//! The Control Plane's public API tier.
//!
//! This tier holds no durable state. It authenticates every caller (operators, Worker Hosts,
//! Gateways and clients) in one authorization layer ([`authorize`]), serves Watch fan-out and
//! transfers, and forwards every call to the state owner over a [`ProtocolChannel`]. The state
//! owner and its controllers live in `supertag-control-plane`. One process serves both, over an
//! in-process channel ([`in_process`]). No file bytes pass through it: artifact and Workspace
//! delivery bytes stay on the Worker Host that produced them, a Volume, or the Workspace's git
//! remote ([`transfers`]). Session checkpoints stay on the Worker Host that wrote them. It could later run as replicas in front of one state owner; no process
//! runs it alone yet.
//!
//! [`Api::routes`] lists every public service. The process serving them puts the protocol fence
//! and then [`Api::authorize`] in front of all of them at once.

mod attempt_safety;
pub mod authorize;
mod conversations;
mod enrollments;
mod host_landings;
pub mod in_process;
mod inbox;
mod inputs;
mod mailbox;
mod manifest_relationships;
mod mcp_effects;
mod memories;
mod metrics;
mod network_logs;
mod operator_access;
mod passthrough;
mod placement;
mod policy;
#[cfg(test)]
mod readiness_tests;
mod run_files;
mod schedules;
mod session_routes;
mod spend;
mod surface_policy;
mod tag_sessions;
mod teams;
pub mod transfers;
mod watch;
mod work_sessions;
mod workspace_mounts;
mod workspaces;

pub use authorize::{Caller, Role};
pub use conversations::ApiConversations;
pub use watch::ApiWatch;

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{Context, ensure};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::v2::{
    operator_client::OperatorClient,
    operator_server::{Operator, OperatorServer},
    projects_client::ProjectsClient,
    projects_server::{Projects, ProjectsServer},
    worker_host_client::WorkerHostClient,
    worker_host_server::{WorkerHost, WorkerHostServer},
    *,
};
use supertag_protocol::{HOST_GENERATION_HEADER, INTERNAL_PRINCIPAL_HEADER, host_generation};
use tonic::{
    Request, Response, Status,
    metadata::{Ascii, MetadataValue},
};

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
const AUTHORIZATION: &str = "authorization";
const PRINCIPAL: &str = INTERNAL_PRINCIPAL_HEADER;
const TIMEOUT: &str = "grpc-timeout";

#[derive(Clone)]
pub struct Api {
    control_plane: ProtocolChannel,
    credentials: Arc<Credentials>,
    /// The Gateway URL `RegisterHost` names for Attempts' data calls, if the deployment set one.
    data_endpoint: Option<Arc<str>>,
    /// The messaging service URL `RegisterHost` names, if the deployment runs one.
    messaging_endpoint: Option<Arc<str>>,
    /// This tier is the messaging service's, which serves only messages between Tags.
    messaging_only: bool,
}

struct Credentials {
    /// This process's internal credential for the state owner.
    internal: MetadataValue<Ascii>,
    /// The admin operator token, as a bearer header value.
    admin: MetadataValue<Ascii>,
    /// The admin operator's principal, such as `operator:local`.
    admin_principal: String,
}

impl Api {
    /// `internal_token` reaches the state owner; the admin operator token and principal come from
    /// process configuration. Every other credential is resolved by the state owner on each call.
    pub fn new(
        control_plane: ProtocolChannel,
        internal_token: String,
        admin_token: String,
        admin_principal: String,
    ) -> anyhow::Result<Self> {
        ensure!(
            internal_token != admin_token,
            "internal and operator tokens must be distinct"
        );
        ensure!(
            admin_principal.strip_prefix("operator:").is_some_and(|id| {
                !id.is_empty()
                    && !id.starts_with("token:")
                    && id.len() <= 255
                    && id.bytes().all(|byte| byte.is_ascii_graphic())
            }),
            "the admin operator principal must be operator:ID and not name an Operator Token"
        );
        ensure!(
            !admin_token.starts_with(supertag_protocol::OPERATOR_TOKEN_SECRET_PREFIX)
                && !admin_token.starts_with(supertag_protocol::AUTH_KEY_SECRET_PREFIX)
                && !admin_token.starts_with(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            "the admin operator token must not look like an issued credential"
        );
        Ok(Self {
            control_plane,
            credentials: Arc::new(Credentials {
                internal: bearer(&internal_token).context("invalid internal credential")?,
                admin: bearer(&admin_token).context("invalid operator token")?,
                admin_principal,
            }),
            data_endpoint: None,
            messaging_endpoint: None,
            messaging_only: false,
        })
    }

    /// Names `endpoint`, a Gateway that forwards Attempts' data calls to this Control Plane,
    /// in every `RegisterHost` response, so a Worklet can tell its Workers to send their data calls
    /// there. The endpoint is advice to the host: it grants nothing, and the Attempt credential
    /// is checked on every data call wherever it arrives.
    pub fn with_data_endpoint(mut self, endpoint: String) -> Self {
        self.data_endpoint = Some(endpoint.into());
        self
    }

    /// Names `endpoint`, a separate messaging service over this Control Plane's database, in every
    /// `RegisterHost` response, so a Worklet's Workers send it their calls about messages
    /// between Tags. As with the data endpoint, naming it grants nothing.
    pub fn with_messaging_endpoint(mut self, endpoint: String) -> Self {
        self.messaging_endpoint = Some(endpoint.into());
        self
    }

    /// Every service of a separate messaging service's listener: messages between Tags, for
    /// Attempts, and health. `shutdown` ends open subscriptions.
    pub async fn messaging_routes(
        mut self,
        shutdown: tokio_util::sync::CancellationToken,
    ) -> tonic::service::Routes {
        use tonic::server::NamedService;
        self.messaging_only = true;
        let (health, health_service) = tonic_health::server::health_reporter();
        for name in [
            attempt_mailbox_server::AttemptMailboxServer::<Self>::NAME,
            attempt_messaging_server::AttemptMessagingServer::<mailbox::ApiMessaging>::NAME,
        ] {
            health
                .set_service_status(name, tonic_health::ServingStatus::Serving)
                .await;
        }
        let mut routes = tonic::service::Routes::builder();
        routes
            .add_service(self.negotiation_service())
            .add_service(self.attempt_mailbox_service())
            .add_service(self.attempt_messaging_service(shutdown))
            .add_service(health_service);
        routes.routes()
    }

    pub fn operator_service(&self) -> OperatorServer<Self> {
        OperatorServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    pub fn worker_host_service(&self) -> WorkerHostServer<Self> {
        WorkerHostServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    /// Worker Hosts, Gateways and clients negotiate their protocol version here before any other
    /// call; [`supertag_protocol::negotiation::fence`] refuses a call that did not. Negotiation
    /// carries no credential, so the negotiated role grants nothing.
    pub fn negotiation_service(
        &self,
    ) -> protocol_negotiation_server::ProtocolNegotiationServer<
        supertag_protocol::negotiation::Negotiator,
    > {
        supertag_protocol::negotiation::Negotiator::new(
            ServiceRole::ControlPlane,
            &[
                ServiceRole::WorkerHost,
                ServiceRole::Client,
                ServiceRole::Gateway,
            ],
        )
        .service()
    }

    /// Every service of the public listener: the operator, client, Worker Host and Gateway API,
    /// enrollment, transfers, Watch fan-out, and health. Gateway services are relayed to the state
    /// owner over `state_owner`. `shutdown` ends open Watch streams.
    pub async fn routes(
        &self,
        transfers: transfers::ApiTransfers,
        state_owner: tonic::transport::Channel,
        shutdown: tokio_util::sync::CancellationToken,
    ) -> tonic::service::Routes {
        use passthrough::Passthrough;
        use tonic::server::NamedService;
        let (health, health_service) = tonic_health::server::health_reporter();
        let mut names = Vec::new();
        let mut routes = tonic::service::Routes::builder();
        macro_rules! add {
            ($($service:expr),* $(,)?) => {$({
                let service = $service;
                fn name<S: NamedService>(_: &S) -> &'static str {
                    S::NAME
                }
                names.push(name(&service));
                routes.add_service(service);
            })*};
        }
        let internal = self.credentials.internal.clone();
        add!(
            self.negotiation_service(),
            self.operator_service(),
            self.operator_access_service(),
            self.enrollments_service(),
            self.conversations_service(shutdown.clone()),
            self.worker_host_service(),
            transfers.artifact_catalog_service(),
            transfers.artifact_volumes_service(),
            transfers.volume_objects_service(),
            self.workspace_volumes_service(),
            self.placement_service(),
            self.auth_keys_service(),
            self.users_service(),
            self.attempt_workspace_mounts_service(),
            transfers.attempt_artifacts_service(),
            transfers.artifact_sources_service(),
            transfers.clone().service(),
            self.projects_service(),
            self.live_inputs_service(),
            self.attempt_inputs_service(),
            self.teams_service(),
            self.attempt_workstreams_service(),
            self.mailbox_service(),
            self.inbox_service(),
            transfers.workspaces_service(),
            transfers.workspace_git_access_service(),
            self.workspace_credentials_service(),
            self.workspace_landings_service(),
            self.host_landings_service(),
            self.policy_service(),
            self.manifest_relationships_service(),
            self.surface_policy_service(),
            self.work_sessions_service(),
            self.attempt_work_sessions_service(),
            self.attempt_mailbox_service(),
            self.attempt_messaging_service(shutdown.clone()),
            transfers.attempt_tag_sessions_service(),
            self.schedules_service(),
            self.attempt_schedules_service(),
            self.memories_service(),
            self.network_logs_service(),
            self.run_files_service(),
            self.attempt_run_files_service(),
            self.attempt_memory_service(),
            self.attempt_mcp_effects_service(),
            self.attempt_changed_paths_service(),
            self.attempt_effects_service(),
            self.session_routes_service(),
            self.spend_service(),
            self.metrics_service(),
            self.project_overview_service(),
            self.operator_events_service(shutdown),
            Passthrough::<connector_server::ConnectorServer<()>>::new(
                state_owner.clone(),
                internal.clone()
            ),
            Passthrough::<reply_progress_server::ReplyProgressServer<()>>::new(
                state_owner.clone(),
                internal.clone()
            ),
            Passthrough::<operator_notifications_server::OperatorNotificationsServer<()>>::new(
                state_owner.clone(),
                internal.clone()
            ),
            // Operators configure Triggers; Gateways read them and deliver events.
            Passthrough::<triggers_server::TriggersServer<()>>::new(state_owner, internal),
        );
        for name in names {
            health
                .set_service_status(name, tonic_health::ServingStatus::Serving)
                .await;
        }
        routes.add_service(health_service);
        routes.routes()
    }

    pub fn projects_service(&self) -> ProjectsServer<Self> {
        ProjectsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    /// Forwards a call with the caller's principal. A host caller's call also carries its
    /// registered generation.
    async fn forward<T, R, F>(
        &self,
        request: Request<T>,
        call: impl FnOnce(ProtocolChannel, Request<T>) -> F,
    ) -> Result<Response<R>, Status>
    where
        F: Future<Output = Result<Response<R>, Status>>,
    {
        let timeout = request_budget(&request)?;
        let deadline = tokio::time::Instant::now() + timeout;
        tokio::time::timeout_at(deadline, async {
            let caller = self.caller(&request).await?;
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(Status::deadline_exceeded("Control Plane request timed out"));
            }
            let mut upstream =
                self.credentials
                    .upstream(request.into_inner(), caller.identity()?, remaining);
            caller.mark_user(upstream.metadata_mut())?;
            if caller.role == Role::Host {
                upstream
                    .metadata_mut()
                    .insert(HOST_GENERATION_HEADER, caller.generation.into());
            }
            call(self.control_plane.clone(), upstream).await
        })
        .await
        .map_err(|_| Status::deadline_exceeded("Control Plane request timed out"))?
        .map_err(supertag_protocol::upstream_status)
    }

    /// Forwards a Worker Host call. A `registered` call must name the host's current generation.
    async fn forward_host<T, R, F>(
        &self,
        request: Request<T>,
        registered: bool,
        call: impl FnOnce(ProtocolChannel, Request<T>) -> F,
    ) -> Result<Response<R>, Status>
    where
        F: Future<Output = Result<Response<R>, Status>>,
    {
        let timeout = request_budget(&request)?;
        let deadline = tokio::time::Instant::now() + timeout;
        tokio::time::timeout_at(deadline, async {
            let host = self.caller(&request).await?;
            if host.role != Role::Host {
                return Err(Status::permission_denied(
                    "caller is not allowed to use this method",
                ));
            }
            if registered && host_generation(&request)? != host.generation {
                return Err(Status::permission_denied(
                    "Worker Host generation is no longer current",
                ));
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(Status::deadline_exceeded("Control Plane request timed out"));
            }
            let mut upstream =
                self.credentials
                    .upstream(request.into_inner(), host.identity()?, remaining);
            if registered {
                upstream
                    .metadata_mut()
                    .insert(HOST_GENERATION_HEADER, host.generation.into());
            }
            call(self.control_plane.clone(), upstream)
                .await
                .map_err(supertag_protocol::upstream_status)
        })
        .await
        .map_err(|_| Status::deadline_exceeded("Control Plane request timed out"))?
    }

    /// Forwards a call made with an Attempt credential. The state owner resolves the credential,
    /// named by its digest, to the one Attempt it may act for.
    async fn forward_attempt<T, R, F>(
        &self,
        request: Request<T>,
        call: impl FnOnce(ProtocolChannel, Request<T>) -> F,
    ) -> Result<Response<R>, Status>
    where
        F: Future<Output = Result<Response<R>, Status>>,
    {
        let timeout = request_budget(&request)?;
        let deadline = tokio::time::Instant::now() + timeout;
        tokio::time::timeout_at(deadline, async {
            let caller = self.attempt_caller(&request).await?;
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(Status::deadline_exceeded("Control Plane request timed out"));
            }
            let upstream =
                self.credentials
                    .upstream(request.into_inner(), caller.identity()?, remaining);
            call(self.control_plane.clone(), upstream)
                .await
                .map_err(supertag_protocol::upstream_status)
        })
        .await
        .map_err(|_| Status::deadline_exceeded("Control Plane request timed out"))?
    }

    /// The caller of a call that must carry an Attempt credential.
    pub(crate) async fn attempt_caller<T>(&self, request: &Request<T>) -> Result<Caller, Status> {
        let caller = self.caller(request).await?;
        if caller.role != Role::Attempt {
            return Err(Status::permission_denied(
                "caller is not allowed to use this method",
            ));
        }
        Ok(caller)
    }

    /// Checks that a Worker Host call names its current generation, for calls that do not forward.
    pub(crate) async fn registered_host<T>(&self, request: &Request<T>) -> Result<Caller, Status> {
        let host = self.caller(request).await?;
        if host.role != Role::Host || host_generation(request)? != host.generation {
            return Err(Status::permission_denied(
                "Worker Host generation is no longer current",
            ));
        }
        Ok(host)
    }
}

impl Credentials {
    fn upstream<T>(
        &self,
        message: T,
        identity: MetadataValue<Ascii>,
        timeout: Duration,
    ) -> Request<T> {
        // Rebuild metadata and extensions so caller claims are never forwarded.
        let mut upstream = Request::new(message);
        upstream
            .metadata_mut()
            .insert(AUTHORIZATION, self.internal.clone());
        upstream.metadata_mut().insert(PRINCIPAL, identity);
        upstream.set_timeout(timeout);
        upstream
    }
}

fn bearer(token: &str) -> anyhow::Result<MetadataValue<Ascii>> {
    ensure!(valid_bearer_token(token), "invalid bearer token format");
    let mut value = format!("Bearer {token}")
        .parse::<MetadataValue<Ascii>>()
        .context("invalid bearer metadata")?;
    value.set_sensitive(true);
    Ok(value)
}

fn valid_bearer_token(token: &str) -> bool {
    let body = token.trim_end_matches('=');
    !body.is_empty()
        && token.len() <= 512
        && body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
}

fn request_budget<T>(request: &Request<T>) -> Result<Duration, Status> {
    let timeout = client_timeout(request)?.min(CALL_TIMEOUT);
    if timeout.is_zero() {
        return Err(Status::deadline_exceeded("request deadline elapsed"));
    }
    Ok(timeout)
}

fn client_timeout<T>(request: &Request<T>) -> Result<Duration, Status> {
    let values = request.metadata().get_all(TIMEOUT);
    let mut timeouts = values.iter();
    let Some(value) = timeouts.next() else {
        return Ok(CALL_TIMEOUT);
    };
    let invalid = || Status::invalid_argument("invalid grpc-timeout");
    if timeouts.next().is_some() {
        return Err(invalid());
    }
    let bytes = value.as_encoded_bytes();
    let Some((&unit, digits)) = bytes.split_last() else {
        return Err(invalid());
    };
    if digits.is_empty() || digits.len() > 8 || !digits.iter().all(u8::is_ascii_digit) {
        return Err(invalid());
    }
    let value = digits
        .iter()
        .fold(0_u64, |value, digit| value * 10 + u64::from(digit - b'0'));
    match unit {
        b'H' => Ok(Duration::from_secs(value * 3_600)),
        b'M' => Ok(Duration::from_secs(value * 60)),
        b'S' => Ok(Duration::from_secs(value)),
        b'm' => Ok(Duration::from_millis(value)),
        b'u' => Ok(Duration::from_micros(value)),
        b'n' => Ok(Duration::from_nanos(value)),
        _ => Err(invalid()),
    }
}

fn operator_client(channel: ProtocolChannel) -> OperatorClient<ProtocolChannel> {
    OperatorClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

fn worker_host_client(channel: ProtocolChannel) -> WorkerHostClient<ProtocolChannel> {
    WorkerHostClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

fn projects_client(channel: ProtocolChannel) -> ProjectsClient<ProtocolChannel> {
    ProjectsClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

#[tonic::async_trait]
impl Projects for Api {
    async fn set_success_criterion(
        &self,
        request: Request<SuccessCriterion>,
    ) -> Result<Response<Outcome>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel)
                .set_success_criterion(request)
                .await
        })
        .await
    }

    async fn record_observation(
        &self,
        request: Request<CriterionObservation>,
    ) -> Result<Response<Outcome>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).record_observation(request).await
        })
        .await
    }

    async fn get_outcome(
        &self,
        request: Request<GetOutcomeRequest>,
    ) -> Result<Response<Outcome>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).get_outcome(request).await
        })
        .await
    }

    async fn decide_delegation(
        &self,
        request: Request<DecideDelegationRequest>,
    ) -> std::result::Result<Response<ProjectDelegation>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).decide_delegation(request).await
        })
        .await
    }

    async fn list_delegations(
        &self,
        request: Request<ListDelegationsRequest>,
    ) -> std::result::Result<Response<ListDelegationsResponse>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).list_delegations(request).await
        })
        .await
    }

    async fn create_project(
        &self,
        request: Request<CreateProjectRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).create_project(request).await
        })
        .await
    }

    async fn recover_project(
        &self,
        request: Request<RecoverProjectRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).recover_project(request).await
        })
        .await
    }

    async fn get_project(
        &self,
        request: Request<GetProjectRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).get_project(request).await
        })
        .await
    }

    async fn list_projects(
        &self,
        request: Request<ListProjectsRequest>,
    ) -> Result<Response<ListProjectsResponse>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).list_projects(request).await
        })
        .await
    }

    async fn list_commit_reviews(
        &self,
        request: Request<ListProjectCommitReviewsRequest>,
    ) -> Result<Response<ListProjectCommitReviewsResponse>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).list_commit_reviews(request).await
        })
        .await
    }

    async fn set_limits(
        &self,
        request: Request<SetProjectLimitsRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).set_limits(request).await
        })
        .await
    }

    async fn set_runtime_actions(
        &self,
        request: Request<SetProjectRuntimeActionsRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).set_runtime_actions(request).await
        })
        .await
    }

    async fn set_instructions(
        &self,
        request: Request<SetProjectInstructionsRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).set_instructions(request).await
        })
        .await
    }

    async fn list_tasks(
        &self,
        request: Request<ListProjectTasksRequest>,
    ) -> Result<Response<ListProjectTasksResponse>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).list_tasks(request).await
        })
        .await
    }

    async fn create_task(
        &self,
        request: Request<CreateProjectTaskRequest>,
    ) -> Result<Response<ProjectTask>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).create_task(request).await
        })
        .await
    }

    async fn update_task(
        &self,
        request: Request<UpdateProjectTaskRequest>,
    ) -> Result<Response<UpdateProjectTaskResponse>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).update_task(request).await
        })
        .await
    }

    async fn pause_project(
        &self,
        request: Request<ProjectActionRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).pause_project(request).await
        })
        .await
    }

    async fn resume_project(
        &self,
        request: Request<ProjectActionRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).resume_project(request).await
        })
        .await
    }

    async fn cancel_project(
        &self,
        request: Request<ProjectActionRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).cancel_project(request).await
        })
        .await
    }

    async fn review_project(
        &self,
        request: Request<ReviewProjectRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).review_project(request).await
        })
        .await
    }

    async fn complete_project(
        &self,
        request: Request<CompleteProjectRequest>,
    ) -> Result<Response<Project>, Status> {
        self.forward(request, |channel, request| async {
            projects_client(channel).complete_project(request).await
        })
        .await
    }
}

#[tonic::async_trait]
impl Operator for Api {
    async fn get_reply_delivery(
        &self,
        request: Request<GetReplyDeliveryRequest>,
    ) -> Result<Response<ReplyDelivery>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_reply_delivery(request).await
        })
        .await
    }

    async fn list_reply_deliveries(
        &self,
        request: Request<ListReplyDeliveriesRequest>,
    ) -> Result<Response<ListReplyDeliveriesResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel)
                .list_reply_deliveries(request)
                .await
        })
        .await
    }

    async fn resolve_reply(
        &self,
        request: Request<ResolveReplyRequest>,
    ) -> Result<Response<ReplyDelivery>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).resolve_reply(request).await
        })
        .await
    }

    async fn list_hosts(
        &self,
        request: Request<ListHostsRequest>,
    ) -> Result<Response<ListHostsResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).list_hosts(request).await
        })
        .await
    }

    async fn get_host(
        &self,
        request: Request<GetHostRequest>,
    ) -> Result<Response<WorkerHostStatus>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_host(request).await
        })
        .await
    }

    async fn set_host_draining(
        &self,
        request: Request<SetHostDrainingRequest>,
    ) -> Result<Response<WorkerHostStatus>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).set_host_draining(request).await
        })
        .await
    }

    async fn bind_host_tags(
        &self,
        request: Request<BindHostTagsRequest>,
    ) -> Result<Response<WorkerHostStatus>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).bind_host_tags(request).await
        })
        .await
    }

    async fn unbind_host_tags(
        &self,
        request: Request<UnbindHostTagsRequest>,
    ) -> Result<Response<WorkerHostStatus>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).unbind_host_tags(request).await
        })
        .await
    }

    async fn create_auth_key(
        &self,
        request: Request<CreateAuthKeyRequest>,
    ) -> Result<Response<AuthKey>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).create_auth_key(request).await
        })
        .await
    }

    async fn put_tag(&self, request: Request<PutTagRequest>) -> Result<Response<Tag>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).put_tag(request).await
        })
        .await
    }

    async fn get_tag(&self, request: Request<GetTagRequest>) -> Result<Response<Tag>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_tag(request).await
        })
        .await
    }

    async fn get_tag_settlement(
        &self,
        request: Request<GetTagRequest>,
    ) -> Result<Response<TagSettlement>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_tag_settlement(request).await
        })
        .await
    }

    async fn retire_tag(
        &self,
        request: Request<RetireTagRequest>,
    ) -> Result<Response<RetireTagResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).retire_tag(request).await
        })
        .await
    }

    async fn list_tags(
        &self,
        request: Request<ListTagsRequest>,
    ) -> Result<Response<ListTagsResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).list_tags(request).await
        })
        .await
    }

    async fn get_organization(
        &self,
        request: Request<GetOrganizationRequest>,
    ) -> Result<Response<Organization>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_organization(request).await
        })
        .await
    }

    async fn get_server_info(
        &self,
        request: Request<GetServerInfoRequest>,
    ) -> Result<Response<ServerInfo>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_server_info(request).await
        })
        .await
    }

    async fn submit_run(
        &self,
        request: Request<SubmitRunRequest>,
    ) -> Result<Response<Run>, Status> {
        supertag_protocol::crash_point("api.submit", "before-forward");
        let run = self
            .forward(request, |channel, request| async {
                operator_client(channel).submit_run(request).await
            })
            .await?;
        supertag_protocol::crash_point("api.submit", "after-forward");
        Ok(run)
    }

    async fn list_runs(
        &self,
        request: Request<ListRunsRequest>,
    ) -> Result<Response<ListRunsResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).list_runs(request).await
        })
        .await
    }

    async fn get_run(&self, request: Request<GetRunRequest>) -> Result<Response<Run>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_run(request).await
        })
        .await
    }

    async fn get_session_delivery(
        &self,
        request: Request<GetSessionDeliveryRequest>,
    ) -> Result<Response<SessionDelivery>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).get_session_delivery(request).await
        })
        .await
    }

    async fn list_native_usage(
        &self,
        request: Request<ListNativeUsageRequest>,
    ) -> Result<Response<ListNativeUsageResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).list_native_usage(request).await
        })
        .await
    }

    async fn list_events(
        &self,
        request: Request<ListEventsRequest>,
    ) -> Result<Response<ListEventsResponse>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).list_events(request).await
        })
        .await
    }

    async fn cancel_run(
        &self,
        request: Request<CancelRunRequest>,
    ) -> Result<Response<Run>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).cancel_run(request).await
        })
        .await
    }

    async fn resolve_attempt(
        &self,
        request: Request<ResolveAttemptRequest>,
    ) -> Result<Response<AttemptResolution>, Status> {
        self.forward(request, |channel, request| async {
            operator_client(channel).resolve_attempt(request).await
        })
        .await
    }
}

#[tonic::async_trait]
impl WorkerHost for Api {
    async fn get_attempt_history(
        &self,
        request: Request<GetAttemptHistoryRequest>,
    ) -> Result<Response<AttemptHistory>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel)
                .get_attempt_history(request)
                .await
        })
        .await
    }

    async fn get_context_pins(
        &self,
        request: Request<GetContextPinsRequest>,
    ) -> Result<Response<ContextResolutionManifest>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel).get_context_pins(request).await
        })
        .await
    }

    async fn commit_context_resolution(
        &self,
        request: Request<CommitContextResolutionRequest>,
    ) -> Result<Response<ContextResolutionManifest>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel)
                .commit_context_resolution(request)
                .await
        })
        .await
    }
    async fn report_host(
        &self,
        request: Request<ReportHostRequest>,
    ) -> Result<Response<WorkerHostStatus>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).report_host(request).await
        })
        .await
    }

    async fn ask_question(
        &self,
        request: Request<AskQuestionRequest>,
    ) -> Result<Response<ProjectQuestion>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel).ask_question(request).await
        })
        .await
    }

    async fn get_attempt_capabilities(
        &self,
        request: Request<GetAttemptCapabilitiesRequest>,
    ) -> Result<Response<AttemptCapabilities>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel)
                .get_attempt_capabilities(request)
                .await
        })
        .await
    }

    async fn register_host(
        &self,
        request: Request<RegisterHostRequest>,
    ) -> Result<Response<HostRecord>, Status> {
        let mut record = self
            .forward_host(request, false, |channel, request| async {
                worker_host_client(channel).register_host(request).await
            })
            .await?;
        if let Some(endpoint) = &self.data_endpoint {
            record.get_mut().data_endpoint = endpoint.to_string();
        }
        if let Some(endpoint) = &self.messaging_endpoint {
            record.get_mut().messaging_endpoint = endpoint.to_string();
        }
        Ok(record)
    }

    async fn claim_run(
        &self,
        request: Request<ClaimRunRequest>,
    ) -> Result<Response<ClaimRunResponse>, Status> {
        supertag_protocol::crash_point("api.claim", "before-forward");
        let claim = self
            .forward_host(request, true, |channel, request| async {
                worker_host_client(channel).claim_run(request).await
            })
            .await?;
        if claim.get_ref().assignment.is_some() {
            supertag_protocol::crash_point("api.claim", "after-forward");
        }
        Ok(claim)
    }

    async fn start_run(
        &self,
        request: Request<StartRunRequest>,
    ) -> Result<Response<StartRunResponse>, Status> {
        supertag_protocol::crash_point("api.start", "before-forward");
        let run = self
            .forward_host(request, true, |channel, request| async {
                worker_host_client(channel).start_run(request).await
            })
            .await?;
        supertag_protocol::crash_point("api.start", "after-forward");
        Ok(run)
    }

    async fn inspect_attempt(
        &self,
        request: Request<InspectAttemptRequest>,
    ) -> Result<Response<Run>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).inspect_attempt(request).await
        })
        .await
    }

    async fn renew_attempt(
        &self,
        request: Request<InspectAttemptRequest>,
    ) -> Result<Response<AttemptAuthority>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).renew_attempt(request).await
        })
        .await
    }

    async fn get_attempt_resolution(
        &self,
        request: Request<InspectAttemptRequest>,
    ) -> Result<Response<GetAttemptResolutionResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .get_attempt_resolution(request)
                .await
        })
        .await
    }

    async fn reclaim_attempt(
        &self,
        request: Request<ReclaimAttemptRequest>,
    ) -> Result<Response<AttemptResolution>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).reclaim_attempt(request).await
        })
        .await
    }

    async fn report_applied_limits(
        &self,
        request: Request<ReportAppliedLimitsRequest>,
    ) -> Result<Response<ReportAppliedLimitsResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .report_applied_limits(request)
                .await
        })
        .await
    }

    async fn report_cleanup_failure(
        &self,
        request: Request<ReportCleanupFailureRequest>,
    ) -> Result<Response<ReportCleanupFailureResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .report_cleanup_failure(request)
                .await
        })
        .await
    }

    async fn report_network_log(
        &self,
        request: Request<ReportNetworkLogRequest>,
    ) -> Result<Response<ReportNetworkLogResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel)
                .report_network_log(request)
                .await
        })
        .await
    }

    async fn report_waiting_for_holder(
        &self,
        request: Request<ReportWaitingForHolderRequest>,
    ) -> Result<Response<Run>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .report_waiting_for_holder(request)
                .await
        })
        .await
    }

    async fn get_checkpoint(
        &self,
        request: Request<InspectAttemptRequest>,
    ) -> Result<Response<GetCheckpointResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).get_checkpoint(request).await
        })
        .await
    }

    async fn reserve_checkpoint(
        &self,
        request: Request<CommitCheckpointRequest>,
    ) -> Result<Response<CheckpointReference>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .reserve_checkpoint(request)
                .await
        })
        .await
    }

    async fn put_trace_object(
        &self,
        request: Request<PutTraceObjectRequest>,
    ) -> Result<Response<PutTraceObjectResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).put_trace_object(request).await
        })
        .await
    }

    async fn close_trace(
        &self,
        request: Request<CloseTraceRequest>,
    ) -> Result<Response<CloseTraceResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).close_trace(request).await
        })
        .await
    }

    async fn index_trace_steps(
        &self,
        request: Request<IndexTraceStepsRequest>,
    ) -> Result<Response<IndexTraceStepsResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).index_trace_steps(request).await
        })
        .await
    }

    async fn commit_checkpoint(
        &self,
        request: Request<CommitCheckpointRequest>,
    ) -> Result<Response<CheckpointReference>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel).commit_checkpoint(request).await
        })
        .await
    }

    async fn list_held_checkpoints(
        &self,
        request: Request<ListHeldCheckpointsRequest>,
    ) -> Result<Response<ListHeldCheckpointsResponse>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .list_held_checkpoints(request)
                .await
        })
        .await
    }

    async fn report_attempt_milestone(
        &self,
        request: Request<ReportAttemptMilestoneRequest>,
    ) -> Result<Response<ReportAttemptMilestoneResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel)
                .report_attempt_milestone(request)
                .await
        })
        .await
    }

    async fn resolve_workspace_ref(
        &self,
        request: Request<ResolveWorkspaceRefRequest>,
    ) -> Result<Response<Run>, Status> {
        self.forward_host(request, true, |channel, request| async {
            worker_host_client(channel)
                .resolve_workspace_ref(request)
                .await
        })
        .await
    }

    async fn report_attempt_usage(
        &self,
        request: Request<ReportAttemptUsageRequest>,
    ) -> Result<Response<ReportAttemptUsageResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel)
                .report_attempt_usage(request)
                .await
        })
        .await
    }

    async fn append_event(
        &self,
        request: Request<AppendEventRequest>,
    ) -> Result<Response<RunEvent>, Status> {
        supertag_protocol::crash_point("api.append-event", "before-forward");
        let event = self
            .forward_attempt(request, |channel, request| async {
                worker_host_client(channel).append_event(request).await
            })
            .await?;
        supertag_protocol::crash_point("api.append-event", "after-forward");
        Ok(event)
    }

    async fn publish_text(
        &self,
        request: Request<PublishRunTextRequest>,
    ) -> Result<Response<PublishRunTextResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            worker_host_client(channel).publish_text(request).await
        })
        .await
    }

    async fn finish_run(
        &self,
        request: Request<FinishRunRequest>,
    ) -> Result<Response<Run>, Status> {
        supertag_protocol::crash_point("api.finish", "before-forward");
        let run = self
            .forward_host(request, true, |channel, request| async {
                worker_host_client(channel).finish_run(request).await
            })
            .await?;
        supertag_protocol::crash_point("api.finish", "after-forward");
        Ok(run)
    }
}

#[cfg(test)]
mod tests;
