//! An uncertain Attempt of any Run blocks its Session's later turns, so the operator Inbox
//! shows it, a conversation turn included, with what it blocks and what its host confirmed. Its
//! owner may decide about it once the host confirmed execution stopped, and SuperTag runs it
//! again on its own when the host confirmed it stopped and it recorded no effect, so a Control
//! Plane restart mid-Attempt loses no work. On SQLite and PostgreSQL.
mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sha2::{Digest, Sha256};
use sqlx::{AnyPool, Connection, Executor, Row};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const BASE: i64 = 1_790_000_000_000;
const OPERATOR: &str = "operator:alice";
const ADA: &str = "user:ada";
const MALLORY: &str = "user:mallory";
/// The lease of an Attempt that never renews it.
const LEASE: i64 = 30_000;
const GRACE: i64 = 60_000;

struct Fixture {
    store: Store,
    host: HostAuthority,
    clock: Arc<AtomicI64>,
    pool: AnyPool,
}

/// Invites the User NAME, who may talk to `tags`, and enrolls one of their devices. The device
/// acts as `user:NAME`.
async fn enroll_client(store: &Store, name: &str, tags: &[&str]) {
    let key = Sha256::digest(format!("client key {name}")).to_vec();
    store
        .invite_user(
            OPERATOR,
            &InviteUserRequest {
                name: name.into(),
                display_name: name.into(),
                operation_id: format!("{name}-key"),
                key_digest: key.clone(),
                allowed_tag_ids: tags.iter().map(|tag| (*tag).into()).collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .enroll(
            &key,
            &EnrollRequest {
                role: PrincipalRole::Client.into(),
                name: name.into(),
                operation_id: format!("{name}-enroll"),
                token_digest: Sha256::digest(format!("client credential {name}")).to_vec(),
            },
        )
        .await
        .unwrap();
}

/// Opens the Control Plane's store at `url`, on the fixture's clock.
async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let observed = clock.clone();
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || observed.load(Ordering::SeqCst))
}

impl Fixture {
    /// Restarts the Control Plane: closes its store and opens the database again.
    async fn restart(&mut self, url: &str) {
        self.store.close().await;
        self.store = open(url, &self.clock).await;
    }

    fn at(&self, ms: i64) {
        self.clock.store(BASE + ms, Ordering::SeqCst);
    }

    /// `principal` writes `text` to `tag`; returns the turn's Run.
    async fn say_to(&self, principal: &str, tag: &str, text: &str) -> Run {
        self.store
            .send_message(
                principal,
                &SendMessageRequest {
                    tag_id: tag.into(),
                    text: text.into(),
                    operation_id: Uuid::new_v4().to_string(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .run
            .unwrap()
    }

    async fn claim(&self) -> Option<Assignment> {
        self.store
            .claim_run(&self.host, &Uuid::new_v4().to_string())
            .await
            .unwrap()
    }

    /// Claims `run_id` and starts its harness.
    async fn running(&self, run_id: &str) -> InspectAttemptRequest {
        let claimed = self.claim().await.expect("a claimable Run");
        assert_eq!(claimed.run.as_ref().unwrap().run_id, run_id);
        let attempt = InspectAttemptRequest {
            run_id: run_id.into(),
            attempt_id: claimed.attempt_id,
            lease_token: claimed.lease_token,
        };
        self.store
            .start_run(
                &self.host,
                &StartRunRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                },
            )
            .await
            .unwrap();
        attempt
    }

    /// The host's Finish, after the lease lapsed: its receipt that execution stopped.
    async fn finish_late(&self, attempt: &InspectAttemptRequest) {
        let run = self
            .store
            .finish_run(
                &self.host,
                &FinishRunRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                    succeeded: true,
                    result: "Done.".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(run.state(), RunState::Uncertain, "{run:?}");
    }

    async fn items(&self, principal: &str) -> Vec<InboxItem> {
        self.store
            .list_inbox_items(
                principal,
                &ListInboxItemsRequest {
                    kind: InboxItemKind::RunAttention as i32,
                    page_size: 100,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .items
            .into_iter()
            .filter(|item| item.key.starts_with("run_attention:"))
            .collect()
    }

    async fn item(&self, principal: &str, run_id: &str) -> InboxItem {
        let items: Vec<_> = self
            .items(principal)
            .await
            .into_iter()
            .filter(|item| item.run_id == run_id)
            .collect();
        assert_eq!(items.len(), 1, "{items:?}");
        items.into_iter().next().unwrap()
    }

    async fn resolve(
        &self,
        principal: &str,
        attempt: &InspectAttemptRequest,
        decision: AttemptDecision,
        confirmed_stopped: bool,
    ) -> Result<AttemptResolution, StoreError> {
        self.store
            .resolve_attempt(
                principal,
                &ResolveAttemptRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    operation_id: Uuid::new_v4().to_string(),
                    decision: decision as i32,
                    evidence:
                        "Resolved from the desktop app: cleanup confirmed per execution report"
                            .into(),
                    confirmed_stopped,
                },
            )
            .await
    }

    async fn state(&self, run_id: &str) -> RunState {
        self.store.get_run(run_id).await.unwrap().state()
    }
}

async fn contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(BASE));
    let store = open(url, &clock).await;
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let host = support::register_host(&store, "laptop").await;
    for tag in ["worker", "helper", "runner"] {
        store.put_tag(tag, "Answer", vec![]).await.unwrap();
    }
    enroll_client(&store, "ada", &["worker", "helper"]).await;
    enroll_client(&store, "mallory", &["worker", "helper"]).await;
    let mut f = Fixture {
        store,
        host,
        clock,
        pool,
    };

    // The Control Plane restarts mid-Attempt, so it never hears how the turn ended: once its
    // lease lapsed it is uncertain, and the person's next message waits.
    let first = f.say_to(ADA, "worker", "Check CI").await;
    let attempt = f.running(&first.run_id).await;
    f.restart(url).await;
    f.at(LEASE);
    assert_eq!(f.store.sweep_expired_attempts().await.unwrap(), 1);
    assert_eq!(f.state(&first.run_id).await, RunState::Uncertain);
    let next = f.say_to(ADA, "worker", "Any news?").await;
    assert_eq!(next.state(), RunState::Queued);
    assert!(f.claim().await.is_none(), "the next turn waits");

    // The operator Inbox shows it, though it is no Project's Run, and so does its owner's.
    let item = f.item(OPERATOR, &first.run_id).await;
    assert_eq!(item.kind(), InboxItemKind::RunAttention);
    assert_eq!(
        item.attempt_id.as_deref(),
        Some(attempt.attempt_id.as_str())
    );
    assert!(item.project_id.is_empty());
    let uncertain = item.uncertain_attempt.clone().unwrap();
    assert_eq!(uncertain.tag_id, "worker");
    assert_eq!(uncertain.session_id, first.session_id);
    assert_eq!(uncertain.blocked_runs, 1);
    let report = uncertain.execution_report.clone().unwrap();
    assert_eq!(report.cleanup(), AttemptCleanup::Unknown);
    assert_eq!(uncertain.auto_resolve_at_ms, 0);
    assert!(
        uncertain.held_reason.contains("not confirmed"),
        "{uncertain:?}"
    );
    assert!(item.reason.contains("1 later turn") || item.reason.contains("One later turn"));
    assert!(!item.reason.contains("Check CI"), "no conversation text");
    f.item(ADA, &first.run_id).await;
    assert!(
        f.items(MALLORY).await.is_empty(),
        "another client sees nothing"
    );

    // Before the host confirms it stopped, its owner cannot decide, nor may it vouch for that.
    assert!(matches!(
        f.resolve(ADA, &attempt, AttemptDecision::Failed, false)
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert!(matches!(
        f.resolve(ADA, &attempt, AttemptDecision::Failed, true)
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // The host's late Finish confirms it stopped. It recorded no effect, so SuperTag runs it
    // again as a new Attempt once the grace period after the lease passed.
    f.finish_late(&attempt).await;
    let uncertain = f
        .item(OPERATOR, &first.run_id)
        .await
        .uncertain_attempt
        .unwrap();
    let report = uncertain.execution_report.clone().unwrap();
    assert_eq!(report.cleanup(), AttemptCleanup::Confirmed);
    assert!(report.complete);
    assert_eq!(uncertain.auto_resolve_at_ms, BASE + LEASE + GRACE);
    assert!(uncertain.held_reason.is_empty());
    f.at(LEASE + GRACE - 1);
    assert_eq!(f.store.sweep_expired_attempts().await.unwrap(), 0);
    assert_eq!(f.state(&first.run_id).await, RunState::Uncertain);
    f.at(LEASE + GRACE);
    assert_eq!(f.store.sweep_expired_attempts().await.unwrap(), 1);
    let requeued = f.store.get_run(&first.run_id).await.unwrap();
    assert_eq!(requeued.state(), RunState::Queued, "{requeued:?}");
    assert!(requeued.result.is_none(), "{requeued:?}");
    let resolution = f
        .store
        .get_attempt_resolution(&f.host, &attempt)
        .await
        .unwrap()
        .unwrap();
    assert!(resolution.automatic, "{resolution:?}");
    assert_eq!(resolution.decision(), AttemptDecision::Retry);
    let audited =
        sqlx::query("SELECT actor, action FROM supertag_v2_audit_entries WHERE target=$1")
            .bind(format!("Run/{}", first.run_id))
            .fetch_all(&f.pool)
            .await
            .unwrap();
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].get::<String, _>("actor"), "control-plane");
    assert_eq!(audited[0].get::<String, _>("action"), "attempt.resolve");
    assert!(f.items(OPERATOR).await.is_empty(), "the item goes with it");
    assert!(matches!(
        f.resolve(OPERATOR, &attempt, AttemptDecision::Retry, true)
            .await,
        Err(StoreError::Conflict(_))
    ));
    // After the redelivery backoff the same Run executes again, as a new Attempt, and completes;
    // then the queue moves on.
    f.at(LEASE + GRACE + 5_000);
    let again = f.running(&first.run_id).await;
    assert_ne!(again.attempt_id, attempt.attempt_id);
    let done = f
        .store
        .finish_run(
            &f.host,
            &FinishRunRequest {
                run_id: again.run_id.clone(),
                attempt_id: again.attempt_id.clone(),
                lease_token: again.lease_token.clone(),
                succeeded: true,
                result: "CI is green.".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(done.state(), RunState::Succeeded, "{done:?}");
    let claimed = f.claim().await.unwrap();
    assert_eq!(claimed.run.unwrap().run_id, next.run_id);
    f.store.cancel_run(&next.run_id).await.unwrap();

    // An Attempt that already said something to the person waits for a person, however long.
    let at = 10 * GRACE;
    f.at(at);
    let said = f.say_to(ADA, "helper", "Deploy it").await;
    let attempt = f.running(&said.run_id).await;
    f.store
        .append_event(
            &AttemptAccess::new(&f.host, &attempt),
            &AppendEventRequest {
                sequence: 1,
                text: "Deploying now.".into(),
                kind: RunEventKind::Message as i32,
            },
        )
        .await
        .unwrap();
    f.restart(url).await;
    f.at(at + LEASE);
    f.store.sweep_expired_attempts().await.unwrap();
    let after = f.say_to(ADA, "helper", "Thanks").await;
    f.finish_late(&attempt).await;
    f.at(at + LEASE + 100 * GRACE);
    assert_eq!(f.store.sweep_expired_attempts().await.unwrap(), 0);
    assert_eq!(f.state(&said.run_id).await, RunState::Uncertain);
    let uncertain = f
        .item(OPERATOR, &said.run_id)
        .await
        .uncertain_attempt
        .unwrap();
    assert_eq!(uncertain.auto_resolve_at_ms, 0);
    assert!(
        uncertain.held_reason.contains("already said something"),
        "{uncertain:?}"
    );
    assert_eq!(
        uncertain.execution_report.unwrap().cleanup(),
        AttemptCleanup::Confirmed
    );
    // Its owner may mark it failed, but only an operator may run it again; no one else decides.
    assert!(matches!(
        f.resolve(MALLORY, &attempt, AttemptDecision::Failed, false)
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        f.resolve(ADA, &attempt, AttemptDecision::Retry, false).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("only an operator")
    ));
    let resolution = f
        .resolve(ADA, &attempt, AttemptDecision::Failed, false)
        .await
        .unwrap();
    assert_eq!(resolution.client_id, "ada");
    assert!(resolution.operator_id.is_empty() && !resolution.automatic);
    assert_eq!(f.state(&said.run_id).await, RunState::Failed);
    assert!(f.items(ADA).await.is_empty());
    let claimed = f.claim().await.unwrap();
    assert_eq!(claimed.run.unwrap().run_id, after.run_id);
    f.store.cancel_run(&after.run_id).await.unwrap();

    // A Run an operator submitted, outside any conversation or Project, is shown too, and an
    // operator who confirmed it stopped may run it again.
    let at = at + 200 * GRACE;
    f.at(at);
    let submitted = f
        .store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: "runner".into(),
                session_id: "manual".into(),
                operation_id: "manual".into(),
                prompt: "Run it".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let attempt = f.running(&submitted.run_id).await;
    f.at(at + LEASE);
    f.store.sweep_expired_attempts().await.unwrap();
    let item = f.item(OPERATOR, &submitted.run_id).await;
    assert_eq!(item.uncertain_attempt.unwrap().blocked_runs, 0);
    assert!(f.items(ADA).await.is_empty(), "a client sees only its own");
    assert!(matches!(
        f.resolve(ADA, &attempt, AttemptDecision::Failed, false)
            .await,
        Err(StoreError::PermissionDenied | StoreError::FailedPrecondition(_))
    ));
    let resolution = f
        .resolve(OPERATOR, &attempt, AttemptDecision::Retry, true)
        .await
        .unwrap();
    assert_eq!(resolution.operator_id, "alice");
    assert_eq!(f.state(&submitted.run_id).await, RunState::Queued);
    assert!(f.items(OPERATOR).await.is_empty());

    f.pool.close().await;
    f.store.close().await;
}

#[tokio::test]
async fn sqlite_uncertain_attempt_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("uncertain.db").display()
    );
    contract(&url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_uncertain_attempt_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_uncertain_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let local = tokio::task::LocalSet::new();
    let outcome = local
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL uncertain Attempt contract failed");
}
