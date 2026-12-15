//! Projects started and steered from a surface thread.
//!
//! Only the authenticated invocation is parsed: the Gateway forwards a verified,
//! allowlisted human's own message text, never history, quotes, or model output.
//! `/project <outcome>`, after a mention of the app where the provider requires one, makes the
//! thread the new Project's home.
//! In a home thread, `@SuperTag status` shows progress. `@SuperTag approve`, `pause`, and `resume` act on that
//! Project, and any other message is the Project's next turn. Every
//! Project turn answers in the home thread. Each action on a Project is
//! audited under the person who wrote the message, in the transaction that
//! accepts the message.
pub(crate) mod handoff;
mod status;

use sqlx::{Acquire, Any, Row, Transaction};
use supertag_protocol::v2::{
    ProjectActionRequest, ProjectStatus, ReplyDeliveryAudit, ReplyState, ReviewProjectRequest, Run,
    RunState, SurfaceAccount,
};
use uuid::Uuid;

use crate::{
    StoreError, projects,
    store::{Result, insert_run, insert_run_with_surface, next_order, run_in},
    surface_policy::{
        AdmissionSurface, VerifiedConnectorOrigin, admit_connector_run_in, connector_surface_in,
    },
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Create(String),
    Propose,
    Confirm(String, String),
    Status,
    Approve,
    Pause,
    Resume,
}

impl Command {
    pub(crate) fn starts_project(&self) -> bool {
        matches!(self, Self::Create(_) | Self::Propose | Self::Confirm(..))
    }
}

/// The explicit Project command: `/project <outcome>` as the start of a message.
pub(crate) const PROJECT: &str = "/project";

/// Recognize a command in a message that already addresses the app: a private conversation, or
/// a Microsoft Teams message whose mention of the app the Gateway removed. The command must be
/// the start of the message. Quotes, code, and embedded or reported commands are ordinary text.
pub(crate) fn parse(text: &str) -> Option<Command> {
    let body = text.trim_start();
    let word = |name: &str| {
        let trimmed = body.trim_end();
        let trimmed = trimmed.strip_suffix(['.', '!']).unwrap_or(trimmed);
        trimmed.eq_ignore_ascii_case(name)
    };
    if word("status") {
        return Some(Command::Status);
    }
    if word("approve") {
        return Some(Command::Approve);
    }
    if word("pause") {
        return Some(Command::Pause);
    }
    if word("resume") {
        return Some(Command::Resume);
    }
    let after = strip_prefix_ignore_case(body, PROJECT)?;
    if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
        return None;
    }
    let outcome = after.trim();
    if outcome.is_empty() {
        return Some(Command::Propose);
    }
    if let Some(rest) = strip_prefix_ignore_case(outcome, "--confirm")
        && (rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        let mut parts = rest.trim().splitn(2, char::is_whitespace);
        return Some(Command::Confirm(
            parts.next().unwrap_or_default().into(),
            parts.next().unwrap_or_default().trim().into(),
        ));
    }
    Some(Command::Create(outcome.to_owned()))
}

/// Recognize a command only at the start of a Slack message, right after a mention of the app:
/// `@SuperTag /project <outcome>`.
pub(crate) fn parse_mentioned(text: &str) -> Option<Command> {
    parse(mentioned_body(text)?)
}

fn mentioned_body(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let rest = if let Some(rest) = strip_prefix_ignore_case(text, "@SuperTag") {
        rest
    } else {
        let inner = text.strip_prefix("<@")?;
        let end = inner.find('>')?;
        let id = &inner[..end];
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return None;
        }
        &inner[end + 1..]
    };
    // A mention must be followed by whitespace before its command.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest)
}

/// A readable, unguessable Project ID: up to three words of the outcome and a random suffix.
pub(crate) fn new_project_id(outcome: &str) -> String {
    let lower = outcome.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(3)
        .collect();
    let mut slug = words.join("-");
    if slug.len() > 40 {
        slug.truncate(40);
        slug = slug.trim_end_matches('-').to_owned();
    }
    if slug.is_empty() {
        slug = "project".into();
    }
    format!("{slug}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

/// The first line of an outcome, shortened for an acknowledgement.
pub(crate) fn outcome_headline(outcome: &str) -> String {
    let line = outcome.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= 120 {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(119).collect();
    cut.push('…');
    cut
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// A verified surface message in one thread.
pub(crate) struct Message<'a> {
    pub origin: VerifiedConnectorOrigin<'a>,
    /// The ordinary thread Session before this thread starts a Project.
    pub session_id: &'a str,
    pub conversation_id: &'a str,
    pub thread_id: &'a str,
    pub event_id: &'a str,
    pub prompt: &'a str,
    /// The command the message gives the app, parsed only when the provider says the message
    /// addresses the app itself.
    pub command: Option<Command>,
    /// The verified person who wrote it, as `<provider>:<user ID>`. Project
    /// actions are recorded and receipted under this principal.
    pub actor: &'a str,
    /// The connector RPC that accepted the message, recorded with its audit entries.
    pub method: &'a str,
}

/// Records a person's action on a Project in the transaction that accepts it.
async fn audit_in(
    tx: &mut Transaction<'_, Any>,
    message: &Message<'_>,
    action: &str,
    project_id: &str,
    failure: Option<&str>,
    now_ms: i64,
) -> Result<()> {
    let record = crate::operator_access::AuditRecord {
        actor: message.actor.into(),
        action: format!("project.{action}"),
        target: format!("Project/{project_id}"),
        succeeded: failure.is_none(),
        code: failure.unwrap_or("OK").into(),
        method: message.method.into(),
    };
    let call = audit_call_id(message.origin.connector_account_id, message.event_id);
    crate::audit::insert_in(tx, Some(&call), now_ms, record, "Project").await
}

/// Groups the audit entries one provider event records, so they reach the audit log once its
/// transaction commits.
pub(crate) fn audit_call_id(account: &str, event_id: &str) -> String {
    format!("surface-event:{account}:{event_id}")
}

pub(crate) enum Handled {
    /// Not a Project message: ordinary thread handling applies.
    Ordinary,
    /// Admitted work, or `None` when the surface admits no new work.
    Work(Option<Run>),
    /// A settled Control Plane answer. Its reply posts in the thread.
    Status(Run),
    /// The thread's Project refused the message. The caller answers it once in the thread.
    Refused(String),
}

struct Home {
    /// The thread started the Project; otherwise it is the Project's chosen notice thread.
    started: bool,
    project_id: String,
    /// The Tag the thread's surface route addresses.
    tag_id: String,
    owner_tag_id: String,
    session_id: String,
}

/// The Project a thread directs (TS `findProjectByHomeSession`): the Project the thread
/// started, else the newest open Project whose operator-chosen notification Run is in it.
async fn home_in(
    tx: &mut Transaction<'_, Any>,
    account: &str,
    conversation: &str,
    thread: &str,
) -> Result<Option<Home>> {
    let started = sqlx::query("SELECT home.project_id, home.tag_id, o.owner_tag_id, o.session_id FROM supertag_v2_surface_projects home JOIN supertag_v2_projects o ON o.project_id=home.project_id WHERE home.account_id=$1 AND home.conversation_id=$2 AND home.thread_id=$3")
        .bind(account).bind(conversation).bind(thread).fetch_optional(&mut **tx).await?;
    let (started, row) = match started {
        Some(row) => (true, Some(row)),
        None => (false, sqlx::query("SELECT o.project_id, t.tag_id, o.owner_tag_id, o.session_id FROM supertag_v2_projects o JOIN supertag_v2_inbound_events e ON e.run_id=o.notification_run_id JOIN supertag_v2_runs t ON t.run_id=e.run_id WHERE e.account_id=$1 AND e.conversation_id=$2 AND e.thread_id=$3 AND o.status NOT IN ($4,$5) ORDER BY o.updated_at_ms DESC, o.project_id DESC LIMIT 1")
            .bind(account).bind(conversation).bind(thread)
            .bind(ProjectStatus::Completed as i64).bind(ProjectStatus::Cancelled as i64)
            .fetch_optional(&mut **tx).await?),
    };
    row.map(|row| {
        Ok(Home {
            started,
            project_id: row.try_get("project_id")?,
            tag_id: row.try_get("tag_id")?,
            owner_tag_id: row.try_get("owner_tag_id")?,
            session_id: row.try_get("session_id")?,
        })
    })
    .transpose()
}

pub(crate) async fn handle_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    mut message: Message<'_>,
    now_ms: i64,
) -> Result<Handled> {
    let account = message.origin.connector_account_id;
    let mut home = home_in(tx, account, message.conversation_id, message.thread_id).await?;
    let command = message.command.take();
    // A thread chosen for a Project's notices may still start a Project of its own.
    if command.as_ref().is_some_and(Command::starts_project)
        && home.as_ref().is_some_and(|home| !home.started)
    {
        home = None;
    }
    // Directives outside a home thread are ordinary messages.
    if home.is_none() && !command.as_ref().is_some_and(Command::starts_project) {
        return Ok(Handled::Ordinary);
    }
    // Every Project action and every Control Plane answer is admitted like
    // ordinary work first: a disabled account or location, an inactive Tag, or a
    // location moved to another Tag stops it before anything changes or replies.
    let origin = VerifiedConnectorOrigin {
        tag_id: home
            .as_ref()
            .map_or(message.origin.tag_id, |home| home.tag_id.as_str()),
        ..message.origin
    };
    let Some(surface) = connector_surface_in(tx, &origin).await? else {
        return Ok(Handled::Work(None));
    };
    let Some(home) = home.as_ref() else {
        let answer = handoff::prepare_in(
            tx,
            handoff::Home::Thread(&message),
            command.expect("creation command"),
            now_ms,
        )
        .await?;
        let text = match answer {
            handoff::Answer::Reply(text) => text,
            handoff::Answer::Start { outcome, source } => {
                let mut savepoint = tx.begin().await?;
                let result = create_in(
                    &mut savepoint,
                    order,
                    &message,
                    surface,
                    &outcome,
                    source.as_ref(),
                    now_ms,
                )
                .await?;
                if let Handled::Refused(reason) = result {
                    savepoint.rollback().await?;
                    reason
                } else {
                    savepoint.commit().await?;
                    return Ok(result);
                }
            }
        };
        return Ok(Handled::Status(
            message_status_in(tx, order, &message, message.origin.tag_id, &text, now_ms).await?,
        ));
    };
    let id = home.project_id.as_str();
    let text = match command {
        Some(Command::Create(_) | Command::Propose | Command::Confirm(..)) => format!(
            "This thread already directs Project {id}. Reply here to steer it, or start another Project in a new thread."
        ),
        Some(Command::Status) => {
            let text = Box::pin(status::read_in(tx, id, now_ms)).await?;
            audit_in(tx, &message, "status", id, None, now_ms).await?;
            text
        }
        Some(Command::Pause) => directive_in(tx, &message, id, "pause", now_ms).await?,
        Some(Command::Resume) => directive_in(tx, &message, id, "resume", now_ms).await?,
        Some(Command::Approve) => directive_in(tx, &message, id, "approve", now_ms).await?,
        // A chosen thread addressed to another Tag keeps that Tag's conversation: the
        // Project's turns run in its owner's Session, which this route cannot admit to.
        None if !home.started && home.tag_id != home.owner_tag_id => {
            return Ok(Handled::Ordinary);
        }
        None => {
            // Any other message in the home thread is the Project's next turn.
            let mut savepoint = tx.begin().await?;
            match admit_connector_run_in(
                &mut savepoint,
                order,
                origin,
                &home.session_id,
                message.event_id,
                message.prompt,
                now_ms,
            )
            .await
            {
                Ok(run) => {
                    savepoint.commit().await?;
                    if run.is_some() {
                        audit_in(tx, &message, "message", id, None, now_ms).await?;
                    }
                    return Ok(Handled::Work(run));
                }
                Err(StoreError::FailedPrecondition(reason)) => {
                    savepoint.rollback().await?;
                    let code = Some("FAILED_PRECONDITION");
                    audit_in(tx, &message, "message", id, code, now_ms).await?;
                    let text = projects::admission_refusal_in(
                        tx,
                        &home.owner_tag_id,
                        &home.session_id,
                        now_ms,
                    )
                    .await?
                    .unwrap_or_else(|| {
                        format!("Project {id} did not accept this message: {reason}")
                    });
                    return Ok(Handled::Refused(text));
                }
                Err(error) => return Err(error),
            }
        }
    };
    Ok(Handled::Status(
        message_status_in(tx, order, &message, &home.tag_id, &text, now_ms).await?,
    ))
}

async fn create_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    message: &Message<'_>,
    surface: Option<AdmissionSurface>,
    outcome: &str,
    source: Option<&(String, String)>,
    now_ms: i64,
) -> Result<Handled> {
    // The Project's authority is what this surface grants the Tag: the
    // invocation cannot raise it, and later surface changes do not either.
    let tag = message.origin.tag_id;
    let runtime_actions = Box::pin(crate::store::surface_runtime_actions_in(
        tx,
        tag,
        surface.as_ref(),
    ))
    .await?;
    let project_id = new_project_id(outcome);
    let session_id = Uuid::new_v4().to_string();
    projects::insert_surface_project_in(
        tx,
        &project_id,
        tag,
        &session_id,
        outcome,
        &runtime_actions,
        now_ms,
    )
    .await?;
    let prompt = format!(
        "The Project just started.\n\n{outcome}\n\nA person started this Project from a surface thread. Your replies post in that thread, and their later messages there reach you as new turns.\n\nWhen the outcome is met, call report_project with ready_for_review or completed and a summary of the result."
    );
    // Admission checks already ran above; the new Project has no limits yet.
    let mut run = Box::pin(insert_run_with_surface(
        tx,
        order,
        tag,
        &session_id,
        &prompt,
        surface.as_ref(),
    ))
    .await?;
    crate::artifact_context::resolve_in(tx, &mut run, now_ms).await?;
    projects::project_link_run_in(tx, &run).await?;
    projects::set_starting_run_in(tx, &project_id, &run.run_id).await?;
    if let Some((source_id, token)) = source
        && !handoff::link_in(tx, source_id, token, &project_id).await?
    {
        return Ok(Handled::Refused(handoff::POLICY_CHANGED.to_owned()));
    }
    // The person's `/project` message is the new Project Session's first input.
    crate::surface_policy::surface_input_in(
        tx,
        &run,
        &message.origin,
        message.event_id,
        false,
        now_ms,
    )
    .await?;
    sqlx::query("INSERT INTO supertag_v2_surface_projects (account_id,conversation_id,thread_id,project_id,tag_id,started_by_event_id) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(message.origin.connector_account_id).bind(message.conversation_id).bind(message.thread_id)
        .bind(&project_id).bind(tag).bind(message.event_id).execute(&mut **tx).await?;
    // Acknowledge in the thread at once; the owner's first turn answers there when it ends.
    let mut text = format!(
        "Started Project {project_id}: {}\n{tag} owns it, and this thread is its home. Reply here to steer it, or say @SuperTag status, approve, pause, or resume.",
        outcome_headline(outcome)
    );
    if let Some((source_id, _)) = source {
        text.push_str(&format!("\nContinued from Run {source_id} in this thread."));
    }
    Box::pin(home_report_in(
        tx,
        &project_id,
        tag,
        "created",
        None,
        &text,
        now_ms,
    ))
    .await?;
    Ok(Handled::Work(Some(run)))
}

/// Anyone who may start Projects from this thread may steer its Project.
/// The operation is recorded under the person who wrote the message and is
/// receipted by its provider event.
async fn directive_in(
    tx: &mut Transaction<'_, Any>,
    message: &Message<'_>,
    id: &str,
    action: &str,
    now_ms: i64,
) -> Result<String> {
    let principal = message.actor;
    let operation_id = format!(
        "surface:{}:{}",
        message.origin.connector_account_id, message.event_id
    );
    let mut savepoint = tx.begin().await?;
    let before = projects::project_in(&mut savepoint, id).await?;
    let result = if action == "approve" {
        let input = ReviewProjectRequest {
            project_id: id.into(),
            operation_id,
            approved: true,
            feedback: String::new(),
        };
        let fingerprint = projects::digest("review", &input);
        projects::review_in(&mut savepoint, principal, &input, &fingerprint, now_ms).await
    } else {
        let input = ProjectActionRequest {
            project_id: id.into(),
            operation_id,
            reason: String::new(),
        };
        let fingerprint = projects::digest(action, &input);
        projects::project_action_in(
            &mut savepoint,
            principal,
            &input,
            action,
            &fingerprint,
            now_ms,
        )
        .await
    };
    let after = match result {
        Ok(after) => after,
        Err(error @ (StoreError::FailedPrecondition(_) | StoreError::InvalidArgument(_))) => {
            savepoint.rollback().await?;
            let code = if matches!(error, StoreError::FailedPrecondition(_)) {
                "FAILED_PRECONDITION"
            } else {
                "INVALID_ARGUMENT"
            };
            let reason = error.to_string();
            audit_in(tx, message, action, id, Some(code), now_ms).await?;
            return Ok(format!("Project {id} was not changed: {reason}."));
        }
        Err(error) => return Err(error),
    };
    savepoint.commit().await?;
    audit_in(tx, message, action, id, None, now_ms).await?;
    let changed = after.revision != before.revision;
    Ok(match action {
        "pause" if changed => format!(
            "Paused. Project {id} starts no new work; running Attempts finish. Resume with @SuperTag resume."
        ),
        "pause" => format!("Project {id} is already paused. Resume with @SuperTag resume."),
        "resume" if changed => format!(
            "Resumed. Project {id} can start work again; the owner received a summary of what changed while it was paused."
        ),
        "resume" => format!("Project {id} is not paused."),
        _ if after.status == ProjectStatus::Completed as i32 => {
            format!("Approved. Project {id} is completed.")
        }
        _ => format!("Project {id} was not changed."),
    })
}

/// The Control Plane answered this message itself. Record it as a settled Run
/// in its own Session so the message is deduplicated like any other and its
/// answer reaches the thread through the durable reply outbox. The message is
/// that Run's input, bound to it at once.
async fn message_status_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    message: &Message<'_>,
    tag_id: &str,
    answer: &str,
    now_ms: i64,
) -> Result<Run> {
    let run = status_run_in(tx, order, tag_id, message.prompt).await?;
    crate::surface_policy::surface_input_in(
        tx,
        &run,
        &message.origin,
        message.event_id,
        true,
        now_ms,
    )
    .await?;
    settle_in(tx, &run.run_id, answer, now_ms).await
}

/// A Control Plane report posted in a thread, recorded as a settled Run in its own Session. It
/// answers no message, so it is no Session's input.
async fn status_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    prompt: &str,
    answer: &str,
    now_ms: i64,
) -> Result<Run> {
    let run = status_run_in(tx, order, tag_id, prompt).await?;
    settle_in(tx, &run.run_id, answer, now_ms).await
}

async fn status_run_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    prompt: &str,
) -> Result<Run> {
    let session = format!("surface-status:{}", Uuid::new_v4());
    Box::pin(insert_run(tx, order, tag_id, &session, prompt)).await
}

/// Settles a just-accepted Run with the Control Plane's own answer: it never runs.
pub(crate) async fn settle_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    answer: &str,
    now_ms: i64,
) -> Result<Run> {
    sqlx::query("UPDATE supertag_v2_runs SET state=$1, result=$2, allowed_actions='[]', completed_at_ms=$3, cleanup_pending=0, cleanup_observed=1 WHERE run_id=$4")
        .bind(RunState::Succeeded as i64).bind(answer).bind(now_ms).bind(run_id).execute(&mut **tx).await?;
    run_in(tx, run_id).await
}

/// Where a Project's notices post: a surface thread that still verifies.
pub(crate) struct NoticeHome {
    /// `run:ID` for a chosen surface Run, `thread` for the start thread.
    pub(crate) id: String,
    account_id: String,
    conversation_id: String,
    thread_id: Option<String>,
}

/// TS `projectHome`: the surface Run an operator chose for the Project, then the thread
/// that started it; the first whose Tag is active and whose Surface Account is still enabled.
pub(crate) async fn notice_home_in(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
) -> Result<Option<NoticeHome>> {
    let chosen: Option<String> = sqlx::query_scalar(
        "SELECT notification_run_id FROM supertag_v2_projects WHERE project_id=$1",
    )
    .bind(project_id)
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    if let Some(run) = chosen
        && let Some(home) = run_home_in(tx, &run).await?
    {
        return Ok(Some(home));
    }
    if let Some(row) = sqlx::query("SELECT account_id, conversation_id, thread_id, tag_id FROM supertag_v2_surface_projects WHERE project_id=$1")
        .bind(project_id).fetch_optional(&mut **tx).await?
    {
        let account_id: String = row.try_get("account_id")?;
        if route_verified_in(tx, &account_id, &row.try_get::<String, _>("tag_id")?).await? {
            return Ok(Some(NoticeHome {
                id: "thread".into(),
                account_id,
                conversation_id: row.try_get("conversation_id")?,
                thread_id: row.try_get("thread_id")?,
            }));
        }
    }
    Ok(None)
}

/// Event ID prefixes of system Runs that copy a person's thread route to post a notice there.
pub(crate) const SYSTEM_ROUTE_EVENTS: [&str; 3] = [
    "approval-budget-stop:",
    "work-session-approval-stop:",
    "work-session-report:",
];

/// The thread of a surface Run a person's message started, while it verifies (TS
/// `getVerifiedSurfaceRun`).
pub(crate) async fn run_home_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
) -> Result<Option<NoticeHome>> {
    let Some(row) = sqlx::query("SELECT e.event_id, e.account_id, e.conversation_id, e.thread_id, t.tag_id FROM supertag_v2_inbound_events e JOIN supertag_v2_runs t ON t.run_id=e.run_id WHERE e.run_id=$1")
        .bind(run_id).fetch_optional(&mut **tx).await? else {
        return Ok(None);
    };
    // A person's message started it (TS `notificationSource`, `actor.kind === "user"`), not a
    // system notice or report that copied a person's route.
    let event: String = row.try_get("event_id")?;
    if SYSTEM_ROUTE_EVENTS
        .iter()
        .any(|prefix| event.starts_with(prefix))
    {
        return Ok(None);
    }
    let account_id: String = row.try_get("account_id")?;
    if !route_verified_in(tx, &account_id, &row.try_get::<String, _>("tag_id")?).await? {
        return Ok(None);
    }
    Ok(Some(NoticeHome {
        id: format!("run:{run_id}"),
        account_id,
        conversation_id: row.try_get("conversation_id")?,
        thread_id: row.try_get("thread_id")?,
    }))
}

/// A route verifies while its Tag is active and, for a connector of a managed Surface Account,
/// while that account is enabled.
async fn route_verified_in(
    tx: &mut Transaction<'_, Any>,
    connector_account_id: &str,
    tag_id: &str,
) -> Result<bool> {
    let retired: Option<Option<i64>> =
        sqlx::query_scalar("SELECT retired_at_ms FROM supertag_v2_tags WHERE tag_id=$1")
            .bind(tag_id)
            .fetch_optional(&mut **tx)
            .await?;
    if !matches!(retired, Some(None)) {
        return Ok(false);
    }
    let account: Option<Vec<u8>> = sqlx::query_scalar("SELECT account.payload FROM supertag_v2_managed_connector_aliases alias JOIN supertag_v2_surface_accounts account ON account.account_id=alias.account_id WHERE alias.connector_account_id=$1")
        .bind(connector_account_id).fetch_optional(&mut **tx).await?;
    Ok(match account {
        Some(bytes) => crate::policy::decode::<SurfaceAccount>(&bytes)?.enabled,
        None => true,
    })
}

/// Posts a Control Plane report once to a Project's notice home, keyed by `key` within the
/// Project and the home, so a changed home gets the report once more. A Project without a
/// home posts nothing. A report the home Tag can no longer accept is skipped: the change it
/// reports has already happened and must not be undone by its notice. `limit_key` names the
/// limit event a limit notice reports, which must still hold when it is delivered.
pub(crate) async fn home_report_in(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
    tag_id: &str,
    key: &str,
    limit_key: Option<&str>,
    text: &str,
    now_ms: i64,
) -> Result<()> {
    let Some(home) = notice_home_in(tx, project_id).await? else {
        return Ok(());
    };
    let notice_key = format!("report:{key}@{}", home.id);
    let prior: Option<String> = sqlx::query_scalar(
        "SELECT run_id FROM supertag_v2_project_notices WHERE project_id=$1 AND notice_key=$2",
    )
    .bind(project_id)
    .bind(&notice_key)
    .fetch_optional(&mut **tx)
    .await?;
    if prior.is_some() {
        return Ok(());
    }
    let mut savepoint = tx.begin().await?;
    let order = next_order(&mut savepoint).await?;
    let run = match Box::pin(status_in(
        &mut savepoint,
        order,
        tag_id,
        &format!("Project {project_id} report {key}"),
        text,
        now_ms,
    ))
    .await
    {
        Ok(run) => run,
        Err(
            StoreError::FailedPrecondition(_)
            | StoreError::InvalidArgument(_)
            | StoreError::PermissionDenied
            | StoreError::NotFound(_),
        ) => {
            savepoint.rollback().await?;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    sqlx::query("INSERT INTO supertag_v2_project_notices (project_id,notice_key,run_id,home,limit_key) VALUES ($1,$2,$3,$4,$5)")
        .bind(project_id).bind(&notice_key).bind(&run.run_id).bind(&home.id).bind(limit_key).execute(&mut *savepoint).await?;
    sqlx::query("INSERT INTO supertag_v2_replies (reply_id, run_id, account_id, conversation_id, thread_id, text, state, ready_order) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(Uuid::new_v4().to_string()).bind(&run.run_id)
        .bind(&home.account_id).bind(&home.conversation_id)
        .bind(&home.thread_id).bind(text)
        .bind(ReplyState::Pending as i64).bind(order).execute(&mut *savepoint).await?;
    savepoint.commit().await?;
    Ok(())
}

/// TS `BudgetNotifications.mayDeliver`: just before a limit notice is delivered, it must still
/// apply. A notice whose Project closed, whose limit event no longer holds (a raised budget or
/// moved deadline), or whose home changed or no longer verifies (a retired Tag, a disabled
/// Surface Account) is withdrawn: failed with the reason recorded, never posted. Returns whether
/// the reply was withdrawn.
pub(crate) async fn withdraw_stale_notice_in(
    tx: &mut Transaction<'_, Any>,
    reply_id: &str,
    now_ms: i64,
) -> Result<bool> {
    let Some(notice) = sqlx::query("SELECT n.project_id, n.home, n.limit_key FROM supertag_v2_replies r JOIN supertag_v2_project_notices n ON n.run_id=r.run_id WHERE r.reply_id=$1 AND n.limit_key IS NOT NULL")
        .bind(reply_id).fetch_optional(&mut **tx).await? else {
        return Ok(false);
    };
    let project_id: String = notice.try_get("project_id")?;
    let limit_key: String = notice.try_get("limit_key")?;
    let home: Option<String> = notice.try_get("home")?;
    if projects::limit_notice_applies_in(tx, &project_id, &limit_key).await?
        && notice_home_in(tx, &project_id).await?.map(|home| home.id) == home
    {
        return Ok(false);
    }
    sqlx::query("UPDATE supertag_v2_replies SET state=$1 WHERE reply_id=$2")
        .bind(ReplyState::Failed as i64)
        .bind(reply_id)
        .execute(&mut **tx)
        .await?;
    crate::replies::audit_in(
        tx,
        reply_id,
        ReplyDeliveryAudit {
            kind: "withdrawn".into(),
            principal: "system".into(),
            evidence: "Operator notification was superseded, resolved, or its destination is no longer verified".into(),
            recorded_at_ms: now_ms,
            state: ReplyState::Failed.into(),
            provider_receipt: None,
        },
    )
    .await?;
    Ok(true)
}

/// Queue the status answer once the thread route of its Run is recorded.
pub(crate) async fn reply_in(tx: &mut Transaction<'_, Any>, run: &Run) -> Result<()> {
    let order = next_order(tx).await?;
    crate::store::enqueue_reply(tx, run, order).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_a_leading_project_command() {
        assert_eq!(
            parse("/project Launch product\nwithin $2,000"),
            Some(Command::Create("Launch product\nwithin $2,000".into()))
        );
        assert_eq!(
            parse("  /PROJECT  Validate scheduling "),
            Some(Command::Create("Validate scheduling".into()))
        );
        assert_eq!(parse("/project"), Some(Command::Propose));
        assert_eq!(parse("/project   "), Some(Command::Propose));
        assert_eq!(
            parse("/project --confirm abc Start here"),
            Some(Command::Confirm("abc".into(), "Start here".into()))
        );
        assert_eq!(
            parse("/project --confirm"),
            Some(Command::Confirm(String::new(), String::new()))
        );
        assert_eq!(parse("status!"), Some(Command::Status));
        assert_eq!(parse_mentioned("<@U1> Status"), Some(Command::Status));
        assert_eq!(parse_mentioned("<@U1> status of this?"), None);
        assert_eq!(parse("approve."), Some(Command::Approve));
        assert_eq!(parse("Pause!"), Some(Command::Pause));
        for text in [
            "> /project launch",
            "&gt; /project launch",
            "Please say /project launch",
            "`/project launch`",
            "```/project launch```",
            "```\n/project launch\n```",
            "/projects launch",
            "/projectlaunch",
            "project launch",
            "@SuperTag project launch",
            "Help me inspect this scheduling product",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn recognizes_only_an_authenticated_leading_invocation() {
        assert_eq!(
            parse_mentioned("<@U123> /project Launch product\nwithin $2,000"),
            Some(Command::Create("Launch product\nwithin $2,000".into()))
        );
        assert_eq!(
            parse_mentioned("@supertag /PROJECT  Validate scheduling "),
            Some(Command::Create("Validate scheduling".into()))
        );
        assert_eq!(
            parse_mentioned("@SuperTag /project"),
            Some(Command::Propose)
        );
        assert_eq!(
            parse_mentioned("@SuperTag /project   "),
            Some(Command::Propose)
        );
        assert_eq!(parse_mentioned("<@U1> approve."), Some(Command::Approve));
        assert_eq!(parse_mentioned("@SuperTag Pause!"), Some(Command::Pause));
        assert_eq!(parse_mentioned("@SuperTag resume"), Some(Command::Resume));
        for text in [
            "> @SuperTag /project launch",
            "&gt; @SuperTag /project launch",
            "Please say @SuperTag /project launch",
            "```@SuperTag /project launch```",
            "@SuperTag `/project launch`",
            "@SuperTag explain projects",
            "@SuperTag /projects launch",
            "@SuperTag/project launch",
            "@SuperTag project launch",
            "/project launch",
            "<@u1> /project launch",
            "<@U1|name> /project launch",
            "<#C1> /project launch",
            "@SuperTag pause the deploy",
            "Help me inspect this scheduling product",
        ] {
            assert_eq!(parse_mentioned(text), None, "{text}");
        }
    }

    #[test]
    fn names_an_project_after_its_outcome() {
        let id = new_project_id("Ship SSO for the admin app");
        assert!(id.starts_with("ship-sso-for-"), "{id}");
        assert_eq!(id.len(), "ship-sso-for-".len() + 8);
        assert!(new_project_id("  …  ").starts_with("project-"));
        assert!(new_project_id(&"a".repeat(80)).len() <= 49);
    }
}
