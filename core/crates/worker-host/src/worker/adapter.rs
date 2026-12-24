pub(crate) mod artifact_acquisition;
mod artifact_capture;
mod effects;
mod inputs;
mod limits;
mod mcp;
mod messaging;
mod questions;
mod review_artifacts;
mod schedules;
mod tag_sessions;
mod text;
mod tools;
mod trace;
mod work_sessions;
pub(crate) mod workspace;
pub(crate) use workspace::RemoteWorkspace;
mod workstreams;

use std::{
    collections::HashSet,
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, ensure};
use prost::Message;
use supertag_protocol::redaction::{
    SensitiveValue, redact_text, sensitive_environment_values, unique_sensitive_values,
};
use supertag_protocol::{
    MAX_CHECKPOINT_BYTES, MAX_MESSAGE_BYTES, authenticated_request, matches_bearer,
    v2::{
        AdapterBootstrap, AppendEventRequest, AppliedExecutionLimits, Assignment, AttemptAuthority,
        ConfirmExecutionLimitsResponse, ExecutionLimits, GetAttemptCapabilitiesRequest,
        GetAttemptHistoryRequest, HarnessAttachRequest, HarnessAttempt, HarnessCompleteRequest,
        HarnessCompleteResponse, HarnessKind, HarnessPublishRequest, HarnessPublishTextRequest,
        HarnessPublishTextResponse, HarnessSettleLiveInputRequest, HarnessTakeLiveInputRequest,
        HarnessUsageRequest, InspectAttemptRequest, LiveInput, ProjectSignal,
        ReportAppliedLimitsRequest, ReportAttemptUsageRequest, ReportAttemptUsageResponse,
        ReportedCostLimit, ResolvedSkill, Run, RunEvent, RunEventKind, RunState, SessionCheckpoint,
        TakeInputResponse,
        harness_server::{Harness, HarnessServer},
    },
    validate_checkpoint_reference,
};
use tokio::{
    io::AsyncWriteExt,
    net::TcpListener,
    process::{Child, Command},
    sync::{Mutex, Semaphore},
    time::{self, Instant},
};
use tokio_stream::wrappers::TcpListenerStream;
use tokio_util::sync::CancellationToken;
use tonic::{Request, Response, Status, transport::Server};

/// The Worker Host's state directory, for the adapter: a Run's commands never read it.
pub(crate) const HOST_STATE_DIRECTORY: &str = "SUPERTAG_HOST_STATE_DIRECTORY";
use uuid::Uuid;

use crate::worker::{Settings, WorkerOptions};
use crate::{
    AttemptClients, RegisteredInputs,
    artifact_snapshots::Snapshots,
    worker::guardian::{MAX_BOOTSTRAP_BYTES, monotonic_now_ns},
    worklet::{
        HostStorage,
        authority::{AttemptClient, Lease},
    },
};

#[derive(Clone)]
struct Bridge {
    token: String,
    assignment: Assignment,
    checkpoint: Option<SessionCheckpoint>,
    resolved_skills: Vec<ResolvedSkill>,
    attempt_token: String,
    host: AttemptClient,
    /// The Attempt's lease, which the Worklet lends: every renewal and lease check goes through
    /// it.
    lease: Lease,
    harness: HarnessKind,
    coordination: AttemptClients,
    /// The host storage the Worklet lends for what the Attempt reads, captures, or reviews.
    storage: HostStorage,
    state: Arc<Mutex<AttemptState>>,
    attached: Arc<AtomicBool>,
    inputs: inputs::InputLane,
    workspace: Option<workspace::RemoteWorkspace>,
    mcp: Option<Arc<crate::worker::mcp::AttemptMcp>>,
    mcp_lane: Arc<Mutex<()>>,
    artifact_checkout: Option<(PathBuf, Snapshots)>,
    artifact_inputs: Option<crate::artifact_inputs::Inputs>,
    artifact_capacity: Arc<Semaphore>,
    /// Secrets this host knows, hidden from every text the harness sends upstream.
    secrets: Arc<Vec<SensitiveValue>>,
    /// The message the harness is writing now.
    text: text::SharedTextStream,
    /// Counts activity lines that name the memory folder, when the turn has one.
    memory_watch: Option<Arc<crate::memory_stats::Watch>>,
    /// The protocol minor the Worklet and its Control Plane both speak.
    protocol_minor: u32,
    /// What the Worker learned mid-Run that narrows its native tool calls.
    tool_authority: Arc<std::sync::Mutex<tools::ToolAuthority>>,
    /// The Attempt's checkout is attached to the operator's mascc, whose conflict warnings the
    /// adapter may report.
    reports_to_mascc: bool,
}

#[derive(Default)]
struct AttemptState {
    outcome: Option<HarnessCompleteRequest>,
    observed_approvals: HashSet<String>,
    applied_limits: Option<AppliedExecutionLimits>,
    native_usage_sequence: u64,
    /// The turn asked a person a question: its Project's creator, or its Tag's Sponsor.
    asked_person: bool,
    /// The operators named by the pending approvals that name who may decide them, and how
    /// many approvals those are. An approval any operator may decide names no one.
    approvers: std::collections::BTreeSet<String>,
    approvals_naming: usize,
    reported_tokens: Option<u64>,
    measured_cost: Option<ReportedCostLimit>,
}

impl AttemptState {
    /// Records a pending approval the turn will wait for, and who may decide it.
    fn observe_approval(&mut self, approval: &supertag_protocol::v2::Approval) {
        if self.observed_approvals.insert(approval.approval_id.clone())
            && !approval.operator_ids.is_empty()
        {
            self.approvers.extend(approval.operator_ids.iter().cloned());
            self.approvals_naming += 1;
        }
    }

    /// The one operator every pending approval names, when there is exactly one.
    fn approver(&self) -> Option<&str> {
        if self.approvals_naming == self.observed_approvals.len() && self.approvers.len() == 1 {
            self.approvers.first().map(String::as_str)
        } else {
            None
        }
    }
}

impl Bridge {
    /// Hides credentials in harness text before it leaves the Worker Host: explicit URL and
    /// authorization credentials, and the values of this host's credential variables, its own
    /// credential, and the adapter's bootstrap token, in any of their encodings.
    fn redact(&self, text: &str) -> String {
        let shaped = enrolled_credentials(text);
        if shaped.is_empty() {
            return redact_text(text, &self.secrets, false);
        }
        let mut secrets = self.secrets.as_ref().clone();
        secrets.extend(shaped);
        redact_text(text, &secrets, false)
    }

    /// Redacts `text` that the Control Plane accepts up to `limit` bytes. `[REDACTED]` can be
    /// longer than a short secret it replaces, so text within the limit stays within it; text
    /// already over the limit is left for the Control Plane to refuse.
    fn redact_within(&self, text: &str, limit: usize) -> String {
        let redacted = self.redact(text);
        if text.len() > limit {
            redacted
        } else {
            bounded(redacted, limit)
        }
    }

    /// Repeats an idempotent upstream call across a transient Control Plane partition
    /// until execution authority ends, so the harness does not fail for a
    /// disconnect its Worker Host is still allowed to ride out.
    async fn retry_upstream<M, R, F, Fut>(&self, message: M, mut call: F) -> Result<R, Status>
    where
        M: Clone,
        F: FnMut(AttemptClient, Request<M>) -> Fut,
        Fut: std::future::Future<Output = Result<Response<R>, Status>>,
    {
        self.retry(message, |request| call(self.host.clone(), request))
            .await
            .map(Response::into_inner)
    }

    /// Repeats one idempotent upstream call within execution authority; see
    /// `InputLane::retry`, which every adapter-facing retry goes through.
    async fn retry<M, R, F, Fut>(&self, message: M, call: F) -> Result<Response<R>, Status>
    where
        M: Clone,
        F: FnMut(Request<M>) -> Fut,
        Fut: std::future::Future<Output = Result<Response<R>, Status>>,
    {
        self.inputs.retry(message, &self.attempt_token, call).await
    }

    fn authenticate<T>(&self, request: &Request<T>) -> Result<(), Status> {
        if !matches_bearer(request, &self.token) {
            return Err(Status::unauthenticated("execution credential required"));
        }
        Ok(())
    }

    fn run_id(&self) -> &str {
        &self
            .assignment
            .run
            .as_ref()
            .expect("validated assignment")
            .run_id
    }

    fn attempt(&self) -> InspectAttemptRequest {
        InspectAttemptRequest {
            run_id: self.run_id().into(),
            attempt_id: self.assignment.attempt_id.clone(),
            lease_token: self.assignment.lease_token.clone(),
        }
    }

    fn require_attached(&self) -> Result<(), Status> {
        if !self.attached.load(Ordering::Acquire) {
            return Err(Status::failed_precondition("adapter must attach first"));
        }
        Ok(())
    }

    fn execution_limits(&self) -> Option<&ExecutionLimits> {
        self.assignment.run.as_ref()?.execution_limits.as_ref()
    }
}

#[tonic::async_trait]
impl Harness for Bridge {
    async fn attach(
        &self,
        request: Request<HarnessAttachRequest>,
    ) -> Result<Response<HarnessAttempt>, Status> {
        self.authenticate(&request)?;
        let capabilities = self
            .retry_upstream(
                GetAttemptCapabilitiesRequest {},
                |mut host, request| async move { host.get_attempt_capabilities(request).await },
            )
            .await?;
        // Every harness gets the recap: an adapter that cannot resume its checkpoint, or has
        // none, starts a fresh native session from it.
        let history = self
            .retry_upstream(
                GetAttemptHistoryRequest {},
                |mut host, request| async move { host.get_attempt_history(request).await },
            )
            .await?;
        if !self.attached.swap(true, Ordering::AcqRel) {
            crate::worker::milestones::report_milestone(
                &self.host,
                &self.attempt_token,
                supertag_protocol::v2::AttemptMilestone::AdapterAttached,
            );
        }
        let mut run = self.assignment.run.clone();
        if let Some(run) = run.as_mut() {
            super::tag_context::guide(
                run,
                capabilities.may_propose_context,
                capabilities.may_read_context,
            );
        }
        Ok(Response::new(HarnessAttempt {
            run,
            attempt_id: self.assignment.attempt_id.clone(),
            checkpoint: self.checkpoint.clone(),
            may_ask_project_question: capabilities.may_ask_project_question,
            coordination: Some(capabilities),
            resolved_skills: self.resolved_skills.clone(),
            history: history.entries,
            summary: history.summary,
            remote_workspace: self.workspace.is_some(),
            may_capture_artifacts: self.artifact_checkout.is_some(),
            may_acquire_artifacts: true,
            may_materialize_artifacts: self.artifact_inputs.is_some(),
        }))
    }

    async fn confirm_execution_limits(
        &self,
        request: Request<AppliedExecutionLimits>,
    ) -> Result<Response<ConfirmExecutionLimitsResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let applied = request.into_inner();
        // The check runs again after the report, which runs without the bridge lock so other
        // bridge calls never wait on the Control Plane.
        let check = |state: &AttemptState| -> Result<bool, Status> {
            if let Some(previous) = &state.applied_limits {
                if previous != &applied {
                    return Err(Status::already_exists(
                        "adapter already confirmed different execution limits",
                    ));
                }
                return Ok(true);
            }
            if state.outcome.is_some() {
                return Err(Status::failed_precondition("execution is complete"));
            }
            Ok(false)
        };
        if check(&*self.state.lock().await)? {
            return Ok(Response::new(ConfirmExecutionLimitsResponse {}));
        }
        limits::verify_confirmation(self.harness, self.execution_limits(), &applied)?;
        // The Run execution report shows what the adapter applied. The Control Plane accepts
        // a repeated report of the same limits and refuses different ones.
        let report = ReportAppliedLimitsRequest {
            attempt: Some(InspectAttemptRequest {
                run_id: self.run_id().into(),
                attempt_id: self.assignment.attempt_id.clone(),
                lease_token: self.assignment.lease_token.clone(),
            }),
            applied: Some(applied.clone()),
        };
        self.retry(report, |request| {
            let lease = self.lease.clone();
            async move { lease.report_applied_limits(request).await }
        })
        .await?;
        let mut state = self.state.lock().await;
        if !check(&state)? {
            state.applied_limits = Some(applied);
        }
        Ok(Response::new(ConfirmExecutionLimitsResponse {}))
    }

    async fn publish(
        &self,
        request: Request<HarnessPublishRequest>,
    ) -> Result<Response<RunEvent>, Status> {
        self.authenticate(&request)?;
        let state = self.state.lock().await;
        if !self.attached.load(Ordering::Acquire) || state.outcome.is_some() {
            return Err(Status::failed_precondition(
                "execution is not accepting events",
            ));
        }
        let event = request.into_inner();
        if event.kind == RunEventKind::Activity as i32
            && let Some(watch) = &self.memory_watch
        {
            watch.saw(&event.text);
        }
        let append = AppendEventRequest {
            sequence: event.sequence,
            text: self.redact_within(&event.text, MAX_EVENT_TEXT_BYTES),
            kind: event.kind,
        };
        // The Control Plane deduplicates an event by sequence and content, so an
        // append whose outcome the transport lost is safely repeated.
        let event = self
            .retry_upstream(append, |mut host, request| async move {
                host.append_event(request).await
            })
            .await?;
        supertag_protocol::crash_point("worker.append-event", "answered");
        drop(state);
        if event.kind == RunEventKind::Message as i32 {
            // The recorded message replaces the text written so far.
            *self.text.lock().unwrap() = Default::default();
        }
        Ok(Response::new(event))
    }

    async fn publish_text(
        &self,
        request: Request<HarnessPublishTextRequest>,
    ) -> Result<Response<HarnessPublishTextResponse>, Status> {
        Bridge::publish_text(self, request).await
    }

    async fn report_usage(
        &self,
        request: Request<HarnessUsageRequest>,
    ) -> Result<Response<ReportAttemptUsageResponse>, Status> {
        self.authenticate(&request)?;
        let mut state = self.state.lock().await;
        if !self.attached.load(Ordering::Acquire) || state.outcome.is_some() {
            return Err(Status::failed_precondition(
                "execution is not accepting usage",
            ));
        }
        let usage = request.into_inner();
        if usage.amount_minor.is_some() != usage.currency.is_some()
            || (usage.native_usage.is_none() && usage.amount_minor.is_none())
        {
            return Err(Status::invalid_argument(
                "native token usage or a reported cost is required",
            ));
        }
        let native_receipt = usage
            .native_usage
            .as_ref()
            .map(|native| (usage.sequence, native.total_tokens));
        let measured_cost = if usage.estimated {
            None
        } else {
            usage
                .amount_minor
                .zip(usage.currency.clone())
                .map(|(amount_minor, currency)| ReportedCostLimit {
                    currency,
                    amount_minor,
                })
        };
        // The Control Plane accepts an exact repeat of a usage sequence, so a
        // report whose answer the transport lost is safely sent again.
        let report = ReportAttemptUsageRequest {
            sequence: usage.sequence,
            amount_minor: usage.amount_minor,
            currency: usage.currency,
            estimated: usage.estimated,
            native_usage: usage.native_usage,
        };
        let response = self
            .retry(report, |request| {
                let mut host = self.host.clone();
                async move { host.report_attempt_usage(request).await }
            })
            .await?;
        if let Some((sequence, tokens)) = native_receipt
            && sequence >= state.native_usage_sequence
        {
            state.native_usage_sequence = sequence;
            state.reported_tokens = tokens;
        }
        if let Some(cost) = measured_cost
            && state
                .measured_cost
                .as_ref()
                .is_none_or(|prior| cost.amount_minor >= prior.amount_minor)
        {
            state.measured_cost = Some(cost);
        }
        Ok(response)
    }

    async fn complete(
        &self,
        request: Request<HarnessCompleteRequest>,
    ) -> Result<Response<HarnessCompleteResponse>, Status> {
        self.authenticate(&request)?;
        let _mcp_call = if self.mcp.is_some() {
            Some(self.mcp_lane.lock().await)
        } else {
            None
        };
        let mut state = self.state.lock().await;
        if !self.attached.load(Ordering::Acquire) {
            return Err(Status::failed_precondition(
                "adapter must attach before proposing a result",
            ));
        }
        let mut outcome = request.into_inner();
        outcome.result = self.redact_within(&outcome.result, MAX_RESULT_BYTES);
        outcome.checkpoint = crate::worklet::checkpoints::kept(outcome.checkpoint.take());
        if outcome.result.len() > MAX_RESULT_BYTES
            || outcome.result.contains('\0')
            || ProjectSignal::try_from(outcome.project_signal).is_err()
            || (!outcome.succeeded && outcome.project_signal != ProjectSignal::Progress as i32)
            || (!outcome.succeeded && outcome.quiet)
            || (!outcome.waiting_approval_ids.is_empty()
                && (!outcome.succeeded
                    || outcome.project_signal != ProjectSignal::Progress as i32
                    || outcome.waiting_approval_ids.len() > 32
                    || outcome
                        .waiting_approval_ids
                        .iter()
                        .any(|id| !state.observed_approvals.contains(id))))
        {
            return Err(Status::invalid_argument("invalid harness outcome"));
        }
        if let Some(checkpoint) = &outcome.checkpoint {
            if !outcome.succeeded {
                return Err(Status::invalid_argument(
                    "failed execution cannot propose a checkpoint",
                ));
            }
            validate_checkpoint_reference(&checkpoint.reference())?;
        }
        if let Some(previous) = &state.outcome {
            if previous != &outcome {
                return Err(Status::already_exists(
                    "adapter already proposed a different result",
                ));
            }
        } else {
            if outcome.succeeded {
                limits::verify_success(
                    self.execution_limits(),
                    state.applied_limits.as_ref(),
                    state.reported_tokens,
                    state.measured_cost.as_ref(),
                )?;
            }
            state.outcome = Some(outcome);
            self.inputs.close();
        }
        Ok(Response::new(HarnessCompleteResponse {}))
    }

    async fn take_live_input(
        &self,
        request: Request<HarnessTakeLiveInputRequest>,
    ) -> Result<Response<TakeInputResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        self.inputs.take(self.attempt(), &self.attempt_token).await
    }

    async fn settle_live_input(
        &self,
        request: Request<HarnessSettleLiveInputRequest>,
    ) -> Result<Response<LiveInput>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        self.inputs
            .settle(self.attempt(), request.into_inner(), &self.attempt_token)
            .await
    }
}

pub(crate) struct ExecutionInputs<'a> {
    pub checkpoint: Option<SessionCheckpoint>,
    pub workspace: Option<&'a Path>,
    pub output_directory: Option<&'a Path>,
    pub resolved_skills: Vec<ResolvedSkill>,
    pub remote_workspace: Option<workspace::RemoteWorkspace>,
    pub mcp: Option<Arc<crate::worker::mcp::AttemptMcp>>,
    /// Where the adapter's process group is recorded before it starts.
    pub processes: crate::worklet::journal::Processes,
    /// When a remote sandbox's harness must stop to leave its cleanup margin.
    pub sandbox_execution_ends: Option<Instant>,
    /// The Attempt's egress proxy variables for the adapter, when its Run has a network scope,
    /// and its mascc variables, when its checkout is attached to one.
    pub egress_environment: Vec<(String, std::ffi::OsString)>,
    /// The protocol minor the Worklet and its Control Plane both speak.
    pub protocol_minor: u32,
    /// The Attempt's checkout as the operator's mascc knows it, whatever its harness: mascc is
    /// told when the turn ends waiting on a person.
    pub mascc: Option<&'a crate::worklet::workspaces::MasccAttachment>,
}

/// Runs the Attempt's adapter. Every error leaves the Attempt's cleanup unconfirmed, and carries
/// the values its reasons must redact: this run's redaction set and the Attempt's resolved MCP
/// credentials.
pub(crate) async fn execute(
    options: &Settings<'_>,
    assignment: Assignment,
    inputs: ExecutionInputs<'_>,
    clients: (
        AttemptClient,
        Lease,
        RegisteredInputs,
        AttemptClients,
        HostStorage,
    ),
    attempt_token: &str,
    valid_until: Instant,
    shutdown: &CancellationToken,
) -> Result<HarnessCompleteRequest> {
    let bootstrap_token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    // The secrets the Worker's `Assign` carried are redacted as its environment's are: its
    // harness's provider credentials, and the network credentials its egress proxy injects,
    // which an upstream can echo back. The host credential stays redacted too, by its shape
    // (see `Bridge::redact`): the harness runs as the OS account whose state directory holds
    // it, so it could read and repeat it.
    let mut secrets = host_secrets(&[attempt_token, &bootstrap_token]);
    secrets.extend(
        crate::credentials::assigned_values()
            .into_iter()
            .chain(
                options
                    .network_credentials
                    .iter()
                    .map(|credential| credential.value().to_owned()),
            )
            .filter(|value| !value.is_empty())
            .map(SensitiveValue::High),
    );
    secrets.extend(clients.1.redaction());
    let secrets = Arc::new(unique_sensitive_values(secrets));
    let mcp_secrets = inputs
        .mcp
        .as_ref()
        .map(|mcp| mcp.secrets().to_vec())
        .unwrap_or_default();
    run(
        options,
        assignment,
        inputs,
        clients,
        (attempt_token, bootstrap_token, secrets.clone()),
        valid_until,
        shutdown,
    )
    .await
    .map_err(|error| {
        let mut redacting = secrets.as_ref().clone();
        redacting.extend(mcp_secrets.into_iter().map(SensitiveValue::High));
        error.context(
            crate::worklet::cleanup_failure::CleanupUnconfirmed::redacting(
                unique_sensitive_values(redacting),
            ),
        )
    })
}

async fn run(
    options: &Settings<'_>,
    mut assignment: Assignment,
    ExecutionInputs {
        checkpoint,
        workspace,
        output_directory,
        resolved_skills,
        remote_workspace,
        mcp,
        processes,
        sandbox_execution_ends,
        egress_environment,
        protocol_minor,
        mascc,
    }: ExecutionInputs<'_>,
    (host, lease, inputs, coordination, storage): (
        AttemptClient,
        Lease,
        RegisteredInputs,
        AttemptClients,
        HostStorage,
    ),
    (attempt_token, bootstrap_token, secrets): (&str, String, Arc<Vec<SensitiveValue>>),
    valid_until: Instant,
    shutdown: &CancellationToken,
) -> Result<HarnessCompleteRequest> {
    ensure!(assignment.run.is_some(), "assignment is missing its Run");
    // Codex on a remote Workspace runs its commands and file operations in the sandbox, through
    // its exec-server there; the bridge lives as long as this run.
    let codex_exec = remote_workspace
        .as_ref()
        .filter(|_| options.harness == HarnessKind::Codex)
        .and_then(workspace::RemoteWorkspace::sandbox_ready)
        .map(crate::worker::codex_exec::CodexExecBridge::bind)
        .transpose()?;
    let mut egress_environment = egress_environment;
    if let Some(exec) = &codex_exec {
        egress_environment.push((
            supertag_protocol::CODEX_EXEC_SOCKET.to_owned(),
            exec.socket().into_os_string(),
        ));
    }
    let native_memory = prepare_native_memory(
        options,
        &assignment,
        (&coordination, &storage),
        attempt_token,
    )
    .await;
    // What other turns proposed goes in the request of the review of its store, shared or one
    // person's, which merges or drops it.
    let trusted = assignment
        .native_memory
        .as_ref()
        .is_some_and(|grant| grant.trusted);
    let shown_proposals = match (&native_memory, assignment.run.as_mut()) {
        (Some(NativeMemory::Host(prepared)), Some(run))
            if trusted
                && run
                    .session_id
                    .starts_with(supertag_protocol::MEMORY_REVIEW_SESSION_PREFIX) =>
        {
            match prepared.review_proposals() {
                Ok((section, shown)) => {
                    run.prompt.push_str(&section);
                    shown
                }
                Err(error) => {
                    crate::failures::note("Memory proposals could not be read", &error);
                    vec![]
                }
            }
        }
        _ => vec![],
    };
    let project_context = attach_project_context(
        options,
        &mut assignment,
        storage.artifact_source.as_ref().map(|source| source.root()),
        remote_workspace.is_some(),
    )
    .await;
    let portable = if remote_workspace.is_none()
        && supertag_protocol::harness::lane_has(
            options.harness,
            supertag_protocol::harness::WORKSPACE_MOUNTS,
            &options.execution_profile,
        )
        && let (Some(root), Some(grant), Some(run)) = (
            std::env::var_os(super::portable_memory::ROOT),
            assignment.native_memory.clone(),
            assignment.run.as_ref(),
        ) {
        let mut copy = run.clone();
        let state = options.state_directory.clone();
        let attempt = assignment.attempt_id.clone();
        let (copy, prepared) = tokio::task::spawn_blocking(move || {
            let prepared = super::portable_memory::attach(
                std::path::Path::new(&root),
                &state,
                &attempt,
                &grant,
                &mut copy,
            );
            (copy, prepared)
        })
        .await?;
        match prepared {
            Ok(prepared) => {
                assignment.run = Some(copy);
                prepared
            }
            Err(error) => {
                crate::failures::note("Portable memory unavailable", &error);
                None
            }
        }
    } else {
        None
    };
    let memory_watch = match &native_memory {
        Some(NativeMemory::Host(prepared)) => Some(Arc::new(crate::memory_stats::Watch::new(
            prepared.folder_names(),
            prepared.harness() == "codex",
        ))),
        _ => None,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let bootstrap = AdapterBootstrap {
        endpoint: format!("http://{}", listener.local_addr()?),
        token: bootstrap_token,
    };
    let artifact_checkout = workspace
        .filter(|_| {
            assignment.run.as_ref().is_some_and(|run| {
                run.allowed_actions
                    .iter()
                    .any(|action| action == "files:read")
            })
        })
        .map(|path| {
            Ok::<_, anyhow::Error>((
                path.to_owned(),
                Snapshots::open(options.state_directory, &assignment.attempt_id)?,
            ))
        })
        .transpose()?;
    let artifact_inputs = artifact_checkout
        .as_ref()
        .filter(|_| remote_workspace.is_none())
        .map(|(path, _)| {
            crate::artifact_inputs::Inputs::prepare_optional(
                options.state_directory,
                &assignment.attempt_id,
                path,
            )
        })
        .transpose()?
        .flatten();
    let bridge = Bridge {
        token: bootstrap.token.clone(),
        assignment,
        checkpoint,
        resolved_skills,
        attempt_token: attempt_token.to_owned(),
        host,
        lease,
        harness: options.harness,
        coordination,
        storage,
        state: Arc::default(),
        attached: Arc::default(),
        inputs: inputs::InputLane::new(inputs, valid_until, shutdown),
        workspace: remote_workspace,
        mcp,
        mcp_lane: Arc::default(),
        artifact_checkout,
        artifact_inputs,
        artifact_capacity: Arc::new(Semaphore::new(1)),
        secrets,
        text: Arc::default(),
        memory_watch,
        protocol_minor,
        tool_authority: Arc::default(),
        reports_to_mascc: egress_environment
            .iter()
            .any(|(name, _)| name.as_str() == MASCC_EXECUTABLE),
    };
    let stop_server = CancellationToken::new();
    let mut server = tokio::spawn(
        Server::builder()
            .add_service(
                HarnessServer::new(bridge.clone())
                    .max_decoding_message_size(MAX_CHECKPOINT_BYTES + MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_CHECKPOINT_BYTES + MAX_MESSAGE_BYTES),
            )
            .add_service(bridge.questions_service())
            .add_service(bridge.workstreams_service())
            .add_service(bridge.mailbox_service())
            .add_service(bridge.work_sessions_service())
            .add_service(bridge.tag_sessions_service())
            .add_service(bridge.schedules_service())
            .add_service(bridge.workspace_service())
            .add_service(bridge.mcp_service())
            .add_service(bridge.artifact_capture_service())
            .add_service(bridge.effects_service())
            .serve_with_incoming_shutdown(
                TcpListenerStream::new(listener),
                stop_server.clone().cancelled_owned(),
            ),
    );
    // A remote sandbox's harness also stops in time to leave the sandbox's cleanup margin.
    let attempt_ends = Instant::now() + options.attempt_timeout;
    let execution_ends = sandbox_execution_ends.map_or(attempt_ends, |ends| ends.min(attempt_ends));
    let provider = start_provider_proxy(options).await?;
    // The adapter and its harness leave the turn's trace in a directory the Worker ships.
    let trace = trace::Trace::start(&bridge, options.state_directory);
    let result = supervise(
        options,
        &bridge,
        bootstrap,
        (valid_until, execution_ends),
        shutdown,
        (
            workspace,
            output_directory,
            native_memory
                .as_ref()
                .map(NativeMemory::working_directory)
                .as_deref(),
            trace.as_ref().map(trace::Trace::directory),
        ),
        (&processes, &egress_environment, provider.as_ref()),
    )
    .await;
    // A turn that ended waiting on a person keeps its place in the operator's mascc.
    if let (Some(mascc), Ok(complete)) = (mascc, &result) {
        hold_while_waiting(&bridge, mascc, complete).await;
    }
    // Whatever became of the turn, what its harness recorded is stored.
    if let Some(trace) = trace {
        trace.finish().await;
    }
    if let Some(provider) = provider {
        provider.stop().await;
    }
    bridge.inputs.close();
    if let Some(prepared) = native_memory {
        finish_native_memory(&bridge, prepared, &shown_proposals).await;
    }
    if let Some(prepared) = portable {
        let success = result.as_ref().is_ok_and(|reply| reply.succeeded);
        match tokio::task::spawn_blocking(move || prepared.finish(success)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                crate::failures::note("Portable memory changes were not kept", &error)
            }
            Err(error) => crate::failures::note("Portable memory changes were not kept", &error),
        }
    }
    if let Some(prepared) = project_context {
        match tokio::task::spawn_blocking(move || prepared.finish()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                crate::failures::note("Project context changes were not kept", &error)
            }
            Err(error) => crate::failures::note("Project context changes were not kept", &error),
        }
    }
    stop_server.cancel();
    if time::timeout(Duration::from_secs(2), &mut server)
        .await
        .is_err()
    {
        server.abort();
        let _ = server.await;
    }
    // A cancelled RPC can leave a blocking filesystem operation finishing in the
    // Host. Never finalize or discard its checkout until that operation stopped.
    let _artifact_idle = time::timeout(Duration::from_secs(5), bridge.artifact_capacity.acquire())
        .await
        .context("artifact filesystem operation did not stop")?
        .context("artifact filesystem lane is closed")?;
    // Codex cannot reconnect to a replacement sandbox mid-turn: whatever it reported, the turn's
    // work is gone with its sandbox.
    if codex_exec
        .as_ref()
        .is_some_and(crate::worker::codex_exec::CodexExecBridge::sandbox_lost)
    {
        return Ok(failed(crate::worker::codex_exec::SANDBOX_LOST));
    }
    result
}

/// Gives a Run of a Project the Attempt's copy of the Project's context, and tells the turn
/// where it is or why it cannot reach it ([`crate::worker::project_context`]).
async fn attach_project_context(
    options: &Settings<'_>,
    assignment: &mut Assignment,
    storage: Option<&Path>,
    remote: bool,
) -> Option<crate::worker::project_context::Prepared> {
    let mut run = assignment
        .run
        .take_if(|run| run.project_context.is_some())?;
    let (storage, state) = (storage.map(Path::to_owned), options.state_directory.clone());
    let attempt = assignment.attempt_id.clone();
    let reads_copies = supertag_protocol::harness::lane_has(
        options.harness,
        supertag_protocol::harness::WORKSPACE_MOUNTS,
        &options.execution_profile,
    );
    let unchanged = run.clone();
    let attached = tokio::task::spawn_blocking(move || {
        let prepared = crate::worker::project_context::attach(
            &mut run,
            &crate::worker::project_context::Turn {
                storage: storage.as_deref(),
                state: &state,
                attempt: &attempt,
                remote,
                reads_copies,
            },
        );
        (run, prepared)
    })
    .await;
    match attached {
        Ok((run, prepared)) => {
            assignment.run = Some(run);
            prepared
        }
        Err(error) => {
            crate::failures::note("Project context could not be prepared", &error);
            assignment.run = Some(unchanged);
            None
        }
    }
}

/// An Attempt's copy of its Tag's native memory: from this host's store, or from the store on
/// the Tag's Volume when it names one.
enum NativeMemory {
    Host(crate::worker::native_memory::Prepared),
    Volume(
        crate::worker::native_memory_volume::Prepared,
        Box<crate::worker::native_memory_volume::Access>,
    ),
}

impl NativeMemory {
    fn working_directory(&self) -> PathBuf {
        match self {
            Self::Host(prepared) => prepared.working_directory(),
            Self::Volume(prepared, _) => prepared.working_directory(),
        }
    }
}

/// The Attempt's copy of its Tag's native memory, when the Control Plane granted one and this
/// harness keeps one. Native memory is a convenience: a copy that cannot be made never stops
/// the turn.
async fn prepare_native_memory(
    options: &Settings<'_>,
    assignment: &Assignment,
    (coordination, host_storage): (&AttemptClients, &HostStorage),
    attempt_token: &str,
) -> Option<NativeMemory> {
    // A remote Workspace keeps the Run's file and command tools in its sandbox, but the harness
    // and its memory folder stay on this host: nothing in the sandbox reaches the folder, and the
    // harness keeps its memories there with its own tools, which run here.
    let grant = assignment.native_memory.clone()?;
    let run = assignment.run.as_ref()?;
    let harness = crate::worker::native_memory::harness_directory(options.harness)
        .or_else(|| fixture_memory_harness(options.harness, &run.tag_id))?;
    let state = options.state_directory.clone();
    let attempt = assignment.attempt_id.clone();
    if let Some(volume) = assignment.volume.clone() {
        // The store lives on the Tag's Volume, so any host that reaches the Volume uses it.
        let access = crate::worker::native_memory_volume::Access {
            objects: host_storage.transfers.volume_objects(),
            memory: coordination.memory.clone(),
            token: attempt_token.to_owned(),
            attempt: InspectAttemptRequest {
                run_id: run.run_id.clone(),
                attempt_id: attempt.clone(),
                lease_token: assignment.lease_token.clone(),
            },
            volume,
            volumes: host_storage.volumes.clone(),
        };
        return match crate::worker::native_memory_volume::Prepared::prepare(
            &access,
            &state,
            (harness, &attempt),
            &grant,
        )
        .await
        {
            Ok(prepared) => {
                acknowledge_seeds(&coordination.memory, attempt_token, &grant).await;
                Some(NativeMemory::Volume(prepared, Box::new(access)))
            }
            Err(error) => {
                crate::failures::note(
                    "Native memory could not be read from the Tag's Volume",
                    &error,
                );
                None
            }
        };
    }
    let tag = run.tag_id.clone();
    // The store lives in the host's artifact storage, which every lane shares, so any lane of
    // the host finds the Tag's memory; the Attempt's copy stays in this lane's state directory.
    // The live storage the host serves from, which `run` opened from `--artifact-directory`;
    // `options.artifact_source` is taken before any turn runs.
    let storage = host_storage.artifact_source.as_ref()?.root().to_owned();
    let granted = grant.clone();
    match tokio::task::spawn_blocking(move || {
        crate::worker::native_memory::Prepared::prepare(
            (&storage, &state),
            &tag,
            harness,
            &attempt,
            &granted,
        )
    })
    .await
    {
        Ok(Ok(prepared)) => {
            if !prepared.seeded().is_empty() {
                acknowledge_seeds(&coordination.memory, attempt_token, &grant).await;
            }
            Some(NativeMemory::Host(prepared))
        }
        Ok(Err(error)) => {
            crate::failures::note("Native memory could not be prepared", &error);
            None
        }
        Err(error) => {
            crate::failures::note("Native memory could not be prepared", &error);
            None
        }
    }
}

/// The memory eval (`tests/evals/memory/run.mjs`) runs the fixture adapter as each built-in
/// harness: a test build keeps a protocol adapter's memory for a Tag named `memeval-HARNESS` in
/// that harness's store, so the scenario exercises every harness's store, reader, proposals, and
/// review on one fixture.
#[cfg(feature = "test-fixtures")]
fn fixture_memory_harness(harness: HarnessKind, tag: &str) -> Option<&'static str> {
    let named = tag.strip_prefix("memeval-")?;
    (harness == HarnessKind::Unspecified)
        .then(|| {
            crate::worker::native_memory::HARNESS_DIRECTORIES
                .iter()
                .copied()
                .find(|directory| *directory == named)
        })
        .flatten()
}

#[cfg(not(feature = "test-fixtures"))]
fn fixture_memory_harness(_: HarnessKind, _: &str) -> Option<&'static str> {
    None
}

/// Tells the Control Plane the grant's seeds are in the store, so no later turn gets them. A lost
/// acknowledgement only grants them again, and the host writes each seed once.
async fn acknowledge_seeds(
    memory: &crate::worker::native_memory_volume::Memory,
    attempt_token: &str,
    grant: &supertag_protocol::v2::NativeMemoryGrant,
) {
    if grant.seeds.is_empty() {
        return;
    }
    let acknowledgement = supertag_protocol::v2::AcknowledgeNativeMemorySeedsRequest {
        seed_ids: grant
            .seeds
            .iter()
            .map(|seed| seed.seed_id.clone())
            .collect(),
    };
    let sent = async {
        let mut request = authenticated_request(acknowledgement, attempt_token, None)
            .map_err(|error| Status::internal(error.to_string()))?;
        request.set_timeout(Duration::from_secs(10));
        memory.clone().acknowledge_seeds(request).await
    }
    .await;
    if let Err(status) = sent {
        crate::failures::note(
            "Native memory seeds were not acknowledged",
            &status.message(),
        );
    }
}

/// Merges the Attempt's native memory back and records what this host now holds. A review that
/// finished drops the proposals it was shown.
async fn finish_native_memory(bridge: &Bridge, memory: NativeMemory, shown_proposals: &[String]) {
    let prepared = match memory {
        NativeMemory::Host(prepared) => prepared,
        // The store on the Volume records itself: moving its head is the record.
        NativeMemory::Volume(prepared, access) => {
            if let Err(error) = prepared.finish(&access).await {
                crate::failures::note(
                    "Native memory changes were not kept on the Tag's Volume",
                    &error,
                );
            }
            return;
        }
    };
    // The turn is the source of what it changed: the Tag's own when its grant says so (a root
    // turn or the review that no outside event started); else, like a Work Session's own turn,
    // only proposals for the review to merge.
    let trusted = bridge
        .assignment
        .native_memory
        .as_ref()
        .map(|grant| grant.trusted);
    let reviewed = bridge
        .state
        .lock()
        .await
        .outcome
        .as_ref()
        .is_some_and(|outcome| outcome.succeeded);
    // A review that finished merged or dropped the proposals it was shown.
    let shown = if reviewed {
        shown_proposals.to_vec()
    } else {
        vec![]
    };
    let writer = bridge
        .assignment
        .run
        .as_ref()
        .map(|run| crate::memory::Writer {
            run_id: run.run_id.clone(),
            session_id: run.session_id.clone(),
            attempt_id: bridge.assignment.attempt_id.clone(),
            trusted,
        });
    if let Some(watch) = &bridge.memory_watch {
        prepared.noted(watch.activity());
    }
    let summary = match tokio::task::spawn_blocking(move || {
        prepared.reviewed(&shown);
        prepared.finish(writer)
    })
    .await
    {
        Ok(Ok(summary)) => summary,
        Ok(Err(error)) => {
            crate::failures::note("Native memory changes were not kept", &error);
            return;
        }
        Err(error) => {
            crate::failures::note("Native memory changes were not kept", &error);
            return;
        }
    };
    let report = supertag_protocol::v2::ReportNativeMemoryRequest {
        revision: summary.revision,
        files: summary.files,
        bytes: summary.bytes,
        digest: summary.digest,
        reset_generation: summary.generation,
    };
    // The harness has stopped, so this goes straight out once, under the host's own credential;
    // a record lost here is replaced by the next turn's.
    let sent = async {
        let mut request = authenticated_request(report, &bridge.attempt_token, None)
            .map_err(|error| Status::internal(error.to_string()))?;
        request.set_timeout(Duration::from_secs(10));
        bridge
            .coordination
            .memory
            .clone()
            .report_native(request)
            .await
    }
    .await;
    if let Err(status) = sent {
        crate::failures::note("Native memory record was not sent", &status.message());
    }
}

/// The variable a harness adapter reads the provider proxy's URL from; Claude Code gets it as
/// `ANTHROPIC_BASE_URL`, OpenCode as its provider's `baseURL`.
const PROVIDER_PROXY_URL: &str = "SUPERTAG_PROVIDER_BASE_URL";
/// The Anthropic credentials Claude Code reads from its environment.
pub(crate) const ANTHROPIC_CREDENTIALS: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// The origin a provider proxy forwards to for a provider, as OpenCode names it: only those
/// whose API SuperTag knows. Test builds may point it at a fixture.
fn provider_origin(provider: &str) -> Option<String> {
    let (fixture, origin) = match provider {
        "anthropic" => (
            "SUPERTAG_TEST_ANTHROPIC_ORIGIN",
            "https://api.anthropic.com",
        ),
        "openai" => ("SUPERTAG_TEST_OPENAI_ORIGIN", "https://api.openai.com"),
        _ => return None,
    };
    #[cfg(feature = "test-fixtures")]
    if let Ok(origin) = std::env::var(fixture) {
        return Some(origin);
    }
    let _ = fixture;
    Some(origin.to_owned())
}

/// A credential the host holds (from its credentials file or environment), when it holds one.
fn environment_credential(variable: &str) -> Option<crate::worker::provider_proxy::Swap> {
    crate::provider_variable(variable)
        .and_then(|value| value.into_string().ok())
        .filter(|value| !value.is_empty())
        .map(|value| crate::worker::provider_proxy::Swap::new(variable, value))
}

/// OpenCode's API key for `provider` from the auth file the host gives its adapter (its
/// `--auth-file`, from the host's `--opencode-auth-file`): `{ PROVIDER: { "type": "api", "key": KEY } }`. A sign-in of another
/// kind can't go behind the proxy.
fn opencode_file_key(options: &WorkerOptions, provider: &str) -> Option<String> {
    let path = options
        .adapter_args
        .windows(2)
        .find(|pair| pair[0] == "--auth-file")
        .map(|pair| std::path::PathBuf::from(&pair[1]))?;
    let file: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let entry = file.get(provider)?;
    (entry.get("type")?.as_str()? == "api")
        .then(|| entry.get("key")?.as_str().map(str::to_owned))
        .flatten()
        .filter(|key| !key.is_empty())
}

/// Names the credential profile the Attempt runs under, for an adapter; unset otherwise.
const CREDENTIAL_PROFILE: &str = "SUPERTAG_CREDENTIAL_PROFILE";

/// Names the private file that hands an adapter its provider keys.
const PROVIDER_CREDENTIALS_FILE: &str = "SUPERTAG_PROVIDER_CREDENTIALS_FILE";

/// A private file of provider keys for one adapter launch, a JSON object of variable to value. The
/// adapter deletes it once read; dropping this removes it if the adapter never did. It keeps the
/// keys out of process environments, which closes accidental leaks, not a boundary: the adapter
/// still holds the key in memory.
struct CredentialHandoff(PathBuf);

impl CredentialHandoff {
    fn write(
        state_directory: &Path,
        secrets: Vec<(&str, std::ffi::OsString)>,
    ) -> Result<Option<Self>> {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        if secrets.is_empty() {
            return Ok(None);
        }
        let mut values = serde_json::Map::new();
        for (name, value) in secrets {
            let value = value
                .into_string()
                .map_err(|_| anyhow!("{name} is not valid UTF-8"))?;
            values.insert(name.to_owned(), serde_json::Value::String(value));
        }
        let directory = state_directory.join("provider-handoff");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&directory)
            .context("create the provider credential handoff directory")?;
        let path = directory.join(format!("{}.json", Uuid::new_v4().simple()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .context("create the provider credential handoff")?;
        let handoff = Self(path);
        io::Write::write_all(&mut file, &serde_json::to_vec(&values)?)
            .context("write the provider credential handoff")?;
        Ok(Some(handoff))
    }
}

impl Drop for CredentialHandoff {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What allowing a harness to run commands without a sandbox means, for `supertag init` and a
/// Worker Host that starts with `allow-unsandboxed-commands`.
pub fn unsandboxed_caveat(name: &str) -> String {
    format!(
        "{name} runs commands without a sandbox, as this host's user: they can read and change anything that user can, including its files, the env_file, and harness sign-ins, and reach the network. Give its Tags only trusted work. SuperTag keeps model keys out of those commands' environment, which stops accidental leaks but is not a boundary. For one, run the host with environment: local-vm on Docker."
    )
}

/// Why this unsandboxed host's model key can't go behind the provider proxy, so the commands its
/// harness runs can reach it; `None` when it can, or when the host runs no command unsandboxed.
/// `credentials` are the harness's provider credentials, which its Workers are assigned.
pub(crate) fn unproxied_key_warning(
    options: &WorkerOptions,
    credentials: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    if !options.execution_profile.allow_unsandboxed_commands {
        return None;
    }
    let held = |variable: &str| {
        credentials
            .get(variable)
            .is_some_and(|value| !value.is_empty())
            || environment_credential(variable).is_some()
    };
    match options.harness {
        HarnessKind::ClaudeCode if !ANTHROPIC_CREDENTIALS.iter().any(|&variable| held(variable)) =>
        {
            Some("Claude Code uses its own sign-in on this host, which the commands it runs without a sandbox can read. Set ANTHROPIC_API_KEY in the host's env_file (default ~/.supertag/.env) to keep the key in the Worker.".to_owned())
        }
        HarnessKind::Opencode => {
            let model = options.provider_model.as_deref()?;
            let provider = crate::credentials::validate_opencode_model(model).ok()?;
            let variable = *crate::provider_environment_for(HarnessKind::Opencode, Some(model))
                .ok()?
                .first()?;
            let held = provider_origin(provider).is_some()
                && (held(variable) || opencode_file_key(options, provider).is_some());
            (!held).then(|| format!("OpenCode's {provider} sign-in on this host can't be kept in the Worker, so the commands it runs without a sandbox can read it. SuperTag keeps an anthropic or openai API key there, from {variable} in the host's env_file or an api key in the OpenCode auth file."))
        }
        // The Cursor SDK takes its backend from CURSOR_BACKEND_URL, but trades the API key for an
        // access token it then sends itself, and the backend can switch it to HTTP/2
        // bidirectional streams, which the provider proxy doesn't carry. So the adapter holds
        // the key: never in an environment (see `CredentialHandoff`), but in its memory.
        HarnessKind::Cursor => Some("Cursor's API key can't be kept in the Worker: the Cursor adapter holds CURSOR_API_KEY in memory, out of every process environment, and the commands it runs without a sandbox, as the same user, can still reach it there or in the host's env_file. Use environment: local-vm to keep the key out of their reach.".to_owned()),
        _ => None,
    }
}

/// On a host that runs commands unsandboxed, a Claude Code or OpenCode Attempt's model key stays
/// in this process: the harness talks to its provider through a proxy that holds it (see
/// `provider_proxy`). `None` elsewhere, and when the host has no key it can hold (a sign-in kept
/// in the macOS Keychain, an OpenCode OAuth sign-in, or a provider SuperTag doesn't proxy), which
/// the harness then reads itself. A Claude Code lane with a command sandbox keeps the key there
/// too, as defense in depth beside the sandbox.
async fn start_provider_proxy(
    options: &Settings<'_>,
) -> Result<Option<crate::worker::provider_proxy::ProviderProxy>> {
    if !options.execution_profile.allow_unsandboxed_commands
        && !options.execution_profile.command_sandbox
    {
        return Ok(None);
    }
    let (origin, swaps) = match options.harness {
        HarnessKind::ClaudeCode => (
            provider_origin("anthropic"),
            ANTHROPIC_CREDENTIALS
                .iter()
                .filter_map(|&variable| environment_credential(variable))
                .collect::<Vec<_>>(),
        ),
        HarnessKind::Opencode => {
            let Some(model) = options.provider_model.as_deref() else {
                return Ok(None);
            };
            let Some(&variable) =
                crate::provider_environment_for(HarnessKind::Opencode, Some(model))?.first()
            else {
                return Ok(None);
            };
            let provider = crate::credentials::validate_opencode_model(model)?;
            let swap = environment_credential(variable).or_else(|| {
                opencode_file_key(options, provider)
                    .map(|key| crate::worker::provider_proxy::Swap::new(variable, key))
            });
            (provider_origin(provider), swap.into_iter().collect())
        }
        _ => return Ok(None),
    };
    let Some(origin) = origin else {
        return Ok(None);
    };
    if swaps.is_empty() {
        return Ok(None);
    }
    crate::worker::provider_proxy::ProviderProxy::start(&origin, swaps)
        .await
        .map(Some)
}

async fn supervise(
    options: &Settings<'_>,
    bridge: &Bridge,
    bootstrap: AdapterBootstrap,
    (valid_until, execution_ends): (Instant, Instant),
    shutdown: &CancellationToken,
    (workspace, output_directory, native_memory, trace): (
        Option<&Path>,
        Option<&Path>,
        Option<&Path>,
        Option<&Path>,
    ),
    (processes, egress_environment, provider): (
        &crate::worklet::journal::Processes,
        &[(String, std::ffi::OsString)],
        Option<&crate::worker::provider_proxy::ProviderProxy>,
    ),
) -> Result<HarnessCompleteRequest> {
    if shutdown.is_cancelled() {
        return Ok(not_launched(bridge, "the Worklet is shutting down"));
    }
    if Instant::now() >= valid_until {
        return Ok(not_launched(
            bridge,
            "Execution authority expired before adapter launch",
        ));
    }
    // Sample the shared clock first so the deadline sent to the guardian is
    // no later than the remaining lifetime observed by this process.
    let now_ns = monotonic_now_ns()?;
    let remaining_ns = u64::try_from(
        valid_until
            .saturating_duration_since(Instant::now())
            .as_nanos(),
    )?;
    let launch_deadline = now_ns
        .checked_add(remaining_ns)
        .context("adapter launch deadline overflow")?;
    let mut command = Command::new(&options.adapter_guardian);
    command
        .args(["__adapter-guardian", "--adapter"])
        .arg(&options.adapter)
        .arg("--")
        .args(&options.adapter_args)
        .env_clear()
        .envs(
            ["PATH", "TMPDIR", "LANG"]
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (OsStr::new(name), value))),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(workspace) = workspace {
        command
            .current_dir(workspace)
            .env(crate::WORKSPACE_DIRECTORY, workspace);
    }
    if let Some(directory) = output_directory {
        command.env(crate::worker::run_outputs::OUTPUT_DIRECTORY, directory);
    }
    command.envs(egress_environment.iter().map(|(name, value)| (name, value)));
    if let Some(directory) = native_memory {
        command.env(crate::worker::native_memory::DIRECTORY, directory);
    }
    if let Some(directory) = trace {
        command.env(supertag_protocol::traces::DIRECTORY, directory);
    }
    let state = options
        .state_directory
        .canonicalize()
        .context("resolve private Worker Host state")?;
    // The adapter denies the Run's commands this directory, which holds the host's credential,
    // wherever the host keeps it.
    command.env(HOST_STATE_DIRECTORY, state);
    let provider_variables =
        crate::provider_environment_for(options.harness, options.provider_model.as_deref())?
            .iter()
            .filter_map(|&name| crate::provider_variable(name).map(|value| (name, value)));
    // The Cursor adapter takes its key from a private file it reads and deletes, so the key never
    // sits in the guardian's or the adapter's environment. Removed here if the adapter never read it.
    let _handoff = if options.harness == HarnessKind::Cursor {
        let (secrets, others): (Vec<_>, Vec<_>) =
            provider_variables.partition(|(name, _)| crate::is_provider_secret(name));
        command.envs(
            others
                .into_iter()
                .map(|(name, value)| (OsStr::new(name), value)),
        );
        CredentialHandoff::write(options.state_directory, secrets)?.inspect(|handoff| {
            command.env(PROVIDER_CREDENTIALS_FILE, &handoff.0);
        })
    } else {
        command.envs(provider_variables.map(|(name, value)| (OsStr::new(name), value)));
        None
    };
    // The adapter refuses to run without the profile's own credential, or to resume a native
    // conversation another account began.
    if let Some(profile) = crate::credentials::profile() {
        command.env(CREDENTIAL_PROFILE, profile);
    }
    // Behind the provider proxy the adapter gets placeholders and the proxy's URL, never the key.
    if let Some(provider) = provider {
        for (variable, placeholder) in provider.placeholders() {
            command.env(variable, placeholder);
        }
        command.env(PROVIDER_PROXY_URL, provider.base_url());
    }
    // Record the spawn before it happens, so a host killed at any point leaves either no
    // adapter or a record a restart can check.
    let pending = processes.prepare()?;
    let spawned = command.spawn();
    pending.record(spawned.as_ref().ok().and_then(Child::id))?;
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            return Ok(not_launched(
                bridge,
                &format!(
                    "Harness adapter could not start: {}",
                    std::io::Error::from(error.kind())
                ),
            ));
        }
    };
    let group = child.id().context("adapter process has no PID")?;
    let reports_to_mascc = egress_environment
        .iter()
        .any(|(name, _)| name.as_str() == MASCC_EXECUTABLE);
    let diagnostics = child
        .stderr
        .take()
        .map(|pipe| tokio::spawn(stderr_tail(pipe)));
    let outcome = time::timeout_at(execution_ends, async {
        let mut input = child
            .stdin
            .take()
            .context("adapter bootstrap pipe is missing")?;
        let payload = bootstrap.encode_to_vec();
        ensure!(
            payload.len() <= MAX_BOOTSTRAP_BYTES,
            "adapter bootstrap exceeds size limit"
        );
        let write_bootstrap = async {
            input.write_all(&(payload.len() as u32).to_le_bytes()).await?;
            input.write_all(&launch_deadline.to_le_bytes()).await?;
            input.write_all(&payload).await
        };
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => return Err(anyhow!("the Worklet is shutting down")),
            _ = time::sleep_until(valid_until) => return Err(anyhow!("execution authority expired during bootstrap")),
            written = write_bootstrap => written?,
        }
        // Keep the pipe open while monitoring. It closes on cancellation,
        // deadline, or Worker Host death and wakes the guardian.
        let outcome = monitor(&mut child, bridge, valid_until, shutdown).await;
        drop(input);
        outcome
    })
    .await;
    bridge.inputs.close();
    if child.try_wait()?.is_none() {
        // Give the guardian time to reap the adapter before forcing down the group.
        let _ = time::timeout(
            crate::worker::guardian::ADAPTER_STOP_GRACE + Duration::from_millis(250),
            child.wait(),
        )
        .await;
    }
    let survivors = signal_group(group, libc::SIGKILL).await?;
    time::timeout(Duration::from_secs(2), async {
        if child.try_wait()?.is_none() {
            child.kill().await?;
        }
        child.wait().await?;
        while signal_group(group, 0).await? {
            time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("adapter process group did not stop")??;
    let reported = bridge.state.lock().await.outcome.clone();
    let complete = match outcome {
        // An adapter that already reported a failure may have stopped its harness abruptly and
        // left processes the guardian then stopped. Its own failure is the better explanation.
        Ok(Ok(_)) if reported.as_ref().is_some_and(|outcome| !outcome.succeeded) => {
            reported.unwrap_or_else(|| failed("Harness adapter exited without an outcome"))
        }
        Ok(Ok(status)) if survivors || !status.success() => {
            failed("Harness adapter exited unsuccessfully or left running descendants")
        }
        Ok(Ok(_)) => {
            reported.unwrap_or_else(|| failed("Harness adapter exited without an outcome"))
        }
        Ok(Err(error)) => {
            crate::failures::note("Harness execution was interrupted", &error);
            failed("Harness execution was interrupted")
        }
        Err(_) => failed("Harness execution timed out"),
    };
    match diagnostics {
        // Only a failure is explained. The process group is gone, so the pipe is closed unless
        // a process that left the group still holds it; wait for it briefly, never for success.
        Some(reader) if !complete.succeeded => {
            let stderr = time::timeout(Duration::from_secs(1), reader)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            report_diagnostics(bridge, &complete.result, &stderr);
        }
        // An adapter that reported to mascc says at the end how those calls went, and that is
        // logged for a turn that succeeded too: nothing else of its standard error is.
        Some(reader) if reports_to_mascc => {
            let stderr = time::timeout(Duration::from_secs(1), reader)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            report_mascc(bridge, &stderr);
        }
        Some(reader) => reader.abort(),
        None if !complete.succeeded => report_diagnostics(bridge, &complete.result, &[]),
        None => {}
    }
    Ok(complete)
}

/// The most of an adapter's standard error a failed Attempt reports in the Worker Host log.
const MAX_ADAPTER_DIAGNOSTICS: usize = 8 * 1024;

/// Reads an adapter's standard error to its end, keeping only the last
/// [`MAX_ADAPTER_DIAGNOSTICS`] bytes, so a chatty adapter costs bounded memory.
async fn stderr_tail(mut pipe: tokio::process::ChildStderr) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut tail = Vec::with_capacity(MAX_ADAPTER_DIAGNOSTICS);
    let mut chunk = [0_u8; 4096];
    let mut cut = false;
    while let Ok(read) = pipe.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        tail.extend_from_slice(&chunk[..read]);
        if tail.len() > MAX_ADAPTER_DIAGNOSTICS {
            tail.drain(..tail.len() - MAX_ADAPTER_DIAGNOSTICS);
            cut = true;
        }
    }
    complete_lines(tail, cut)
}

/// Drops a first line that keeping the tail cut short: it could begin inside a secret that
/// redaction can then no longer recognize.
fn complete_lines(mut tail: Vec<u8>, cut: bool) -> Vec<u8> {
    if cut {
        let start = tail
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(tail.len(), |at| at + 1);
        tail.drain(..start);
    }
    tail
}

/// Explains a failed Attempt in the Worker Host log with the adapter's own last words,
/// redacted like every other harness text that leaves the adapter.
fn report_diagnostics(bridge: &Bridge, result: &str, stderr: &[u8]) {
    use supertag_protocol::terminal_text::warn;
    warn(&format!(
        "Run {} Attempt {} failed: {}",
        bridge.run_id(),
        bridge.assignment.attempt_id,
        bridge.redact(result),
    ));
    let text = bridge.redact(String::from_utf8_lossy(stderr).trim());
    if text.is_empty() {
        warn("  The harness adapter wrote nothing to standard error.");
        return;
    }
    warn("  Harness adapter standard error (its last lines):");
    for line in text.lines() {
        warn(&format!("  | {line}"));
    }
}

/// Why a turn that just ended waits on a person, as other agents read it in mascc after "is
/// paused: ": it asked for an approval, or asked a person a question. The person is named only
/// when exactly one operator may decide every approval and no question was asked; an
/// operator's ID that is an address, a client, or the machine's own `local` names no one.
fn waiting_reason(
    complete: &HarnessCompleteRequest,
    asked_person: bool,
    approver: Option<&str>,
) -> Option<String> {
    let approval = !complete.waiting_approval_ids.is_empty();
    if !complete.succeeded || !(approval || asked_person) {
        return None;
    }
    let name = approver
        .filter(|_| approval && !asked_person)
        .filter(|name| {
            *name != "local"
                && !name.contains('@')
                && !name.contains(':')
                && !name.chars().any(char::is_control)
        });
    Some(match name {
        Some(name) => format!("waiting on {name}"),
        None => "waiting on a person".to_owned(),
    })
}

/// Tells the operator's mascc that the Session waits on a person, when the turn ended that way
/// (`mascc workspace hold`), so its work keeps its locks and others read why it is paused. The
/// Session's next turn resumes it: any later hook event does. Best effort: a mascc with no open
/// work for the Session yet is no failure, and any other is one line in the Worker Host log.
async fn hold_while_waiting(
    bridge: &Bridge,
    mascc: &crate::worklet::workspaces::MasccAttachment,
    complete: &HarnessCompleteRequest,
) {
    let reason = {
        let state = bridge.state.lock().await;
        waiting_reason(complete, state.asked_person, state.approver())
    };
    let Some(reason) = reason else {
        return;
    };
    match supertag_workspaces::mascc::hold(
        &mascc.executable,
        &mascc.repository,
        &mascc.task,
        &reason,
        mascc.store.as_ref(),
    )
    .await
    {
        Ok(true) => {}
        Ok(false) => tracing::debug!(
            "mascc has no open work of {} to hold while it waits",
            mascc.task
        ),
        Err(error) => crate::failures::note_unrecorded(
            "mascc was not told that the Session waits on a person",
            &error,
        ),
    }
}

/// The variable that names the operator's mascc to an adapter whose checkout is attached to it.
const MASCC_EXECUTABLE: &str = "SUPERTAG_MASCC";

/// Says in the Worker Host log how an adapter's calls to the operator's mascc went: the lines
/// it wrote about them to its standard error, a summary and its first failing calls.
fn report_mascc(bridge: &Bridge, stderr: &[u8]) {
    let text = bridge.redact(String::from_utf8_lossy(stderr).trim());
    for line in text.lines().filter(|line| line.starts_with("mascc hook")) {
        supertag_protocol::terminal_text::warn(&format!(
            "Run {} Attempt {}: {line}",
            bridge.run_id(),
            bridge.assignment.attempt_id,
        ));
    }
}

/// An Attempt whose adapter never ran fails with `reason`, named in the Worker Host log.
fn not_launched(bridge: &Bridge, reason: &str) -> HarnessCompleteRequest {
    supertag_protocol::terminal_text::warn(&format!(
        "Run {} Attempt {} failed before its harness adapter ran: {reason}",
        bridge.run_id(),
        bridge.assignment.attempt_id,
    ));
    failed(reason)
}

/// Every value in `text` shaped like an enrolled credential (`stcr_` and 64 lowercase hex
/// digits), such as the host's own, which a Worker does not hold but its harness, running as the
/// host's OS account, could read from the state directory and repeat. Its percent and JSON
/// encodings are the credential's own characters; a base64 run that decodes to text holding one
/// is found too, and hidden whole along with the credential itself.
pub(crate) fn enrolled_credentials(text: &str) -> Vec<SensitiveValue> {
    let mut found: Vec<SensitiveValue> = shaped_credentials(text.as_bytes())
        .into_iter()
        .map(SensitiveValue::High)
        .collect();
    let prefix = supertag_protocol::CREDENTIAL_SECRET_PREFIX;
    // The fewest base64 characters that can hold a whole credential.
    let shortest = (prefix.len() + 64).div_ceil(3) * 4;
    for run in text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '-' | '_')))
        .filter(|run| run.len() >= shortest)
    {
        // The run may start mid-quantum when letters join it to the text before.
        for offset in 0..4 {
            let shaped = shaped_credentials(&decode_base64_lenient(&run[offset..]));
            if !shaped.is_empty() {
                found.extend(shaped.into_iter().map(SensitiveValue::High));
                found.push(SensitiveValue::High(run.to_owned()));
                break;
            }
        }
    }
    found
}

/// The enrolled-credential-shaped values in `bytes`.
fn shaped_credentials(bytes: &[u8]) -> Vec<String> {
    let prefix = supertag_protocol::CREDENTIAL_SECRET_PREFIX.as_bytes();
    let mut found = Vec::new();
    let mut start = 0;
    while let Some(at) = bytes[start..]
        .windows(prefix.len())
        .position(|window| window == prefix)
    {
        let at = start + at;
        if let Some(candidate) = bytes
            .get(at..at + prefix.len() + 64)
            .and_then(|candidate| std::str::from_utf8(candidate).ok())
            .filter(|candidate| {
                supertag_protocol::is_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX, candidate)
            })
        {
            found.push(candidate.to_owned());
        }
        start = at + prefix.len();
    }
    found
}

/// Decodes standard or URL-safe base64 without padding, a trailing partial quantum included.
fn decode_base64_lenient(text: &str) -> Vec<u8> {
    let value = |byte: u8| -> u32 {
        match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' | b'-' => 62,
            _ => 63,
        }
    };
    let mut decoded = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for quantum in text.as_bytes().chunks(4) {
        // Two characters carry one byte, three carry two; one carries none.
        let bytes = quantum.len() * 6 / 8;
        let bits = quantum
            .iter()
            .fold(0u32, |bits, byte| (bits << 6) | value(*byte))
            << (6 * (4 - quantum.len()));
        decoded.extend_from_slice(&bits.to_be_bytes()[1..=bytes]);
    }
    decoded
}

/// The secrets of this Worker Host's environment, plus `credentials` it holds itself.
pub(crate) fn host_secrets(credentials: &[&str]) -> Vec<SensitiveValue> {
    let environment = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect::<Vec<_>>();
    let mut secrets = sensitive_environment_values(
        environment
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    secrets.extend(crate::credentials::redactions());
    secrets.extend(
        credentials
            .iter()
            .map(|credential| SensitiveValue::High((*credential).to_owned())),
    );
    unique_sensitive_values(secrets)
}

pub(crate) fn failed(message: &str) -> HarnessCompleteRequest {
    HarnessCompleteRequest {
        result: message.into(),
        succeeded: false,
        project_signal: 0,
        checkpoint: None,
        waiting_approval_ids: vec![],
        quiet: false,
    }
}

async fn monitor(
    child: &mut Child,
    bridge: &Bridge,
    mut valid_until: Instant,
    shutdown: &CancellationToken,
) -> Result<ExitStatus> {
    let status = tokio::select! {
        biased;
        _ = shutdown.cancelled() => return Err(anyhow!("the Worklet is shutting down")),
        result = monitor_authority(bridge, &mut valid_until) => {
            if let Err(error) = &result {
                // A halt, a revocation, or a lost lease ends the Attempt: refuse its tools now.
                bridge.end_tools(&format!("{error:#}"));
            }
            result?;
            unreachable!("authority monitoring ends only on rejection")
        },
        status = child.wait() => status?,
    };
    ensure!(!shutdown.is_cancelled(), "the Worklet is shutting down");
    ensure!(
        Instant::now() < valid_until,
        "execution authority expired before adapter exit was observed"
    );
    Ok(status)
}

async fn monitor_authority(bridge: &Bridge, valid_until: &mut Instant) -> Result<()> {
    const INSPECT_TIMEOUT: Duration = Duration::from_secs(2);
    // The Worklet can still be waiting for the Control Plane after a short local timeout.
    // Give a renewal time to finish before asking the Worklet to send another one.
    const RENEW_TIMEOUT: Duration = Duration::from_secs(15);
    let lease = &bridge.lease;
    hold_authority(
        AuthorityCalls {
            renew: || lease.renew(RENEW_TIMEOUT),
            inspect: || lease.inspect(INSPECT_TIMEOUT),
            renewed: |run: &Run| bridge.revoke_tools(&run.revoked_actions),
            observed: |deadline| bridge.inputs.set_deadline(deadline),
        },
        (bridge.run_id(), bridge.assignment.attempt_id.as_str()),
        valid_until,
    )
    .await
}

/// How [`hold_authority`] reaches the Control Plane and tells the bridge what it learned.
struct AuthorityCalls<R, I, N, O> {
    renew: R,
    inspect: I,
    /// A renewal returned the Run: apply the actions it revoked.
    renewed: N,
    /// The Attempt still holds its lease until this instant.
    observed: O,
}

/// Keeps the Attempt `(run_id, attempt_id)`'s authority until the Control Plane ends it or it
/// lapses at `valid_until`, which each renewal moves. While the Control Plane is out of reach,
/// renewals and checks fail as retryable and are repeated, and the harness keeps running: the
/// lease the Control Plane granted includes its partition grace. Returns only an error.
async fn hold_authority<R, RF, I, IF>(
    calls: AuthorityCalls<R, I, impl Fn(&Run), impl Fn(Instant)>,
    (run_id, attempt_id): (&str, &str),
    valid_until: &mut Instant,
) -> Result<()>
where
    R: Fn() -> RF,
    RF: std::future::Future<Output = Result<AttemptAuthority, Status>>,
    I: Fn() -> IF,
    IF: std::future::Future<Output = Result<Run, Status>>,
{
    const POLL: Duration = Duration::from_millis(250);
    let mut poll_at = Instant::now();
    let mut renew_at = renewal_time(*valid_until);
    loop {
        time::sleep_until(poll_at.min(renew_at).min(*valid_until)).await;
        let sent = Instant::now();
        ensure!(sent < *valid_until, "execution authority expired");
        let observed = if sent >= renew_at {
            let renewed = time::timeout_at(*valid_until, (calls.renew)())
                .await
                .context("execution authority expired during renewal")?;
            ensure!(
                Instant::now() < *valid_until,
                "execution authority expired during renewal"
            );
            match renewed {
                Ok(authority) => {
                    let deadline = sent
                        .checked_add(Duration::from_millis(authority.valid_for_ms))
                        .context("invalid execution authority duration")?;
                    ensure!(
                        deadline > Instant::now(),
                        "Control Plane ended execution authority"
                    );
                    *valid_until = deadline;
                    renew_at = renewal_time(deadline);
                    let run = authority.run.context("execution authority has no Run")?;
                    (calls.renewed)(&run);
                    Ok(run)
                }
                Err(error) => {
                    renew_at = Instant::now() + POLL;
                    Err(error)
                }
            }
        } else {
            time::timeout_at(*valid_until, (calls.inspect)())
                .await
                .context("execution authority expired during inspection")?
        };
        match observed {
            Ok(run) => {
                ensure!(
                    run.run_id == run_id
                        && run.attempt_id.as_deref() == Some(attempt_id)
                        && run.state() == RunState::Running,
                    "Control Plane ended the Attempt"
                );
                (calls.observed)(*valid_until);
            }
            Err(error) if crate::retryable(&error) => {}
            Err(error) => return Err(error.into()),
        }
        poll_at = Instant::now() + POLL;
    }
}

fn renewal_time(valid_until: Instant) -> Instant {
    let now = Instant::now();
    now + (valid_until.saturating_duration_since(now) / 3).min(Duration::from_secs(5))
}

async fn signal_group(group: u32, signal: i32) -> Result<bool> {
    let group = i32::try_from(group).context("adapter process group is out of range")?;
    ensure!(group > 0, "invalid adapter process group");
    // Darwin answers EPERM instead of ESRCH while a group holds only zombies that their
    // reaper has not collected yet, as when a harness process was killed with its guardian.
    let mut zombie_retries = if cfg!(target_os = "macos") { 100 } else { 0 };
    loop {
        // The child was launched as leader of a dedicated Unix process group.
        let result = unsafe { libc::kill(-group, signal) };
        if result == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => return Ok(false),
            Some(libc::EPERM) if zombie_retries > 0 => {
                zombie_retries -= 1;
                time::sleep(Duration::from_millis(10)).await;
            }
            _ => {
                return Err(error)
                    .with_context(|| format!("signal {signal} to adapter process group {group}"));
            }
        }
    }
}

/// The largest event text the Control Plane accepts.
const MAX_EVENT_TEXT_BYTES: usize = 16_384;
/// The largest result a harness may propose.
const MAX_RESULT_BYTES: usize = 262_144;

/// `text` cut at a character boundary to at most `limit` bytes.
fn bounded(mut text: String, limit: usize) -> String {
    if text.len() > limit {
        let mut end = limit;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

#[cfg(test)]
mod partition_tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const GRANTED: Duration = Duration::from_secs(330);

    fn running() -> Run {
        Run {
            run_id: "run".into(),
            attempt_id: Some("attempt".into()),
            state: RunState::Running as i32,
            ..Run::default()
        }
    }

    /// Holds the Attempt's authority for `run` of simulated time while the Control Plane is out
    /// of reach from 10 seconds to 130 seconds, then answers as `after`. Returns how the hold
    /// ended, if it did, and how many renewals were answered after the partition.
    async fn partitioned(
        after: fn() -> Result<AttemptAuthority, Status>,
        run: Duration,
    ) -> (Option<anyhow::Error>, usize) {
        let start = Instant::now();
        let out_of_reach = move || {
            let elapsed = start.elapsed();
            elapsed >= Duration::from_secs(10) && elapsed < Duration::from_secs(130)
        };
        let answered = Arc::new(Mutex::new(0));
        let counted = answered.clone();
        let mut valid_until = start + GRANTED;
        let hold = hold_authority(
            AuthorityCalls {
                renew: move || {
                    let counted = counted.clone();
                    async move {
                        if out_of_reach() {
                            return Err(Status::unavailable("Control Plane unreachable"));
                        }
                        if start.elapsed() >= Duration::from_secs(130) {
                            *counted.lock().unwrap() += 1;
                            return after();
                        }
                        Ok(AttemptAuthority {
                            run: Some(running()),
                            valid_for_ms: GRANTED.as_millis() as u64,
                        })
                    }
                },
                inspect: move || async move {
                    if out_of_reach() {
                        Err(Status::unavailable("Control Plane unreachable"))
                    } else {
                        Ok(running())
                    }
                },
                renewed: |_: &Run| {},
                observed: |_| {},
            },
            ("run", "attempt"),
            &mut valid_until,
        );
        let ended = tokio::select! {
            result = hold => Some(result.unwrap_err()),
            () = time::sleep(run) => None,
        };
        let answered = *answered.lock().unwrap();
        (ended, answered)
    }

    #[tokio::test(start_paused = true)]
    async fn a_two_minute_partition_keeps_the_attempt_when_its_lease_was_not_taken() {
        let (ended, renewed) = partitioned(
            || {
                Ok(AttemptAuthority {
                    run: Some(running()),
                    valid_for_ms: GRANTED.as_millis() as u64,
                })
            },
            Duration::from_secs(600),
        )
        .await;
        assert!(ended.is_none(), "the hold ended: {ended:?}");
        assert!(renewed > 0, "no renewal was answered after the partition");
    }

    #[tokio::test(start_paused = true)]
    async fn the_attempt_stops_when_its_lease_went_elsewhere_during_the_partition() {
        let (ended, _) = partitioned(
            || Err(Status::permission_denied("the Attempt is not this host's")),
            Duration::from_secs(600),
        )
        .await;
        let ended = ended.expect("the hold ended");
        let status = ended
            .downcast_ref::<Status>()
            .expect("the Control Plane's answer");
        assert_eq!(status.code(), tonic::Code::PermissionDenied);
    }

    #[tokio::test(start_paused = true)]
    async fn the_attempt_stops_when_the_control_plane_settled_it() {
        let (ended, _) = partitioned(
            || {
                Ok(AttemptAuthority {
                    run: Some(Run {
                        state: RunState::Uncertain as i32,
                        ..running()
                    }),
                    valid_for_ms: 0,
                })
            },
            Duration::from_secs(600),
        )
        .await;
        assert!(
            format!("{:#}", ended.expect("the hold ended")).contains("ended execution authority")
        );
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

    #[test]
    fn an_enrolled_credential_is_found_and_hidden_in_its_encodings() {
        let token = format!(
            "{}{}",
            supertag_protocol::CREDENTIAL_SECRET_PREFIX,
            "ab12".repeat(16)
        );
        for encoded in [
            token.clone(),
            STANDARD.encode(&token),
            URL_SAFE_NO_PAD.encode(&token),
            // Inside a larger document, at an offset its own encoding does not start at.
            STANDARD.encode(format!("{{\"token\":\"{token}\"}}")),
            URL_SAFE_NO_PAD.encode(format!("x{token}y")),
        ] {
            let text = format!("the harness said: {encoded} and stopped");
            let found = enrolled_credentials(&text);
            let redacted = redact_text(&text, &found, false);
            assert!(!redacted.contains(&encoded), "{redacted}");
            assert!(!redacted.contains(&token), "{redacted}");
            assert!(redacted.starts_with("the harness said: "), "{redacted}");
        }
        assert!(enrolled_credentials("nothing shaped like a credential here").is_empty());
        let unrelated = STANDARD.encode("a".repeat(120));
        assert!(enrolled_credentials(&unrelated).is_empty());
    }
}

#[cfg(test)]
mod waiting_tests {
    use super::*;
    use supertag_protocol::v2::Approval;

    fn approval(id: &str, operators: &[&str]) -> Approval {
        Approval {
            approval_id: id.into(),
            operator_ids: operators.iter().map(|id| (*id).to_owned()).collect(),
            ..Default::default()
        }
    }

    fn ended(succeeded: bool, waiting: &[&str]) -> HarnessCompleteRequest {
        HarnessCompleteRequest {
            succeeded,
            waiting_approval_ids: waiting.iter().map(|id| (*id).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_turn_that_ends_waiting_on_a_person_says_so_and_names_them_only_when_known() {
        // A turn that waits on no one is not held, and neither is one that failed.
        assert_eq!(waiting_reason(&ended(true, &[]), false, None), None);
        assert_eq!(
            waiting_reason(&ended(false, &["a"]), true, Some("ada")),
            None
        );
        // A question goes to a person the Worker cannot name.
        assert_eq!(
            waiting_reason(&ended(true, &[]), true, Some("ada")).as_deref(),
            Some("waiting on a person")
        );
        // An approval names its one approver; an address, a client, or the machine's own
        // operator names no one.
        assert_eq!(
            waiting_reason(&ended(true, &["a"]), false, Some("ada")).as_deref(),
            Some("waiting on ada")
        );
        for unnamed in [
            None,
            Some("local"),
            Some("ada@example.invalid"),
            Some("client:ada-laptop"),
        ] {
            assert_eq!(
                waiting_reason(&ended(true, &["a"]), false, unnamed).as_deref(),
                Some("waiting on a person"),
                "{unnamed:?}"
            );
        }
        assert_eq!(
            waiting_reason(&ended(true, &["a"]), true, Some("ada")).as_deref(),
            Some("waiting on a person")
        );

        // The approver is known when every pending approval names the same single operator.
        let mut state = AttemptState::default();
        assert_eq!(state.approver(), None);
        state.observe_approval(&approval("a", &["ada"]));
        state.observe_approval(&approval("a", &["ada"]));
        state.observe_approval(&approval("b", &["ada"]));
        assert_eq!(state.approver(), Some("ada"));
        let mut several = AttemptState::default();
        several.observe_approval(&approval("a", &["ada", "grace"]));
        assert_eq!(several.approver(), None);
        // One that any operator may decide, or that another path recorded by its ID alone,
        // names no one.
        state.observe_approval(&approval("c", &[]));
        assert_eq!(state.approver(), None);
        let mut untracked = AttemptState::default();
        untracked.observe_approval(&approval("a", &["ada"]));
        untracked.observed_approvals.insert("tool-gate".into());
        assert_eq!(untracked.approver(), None);
    }
}
