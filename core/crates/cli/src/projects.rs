use anyhow::{Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};
use supertag_control_plane::project_limits::Timestamp;
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        CommitReview, CommitReviewDecision, CompleteProjectRequest, CreateProjectRequest,
        CreateProjectTaskRequest, GetProjectRequest, ListProjectCommitReviewsRequest,
        ListProjectTasksRequest, ListProjectsRequest, Project, ProjectActionRequest, ProjectTask,
        ProjectTaskState, RecoverProjectRequest, ReviewProjectRequest, RuntimeActions,
        SetProjectInstructionsRequest, SetProjectLimitsRequest, SetProjectRuntimeActionsRequest,
        UpdateProjectTaskRequest, WorkspaceReference, WorkspaceSpec,
        projects_client::ProjectsClient,
    },
};
use uuid::Uuid;

use crate::{Connection, connect_operator, request};

#[derive(Subcommand)]
pub enum ProjectCommand {
    /// List requests for another Tag to own sustained work, optionally filtered by Project.
    Delegations {
        /// Restrict the list to requests from this Project.
        project_id: Option<String>,
    },
    /// Approve or deny a request to fund another Tag's Project.
    DecideDelegation {
        /// Request ID from the list of delegations.
        delegation_id: String,
        #[arg(value_enum)]
        decision: DelegationDecision,
        /// Explain the decision to the requester.
        #[arg(long)]
        reason: String,
        /// Additional amount for future requests to this Tag, in minor currency units.
        #[arg(long, default_value_t = 0)]
        preauthorize_minor: u64,
        /// Reuse the same key when retrying this decision.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Record a Project and queue the owner's first Run.
    Create(Box<CreateArgs>),
    /// List commit review requests and recorded verdicts for a Project.
    CommitReviews {
        project_id: String,
        /// Most entries to return on one page.
        #[arg(long, default_value_t = 50)]
        limit: u32,
        /// Continue from the next_before_order the previous page returned.
        #[arg(long, default_value_t = 0)]
        before_order: u64,
    },
    /// Change the deadline or monetary limit.
    SetLimits {
        project_id: String,
        /// New RFC 3339 deadline with a time zone.
        #[arg(long, value_parser = deadline)]
        deadline: Option<i64>,
        /// Remove the deadline.
        #[arg(long, conflicts_with = "deadline")]
        clear_deadline: bool,
        /// New spending limit in minor currency units, such as cents.
        #[arg(long)]
        budget_minor: Option<u64>,
        /// Three-letter currency of the spending limit.
        #[arg(long)]
        currency: Option<String>,
        /// Remove the spending limit.
        #[arg(long, conflicts_with_all = ["budget_minor", "currency"])]
        clear_budget: bool,
        /// The revision you last read. If given, the change is refused when the resource has changed since.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Replace the Project's instructions. The change reaches the next turn of its conversation
    /// and Work Sessions started after it.
    SetInstructions {
        project_id: String,
        /// The new instructions, up to 16,000 characters.
        #[arg(
            long,
            conflicts_with_all = ["instructions_file", "clear"],
            required_unless_present_any = ["instructions_file", "clear"]
        )]
        instructions: Option<String>,
        /// File holding the new instructions; `-` reads standard input.
        #[arg(long, value_name = "PATH", conflicts_with = "clear")]
        instructions_file: Option<String>,
        /// Remove the instructions.
        #[arg(long)]
        clear: bool,
        /// The revision you last read. If given, the change is refused when the resource has changed since.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// List the files of the Project's context, or print one. Reads them from the Worker Host
    /// on this machine that keeps them; they never pass through the Control Plane.
    Context {
        project_id: String,
        /// A file to print, as the listing names it, such as CONTEXT.md.
        file: Option<String>,
    },
    /// Replace the runtime-action ceiling for future Project turns.
    SetRuntimeActions {
        project_id: String,
        /// Runtime action future turns may use. Repeat for each action.
        #[arg(
            long = "runtime-action",
            conflicts_with = "no_runtime_actions",
            required_unless_present = "no_runtime_actions"
        )]
        runtime_actions: Vec<String>,
        /// Allow no runtime actions in future turns.
        #[arg(long)]
        no_runtime_actions: bool,
        /// The revision you last read. If given, the change is refused when the resource has changed since.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Pause the Project. Resuming it later queues an owner turn that reports what happened.
    Pause(Action),
    /// Resume a paused Project.
    Resume(Action),
    /// Cancel the Project and its open Runs.
    Cancel(Action),
    /// Approve the owner's assessment of a Project ready for review, or
    /// request changes with feedback the owner works from.
    Review {
        project_id: String,
        #[arg(value_enum)]
        decision: ReviewDecision,
        /// What to change; required to request changes, refused on approval.
        #[arg(long, default_value = "")]
        feedback: String,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// List, add, change, reorder, or cancel the Tasks of a Project's list.
    #[command(subcommand)]
    Task(TaskCommand),
    /// Complete an open Project, ongoing or not, with an assessment of its
    /// outcome and the results that support it. Its open Runs are cancelled.
    Complete {
        project_id: String,
        /// File holding the assessment; `-` reads standard input.
        #[arg(long)]
        summary_file: String,
        /// Operator only. Record why the Project can end with unresolved work.
        /// Shares the reason and assessment with the Project's home thread.
        #[arg(long)]
        override_reason: Option<String>,
        /// Refuse when the Project changed since this revision.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
}

/// The Tasks of a Project's list. The Project's conversation and its Work Sessions keep the same
/// list with their task tools.
#[derive(Subcommand)]
pub enum TaskCommand {
    /// List active Tasks in order and count completed Tasks.
    List {
        project_id: String,
        /// Include completed and cancelled Tasks.
        #[arg(long)]
        all: bool,
    },
    /// Add a Task to the Project's list. A title that matches an active Task returns that Task.
    Create {
        project_id: String,
        /// Up to 200 characters on one line.
        title: String,
        /// A note of up to 500 characters.
        #[arg(long, default_value = "")]
        note: String,
        /// Its place in the list, from 1. Defaults to last.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        position: Option<u32>,
    },
    /// Change a Task's title, state, note, or place, or cancel it. Moving it to open releases
    /// the Work Session that claimed it; moving it to blocked notifies the Project's conversation.
    Update {
        project_id: String,
        /// The Task's number, as the list names it.
        number: u32,
        /// A new title, up to 200 characters on one line.
        #[arg(long)]
        title: Option<String>,
        /// A new state.
        #[arg(long, value_enum)]
        state: Option<TaskState>,
        /// A note of up to 500 characters; empty removes it.
        #[arg(long)]
        note: Option<String>,
        /// A new place in the list, from 1.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        position: Option<u32>,
        /// The revision returned by the last list, create, or update.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        expected_revision: u64,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum TaskState {
    Open,
    InProgress,
    Blocked,
    Done,
    Cancelled,
}

impl From<TaskState> for ProjectTaskState {
    fn from(value: TaskState) -> Self {
        match value {
            TaskState::Open => Self::Open,
            TaskState::InProgress => Self::InProgress,
            TaskState::Blocked => Self::Blocked,
            TaskState::Done => Self::Done,
            TaskState::Cancelled => Self::Cancelled,
        }
    }
}

pub(crate) fn task_output(task: &ProjectTask) -> Value {
    json!({
        "number": task.number,
        "revision": task.revision,
        "holder_session_ids": task.holder_session_ids,
        "title": task.title,
        "state": match task.state() {
            ProjectTaskState::InProgress => "in_progress",
            ProjectTaskState::Blocked => "blocked",
            ProjectTaskState::Done => "done",
            ProjectTaskState::Cancelled => "cancelled",
            ProjectTaskState::Open | ProjectTaskState::Unspecified => "open",
        },
        "owner_session_id": (!task.owner_session_id.is_empty()).then_some(&task.owner_session_id),
        "note": (!task.note.is_empty()).then_some(&task.note),
        "position": task.position,
        "updated_at_ms": task.updated_at_ms,
    })
}

async fn task(
    client: &mut ProjectsClient<ProtocolChannel>,
    token: &str,
    command: TaskCommand,
) -> Result<Value> {
    Ok(match command {
        TaskCommand::List { project_id, all } => {
            let listed = client
                .list_tasks(request(
                    ListProjectTasksRequest {
                        project_id,
                        include_done: all,
                    },
                    token,
                )?)
                .await?
                .into_inner();
            json!({
                "tasks": listed.tasks.iter().map(task_output).collect::<Vec<_>>(),
                "done": listed.done,
            })
        }
        TaskCommand::Create {
            project_id,
            title,
            note,
            position,
        } => task_output(
            &client
                .create_task(request(
                    CreateProjectTaskRequest {
                        project_id,
                        title,
                        note,
                        position: position.unwrap_or_default(),
                    },
                    token,
                )?)
                .await?
                .into_inner(),
        ),
        TaskCommand::Update {
            project_id,
            number,
            title,
            state,
            note,
            position,
            expected_revision,
        } => {
            let updated = client
                .update_task(request(
                    UpdateProjectTaskRequest {
                        project_id,
                        number,
                        title,
                        state: state.map_or(ProjectTaskState::Unspecified, Into::into) as i32,
                        note,
                        position: position.unwrap_or_default(),
                        expected_revision,
                    },
                    token,
                )?)
                .await?
                .into_inner();
            let mut value = updated.task.as_ref().map(task_output).unwrap_or_default();
            if !updated.wake.is_empty() {
                value["wake"] = json!(updated.wake);
            }
            value
        }
    })
}

#[derive(Args)]
pub struct CreateArgs {
    project_id: String,
    /// Tag that owns the Project until it is met.
    #[arg(long)]
    owner: String,
    /// An ongoing responsibility with no finish, instead of an outcome that completes.
    #[arg(long)]
    ongoing: bool,
    /// RFC 3339 time with a time zone by which the outcome is due.
    #[arg(long, value_parser = deadline)]
    deadline: Option<i64>,
    /// Spending limit in minor currency units, such as cents. Requires --currency.
    #[arg(long)]
    budget_minor: Option<u64>,
    /// Three-letter currency of the spending limit.
    #[arg(long)]
    currency: Option<String>,
    /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
    #[arg(long)]
    operation_id: Option<String>,
    /// Narrow runtime actions to this list; repeat for each allowed action.
    #[arg(long = "runtime-action", conflicts_with = "no_runtime_actions")]
    runtime_actions: Vec<String>,
    /// Create the Project with no runtime actions.
    #[arg(long)]
    no_runtime_actions: bool,
    /// Post the Project's limit notices and completion report in the thread of this
    /// surface Run, in place of its start thread.
    #[arg(long)]
    notification_run: Option<String>,
    /// Standing instructions for the Project's work, up to 16,000 characters. Unlike the
    /// outcome, they can change later with `project set-instructions`.
    #[arg(long, conflicts_with = "instructions_file")]
    instructions: Option<String>,
    /// File holding the instructions; `-` reads standard input.
    #[arg(long, value_name = "PATH")]
    instructions_file: Option<String>,
    /// The Workspace the Project's turns and Work Sessions work in, in place of its owner
    /// Tag's. A Worker Host bound to the owner must serve it. Fixed once the Project exists.
    #[arg(long, value_name = "WORKSPACE")]
    workspace: Option<String>,
    /// Full local Git base commit every Session starts from. Omit for a remote Workspace.
    #[arg(long, requires = "workspace", conflicts_with = "workspace_ref")]
    workspace_base: Option<String>,
    /// Local Git branch whose current commit each new Session starts from, such as main.
    #[arg(long, requires = "workspace")]
    workspace_ref: Option<String>,
    /// Another Workspace the Project's Runs read, checked out read-only beside its own and
    /// never delivered. May be repeated.
    #[arg(
        long = "workspace-reference",
        value_name = "WORKSPACE",
        requires = "workspace"
    )]
    workspace_references: Vec<String>,
    /// Create this Project as the successor of SOURCE, which must already be cancelled with
    /// the reason "Recovering to PROJECT_ID". Keep its owner and deadline.
    #[arg(
        long,
        value_name = "SOURCE",
        requires_all = ["operation_id", "workspace_base"],
        // Clap waives a requirement that conflicts with a flag already given, so
        // --workspace-ref would otherwise stand in for the pinned base.
        conflicts_with = "workspace_ref"
    )]
    recover_from: Option<String>,
    outcome: String,
}

#[derive(Args)]
pub struct Action {
    project_id: String,
    /// Why, recorded in the Project history.
    #[arg(long, default_value = "")]
    reason: String,
    /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
    #[arg(long)]
    operation_id: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum DelegationDecision {
    Approve,
    Deny,
}

fn delegation_output(value: supertag_protocol::v2::ProjectDelegation) -> Value {
    json!({
        "delegation_id": value.delegation_id,
        "project_id": value.project_id,
        "tag_id": value.tag_id,
        "statement": value.statement,
        "budget_minor": value.budget_minor,
        "state": value.state,
        "child_project_id": value.child_project_id,
        "reason": value.reason,
    })
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ReviewDecision {
    Approve,
    RequestChanges,
}

pub(crate) fn deadline(input: &str) -> Result<i64> {
    Ok(Timestamp::parse(input)
        .context("use an RFC 3339 deadline with a time zone")?
        .as_millis())
}

/// A Project's instructions from `--instructions` or `--instructions-file`; `None` when neither
/// is given.
fn instructions(text: Option<String>, file: Option<String>) -> Result<Option<String>> {
    let Some(file) = file else {
        return Ok(text);
    };
    let read = if file == "-" {
        std::io::read_to_string(std::io::stdin()).context("read the instructions from stdin")?
    } else {
        std::fs::read_to_string(&file)
            .with_context(|| format!("read the instructions file {file}"))?
    };
    anyhow::ensure!(
        !read.trim().is_empty(),
        "the instructions file is empty; use --clear to remove a Project's instructions"
    );
    Ok(Some(read))
}

fn operation_id(value: Option<String>) -> String {
    value.unwrap_or_else(|| Uuid::new_v4().to_string())
}

impl From<Action> for ProjectActionRequest {
    fn from(value: Action) -> Self {
        Self {
            project_id: value.project_id,
            reason: value.reason,
            operation_id: operation_id(value.operation_id),
        }
    }
}

// Options for `supertag get projects`.
#[derive(Args)]
pub struct ListArgs {
    /// Most Projects to return on one page, up to 100. A page holds fewer when more would not fit in one response.
    #[arg(long, default_value_t = 20, conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

pub(crate) fn client(channel: ProtocolChannel) -> ProjectsClient<ProtocolChannel> {
    ProjectsClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

pub(crate) async fn fetch(
    channel: ProtocolChannel,
    token: &str,
    project_id: String,
) -> Result<Value> {
    Ok(output(
        client(channel)
            .get_project(request(GetProjectRequest { project_id }, token)?)
            .await?
            .into_inner(),
    ))
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let page = client(channel)
        .list_projects(request(
            ListProjectsRequest {
                limit: args.limit,
                after_id: args.cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(json!({
        "projects": page.projects.into_iter().map(output).collect::<Vec<_>>(),
        "next_cursor": page.next_cursor,
    }))
}

pub async fn run(connection: Connection, command: ProjectCommand) -> Result<()> {
    let state = crate::local_state_of(&connection)?;
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel);
    let mut requested_actions = None;
    let response = match command {
        ProjectCommand::Delegations { project_id } => {
            let page = client
                .list_delegations(request(
                    supertag_protocol::v2::ListDelegationsRequest {
                        project_id: project_id.unwrap_or_default(),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            crate::terminal::print_json(&json!({
                "delegations": page.delegations.into_iter().map(delegation_output).collect::<Vec<_>>(),
            }))?;
            return Ok(());
        }
        ProjectCommand::DecideDelegation {
            delegation_id,
            decision,
            reason,
            preauthorize_minor,
            operation_id: id,
        } => {
            let approve = matches!(decision, DelegationDecision::Approve);
            anyhow::ensure!(
                approve || preauthorize_minor == 0,
                "only an approval can preauthorize future requests"
            );
            let receipt = client
                .decide_delegation(request(
                    supertag_protocol::v2::DecideDelegationRequest {
                        delegation_id,
                        approve,
                        reason,
                        preauthorize_minor,
                        operation_id: operation_id(id),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            crate::terminal::print_json(&delegation_output(receipt))?;
            return Ok(());
        }
        ProjectCommand::CommitReviews {
            project_id,
            limit,
            before_order,
        } => {
            let page = client
                .list_commit_reviews(request(
                    ListProjectCommitReviewsRequest {
                        project_id,
                        limit,
                        before_order,
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            crate::terminal::print_json(&json!({
                "reviews": page.reviews.into_iter().map(commit_review_output).collect::<Vec<_>>(),
                "next_before_order": page.next_before_order,
            }))?;
            return Ok(());
        }
        ProjectCommand::Task(command) => {
            crate::terminal::print_json(&task(&mut client, &token, command).await?)?;
            return Ok(());
        }
        ProjectCommand::Context { project_id, file } => {
            let project = client
                .get_project(request(GetProjectRequest { project_id }, &token)?)
                .await?
                .into_inner();
            let context =
                crate::memories::project_context(state.as_deref(), &project, file).await?;
            crate::terminal::print_json(&context)?;
            return Ok(());
        }
        ProjectCommand::Create(args) => {
            let CreateArgs {
                project_id,
                owner,
                outcome,
                ongoing,
                deadline,
                budget_minor,
                currency,
                operation_id: id,
                runtime_actions,
                no_runtime_actions,
                notification_run,
                instructions: text,
                instructions_file,
                workspace,
                workspace_base,
                workspace_ref,
                workspace_references,
                recover_from,
            } = *args;
            if no_runtime_actions || !runtime_actions.is_empty() {
                requested_actions = Some(runtime_actions);
            }
            let workspace = workspace.map(|workspace_id| WorkspaceSpec {
                workspace_id,
                base_commit: workspace_base.unwrap_or_default(),
                base_ref: workspace_ref.unwrap_or_default(),
                references: workspace_references
                    .into_iter()
                    .map(|workspace_id| WorkspaceReference {
                        workspace_id,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            });
            let project = CreateProjectRequest {
                project_id,
                owner_tag_id: owner,
                outcome,
                ongoing,
                deadline_ms: deadline,
                budget_limit_minor: budget_minor,
                budget_currency: currency,
                operation_id: operation_id(id),
                runtime_actions: requested_actions
                    .clone()
                    .map(|actions| RuntimeActions { actions }),
                notification_run_id: notification_run,
                instructions: instructions(text, instructions_file)?.unwrap_or_default(),
                workspace,
            };
            match recover_from {
                // A Control Plane that cannot recover refuses the call. Never create instead:
                // that would skip every check on the source.
                Some(source_project_id) => {
                    client
                        .recover_project(request(
                            RecoverProjectRequest {
                                source_project_id,
                                successor: Some(project),
                            },
                            &token,
                        )?)
                        .await?
                }
                None => client.create_project(request(project, &token)?).await?,
            }
        }
        ProjectCommand::SetInstructions {
            project_id,
            instructions: text,
            instructions_file,
            clear: _,
            expected_revision,
            operation_id: id,
        } => {
            client
                .set_instructions(request(
                    SetProjectInstructionsRequest {
                        project_id,
                        operation_id: operation_id(id),
                        expected_revision,
                        instructions: instructions(text, instructions_file)?.unwrap_or_default(),
                    },
                    &token,
                )?)
                .await?
        }
        ProjectCommand::SetLimits {
            project_id,
            deadline,
            clear_deadline,
            budget_minor,
            currency,
            clear_budget,
            expected_revision,
            operation_id: id,
        } => {
            client
                .set_limits(request(
                    SetProjectLimitsRequest {
                        project_id,
                        deadline_ms: deadline,
                        clear_deadline,
                        budget_limit_minor: budget_minor,
                        budget_currency: currency,
                        clear_budget,
                        expected_revision,
                        operation_id: operation_id(id),
                    },
                    &token,
                )?)
                .await?
        }
        ProjectCommand::SetRuntimeActions {
            project_id,
            runtime_actions,
            no_runtime_actions: _,
            expected_revision,
            operation_id: id,
        } => {
            let revision = match expected_revision {
                Some(revision) => revision,
                None => {
                    client
                        .get_project(request(
                            GetProjectRequest {
                                project_id: project_id.clone(),
                            },
                            &token,
                        )?)
                        .await?
                        .into_inner()
                        .revision
                }
            };
            requested_actions = Some(runtime_actions.clone());
            client
                .set_runtime_actions(request(
                    SetProjectRuntimeActionsRequest {
                        project_id,
                        operation_id: operation_id(id),
                        expected_revision: revision,
                        runtime_actions: Some(RuntimeActions {
                            actions: runtime_actions,
                        }),
                    },
                    &token,
                )?)
                .await?
        }
        ProjectCommand::Pause(action) => {
            client
                .pause_project(request(action.into(), &token)?)
                .await?
        }
        ProjectCommand::Resume(action) => {
            client
                .resume_project(request(action.into(), &token)?)
                .await?
        }
        ProjectCommand::Cancel(action) => {
            client
                .cancel_project(request(action.into(), &token)?)
                .await?
        }
        ProjectCommand::Complete {
            project_id,
            summary_file,
            override_reason,
            expected_revision,
            operation_id: id,
        } => {
            let summary = if summary_file == "-" {
                std::io::read_to_string(std::io::stdin()).context("read the summary from stdin")?
            } else {
                std::fs::read_to_string(&summary_file)
                    .with_context(|| format!("read the summary file {summary_file}"))?
            };
            anyhow::ensure!(
                !summary.trim().is_empty(),
                "the summary file is empty; write an assessment of the outcome and its results"
            );
            client
                .complete_project(request(
                    CompleteProjectRequest {
                        project_id,
                        summary: summary.trim().to_owned(),
                        override_reason,
                        expected_revision,
                        operation_id: operation_id(id),
                    },
                    &token,
                )?)
                .await?
        }
        ProjectCommand::Review {
            project_id,
            decision,
            feedback,
            operation_id: id,
        } => {
            client
                .review_project(request(
                    ReviewProjectRequest {
                        project_id,
                        approved: matches!(decision, ReviewDecision::Approve),
                        feedback,
                        operation_id: operation_id(id),
                    },
                    &token,
                )?)
                .await?
        }
    };
    let project = response.into_inner();
    if let Some(requested) = requested_actions {
        let allowed = project
            .runtime_actions
            .as_ref()
            .map(|scope| scope.actions.as_slice())
            .unwrap_or_default();
        let mut dropped: Vec<_> = requested
            .into_iter()
            .filter(|action| !allowed.contains(action))
            .collect();
        dropped.sort();
        dropped.dedup();
        if !dropped.is_empty() {
            errln!(
                "Warning: Project omitted actions its owner does not allow: {}.",
                crate::terminal::text(&dropped.join(", "))
            );
        }
    }
    crate::terminal::print_json(&output(project))?;
    Ok(())
}

fn commit_review_output(review: CommitReview) -> Value {
    json!({
        "request_id": review.request_id,
        "project_id": review.project_id,
        "commit": review.commit,
        "workspace_id": review.workspace_id,
        "source_run_id": review.source_run_id,
        "requester_tag_id": review.requester_tag_id,
        "reviewer_tag_id": review.reviewer_tag_id,
        "requested_at_ms": review.requested_at_ms,
        "verdict": review.verdict.map(|verdict| json!({
            "decision": match verdict.decision() {
                CommitReviewDecision::Approved => "approved",
                CommitReviewDecision::ChangesRequested => "changes_requested",
                CommitReviewDecision::Unspecified => "unspecified",
            },
            "summary": verdict.summary,
            "run_id": verdict.run_id,
            "recorded_at_ms": verdict.recorded_at_ms,
        })),
    })
}

pub(crate) fn output(project: Project) -> Value {
    json!({
        "project_id": project.project_id,
        "owner_tag_id": project.owner_tag_id,
        "session_id": project.session_id,
        "outcome": project.outcome,
        "instructions": project.instructions,
        // The Worker Host that holds the Project's context; absent until a turn starts it.
        "context_host_id": (!project.context_host_id.is_empty()).then_some(&project.context_host_id),
        // Absent while the Project works in its owner Tag's Workspace.
        "workspace": project.workspace.as_ref().map(|spec| json!({
            "workspace_id": spec.workspace_id,
            "base_commit": (!spec.base_commit.is_empty()).then_some(&spec.base_commit),
            "ref": (!spec.base_ref.is_empty()).then_some(&spec.base_ref),
            "references": crate::describe_references(&spec.references),
        })),
        "ongoing": project.ongoing,
        "starting_run_id": project.starting_run_id,
        "status": project.status().as_str_name(),
        "revision": project.revision,
        "deadline_ms": project.deadline_ms,
        "budget_limit_minor": project.budget_limit_minor,
        "budget_currency": project.budget_currency,
        "paused_at_ms": project.paused_at_ms,
        "idle_since_ms": project.idle_since_ms,
        "reported_spend_minor": project.reported_spend_minor,
        "runtime_actions": project.runtime_actions.as_ref().map(|scope| scope.actions.as_slice()).unwrap_or_default(),
        "completion_summary": project.completion_summary,
        "cancelled_at_ms": project.cancelled_at_ms,
        "cancellation_reason": project.cancellation_reason,
        "created_at_ms": project.created_at_ms,
        "updated_at_ms": project.updated_at_ms,
        "closed_at_ms": project.closed_at_ms,
    })
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Projects {
        #[command(subcommand)]
        command: ProjectCommand,
    }

    #[test]
    fn recovery_requires_a_stable_operation_and_a_pinned_base() {
        let parse = |flags: &[&str]| {
            let base = ["project", "create", "next", "Ship it", "--owner", "lead"];
            Projects::try_parse_from(base.iter().chain(flags).copied())
        };
        let source = ["--recover-from", "first"];
        let operation = ["--operation-id", "recover-first"];
        let commit = "1111111111111111111111111111111111111111";
        let pinned = ["--workspace", "repo", "--workspace-base", commit];
        let branch = ["--workspace", "repo", "--workspace-ref", "main"];
        assert!(parse(&source).is_err());
        assert!(parse(&[&source[..], &operation[..]].concat()).is_err());
        assert!(parse(&[&source[..], &pinned[..]].concat()).is_err());
        assert!(parse(&[&source[..], &operation[..], &branch[..]].concat()).is_err());

        let parsed = parse(&[&source[..], &operation[..], &pinned[..]].concat())
            .unwrap_or_else(|error| panic!("{error}"));
        let ProjectCommand::Create(args) = parsed.command else {
            panic!("expected Project create")
        };
        assert_eq!(args.recover_from.as_deref(), Some("first"));
        assert_eq!(args.project_id, "next");
        assert_eq!(args.outcome, "Ship it");

        // Ordinary creation needs none of them.
        let parsed = parse(&[]).unwrap_or_else(|error| panic!("{error}"));
        let ProjectCommand::Create(args) = parsed.command else {
            panic!("expected Project create")
        };
        assert_eq!(args.recover_from, None);
    }
}

#[cfg(test)]
mod task_tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Tasks {
        #[command(subcommand)]
        command: TaskCommand,
    }

    #[test]
    fn cancellation_requires_a_revision_and_preserves_task_history() {
        let args = ["task", "update", "sales", "4", "--state", "cancelled"];
        assert!(Tasks::try_parse_from(args).is_err());
        assert!(
            Tasks::try_parse_from(args.into_iter().chain(["--expected-revision", "0"])).is_err()
        );
        let parsed =
            Tasks::try_parse_from(args.into_iter().chain(["--expected-revision", "2"])).unwrap();
        let TaskCommand::Update {
            number,
            state: Some(state),
            expected_revision,
            ..
        } = parsed.command
        else {
            panic!("expected Task update")
        };
        assert_eq!(expected_revision, 2);
        let output = task_output(&ProjectTask {
            number,
            state: ProjectTaskState::from(state) as i32,
            revision: 3,
            holder_session_ids: vec!["work/1".into()],
            ..Default::default()
        });
        assert_eq!(output["number"], 4);
        assert_eq!(output["state"], "cancelled");
        assert_eq!(output["revision"], 3);
        assert_eq!(output["holder_session_ids"], json!(["work/1"]));
    }
}
