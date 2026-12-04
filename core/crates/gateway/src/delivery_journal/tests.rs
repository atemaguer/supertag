use super::*;
use axum::{Router, body::Body, routing::post};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use supertag_protocol::v2::{ClaimReplyResponse, Reply, ReplyLease, SettleReplyRequest};
use tokio::{net::TcpListener, sync::Notify};
use tonic::transport::{Channel, Endpoint, Server};

#[derive(Clone, Copy)]
pub(crate) enum Mode {
    Transient,
    Revoke,
    Hold,
    /// The first renewal finds the Control Plane gone; every later one is granted.
    Restarted,
}
#[derive(Clone)]
pub(crate) struct Fixture {
    pub(crate) calls: Arc<AtomicUsize>,
    renewal_started: Arc<Notify>,
    provider_progress: Arc<Notify>,
    renewed: Arc<Notify>,
    mode: Mode,
    initial_error: Option<tonic::Code>,
    gateway_token: &'static str,
    account: &'static str,
    /// The reply every claim hands out, with the lease `lease`.
    claimed: Option<Reply>,
    /// Operation IDs of the claims received, in order.
    pub(crate) claims: Arc<Mutex<Vec<String>>>,
    pub(crate) settled: Arc<Mutex<Vec<SettleReplyRequest>>>,
}
impl Fixture {
    pub(crate) fn new(mode: Mode) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            renewal_started: Arc::new(Notify::new()),
            provider_progress: Arc::new(Notify::new()),
            renewed: Arc::new(Notify::new()),
            mode,
            initial_error: None,
            gateway_token: "private-gateway-token",
            account: "account",
            claimed: None,
            claims: Arc::default(),
            settled: Arc::default(),
        }
    }
    /// A Control Plane that hands `reply` to a connector authenticated as `account`.
    pub(crate) fn claiming(
        mut self,
        gateway_token: &'static str,
        account: &'static str,
        reply: Reply,
    ) -> Self {
        self.gateway_token = gateway_token;
        self.account = account;
        self.claimed = Some(reply);
        self
    }
    pub(crate) async fn serve(&self) -> Result<(Channel, AbortOnDrop)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let fixture = self.clone();
        let server = tokio::spawn(async move {
            Server::builder()
                .add_service(supertag_protocol::v2::connector_server::ConnectorServer::new(fixture))
                .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
                .await
                .unwrap();
        });
        let channel = Endpoint::from_shared(format!("http://{address}"))?
            .connect()
            .await?;
        Ok((channel, AbortOnDrop(server)))
    }
    async fn client(&self) -> Result<(ConnectorClient<ProtocolChannel>, AbortOnDrop)> {
        let (channel, server) = self.serve().await?;
        Ok((
            ConnectorClient::new(supertag_protocol::negotiation::bind_current(channel)),
            server,
        ))
    }
}
pub(crate) struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
fn target() -> Claim {
    Claim {
        reply_id: "reply".into(),
        lease_token: "lease".into(),
    }
}

#[test]
fn a_lapsed_claim_settles_uncertain_only_after_the_send_intent() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let journal = Journal::open(&temporary.path().join("state"), "account", "slack")?;
    // Nothing reached the provider: keep the claim so its operation can be replayed.
    journal.save(&Entry::Claim {
        operation_id: "claim".into(),
    })?;
    assert!(!journal.lapsed(target())?);
    assert!(matches!(
        journal.load()?,
        Some(Entry::Claim { operation_id }) if operation_id == "claim"
    ));
    // The request may have been sent: it is never sent again.
    journal.save(&Entry::Sending { target: target() })?;
    assert!(journal.lapsed(target())?);
    assert!(matches!(
        journal.load()?,
        Some(Entry::Settle { target, outcome: Outcome::Uncertain }) if target.reply_id == "reply"
    ));
    Ok(())
}

#[tokio::test]
async fn a_connection_lost_mid_response_is_retried_not_rejected() -> Result<()> {
    // How tonic reports a connection that broke while a response body was being read,
    // for example a dropped WebSocket tunnel: `Unknown` with only the local I/O cause.
    let broken = || {
        tonic::Status::from_error(Box::new(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "connection reset",
        )))
    };
    assert_eq!(broken().code(), tonic::Code::Unknown);
    assert!(
        private_call(async { Err::<(), _>(broken()) }, "accept event")
            .await?
            .is_none()
    );
    assert!(!settle_call(async { Err(broken()) }, "settle reply").await?);
    // A status the Control Plane itself sent is still definitive.
    assert!(
        private_call(
            async { Err::<(), _>(tonic::Status::unknown("rejected")) },
            "accept event"
        )
        .await
        .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn transient_renewals_do_not_pause_or_abandon_held_provider_io() -> Result<()> {
    let fixture = Fixture::new(Mode::Transient);
    let (client, _lease_server) = fixture.client().await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let http_fixture = fixture.clone();
    let router = Router::new().route(
        "/reply",
        post(move || {
            let fixture = http_fixture.clone();
            async move {
                fixture.renewal_started.notified().await;
                Body::from_stream(async_stream::stream! {
                    yield Ok::<_, std::io::Error>("partial-");
                    fixture.renewed.notified().await;
                    yield Ok::<_, std::io::Error>("receipt");
                })
            }
        }),
    );
    let _provider = AbortOnDrop(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    }));
    // Loopback only: a proxy from the environment (such as a sandbox's egress proxy) would
    // relay or buffer the streamed body and break the progress handshake below.
    let provider = reqwest::Client::builder().no_proxy().build()?;
    let work = async {
        let mut response = provider
            .post(format!("http://{address}/reply"))
            .send()
            .await?;
        let first = response.chunk().await?.context("first provider chunk")?;
        assert_eq!(first.as_ref(), b"partial-");
        // Renewal cannot return until the provider future has made progress.
        fixture.provider_progress.notify_one();
        let rest = response.bytes().await?;
        assert_eq!(rest.as_ref(), b"receipt");
        Ok("receipt")
    };
    let result = time::timeout(
        Duration::from_secs(13),
        with_claim_lease(client, "private-gateway-token", "account", &target(), work),
    )
    .await??;
    assert_eq!(result, Some("receipt"));
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 5);
    Ok(())
}

#[tokio::test]
async fn initial_renewal_must_prove_authority_before_provider_poll() -> Result<()> {
    for code in [
        tonic::Code::Unavailable,
        tonic::Code::Cancelled,
        tonic::Code::DeadlineExceeded,
        tonic::Code::FailedPrecondition,
        tonic::Code::PermissionDenied,
    ] {
        let mut fixture = Fixture::new(Mode::Revoke);
        fixture.initial_error = Some(code);
        let (client, _server) = fixture.client().await?;
        let polled = AtomicBool::new(false);
        let result = with_claim_lease(
            client,
            "private-gateway-token",
            "account",
            &target(),
            async {
                polled.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
        assert!(!polled.load(Ordering::SeqCst));
        if code == tonic::Code::PermissionDenied {
            assert!(result.is_err());
        } else {
            assert!(result?.is_none());
        }
    }
    Ok(())
}

#[tokio::test]
async fn explicit_revocation_drops_pending_provider_without_waiting_for_expiry() -> Result<()> {
    let fixture = Fixture::new(Mode::Revoke);
    let (client, _server) = fixture.client().await?;
    let result = time::timeout(
        Duration::from_secs(5),
        with_claim_lease(
            client,
            "private-gateway-token",
            "account",
            &target(),
            std::future::pending::<Result<()>>(),
        ),
    )
    .await??;
    assert!(result.is_none());
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn renewal_timeouts_retry_without_extending_last_proven_deadline() -> Result<()> {
    let fixture = Fixture::new(Mode::Hold);
    let (client, _server) = fixture.client().await?;
    let started = time::Instant::now();
    let result = time::timeout(
        Duration::from_secs(12),
        with_claim_lease(
            client,
            "private-gateway-token",
            "account",
            &target(),
            std::future::pending::<Result<()>>(),
        ),
    )
    .await??;
    assert!(result.is_none());
    assert!(started.elapsed() >= Duration::from_secs(10));
    assert!(
        fixture.calls.load(Ordering::SeqCst) >= 3,
        "timed-out renewal must retry before authority expires"
    );
    Ok(())
}

#[tonic::async_trait]
impl supertag_protocol::v2::connector_server::Connector for Fixture {
    async fn accept_event(
        &self,
        _request: tonic::Request<supertag_protocol::v2::AcceptEventRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::Task>, tonic::Status> {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn accept_slack_event(
        &self,
        _request: tonic::Request<supertag_protocol::v2::AcceptSlackEventRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::AcceptSlackEventResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn accept_github_event(
        &self,
        _request: tonic::Request<supertag_protocol::v2::AcceptGithubEventRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::AcceptGithubEventResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn accept_linear_event(
        &self,
        _request: tonic::Request<supertag_protocol::v2::AcceptLinearEventRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::AcceptLinearEventResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn accept_lark_event(
        &self,
        _request: tonic::Request<supertag_protocol::v2::AcceptLarkEventRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::AcceptLarkEventResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn accept_microsoft_teams_activity(
        &self,
        _request: tonic::Request<supertag_protocol::v2::AcceptMicrosoftTeamsActivityRequest>,
    ) -> Result<
        tonic::Response<supertag_protocol::v2::AcceptMicrosoftTeamsActivityResponse>,
        tonic::Status,
    > {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn get_microsoft_teams_reply_route(
        &self,
        _request: tonic::Request<supertag_protocol::v2::GetMicrosoftTeamsReplyRouteRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::MicrosoftTeamsReplyRoute>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn claim_reply(
        &self,
        request: tonic::Request<supertag_protocol::v2::ClaimReplyRequest>,
    ) -> Result<tonic::Response<ClaimReplyResponse>, tonic::Status> {
        let Some(reply) = self.claimed.clone() else {
            return Err(tonic::Status::unimplemented("lease fixture only"));
        };
        self.claims
            .lock()
            .unwrap()
            .push(request.into_inner().operation_id);
        Ok(tonic::Response::new(ClaimReplyResponse {
            reply: Some(reply),
            lease_token: "lease".into(),
        }))
    }
    async fn renew_reply(
        &self,
        request: tonic::Request<RenewReplyRequest>,
    ) -> Result<tonic::Response<ReplyLease>, tonic::Status> {
        assert_eq!(
            request.metadata().get("authorization").unwrap(),
            format!("Bearer {}", self.gateway_token).as_str()
        );
        assert_eq!(
            request
                .metadata()
                .get(supertag_protocol::CONNECTOR_ACCOUNT_HEADER)
                .unwrap(),
            self.account
        );
        assert_eq!(request.get_ref().reply_id, "reply");
        assert_eq!(request.get_ref().lease_token, "lease");
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(code) = self.initial_error {
            return Err(tonic::Status::new(code, "fixture"));
        }
        if matches!(self.mode, Mode::Restarted) {
            if call == 0 {
                return Err(tonic::Status::unavailable("fixture restarting"));
            }
            return Ok(tonic::Response::new(ReplyLease {
                valid_for_ms: 10_000,
            }));
        }
        if call == 0 {
            return Ok(tonic::Response::new(ReplyLease {
                valid_for_ms: 10_000,
            }));
        }
        self.renewal_started.notify_one();
        match self.mode {
            Mode::Transient => {
                if call == 1 {
                    self.provider_progress.notified().await;
                }
                let code = match call {
                    1 => Some(tonic::Code::Unavailable),
                    2 => Some(tonic::Code::Cancelled),
                    3 => Some(tonic::Code::DeadlineExceeded),
                    _ => None,
                };
                if let Some(code) = code {
                    return Err(tonic::Status::new(code, "fixture"));
                }
                self.renewed.notify_one();
                Ok(tonic::Response::new(ReplyLease {
                    valid_for_ms: 10_000,
                }))
            }
            Mode::Revoke => Err(tonic::Status::failed_precondition("expired")),
            Mode::Hold => std::future::pending().await,
            Mode::Restarted => unreachable!("answered above"),
        }
    }
    async fn settle_reply(
        &self,
        request: tonic::Request<SettleReplyRequest>,
    ) -> Result<tonic::Response<Reply>, tonic::Status> {
        let Some(mut reply) = self.claimed.clone() else {
            return Err(tonic::Status::unimplemented("lease fixture only"));
        };
        let request = request.into_inner();
        reply.state = request.state;
        reply.provider_receipt = request.provider_receipt.clone();
        self.settled.lock().unwrap().push(request);
        Ok(tonic::Response::new(reply))
    }
    async fn claim_connector(
        &self,
        _request: tonic::Request<supertag_protocol::v2::ClaimConnectorRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::ConnectorLease>, tonic::Status> {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn renew_connector(
        &self,
        _request: tonic::Request<supertag_protocol::v2::RenewConnectorRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::ConnectorLease>, tonic::Status> {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
    async fn release_connector(
        &self,
        _request: tonic::Request<supertag_protocol::v2::ReleaseConnectorRequest>,
    ) -> Result<tonic::Response<supertag_protocol::v2::ReleaseConnectorResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("lease fixture only"))
    }
}

#[tokio::test]
async fn shutdown_ends_only_a_held_reply_claim() -> anyhow::Result<()> {
    let shutdown = CancellationToken::new();
    shutdown.cancel();
    // A held claim the Control Plane has not answered ends at shutdown, without its answer; the
    // journal keeps its operation for drain to replay.
    let held = Hold {
        wait: Duration::from_secs(8),
        shutdown: shutdown.clone(),
    };
    assert_eq!(held.wait_ms(), 8_000);
    assert_eq!(held.deadline(), Duration::from_secs(13));
    let unanswered = std::future::pending::<Result<(), tonic::Status>>();
    let at = time::Instant::now();
    assert!(
        claim_call(unanswered, &held, "claim reply")
            .await?
            .is_none()
    );
    assert!(at.elapsed() < Duration::from_secs(1));
    // Drain replays it without a wait, which shutdown does not cut short.
    let replay = Hold {
        shutdown,
        ..Hold::default()
    };
    assert_eq!(
        claim_call(async { Ok::<_, tonic::Status>(7) }, &replay, "claim reply").await?,
        Some(7)
    );
    Ok(())
}

/// What `paced` settles when the provider answers `answers` in turn, and how many sends and
/// fresh credentials that took.
async fn paced_through(answers: Vec<Result<Outcome, Refused>>) -> (Outcome, usize, usize) {
    let answers = std::sync::Mutex::new(answers.into_iter());
    let (sends, mints) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let outcome = paced(
        (),
        |()| async {
            sends.fetch_add(1, Ordering::SeqCst);
            answers.lock().unwrap().next().unwrap()
        },
        || async {
            mints.fetch_add(1, Ordering::SeqCst);
            Some(())
        },
    )
    .await;
    (
        outcome,
        sends.load(Ordering::SeqCst),
        mints.load(Ordering::SeqCst),
    )
}

#[tokio::test]
async fn a_refusal_that_wrote_nothing_is_sent_again_within_bounds() {
    let limited = || Err(Refused::RateLimited(Duration::ZERO));
    let delivered = || {
        Ok(Outcome::Delivered {
            provider_receipt: "1".into(),
        })
    };
    // A rate limit, then a dropped credential, then the reply is written.
    let (outcome, sends, mints) =
        paced_through(vec![limited(), Err(Refused::Unauthorized), delivered()]).await;
    assert!(matches!(outcome, Outcome::Delivered { .. }));
    assert_eq!((sends, mints), (3, 2));
    // A rate limit that outlasts three sends fails the reply.
    let (outcome, sends, _) = paced_through(vec![limited(), limited(), limited()]).await;
    assert!(matches!(outcome, Outcome::Failed));
    assert_eq!(sends, 3);
    // A fresh credential is tried once.
    let (outcome, sends, _) =
        paced_through(vec![Err(Refused::Unauthorized), Err(Refused::Unauthorized)]).await;
    assert!(matches!(outcome, Outcome::Failed));
    assert_eq!(sends, 2);
    // An uncertain send is never repeated.
    let (outcome, sends, _) = paced_through(vec![Ok(Outcome::Uncertain), delivered()]).await;
    assert!(matches!(outcome, Outcome::Uncertain));
    assert_eq!(sends, 1);
}
