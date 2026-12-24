//! One explicitly advertised Project tool. Native input never supplies an
//! Attempt identity or an operator credential; the private bridge supplies it.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        AttemptCapabilities, HarnessAskQuestionRequest, ProjectSignal,
        harness_artifacts_client::HarnessArtifactsClient,
        harness_questions_client::HarnessQuestionsClient,
    },
};
use tonic::{Code, transport::Channel};

use crate::coordination::{self, Arguments, Inventory, Reach};

pub(crate) const NONE: &str = "none-v1";
pub(crate) const PROJECT_ASK: &str = "project-ask-text-v1";
pub(crate) const FULL_COORDINATION: &str = "coordination-v1";
pub(crate) const DIRECT_COORDINATION: &str = "coordination-v2";
pub(crate) const WORK_SESSIONS: &str = "coordination-v3";
pub(crate) const WORK_SESSION_LIFECYCLE: &str = "coordination-v4";
pub(crate) const DIRECT_REVIEW: &str = "coordination-v2-review-v1";
pub(crate) const WORK_SESSIONS_REVIEW: &str = "coordination-v3-review-v1";
pub(crate) const WORK_SESSION_LIFECYCLE_REVIEW: &str = "coordination-v4-review-v1";
pub(crate) const CHILD_QUESTIONS: &str = "work-session-ask-v1";
pub(crate) const ARTIFACT_ACQUIRE_SUFFIX: &str = "+artifact-acquire-v1";
pub(crate) const ARTIFACT_ATTACH_SUFFIX: &str = "+artifact-attach-v1";
pub(crate) const ARTIFACT_CAPTURE_SUFFIX: &str = "+artifact-capture-v1";
pub(crate) const TAG_SESSIONS_SUFFIX: &str = "+tag-sessions-v6";
pub(crate) const OWN_SESSION_SUFFIX: &str = "+own-session-v3";
pub(crate) const SCHEDULE_SUFFIX: &str = "+schedule-v1";
pub(crate) const CLOSE_SESSION_SUFFIX: &str = "+close-session-v3";
pub(crate) const QUIET_SUFFIX: &str = "+quiet-v1";
pub(crate) const MESSAGE_SESSION_SUFFIX: &str = "+message-session-v1";
pub(crate) const SESSION_SUMMARY_SUFFIX: &str = "+session-summary-v1";
pub(crate) const PROJECT_REPORT_SUFFIX: &str = "+project-report-v1";
/// A Project's Session: `ask_tag`, and none of the tools that reach other Tags.
pub(crate) const ASK_TAG_SUFFIX: &str = "+ask-tag-v1";
/// A turn that reaches no Tag: none of the tools that reach other Tags.
pub(crate) const NO_TAGS_SUFFIX: &str = "+no-tags-v1";
pub(crate) const ONGOING_PROJECT_REPORT_SUFFIX: &str = "+project-report-ongoing-v1";
const ONGOING_COMPLETION_REFUSED: &str = "This Project is ongoing, so it never completes; only an operator ends it. Report ready_for_review or blocked instead, or finish the turn without a report.";
const REPORT_SUMMARY_MAX: usize = 16_000;
const QUIET_NOTE_MAX: usize = 500;

#[derive(Clone, Copy)]
pub(crate) struct Tools {
    pub(crate) coordination: Inventory,
    /// Which Tags the turn reaches: other Tags from the inbox Session or a person conversation,
    /// its own Tag from a Project's Session.
    pub(crate) reach: Reach,
    pub(crate) capture_artifact: bool,
    pub(crate) acquire_artifacts: bool,
    pub(crate) attach_artifacts: bool,
    /// `list_sessions`, `search_sessions`, `read_session`, `read_turn`, `read_trace`,
    /// `search_traces`, `list_projects`, and `read_project` for a root turn; `read_session`,
    /// `read_turn`, `read_trace`, and `search_traces` of its own Session for a Work Session's
    /// own Run.
    pub(crate) tag_sessions: crate::tag_sessions::Reads,
    /// `set_session_summary`, for a root turn and a Work Session's own Run.
    pub(crate) session_summary: bool,
    /// `schedule` and `cancel_schedule`, for a root turn.
    pub(crate) schedule: bool,
    pub(crate) subscriptions: bool,
    pub(crate) tag_context: bool,
    /// `close_session`, with `start_session`.
    pub(crate) close_sessions: bool,
    /// `stay_quiet`, for a turn no person is waiting on.
    pub(crate) quiet: bool,
    /// `message_session`, for a turn whose Session a conflict lets message another.
    pub(crate) message_session: bool,
    pub(crate) delegate_project: bool,
    /// `report_project`, for the owner Session of an open Project.
    pub(crate) report_project: Reporting,
    /// `list_tasks`, `create_task`, `update_task`, and `claim_task`, for the Project's
    /// conversation and its Work Sessions.
    pub(crate) project_tasks: crate::project_tasks::Access,
}

/// Whether a turn offers `report_project`, and which statuses it offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reporting {
    None,
    /// `ready_for_review`, `completed`, or `blocked`.
    Finishing,
    /// An ongoing Project never completes: `ready_for_review` or `blocked`.
    Ongoing,
}

impl Reporting {
    pub(crate) fn new(capabilities: &AttemptCapabilities) -> Self {
        match (
            capabilities.may_ask_project_question,
            capabilities.project_ongoing,
        ) {
            (false, _) => Self::None,
            (true, false) => Self::Finishing,
            (true, true) => Self::Ongoing,
        }
    }

    pub(crate) fn offered(self) -> bool {
        self != Self::None
    }

    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Finishing => PROJECT_REPORT_SUFFIX,
            Self::Ongoing => ONGOING_PROJECT_REPORT_SUFFIX,
        }
    }
}

/// The status a Project's owner reported during this turn. It applies only when the
/// turn succeeds without waiting for an answer or an approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectReport {
    pub(crate) signal: ProjectSignal,
    pub(crate) summary: String,
}

impl Tools {
    pub(crate) fn enabled(self) -> bool {
        self.coordination != Inventory::None
            || self.capture_artifact
            || self.acquire_artifacts
            || self.tag_sessions.offered()
            || self.tag_context
            || self.schedule
            || self.close_sessions
            || self.quiet
            || self.delegate_project
            || self.message_session
            || self.report_project.offered()
            || self.project_tasks.offered()
    }

    /// Names the tools a native thread registers. A checkpointed thread resumes only with the
    /// same manifest; otherwise the turn starts a fresh thread that registers today's tools.
    pub(crate) fn manifest(self) -> String {
        let base = match self.coordination {
            Inventory::None => NONE,
            Inventory::Ask => PROJECT_ASK,
            Inventory::ChildQuestions => CHILD_QUESTIONS,
            Inventory::Workstream => FULL_COORDINATION,
            Inventory::Direct => DIRECT_COORDINATION,
            Inventory::DirectReview => DIRECT_REVIEW,
            Inventory::WorkSessions => WORK_SESSIONS,
            Inventory::WorkSessionsReview => WORK_SESSIONS_REVIEW,
            Inventory::WorkSessionLifecycle => WORK_SESSION_LIFECYCLE,
            Inventory::WorkSessionLifecycleReview => WORK_SESSION_LIFECYCLE_REVIEW,
        };
        let mut manifest = base.to_owned();
        match self.reach {
            Reach::Tags => {}
            Reach::OwnTag => manifest.push_str(ASK_TAG_SUFFIX),
            Reach::None if self.coordination >= Inventory::Workstream => {
                manifest.push_str(NO_TAGS_SUFFIX)
            }
            Reach::None => {}
        }
        if self.capture_artifact {
            manifest.push_str(ARTIFACT_CAPTURE_SUFFIX);
        }
        if self.acquire_artifacts {
            manifest.push_str(ARTIFACT_ACQUIRE_SUFFIX);
        }
        if self.attach_artifacts {
            manifest.push_str(ARTIFACT_ATTACH_SUFFIX);
        }
        match self.tag_sessions {
            crate::tag_sessions::Reads::None => {}
            crate::tag_sessions::Reads::Own => manifest.push_str(OWN_SESSION_SUFFIX),
            crate::tag_sessions::Reads::All => manifest.push_str(TAG_SESSIONS_SUFFIX),
        }
        if self.session_summary {
            manifest.push_str(SESSION_SUMMARY_SUFFIX);
        }
        if self.tag_context {
            manifest.push_str("+tag-context-v1");
        }
        if self.schedule {
            manifest.push_str(SCHEDULE_SUFFIX);
            if self.subscriptions {
                manifest.push_str("+subscriptions-v1");
            }
        }
        if self.close_sessions {
            manifest.push_str(CLOSE_SESSION_SUFFIX);
        }
        if self.quiet {
            manifest.push_str(QUIET_SUFFIX);
        }
        if self.delegate_project {
            manifest.push_str("+delegate-project-v1");
        }
        if self.message_session {
            manifest.push_str(MESSAGE_SESSION_SUFFIX);
        }
        manifest.push_str(self.report_project.suffix());
        manifest.push_str(self.project_tasks.suffix());
        manifest
    }

    pub(crate) fn arguments(self, params: &Value) -> Result<Arguments> {
        if params["tool"] == "capture_artifact" && self.capture_artifact {
            return Ok(Arguments::Capture(crate::artifact::Capture::parse(params)?));
        }
        if (matches!(
            params["tool"].as_str(),
            Some("find_artifacts" | "inspect_artifact" | "read_artifact")
        ) && self.acquire_artifacts)
            || (params["tool"] == "attach_artifact" && self.attach_artifacts)
        {
            return Ok(Arguments::Acquire(crate::artifact::Acquisition::parse(
                params,
            )?));
        }
        if params["tool"] == "report_project" && self.report_project.offered() {
            return Ok(Arguments::Report(validate_report(params)?));
        }
        if params["tool"] == "stay_quiet" && self.quiet {
            return Ok(Arguments::Quiet(validate_quiet(params)?));
        }
        if params["tool"] == "delegate_project" && self.delegate_project {
            return Ok(Arguments::DelegateProject(coordination::delegation(
                params,
            )?));
        }
        if params["tool"] == "message_session" && self.message_session {
            return Ok(Arguments::MessageSession(coordination::session_message(
                params,
            )?));
        }
        if self.close_sessions
            && let Some(close) = coordination::close_arguments(params)?
        {
            return Ok(Arguments::CloseSession(close));
        }
        if (self.schedule || self.tag_context)
            && params["namespace"] == "supertag"
            && let Some(call) = crate::schedules::arguments(params)?
        {
            return Ok(Arguments::Schedule(call));
        }
        if self.project_tasks.offered()
            && params["namespace"] == "supertag"
            && let Some(call) = crate::project_tasks::arguments(params)?
        {
            return Ok(Arguments::ProjectTasks(call));
        }
        if (self.tag_sessions.offered() || self.session_summary)
            && params["namespace"] == "supertag"
            && let Some(call) = crate::tag_sessions::arguments(params)?
        {
            return Ok(Arguments::TagSessions(call));
        }
        coordination::arguments(params, self.coordination, self.reach)
    }
}

pub(crate) struct Bridge {
    client: HarnessQuestionsClient<Channel>,
    artifacts: HarnessArtifactsClient<Channel>,
    token: String,
    run_id: String,
    tag_id: String,
    session_id: String,
    attempt_id: String,
    capabilities: AttemptCapabilities,
    tools: Tools,
    current: Tools,
    coordination: coordination::Client,
    /// The turn's reports to the operator's mascc, when its checkout is attached to one.
    pub(crate) mascc: Option<crate::mascc::Observer>,
    tag_sessions: crate::tag_sessions::Client,
    project_tasks: crate::project_tasks::Client,
    schedules: crate::schedules::Client,
    calls: BTreeMap<String, (Arguments, Value)>,
    secrets: Vec<String>,
    asked: bool,
    report: Option<ProjectReport>,
    quiet: Option<String>,
}
impl Bridge {
    pub(crate) fn new(
        (channel, artifact_channel): (Channel, Channel),
        token: &str,
        run: &supertag_protocol::v2::Run,
        attempt_id: &str,
        capabilities: AttemptCapabilities,
        tools: Tools,
        current: Tools,
    ) -> Self {
        Self {
            client: HarnessQuestionsClient::new(channel.clone())
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .max_decoding_message_size(MAX_MESSAGE_BYTES),
            artifacts: HarnessArtifactsClient::new(artifact_channel)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .max_decoding_message_size(MAX_MESSAGE_BYTES),
            token: token.into(),
            run_id: run.run_id.clone(),
            tag_id: run.tag_id.clone(),
            session_id: run.session_id.clone(),
            attempt_id: attempt_id.into(),
            capabilities,
            tools,
            current,
            tag_sessions: crate::tag_sessions::Client::new(channel.clone()),
            project_tasks: crate::project_tasks::Client::new(channel.clone()),
            schedules: crate::schedules::Client::new(channel.clone()),
            coordination: coordination::Client::new(channel),
            mascc: None,
            calls: BTreeMap::new(),
            secrets: vec![],
            asked: false,
            report: None,
            quiet: None,
        }
    }
    pub(crate) fn enabled(&self) -> bool {
        self.tools.enabled()
    }

    pub(crate) fn inventory(&self) -> Tools {
        self.tools
    }
    /// The Tag portfolio for this turn's context, when this turn reads the Tag's Sessions.
    /// Whether what this turn changes in the Tag's memory is the Tag's own, not a proposal.
    pub(crate) fn memory_trusted(&self) -> bool {
        self.capabilities.memory_trusted
    }

    /// With it, where this turn's Workspace changes go, which every turn with a Workspace gets.
    pub(crate) fn portfolio(&self) -> String {
        let portfolio = if self.tools.tag_sessions == crate::tag_sessions::Reads::All
            && self.capabilities.may_read_tag_sessions
        {
            self.capabilities.tag_portfolio.as_str()
        } else {
            ""
        };
        [portfolio, self.capabilities.delivery_note.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub(crate) fn set_secrets(&mut self, secrets: &[String]) {
        self.secrets = secrets.to_vec();
    }
    pub(crate) fn waiting_approvals(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.coordination.pending.values().cloned().collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
    /// The Project status this turn reported, unless it asked a question or left
    /// approvals pending. A failed turn never applies it.
    pub(crate) fn project_report(&self) -> Option<ProjectReport> {
        if self.asked || !self.coordination.pending.is_empty() {
            return None;
        }
        self.report.clone()
    }
    /// Why this turn stays quiet, if it called `stay_quiet` and reported nothing, asked
    /// nothing, and left no approvals pending.
    pub(crate) fn quiet_note(&self) -> Option<String> {
        if self.asked || self.report.is_some() || !self.coordination.pending.is_empty() {
            return None;
        }
        self.quiet.clone()
    }
    pub(crate) fn manifest(&self) -> String {
        self.tools.manifest()
    }
    pub(crate) fn tools(&self) -> Value {
        let mut specs = tool_specs(self.tools.coordination, self.tools.reach);
        if self.tools.capture_artifact {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(crate::artifact::spec());
        }
        if self.tools.acquire_artifacts {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .extend(crate::artifact::acquisition_specs(
                    self.tools.attach_artifacts,
                ));
        }
        if self.tools.tag_sessions.offered() {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .extend(crate::tag_sessions::tool_specs(self.tools.tag_sessions));
        }
        if self.tools.session_summary {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(crate::tag_sessions::summary_spec());
        }
        if self.tools.close_sessions {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(coordination::close_spec());
        }
        // The Tag's open Work Sessions, so the model knows its room before it starts one.
        if self.capabilities.may_start_work_session && self.capabilities.max_work_sessions > 0 {
            for tool in specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
            {
                if tool["name"] == "start_session" {
                    let description = tool["description"].as_str().unwrap_or_default().to_owned();
                    tool["description"] = json!(format!(
                        "{} This Tag has {} of {} Work Sessions open; close one that is done with close_session.",
                        description,
                        self.capabilities.open_work_sessions,
                        self.capabilities.max_work_sessions
                    ));
                }
            }
        }
        if self.tools.tag_context {
            let tools = specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications");
            if self.capabilities.may_read_context {
                tools.push(json!({"type":"function","name":"read_tag_context","description":"Read the published knowledge files for this Tag and source.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}));
            }
            if self.capabilities.may_propose_context {
                tools.push(json!({"type":"function","name":"propose_tag_context","description":"Stage durable shared knowledge and reusable native Skills for future Runs on this source. Submit once per turn. patchJson is a JSON object mapping paths to full Markdown strings or null to retire. Include CONTEXT.md, optionally knowledge/name.md and skills/name/SKILL.md. Each Skill starts with --- then name: name then description: Plain description then --- on separate lines. Lowercase hyphen names. No other metadata, exclamation marks, scripts or secrets. Cite evidence in rationale. Applies after successful completion and required review.","inputSchema":{"type":"object","properties":{"patchJson":{"type":"string"},"rationale":{"type":"string"}},"required":["patchJson","rationale"],"additionalProperties":false}}));
            }
        }
        if self.tools.subscriptions && self.capabilities.may_subscribe {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .extend(crate::schedules::subscription_specs());
        }
        if self.tools.schedule {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .extend(crate::schedules::tool_specs(
                    &self.capabilities.time_zone,
                    std::time::SystemTime::now().into(),
                ));
        }
        if self.tools.project_tasks.offered() {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .extend(crate::project_tasks::tool_specs(self.tools.project_tasks));
        }
        if self.tools.report_project.offered() {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(report_spec(self.tools.report_project));
        }
        if self.tools.quiet {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(quiet_spec());
        }
        if self.tools.delegate_project {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(coordination::delegation_spec());
        }
        if self.tools.message_session {
            specs[0]["tools"]
                .as_array_mut()
                .expect("tool specifications")
                .push(coordination::message_session_spec());
        }
        specs
    }
    pub(crate) async fn call(&mut self, params: &Value) -> Result<Value> {
        ensure!(
            self.enabled(),
            "Codex coordination tools were not admitted for this Run"
        );
        let arguments = match self.tools.arguments(params) {
            Ok(arguments) => arguments,
            Err(error) => match coordination::retryable(&error) {
                Some(mistake) => return Ok(coordination::response(mistake.to_string(), false)),
                None => return Err(error),
            },
        };
        let call_id = params["callId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
            .context("Codex tool call identity is invalid")?;
        if let Some((previous, result)) = self.calls.get(call_id) {
            ensure!(
                previous == &arguments,
                "Codex reused a tool call identity with different arguments"
            );
            return Ok(result.clone());
        }
        ensure!(
            self.calls.len() < 32,
            "Codex exceeded its coordination tool call limit"
        );
        let operation_id = operation_id(params)?;
        let result = match &arguments {
            Arguments::Acquire(acquisition)
                if self.current.acquire_artifacts
                    && (!acquisition.materializes() || self.current.attach_artifacts)
                    && !self.asked =>
            {
                acquisition
                    .invoke(
                        &mut self.artifacts,
                        operation_id,
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::Capture(capture) if self.current.capture_artifact && !self.asked => {
                capture
                    .invoke(
                        &mut self.artifacts,
                        operation_id,
                        (&self.run_id, &self.attempt_id),
                        params["threadId"].as_str(),
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::Ask(text)
                if self.tools.coordination == Inventory::ChildQuestions
                    && self.capabilities.may_ask_work_session_question
                    && self.coordination.pending.is_empty() =>
            {
                let reply = self
                    .coordination
                    .ask_work_session(
                        operation_id,
                        crate::auth::redact(text.clone(), &self.secrets),
                        (&self.run_id, &self.attempt_id, &self.session_id),
                        &self.token,
                        &self.secrets,
                    )
                    .await?;
                self.asked |= reply["success"] == true;
                reply
            }
            Arguments::Ask(text)
                if self.capabilities.may_ask_project_question
                    && self.report.is_none()
                    && self.coordination.pending.is_empty() =>
            {
                let reply = self
                    .ask(
                        operation_id,
                        crate::auth::redact(text.clone(), &self.secrets),
                    )
                    .await?;
                self.asked |= reply["success"] == true;
                reply
            }
            Arguments::AskTag(text) if self.capabilities.may_ask_tag && !self.asked => {
                self.coordination
                    .ask_tag(text, operation_id, &self.token, &self.secrets)
                    .await?
            }
            Arguments::Post(post) if self.capabilities.may_use_workstream && !self.asked => {
                self.coordination
                    .post(
                        post,
                        operation_id,
                        &self.run_id,
                        &self.attempt_id,
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::ReadWorkstream(page) if self.capabilities.may_use_workstream => {
                self.coordination
                    .read_workstream(page, &self.token, &self.secrets)
                    .await?
            }
            Arguments::ReadMailbox(page) if self.capabilities.may_read_mailbox => {
                self.coordination
                    .read_mailbox(page, &self.tag_id, &self.token, &self.secrets)
                    .await?
            }
            Arguments::WaitForMessages(wait) if self.capabilities.may_read_mailbox => {
                self.coordination
                    .wait_for_messages(wait, &self.tag_id, &self.token, &self.secrets)
                    .await?
            }
            Arguments::AcknowledgeMessages(input)
                if self.capabilities.may_read_mailbox && !self.asked =>
            {
                self.coordination
                    .acknowledge_messages(input, &self.token, &self.secrets)
                    .await?
            }
            Arguments::ReadReviewPatch(page) if self.capabilities.may_read_mailbox => {
                self.coordination
                    .read_review_patch(page, &self.token, &self.secrets)
                    .await?
            }
            Arguments::ReadReviewFile(page) if self.capabilities.may_read_mailbox => {
                self.coordination
                    .read_review_file(page, &self.token, &self.secrets)
                    .await?
            }
            Arguments::Send(message)
                if !self.asked
                    && (self.capabilities.may_send_tag_message
                        || (self.capabilities.may_request_commit_review
                            && message.requests_review())) =>
            {
                self.coordination
                    .send(
                        message,
                        operation_id,
                        (&self.run_id, &self.attempt_id, &self.tag_id),
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::DelegateProject(input) if self.current.delegate_project && !self.asked => {
                self.coordination
                    .delegate_project(input, operation_id, &self.token, &self.secrets)
                    .await?
            }
            Arguments::MessageSession(message) if self.current.message_session && !self.asked => {
                self.coordination
                    .message_session(
                        message,
                        operation_id,
                        (&self.run_id, &self.attempt_id, &self.tag_id),
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::Start(start)
                if self.capabilities.may_start_work_session
                    && !self.asked
                    && self.coordination.pending.is_empty() =>
            {
                self.coordination
                    .start_session(
                        start,
                        operation_id,
                        (&self.run_id, &self.tag_id, &self.session_id),
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::Continue(continuation)
                if self.capabilities.may_continue_work_session
                    && !self.asked
                    && self.coordination.pending.is_empty() =>
            {
                self.coordination
                    .continue_session(
                        continuation,
                        operation_id,
                        (&self.run_id, &self.tag_id, &self.session_id),
                        &self.token,
                        &self.secrets,
                    )
                    .await?
            }
            Arguments::TagSessions(call @ crate::tag_sessions::Call::SetSummary(_))
                if self.current.session_summary
                    && self.capabilities.may_set_session_summary
                    && !self.asked =>
            {
                self.tag_sessions
                    .call(call, &self.token, &self.secrets)
                    .await?
            }
            Arguments::TagSessions(call)
                if self.current.tag_sessions.allows(call)
                    && crate::tag_sessions::Reads::new(&self.capabilities).allows(call)
                    && !self.asked =>
            {
                self.tag_sessions
                    .call(call, &self.token, &self.secrets)
                    .await?
            }
            Arguments::ProjectTasks(call)
                if self.current.project_tasks.allows(call)
                    && crate::project_tasks::Access::new(&self.capabilities).allows(call)
                    && !self.asked =>
            {
                self.project_tasks
                    .call(call, &self.token, &self.secrets)
                    .await?
            }
            Arguments::CloseSession(close)
                if self.current.close_sessions
                    && (self.capabilities.may_start_work_session
                        || self.capabilities.may_close_work_session)
                    && !self.asked =>
            {
                self.coordination
                    .close_session(close, &self.tag_id, &self.token, &self.secrets)
                    .await?
            }
            Arguments::Schedule(call)
                if !self.asked
                    && match call {
                        crate::schedules::Call::Context(x) => {
                            self.current.tag_context
                                && if x.patch_json.is_empty() {
                                    self.capabilities.may_read_context
                                } else {
                                    self.capabilities.may_propose_context
                                }
                        }
                        _ => self.current.schedule && self.capabilities.may_schedule,
                    } =>
            {
                self.schedules
                    .call(call, operation_id, &self.token, &self.secrets)
                    .await?
            }
            // An ongoing Project never completes. Refuse that status so the owner
            // can recover, rather than failing the turn at Finish.
            Arguments::Report(report)
                if self.current.report_project.offered()
                    && (report.signal == ProjectSignal::Completed
                        && (self.capabilities.project_ongoing
                            || self.tools.report_project == Reporting::Ongoing)) =>
            {
                coordination::response(ONGOING_COMPLETION_REFUSED, false)
            }
            Arguments::Report(report)
                if self.current.report_project.offered()
                    && !self.asked
                    && self.coordination.pending.is_empty() =>
            {
                self.report = Some(ProjectReport {
                    signal: report.signal,
                    summary: crate::auth::redact(report.summary.clone(), &self.secrets),
                });
                coordination::response(
                    "Project status recorded. It applies when this turn ends, and your summary becomes this turn's result.",
                    true,
                )
            }
            Arguments::Quiet(note)
                if self.current.quiet
                    && self.capabilities.may_stay_quiet
                    && !self.asked
                    && self.report.is_none()
                    && self.coordination.pending.is_empty() =>
            {
                self.quiet = Some(crate::auth::redact(note.clone(), &self.secrets));
                coordination::response(QUIET_RECORDED, true)
            }
            _ => coordination::refused(),
        };
        self.calls
            .insert(call_id.into(), (arguments, result.clone()));
        Ok(result)
    }

    async fn ask(&mut self, operation_id: String, text: String) -> Result<Value> {
        let input = HarnessAskQuestionRequest {
            operation_id,
            text: text.clone(),
        };
        let mut result = None;
        for retry in 0..3 {
            match self
                .client
                .ask_question(crate::request(input.clone(), &self.token)?)
                .await
            {
                Ok(response) => {
                    let question = response.into_inner();
                    ensure!(
                        question.run_id == self.run_id
                            && question.attempt_id == self.attempt_id
                            && question.text == text,
                        "question receipt has mismatched identity"
                    );
                    result = Some(
                        json!({"success":true,"contentItems":[{"type":"inputText","text":"Your question was recorded. End this turn with a short reply and make no further tool calls. The answer arrives in this Session's next Run."}]}),
                    );
                    break;
                }
                Err(status)
                    if retry < 2
                        && matches!(status.code(), Code::Unavailable | Code::DeadlineExceeded) =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(status)
                    if matches!(
                        status.code(),
                        Code::PermissionDenied
                            | Code::Unauthenticated
                            | Code::FailedPrecondition
                            | Code::AlreadyExists
                            | Code::InvalidArgument
                    ) =>
                {
                    result = Some(
                        json!({"success":false,"contentItems":[{"type":"inputText","text":"The Project question was refused. End your turn and report that the question could not be accepted."}]}),
                    );
                    break;
                }
                Err(_) => bail!("could not confirm the Project question receipt"),
            }
        }
        result.context("could not confirm the Project question receipt")
    }
}

pub(crate) fn tool_specs(inventory: Inventory, reach: Reach) -> Value {
    let (description, max) = if inventory == Inventory::ChildQuestions {
        (
            "Record one question for the parent Session. Finish this turn so the parent can receive it and relay an answer.",
            2000,
        )
    } else {
        (
            "Ask one question of the operator for a duty event, the Project's creator for a Project, or this Tag's Sponsor otherwise. After this returns, end your turn with a short reply and make no further tool calls. The answer arrives in this Session's next Run.",
            16000,
        )
    };
    let mut tools = Vec::new();
    if inventory != Inventory::None {
        tools.push(json!({
        "type":"function", "name":"ask",
        "description":description,
        "inputSchema":{
            "type":"object", "properties":{"text":{"type":"string","minLength":1,"maxLength":max}},
            "required":["text"], "additionalProperties":false
        }
        }));
    }
    if inventory >= Inventory::Workstream {
        tools.extend(coordination::tool_specs(inventory, reach));
    } else if reach == Reach::OwnTag {
        tools.push(coordination::ask_tag_spec());
    }
    json!([{
        "type":"namespace", "name":"supertag",
        "description":"Coordination through this Run's supervised execution.",
        "tools":tools
    }])
}

pub(crate) fn validate_tool(params: &Value) -> Result<String> {
    ensure!(
        params["namespace"] == "supertag" && params["tool"] == "ask",
        "Codex requested an unregistered coordination tool"
    );
    let args = params["arguments"]
        .as_object()
        .context("Codex question arguments must be an object")?;
    ensure!(
        args.len() == 1,
        "Codex question arguments do not match the admitted schema"
    );
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .context("Codex question text is missing")?
        .trim();
    ensure!(
        !text.is_empty() && text.encode_utf16().count() <= 16_000 && !text.contains('\0'),
        "Codex question text is invalid"
    );
    Ok(text.into())
}

fn report_spec(reporting: Reporting) -> Value {
    let (description, statuses) = if reporting == Reporting::Ongoing {
        (
            "Report this ongoing Project's status when the turn ends: ready_for_review when a person should review your assessment, or blocked when you cannot continue without help. An ongoing Project never completes; only an operator ends it. The summary becomes this turn's result. Call this last, then finish the turn.",
            json!(["ready_for_review", "blocked"]),
        )
    } else {
        (
            "Report this Project's status when the turn ends: ready_for_review when the outcome is met and a person should review it, completed when it is met and needs no review, or blocked when you cannot continue without help. The summary becomes this turn's result. Call this last, then finish the turn.",
            json!(["ready_for_review", "completed", "blocked"]),
        )
    };
    json!({
        "type":"function", "name":"report_project",
        "description":description,
        "inputSchema":{
            "type":"object",
            "properties":{
                "status":{"type":"string","enum":statuses},
                "summary":{"type":"string","minLength":1,"maxLength":REPORT_SUMMARY_MAX}
            },
            "required":["status","summary"], "additionalProperties":false
        }
    })
}

/// What `stay_quiet` tells the model; the harness adapters say the same.
pub(crate) const QUIET_DESCRIPTION: &str = "Finish this turn without posting anything, when it found nothing that needs a person's attention: no reply is posted to the thread or conversation and nothing counts as unread. The note says why in one line; it is kept in the Tag's history, never posted. Use it only when nothing changed since what you last reported. Report a change even when it seems minor, and say when a problem you reported is resolved; the person decides what matters. A problem the person already knows about and someone is handling, with nothing new, needs no message, and neither does movement within a stated normal range or a blip that recovered before you reported it. Call this last, then finish the turn.";
const QUIET_RECORDED: &str = "Recorded: nothing from this turn is posted.";

fn quiet_spec() -> Value {
    json!({
        "type":"function", "name":"stay_quiet",
        "description":QUIET_DESCRIPTION,
        "inputSchema":{
            "type":"object",
            "properties":{"note":{"type":"string","minLength":1,"maxLength":QUIET_NOTE_MAX}},
            "required":["note"], "additionalProperties":false
        }
    })
}

pub(crate) fn validate_quiet(params: &Value) -> Result<String> {
    ensure!(
        params["namespace"] == "supertag" && params["tool"] == "stay_quiet",
        "Codex requested an unregistered coordination tool"
    );
    let args = params["arguments"]
        .as_object()
        .context("Codex stay_quiet arguments must be an object")?;
    ensure!(
        args.len() == 1,
        "Codex stay_quiet arguments do not match the admitted schema"
    );
    let note = args
        .get("note")
        .and_then(Value::as_str)
        .context("Codex stay_quiet note is missing")?
        .trim();
    ensure!(
        !note.is_empty() && note.chars().count() <= QUIET_NOTE_MAX && !note.contains('\0'),
        "Codex stay_quiet note is invalid"
    );
    Ok(note.into())
}

pub(crate) fn validate_report(params: &Value) -> Result<ProjectReport> {
    ensure!(
        params["namespace"] == "supertag" && params["tool"] == "report_project",
        "Codex requested an unregistered coordination tool"
    );
    let args = params["arguments"]
        .as_object()
        .context("Codex Project report arguments must be an object")?;
    ensure!(
        args.len() == 2,
        "Codex Project report arguments do not match the admitted schema"
    );
    let signal = match args.get("status").and_then(Value::as_str) {
        Some("ready_for_review") => ProjectSignal::ReadyForReview,
        Some("completed") => ProjectSignal::Completed,
        Some("blocked") => ProjectSignal::Blocked,
        _ => bail!("Codex Project report status is invalid"),
    };
    let summary = args
        .get("summary")
        .and_then(Value::as_str)
        .context("Codex Project report summary is missing")?
        .trim();
    ensure!(
        !summary.is_empty()
            && summary.encode_utf16().count() <= REPORT_SUMMARY_MAX
            && !summary.contains('\0'),
        "Codex Project report summary is invalid"
    );
    Ok(ProjectReport {
        signal,
        summary: summary.into(),
    })
}

/// The operation ID of one coordination request in a turn: the tool and its arguments, not
/// Codex's call identity, so calling a tool again with the same arguments after an unknown
/// outcome is the same request, and the Control Plane returns its first result.
fn operation_id(params: &Value) -> Result<String> {
    Ok(format!(
        "codex-{:x}",
        Sha256::digest(serde_json::to_vec(&(
            params["threadId"].as_str(),
            params["turnId"].as_str(),
            params["tool"].as_str(),
            &params["arguments"],
        ))?)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_request_is_the_same_operation() -> Result<()> {
        let params = |call: &str, title: &str| {
            json!({"threadId":"thread","turnId":"turn","namespace":"supertag","tool":"start_session",
                "callId":call,"arguments":{"title":title,"instruction":"Build it"}})
        };
        // Codex calls again with a new call identity after an unknown outcome.
        assert_eq!(
            operation_id(&params("call-1", "Build"))?,
            operation_id(&params("call-2", "Build"))?
        );
        assert_ne!(
            operation_id(&params("call-1", "Build"))?,
            operation_id(&params("call-1", "Other"))?
        );
        Ok(())
    }

    fn names(inventory: Inventory, reach: Reach) -> Vec<String> {
        tool_specs(inventory, reach)[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_project_turn_asks_its_tag_and_reaches_no_other_tag() {
        let project = names(Inventory::WorkSessionLifecycleReview, Reach::OwnTag);
        for name in ["ask", "ask_tag", "start_session", "continue_session"] {
            assert!(project.iter().any(|tool| tool == name), "{project:?}");
        }
        for name in [
            "send_message",
            "read_mailbox",
            "post",
            "read_workstream",
            "read_review_patch",
            "read_review_file",
        ] {
            assert!(!project.iter().any(|tool| tool == name), "{project:?}");
        }
        let inbox = names(Inventory::DirectReview, Reach::Tags);
        for name in ["send_message", "read_mailbox", "post", "read_workstream"] {
            assert!(inbox.iter().any(|tool| tool == name), "{inbox:?}");
        }
        assert!(!inbox.iter().any(|tool| tool == "ask_tag"));
        // A Work Session always runs on its parent's Tag: start_session names no Tag.
        let start = tool_specs(Inventory::WorkSessions, Reach::OwnTag)[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "start_session")
            .cloned()
            .unwrap();
        assert!(start["inputSchema"]["properties"].get("tag").is_none());
        let description = start["description"].as_str().unwrap();
        assert!(
            description.contains("Omit harness to keep codex"),
            "{description}"
        );
        assert!(!description.contains("Team"), "{description}");
        // The tools a Project's Session lacks are refused even when named.
        let send = json!({"namespace":"supertag","tool":"send_message",
            "arguments":{"to":"other","text":"hello"}});
        assert!(
            coordination::arguments(&send, Inventory::WorkSessionLifecycleReview, Reach::OwnTag)
                .is_err()
        );
        let ask =
            json!({"namespace":"supertag","tool":"ask_tag","arguments":{"text":"Need review"}});
        assert!(matches!(
            coordination::arguments(&ask, Inventory::WorkSessionLifecycleReview, Reach::OwnTag),
            Ok(Arguments::AskTag(text)) if text == "Need review"
        ));
        assert!(coordination::arguments(&ask, Inventory::DirectReview, Reach::Tags).is_err());
        let delegate = json!({"namespace":"supertag","tool":"start_session",
            "arguments":{"title":"t","instruction":"i","tag":"other"}});
        assert!(
            coordination::arguments(&delegate, Inventory::WorkSessions, Reach::OwnTag).is_err()
        );
    }

    fn call(arguments: Value) -> Value {
        json!({"namespace":"supertag","tool":"report_project","arguments":arguments})
    }

    #[test]
    fn report_maps_each_status_to_its_signal_and_trims_the_summary() -> Result<()> {
        for (status, signal) in [
            ("ready_for_review", ProjectSignal::ReadyForReview),
            ("completed", ProjectSignal::Completed),
            ("blocked", ProjectSignal::Blocked),
        ] {
            let report = validate_report(&call(json!({"status":status,"summary":"  Shipped. "})))?;
            assert_eq!(report.signal, signal);
            assert_eq!(report.summary, "Shipped.");
        }
        Ok(())
    }

    #[test]
    fn report_rejects_other_statuses_blank_or_oversized_summaries_and_extra_fields() {
        for arguments in [
            json!({"status":"progress","summary":"Working"}),
            json!({"status":"working","summary":"Working"}),
            json!({"status":"completed","summary":"   "}),
            json!({"status":"completed","summary":"a\0b"}),
            json!({"status":"completed","summary":"x".repeat(REPORT_SUMMARY_MAX + 1)}),
            json!({"status":"completed"}),
            json!({"summary":"Done"}),
            json!({"status":"completed","summary":"Done","project_id":"other"}),
            json!(["completed", "Done"]),
        ] {
            assert!(
                validate_report(&call(arguments.clone())).is_err(),
                "{arguments}"
            );
        }
        let mut foreign = call(json!({"status":"completed","summary":"Done"}));
        foreign["namespace"] = json!("operator");
        assert!(validate_report(&foreign).is_err());
    }

    #[test]
    fn message_session_is_parsed_and_named_only_with_its_capability() -> Result<()> {
        let tools = |message_session: bool| Tools {
            coordination: Inventory::ChildQuestions,
            reach: Reach::None,
            capture_artifact: false,
            acquire_artifacts: false,
            attach_artifacts: false,
            tag_sessions: crate::tag_sessions::Reads::None,
            session_summary: false,
            schedule: false,
            subscriptions: false,
            tag_context: false,
            close_sessions: false,
            quiet: false,
            delegate_project: false,
            message_session,
            report_project: Reporting::new(&AttemptCapabilities::default()),
            project_tasks: crate::project_tasks::Access::None,
        };
        let params = json!({"namespace":"supertag","tool":"message_session","arguments":{
            "session":"helper/work/1","text":"Keep charge()'s signature"}});
        // A Work Session's turn a conflict gives one address: the tool, and still none that
        // reaches a Tag.
        assert!(matches!(
            tools(true).arguments(&params)?,
            Arguments::MessageSession(_)
        ));
        assert!(tools(true).manifest().contains(MESSAGE_SESSION_SUFFIX));
        let send = json!({"namespace":"supertag","tool":"send_message","arguments":{
            "to":"helper","text":"Hello"}});
        assert!(tools(true).arguments(&send).is_err());
        // Without the capability the call is no registered tool, and the thread's manifest
        // names none.
        assert!(tools(false).arguments(&params).is_err());
        assert!(!tools(false).manifest().contains(MESSAGE_SESSION_SUFFIX));
        // The tool alone is enough to register SuperTag's tools.
        let only = Tools {
            coordination: Inventory::None,
            ..tools(true)
        };
        assert!(only.enabled());
        Ok(())
    }

    #[test]
    fn report_is_offered_and_parsed_only_when_admitted() -> Result<()> {
        let tools = |report_project: Reporting| Tools {
            coordination: Inventory::Ask,
            reach: Reach::None,
            capture_artifact: false,
            acquire_artifacts: false,
            attach_artifacts: false,
            tag_sessions: crate::tag_sessions::Reads::None,
            session_summary: false,
            schedule: false,
            subscriptions: false,
            tag_context: false,
            close_sessions: false,
            quiet: false,
            delegate_project: false,
            message_session: false,
            report_project,
            project_tasks: crate::project_tasks::Access::None,
        };
        let params = call(json!({"status":"completed","summary":"Done"}));
        assert!(matches!(
            tools(Reporting::Finishing).arguments(&params)?,
            Arguments::Report(_)
        ));
        // An ongoing Project's call still parses, so the bridge can refuse it and the
        // turn continues.
        assert!(matches!(
            tools(Reporting::Ongoing).arguments(&params)?,
            Arguments::Report(_)
        ));
        assert!(tools(Reporting::None).arguments(&params).is_err());
        let statuses = |reporting| {
            report_spec(reporting)["inputSchema"]["properties"]["status"]["enum"].clone()
        };
        assert_eq!(
            statuses(Reporting::Finishing),
            json!(["ready_for_review", "completed", "blocked"])
        );
        assert_eq!(
            statuses(Reporting::Ongoing),
            json!(["ready_for_review", "blocked"])
        );
        assert!(
            report_spec(Reporting::Ongoing)["description"]
                .as_str()
                .is_some_and(|text| text.contains("never completes"))
        );
        let capabilities = |ask, ongoing| AttemptCapabilities {
            may_ask_project_question: ask,
            project_ongoing: ongoing,
            ..Default::default()
        };
        assert_eq!(Reporting::new(&capabilities(false, true)), Reporting::None);
        assert_eq!(
            Reporting::new(&capabilities(true, false)),
            Reporting::Finishing
        );
        assert_eq!(
            Reporting::new(&capabilities(true, true)),
            Reporting::Ongoing
        );
        Ok(())
    }
}
