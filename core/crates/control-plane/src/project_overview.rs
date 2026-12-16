//! One operator read of a Project: what it is, what it may spend and when it
//! ends, what needs a person, and the work of every Session beneath it.
//!
//! The read is a projection over durable records in one transaction. It never
//! changes the Project: limits are shown as the last sweep recorded them.
use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::*;
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store,
    project_limits::{self as limits, NoticeKind},
    store::{Result, name},
};

const DEFAULT_PAGE: u32 = 20;
const MAX_PAGE: u32 = 50;
/// Sessions listed in one read; `total_sessions` counts the rest.
const MAX_SESSIONS: i64 = 100;
const CONVERSATION_TURNS: i64 = 20;
const PROMPT_CHARS: usize = 2_000;
const RESULT_CHARS: usize = 4_000;
const QUESTION_CHARS: usize = 8_000;
const SUMMARY_CHARS: usize = 600;

/// A bounded excerpt that ends with an ellipsis when it was cut.
fn excerpt(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(chars.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

fn notice_kind(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::ProjectBudgetThreshold => "project_budget_threshold",
        NoticeKind::ProjectBudgetExhausted => "project_budget_exhausted",
        NoticeKind::ProjectDeadlineSet => "project_deadline_set",
        NoticeKind::ProjectDeadlineApproaching => "project_deadline_approaching",
        NoticeKind::DeadlinePassed => "project_deadline_passed",
    }
}

fn pool(project: &Project, model: &limits::ProjectLimits) -> ProjectBudgetPool {
    let reported = model
        .state
        .reported_spend
        .as_ref()
        .map(|entry| &entry.spend);
    let unknown = reported.map_or(0, |spend| spend.unknown_attempt_ids.len() as u32);
    let estimated = reported.map_or(0, |spend| spend.estimated_cost_attempts as u32);
    let spent = reported.map(|spend| spend.amount_minor);
    let Some(limit) = project.budget_limit_minor else {
        return ProjectBudgetPool {
            measure: ProjectBudgetMeasure::Unlimited as i32,
            currency: project.budget_currency.clone(),
            spent_minor: spent,
            unknown_cost_attempts: unknown,
            estimated_cost_attempts: estimated,
            ..Default::default()
        };
    };
    if project.budget_currency.is_none() {
        // A limit without a currency has nothing to count against it.
        return ProjectBudgetPool {
            measure: ProjectBudgetMeasure::Unmeasured as i32,
            limit_minor: Some(limit),
            ..Default::default()
        };
    }
    // Nothing is spent before the first sweep records reported cost.
    let spent = spent.unwrap_or(0);
    ProjectBudgetPool {
        measure: ProjectBudgetMeasure::ProviderReportedCost as i32,
        currency: project.budget_currency.clone(),
        limit_minor: Some(limit),
        spent_minor: Some(spent),
        available_minor: Some(
            (i128::from(limit) - i128::from(spent))
                .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
        ),
        overrun_minor: spent.saturating_sub(limit),
        exhausted: model
            .state
            .budget_exhausted
            .as_ref()
            .is_some_and(|entry| entry.limit_minor == limit),
        unknown_cost_attempts: unknown,
        estimated_cost_attempts: estimated,
    }
}

fn deadline(model: &limits::ProjectLimits, now_ms: i64) -> Option<ProjectDeadlineView> {
    let at = model.deadline?.as_millis();
    let passed = now_ms >= at;
    Some(ProjectDeadlineView {
        at_ms: at,
        passed,
        grace_ends_at_ms: at.saturating_add(limits::deadline_grace_ms(model)),
        remaining: if passed {
            format!(
                "passed {} ago",
                limits::readable_duration(now_ms.saturating_sub(at))
            )
        } else {
            format!(
                "{} left",
                limits::readable_duration(at.saturating_sub(now_ms))
            )
        },
    })
}

fn run_state(row: &sqlx::any::AnyRow) -> Result<RunState> {
    Ok(RunState::try_from(row.try_get::<i64, _>("state")? as i32).unwrap_or_default())
}

fn turn(row: &sqlx::any::AnyRow, starting_run_id: &str, now_ms: i64) -> Result<ProjectTurn> {
    let run_id: String = row.try_get("run_id")?;
    let link: Option<String> = row.try_get("link_kind")?;
    let report: Option<i64> = row.try_get("session_kind")?;
    let kind = if run_id == starting_run_id {
        "start"
    } else if report == Some(crate::work_sessions::REPORT) {
        "report"
    } else {
        match link.as_deref() {
            Some("notice") => "notice",
            Some("resume") => "resume",
            Some("idle") => "idle",
            _ if report == Some(crate::work_sessions::CHILD) => "work",
            _ => "message",
        }
    };
    let state = run_state(row)?;
    Ok(ProjectTurn {
        failure: failure(row, state, now_ms)?,
        state: state as i32,
        tag_id: row.try_get("tag_id")?,
        session_id: row.try_get("session_id")?,
        kind: kind.into(),
        prompt: excerpt(&row.try_get::<String, _>("prompt")?, PROMPT_CHARS),
        result: excerpt(
            &row.try_get::<Option<String>, _>("result")?
                .unwrap_or_default(),
            RESULT_CHARS,
        ),
        completed_at_ms: row.try_get("completed_at_ms")?,
        run_id,
    })
}

const TURN_COLUMNS: &str = "t.run_id, t.tag_id, t.session_id, t.state, t.prompt, t.result, t.completed_at_ms, t.attempt_id, t.harness_kind, t.cleanup_pending, t.cleanup_observed, t.lease_expires_at_ms, ot.kind AS link_kind, wt.kind AS session_kind";

/// A Session as its latest turn and its latest delivery show it.
struct SessionState {
    status: ProjectSessionStatus,
    question: String,
    latest_run_id: String,
    run_count: u32,
    started_at_ms: Option<i64>,
    latest_completed_at_ms: Option<i64>,
    delivery: Option<ProjectSessionDelivery>,
    failure: Option<ProjectSessionFailure>,
    /// Who it waits on, when it waits on a person.
    waiting_on: String,
    /// The pending approval request's summary, when it waits on one.
    approval: String,
    /// Its latest landing in words.
    landing: String,
    stage: ProjectSessionStage,
}

/// Where a Session's work stands: a person it waits on comes first, then work under way, then
/// what became of what it delivered.
fn stage(
    status: ProjectSessionStatus,
    waits_on_person: bool,
    landing: Option<(WorkspaceLandingState, WorkspaceLandingMode)>,
    review_open: bool,
) -> ProjectSessionStage {
    if waits_on_person {
        return ProjectSessionStage::WaitingOnPerson;
    }
    if matches!(
        status,
        ProjectSessionStatus::Queued
            | ProjectSessionStatus::Running
            | ProjectSessionStatus::Waiting
    ) {
        return ProjectSessionStage::Working;
    }
    match landing {
        Some((WorkspaceLandingState::Landed, WorkspaceLandingMode::Review)) => {
            ProjectSessionStage::InReview
        }
        Some((WorkspaceLandingState::Landed, WorkspaceLandingMode::Merge)) => {
            ProjectSessionStage::Landed
        }
        // A pushed branch has merged nowhere, and neither has a landing that waits or conflicts.
        _ if review_open => ProjectSessionStage::InReview,
        _ => ProjectSessionStage::Unspecified,
    }
}

/// Why a failed, uncertain, or uncleanly cancelled turn did not succeed, with the commands
/// that act on it. The recovery command matches `supertag ps`: a cancelled Run can only be
/// marked failed, and the host's own report that execution stopped stands in for the
/// operator's confirmation. `None` for a cancelled turn whose cleanup finished.
fn failure(
    row: &sqlx::any::AnyRow,
    state: RunState,
    now_ms: i64,
) -> Result<Option<ProjectSessionFailure>> {
    let run_id: String = row.try_get("run_id")?;
    let attempt_id: Option<String> = row.try_get("attempt_id")?;
    let cleanup_pending = row.try_get::<i64, _>("cleanup_pending")? == 1;
    let observed = row.try_get::<i64, _>("cleanup_observed")? == 1;
    let lapsed = row
        .try_get::<Option<i64>, _>("lease_expires_at_ms")?
        .is_none_or(|at| at <= now_ms);
    let result = row
        .try_get::<Option<String>, _>("result")?
        .unwrap_or_default();
    let (decision, message) = match state {
        RunState::Failed => (None, result),
        RunState::Uncertain => (Some("retry"), result),
        RunState::Cancelled if cleanup_pending && lapsed => (
            Some("failed"),
            "Cancelled, but the host did not confirm its execution stopped before its lease lapsed.".into(),
        ),
        RunState::Cancelled if cleanup_pending => (
            None,
            "Cancelled; the host has not yet confirmed its execution stopped.".into(),
        ),
        _ => return Ok(None),
    };
    let mut next_actions = vec![format!("supertag run events {run_id}")];
    if let (Some(decision), Some(attempt)) = (decision, &attempt_id) {
        let confirm = if observed { "" } else { " --confirmed-stopped" };
        next_actions.push(format!(
            "supertag run resolve-attempt {run_id} {attempt} --decision {decision} --evidence TEXT{confirm}"
        ));
    }
    Ok(Some(ProjectSessionFailure {
        state: state as i32,
        harness_kind: row.try_get::<i64, _>("harness_kind")? as i32,
        message: excerpt(&message, RESULT_CHARS),
        next_actions,
        run_id,
    }))
}

/// The status of a Session from its latest turn, the question it waits on, why its latest turn
/// failed, and its latest Workspace delivery.
async fn session_status(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
    tag_id: &str,
    session_id: &str,
    now_ms: i64,
) -> Result<SessionState> {
    let counted = sqlx::query(
        "SELECT COUNT(*) AS n, MIN(accepted_at_ms) AS started FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2",
    )
    .bind(tag_id)
    .bind(session_id)
    .fetch_one(&mut **tx)
    .await?;
    let count: i64 = counted.try_get("n")?;
    let started_at_ms: Option<i64> = counted.try_get("started")?;
    let Some(latest) = sqlx::query("SELECT run_id, attempt_id, state, result, harness_kind, completed_at_ms, cleanup_pending, cleanup_observed, lease_expires_at_ms FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 ORDER BY accepted_order DESC LIMIT 1")
        .bind(tag_id).bind(session_id).fetch_optional(&mut **tx).await? else {
        return Ok(SessionState {
            status: ProjectSessionStatus::NotStarted,
            question: String::new(),
            latest_run_id: String::new(),
            run_count: 0,
            started_at_ms: None,
            latest_completed_at_ms: None,
            delivery: None,
            failure: None,
            waiting_on: String::new(),
            approval: String::new(),
            landing: String::new(),
            stage: ProjectSessionStage::Unspecified,
        });
    };
    let run_id: String = latest.try_get("run_id")?;
    let state = run_state(&latest)?;
    // A question to a person waits through the Session's later turns, at work or not.
    let asked = crate::inbox::open_question_in(tx, tag_id, session_id).await?;
    let mut question = asked
        .as_ref()
        .map(|question| excerpt(&question.text, QUESTION_CHARS))
        .unwrap_or_default();
    // A person must answer or decide before the Session goes on.
    let mut person = asked.is_some();
    let status = match state {
        RunState::Queued | RunState::Claimed | RunState::Unspecified => {
            ProjectSessionStatus::Queued
        }
        RunState::Running => ProjectSessionStatus::Running,
        RunState::Failed => ProjectSessionStatus::Failed,
        RunState::Cancelled => ProjectSessionStatus::Cancelled,
        RunState::Uncertain => ProjectSessionStatus::Uncertain,
        RunState::Succeeded if person => ProjectSessionStatus::Waiting,
        RunState::Succeeded => {
            // A Work Session's question to the Session that started it.
            let asked: Option<String> = sqlx::query_scalar("SELECT q.text FROM supertag_v2_work_session_questions q JOIN supertag_v2_runs t ON t.run_id=q.run_id AND t.attempt_id=q.attempt_id WHERE q.run_id=$1 AND q.published_at_ms IS NOT NULL AND q.answer_run_id IS NULL")
                .bind(&run_id).fetch_optional(&mut **tx).await?;
            if let Some(text) = asked {
                question = excerpt(&text, QUESTION_CHARS);
                ProjectSessionStatus::Waiting
            } else if crate::approvals::session_waits_in(tx, tag_id, session_id).await? {
                person = true;
                ProjectSessionStatus::Waiting
            } else {
                ProjectSessionStatus::Succeeded
            }
        }
    };
    let failure = failure(&latest, state, now_ms)?;
    let delivered = sqlx::query("SELECT run_id, workspace_delivery FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 AND state=$3 AND workspace_delivery IS NOT NULL ORDER BY accepted_order DESC LIMIT 1")
        .bind(tag_id).bind(session_id).bind(RunState::Succeeded as i64)
        .fetch_optional(&mut **tx).await?;
    let delivery = match delivered {
        Some(row) => crate::workspaces::delivery_from_row(&row)?.map(|delivery| {
            Ok::<_, crate::store::StoreError>(ProjectSessionDelivery {
                run_id: row.try_get("run_id")?,
                patch: delivery.patch.is_some(),
                workspace_id: delivery.workspace_id,
                base_commit: delivery.base_commit,
                head_commit: delivery.head_commit,
                committed: delivery.committed,
                changed_files: delivery.changed_files,
                branch: supertag_protocol::session_branch(tag_id, session_id),
            })
        }),
        None => None,
    }
    .transpose()?;
    // An approval request its latest turn asked for, at work or ended to wait.
    let approval = match state {
        RunState::Running | RunState::Succeeded => {
            crate::approvals::pending_for_run_in(tx, &run_id).await?
        }
        _ => None,
    };
    let waiting_on = match &approval {
        Some(approval) => crate::approvals::waits_on_in(tx, tag_id, &approval.operator_ids).await?,
        None if person => crate::approvals::waits_on_in(tx, tag_id, &[]).await?,
        None => String::new(),
    };
    let landed = sqlx::query(
        "SELECT state,payload FROM supertag_v2_workspace_landings WHERE tag_id=$1 AND session_id=$2 AND state<>$3 ORDER BY created_order DESC LIMIT 1",
    )
    .bind(tag_id)
    .bind(session_id)
    .bind(WorkspaceLandingState::Superseded as i64)
    .fetch_optional(&mut **tx)
    .await?;
    let (landing, landing_state) = match landed {
        Some(row) => {
            let stored: i64 = row.try_get("state")?;
            let landing: WorkspaceLanding =
                crate::policy::decode(&row.try_get::<Vec<u8>, _>("payload")?)?;
            (
                crate::tag_sessions::landing_words(stored, &landing),
                Some((
                    WorkspaceLandingState::try_from(stored as i32).unwrap_or_default(),
                    landing.mode(),
                )),
            )
        }
        None => (String::new(), None),
    };
    // A commit review of what it delivered that no reviewer has decided.
    let review_open = match &delivery {
        Some(delivery) => crate::review_status::latest_in(
            tx,
            project_id,
            &delivery.run_id,
            &delivery.workspace_id,
            &delivery.head_commit,
        )
        .await?
        .is_some_and(|(_, decision)| decision.is_none()),
        None => false,
    };
    Ok(SessionState {
        stage: stage(status, !waiting_on.is_empty(), landing_state, review_open),
        waiting_on,
        approval: approval
            .map(|approval| approval.summary)
            .unwrap_or_default(),
        landing,
        status,
        question,
        latest_run_id: run_id,
        run_count: count as u32,
        started_at_ms,
        latest_completed_at_ms: latest.try_get("completed_at_ms")?,
        delivery,
        failure,
    })
}

fn session_view(session_id: String, tag_id: String, state: SessionState) -> ProjectSessionView {
    ProjectSessionView {
        session_id,
        tag_id,
        status: state.status as i32,
        question: state.question,
        run_count: state.run_count,
        latest_run_id: state.latest_run_id,
        latest_completed_at_ms: state.latest_completed_at_ms,
        started_at_ms: state.started_at_ms,
        delivery: state.delivery,
        failure: state.failure,
        stage: state.stage as i32,
        waiting_on: state.waiting_on,
        approval: state.approval,
        landing: state.landing,
        ..Default::default()
    }
}

impl Store {
    pub async fn project_overview(
        &self,
        principal: &str,
        input: &GetProjectOverviewRequest,
    ) -> Result<ProjectOverview> {
        name("Project ID", &input.project_id)?;
        let limit = match input.limit {
            0 => DEFAULT_PAGE,
            value => value.min(MAX_PAGE),
        };
        let now_ms = self.execution_now_ms();
        let mut tx = self.pool.begin().await?;
        crate::projects::ensure_project_access_in(&mut tx, principal, &input.project_id).await?;
        let overview = overview_in(&mut tx, input, limit, now_ms).await?;
        tx.commit().await?;
        Ok(overview)
    }
}

/// A later turn may make no changes. Check the commit it inherited even
/// when the landing belongs to an earlier Run of the same Session.
fn delivery_landed(landing: Option<&WorkspaceLanding>, head: &str, merge: bool) -> bool {
    landing.is_some_and(|l| {
        l.state() == WorkspaceLandingState::Landed
            && l.delivery.as_ref().is_some_and(|d| d.head_commit == head)
            && (!merge || l.mode() == WorkspaceLandingMode::Merge)
    })
}

/// Only the current delivery of each Session counts. A branch push cannot
/// satisfy a Work Session's required merge, and an old conflict cannot veto a
/// newer landed delivery.
async fn outstanding_delivery_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
) -> Result<Option<String>> {
    let rows = sqlx::query(
        "SELECT t.session_id,t.workspace_remote,t.workspace_delivery,w.close_reason,w.work_session_id,
                ll.landed_commit,l.payload
         FROM supertag_v2_project_runs p
         JOIN supertag_v2_runs t ON t.run_id=p.run_id AND p.project_id=$1
         JOIN supertag_v2_workspace_heads h ON h.attempt_id=t.attempt_id
         LEFT JOIN supertag_v2_work_sessions w ON w.work_session_id=t.session_id AND w.project_id=p.project_id
         LEFT JOIN supertag_v2_local_landings ll ON ll.run_id=t.run_id
         LEFT JOIN supertag_v2_workspace_landings l ON l.landing_id=(
             SELECT latest.landing_id FROM supertag_v2_workspace_landings latest
             WHERE latest.tag_id=t.tag_id AND latest.session_id=t.session_id AND latest.state<>$2
             ORDER BY latest.created_order DESC LIMIT 1)
         WHERE t.workspace_delivery IS NOT NULL
           AND (w.close_reason IS NULL OR w.close_reason<>$3)
         ORDER BY t.accepted_order",
    )
    .bind(id)
    .bind(WorkspaceLandingState::Superseded as i64)
    .bind(WorkSessionCloseReason::Discarded as i64)
    .fetch_all(&mut **tx)
    .await?;
    for row in rows {
        let Some(delivery) = crate::workspaces::delivery_from_row(&row)? else {
            continue;
        };
        if delivery.head_commit == delivery.base_commit {
            continue;
        }
        let session: String = row.try_get("session_id")?;
        let remote: Vec<u8> = row.try_get("workspace_remote")?;
        let reason: Option<i64> = row.try_get("close_reason")?;
        if remote.is_empty() {
            // A local Workspace has no catalog policy. Wait on explicit
            // close-to-land or a recorded failure, never assume a merge.
            let landed: Option<String> = row.try_get("landed_commit")?;
            if landed.as_deref() == Some("")
                || (landed.is_none()
                    && reason.is_some_and(|v| {
                        v == WorkSessionCloseReason::Tag as i64
                            || v == WorkSessionCloseReason::Operator as i64
                    }))
            {
                return Ok(Some(format!(
                    "local delivery for Session {session} needs confirmation"
                )));
            }
            continue;
        }
        let remote: Workspace = crate::policy::decode(&remote)?;
        let landing: Option<WorkspaceLanding> = row
            .try_get::<Option<Vec<u8>>, _>("payload")?
            .as_deref()
            .map(crate::policy::decode)
            .transpose()?;
        let child: Option<String> = row.try_get("work_session_id")?;
        let merge = matches!(
            remote.land.and_then(|v| v.mode),
            Some(workspace_land::Mode::Merge(_))
        );
        if !delivery_landed(
            landing.as_ref(),
            &delivery.head_commit,
            merge && child.is_some(),
        ) {
            return Ok(Some(format!(
                "delivery for Session {session} has not landed"
            )));
        }
    }
    Ok(None)
}

/// The overview, review acceptance and finishing Run use the same durable
/// records. Never infer completion from a page of Sessions or require a Task.
pub(crate) async fn completion_blockers_in(
    tx: &mut Transaction<'_, Any>,
    project: &Project,
    now_ms: i64,
    manual: bool,
) -> Result<Option<String>> {
    let id = &project.project_id;
    let mut issues = Vec::new();
    let tasks = crate::project_tasks::list_in(tx, id, false).await?;
    if !tasks.tasks.is_empty() {
        let numbers = tasks
            .tasks
            .iter()
            .take(10)
            .map(|t| format!("#{}", t.number))
            .collect::<Vec<_>>()
            .join(", ");
        issues.push(format!(
            "unfinished Tasks ({}) {numbers}",
            tasks.tasks.len()
        ));
    }
    let approvals = crate::approvals::project_pending_count_in(tx, id, now_ms).await?;
    if approvals > 0 {
        issues.push(format!("pending approval requests ({approvals})"));
    }
    if crate::inbox::open_question_in(tx, &project.owner_tag_id, &project.session_id)
        .await?
        .is_some()
    {
        issues.push("unanswered question".into());
    }
    if crate::mailbox::project_asks::waiting_in(tx, id).await? {
        issues.push("waiting for a Tag to answer".into());
    }
    if crate::commit_reviews::pending_project_in(tx, id).await? {
        issues.push("pending commit review or review response".into());
    }
    if crate::work_sessions::reports::parent_has_pending_in(
        tx,
        &project.owner_tag_id,
        &project.session_id,
    )
    .await?
    {
        issues.push("unfinished Work Session or outstanding report".into());
    }
    let delegations: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_project_delegations WHERE parent_id=$1 AND state IN ('proposed','accepted')",
    ).bind(id).fetch_one(&mut **tx).await?;
    if delegations > 0 {
        issues.push(format!("pending delegations ({delegations})"));
    }
    // Manual completion explicitly cancels the owner's Runs. A model or a
    // reviewer must never silently cancel a queued correction or active work.
    // A still-queued resume summary or idle reminder is superseded by the
    // owner's result. Neither carries a user instruction or a child's report.
    if !manual {
        let active: Option<String> = sqlx::query_scalar(
            "SELECT t.run_id FROM supertag_v2_runs t JOIN supertag_v2_project_runs p ON p.run_id=t.run_id
             WHERE p.project_id=$1 AND (t.cleanup_pending=1
                OR (t.state=$2 AND p.kind NOT IN ('resume','idle')) OR t.state IN ($3,$4,$5))
             ORDER BY t.accepted_order LIMIT 1",
        ).bind(id).bind(RunState::Queued as i64).bind(RunState::Claimed as i64)
            .bind(RunState::Running as i64).bind(RunState::Uncertain as i64)
            .fetch_optional(&mut **tx).await?;
        if let Some(run) = active {
            issues.push(format!("Run {run} is still outstanding"));
        }
    }
    if let Some(issue) = outstanding_delivery_in(tx, id).await? {
        issues.push(issue);
    }
    if let Some(issue) = crate::success_criteria::completion_blocker_in(tx, id, now_ms).await? {
        issues.push(issue);
    }
    Ok((!issues.is_empty()).then(|| {
        format!(
            "Cannot complete Project {id} yet. Resolve {}",
            issues.join(", ")
        )
    }))
}

/// The overview of one Project, read in `tx`. The caller has checked access.
pub(crate) async fn overview_in(
    tx: &mut Transaction<'_, Any>,
    input: &GetProjectOverviewRequest,
    limit: u32,
    now_ms: i64,
) -> Result<ProjectOverview> {
    let (project, model) = crate::projects::project_limits_in(tx, &input.project_id).await?;
    let id = project.project_id.clone();
    let status = project.status();
    let closed = matches!(status, ProjectStatus::Completed | ProjectStatus::Cancelled);

    // The owner's Session, then each Work Session under the Project.
    let owner = session_status(tx, &id, &project.owner_tag_id, &project.session_id, now_ms).await?;
    // The question is acted on once the turn that carries it is the conversation's latest.
    let owner_question = if owner.status == ProjectSessionStatus::Waiting {
        owner.question.clone()
    } else {
        String::new()
    };
    let owner_latest = owner.latest_run_id.clone();
    let mut sessions = vec![session_view(
        project.session_id.clone(),
        project.owner_tag_id.clone(),
        owner,
    )];
    sessions[0].owner = true;
    let total_work: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_work_sessions WHERE project_id=$1")
            .bind(&id)
            .fetch_one(&mut **tx)
            .await?;
    let work = sqlx::query("SELECT work_session_id, title, parent_session_id, tag_id FROM supertag_v2_work_sessions WHERE project_id=$1 ORDER BY created_order LIMIT $2")
            .bind(&id).bind(MAX_SESSIONS - 1).fetch_all(&mut **tx).await?;
    for row in work {
        let session_id: String = row.try_get("work_session_id")?;
        let tag_id: String = row.try_get("tag_id")?;
        let state = session_status(tx, &id, &tag_id, &session_id, now_ms).await?;
        let mut view = session_view(session_id, tag_id, state);
        view.title = row.try_get("title")?;
        view.parent_session_id = row.try_get("parent_session_id")?;
        sessions.push(view);
    }

    // Each Session's summary, read once for each Tag.
    let mut by_tag: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for session in &sessions {
        by_tag
            .entry(session.tag_id.clone())
            .or_default()
            .push(session.session_id.clone());
    }
    for (tag, ids) in by_tag {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let mut summaries = crate::session_summaries::for_readers_in(tx, &tag, &ids).await?;
        for session in sessions.iter_mut().filter(|session| session.tag_id == tag) {
            if let Some(summary) = summaries.remove(&session.session_id) {
                session.summary = excerpt(
                    crate::session_summaries::brief(&summary).trim(),
                    SUMMARY_CHARS,
                );
            }
        }
    }

    let pending_approvals = crate::approvals::project_pending_count_in(tx, &id, now_ms).await?;

    // What needs a person, each with the command that acts on it.
    let mut attention = vec![];
    if !owner_question.is_empty() {
        attention.push(ProjectAttention {
            kind: ProjectAttentionKind::Question as i32,
            message: format!("{} asks: \"{owner_question}\"", project.owner_tag_id),
            next_actions: vec![format!("supertag question answer {owner_latest} TEXT")],
            run_id: owner_latest.clone(),
            tag_id: project.owner_tag_id.clone(),
        });
    }
    match status {
            ProjectStatus::ReadyForReview => attention.push(ProjectAttention {
                kind: ProjectAttentionKind::Review as i32,
                message: "The owner submitted the Project for review.".into(),
                next_actions: vec![
                    format!("supertag project review {id} approve"),
                    format!("supertag project review {id} request-changes --feedback TEXT"),
                ],
                ..Default::default()
            }),
            ProjectStatus::Limited => attention.push(ProjectAttention {
                kind: ProjectAttentionKind::Limited as i32,
                message: "The Project reached its budget or deadline limit. Raise the budget or move the deadline to resume it.".into(),
                next_actions: vec![
                    format!("supertag project set-limits {id} --budget-minor AMOUNT"),
                    format!("supertag project set-limits {id} --deadline RFC3339_TIME"),
                ],
                ..Default::default()
            }),
            ProjectStatus::Blocked => attention.push(ProjectAttention {
                kind: ProjectAttentionKind::Blocked as i32,
                message: "The Project is blocked: its owner reported a blocker, or two turns in a row ended with nothing running and nothing asked. A message in its Session starts its next turn.".into(),
                next_actions: vec![format!(
                    "supertag run submit --tag {} --session {} TEXT",
                    project.owner_tag_id, project.session_id
                )],
                tag_id: project.owner_tag_id.clone(),
                ..Default::default()
            }),
            ProjectStatus::Cancelled => attention.push(ProjectAttention {
                kind: ProjectAttentionKind::Cancelled as i32,
                message: match project.cancellation_reason.as_deref() {
                    Some(reason) => format!("The Project was cancelled: {reason}"),
                    None => "The Project was cancelled.".into(),
                },
                ..Default::default()
            }),
            _ => {}
        }
    if let (Some(paused_at), false) = (project.paused_at_ms, closed) {
        attention.push(ProjectAttention {
            kind: ProjectAttentionKind::Paused as i32,
            message: format!(
                "Paused since {}: no new turn starts, and running Attempts finish.",
                limits::Timestamp::from_millis(paused_at)
                    .map_or_else(|| paused_at.to_string(), |at| at.to_string())
            ),
            next_actions: vec![format!("supertag project resume {id}")],
            ..Default::default()
        });
    }
    if pending_approvals > 0 && !closed {
        attention.push(ProjectAttention {
            kind: ProjectAttentionKind::Approvals as i32,
            message: format!(
                "{pending_approvals} approval request{} wait{} for a decision.",
                if pending_approvals == 1 { "" } else { "s" },
                if pending_approvals == 1 { "s" } else { "" }
            ),
            next_actions: vec![format!("supertag get inbox-items --project {id}")],
            ..Default::default()
        });
    }

    if status == ProjectStatus::ReadyForReview
        && let Some(message) = completion_blockers_in(tx, &project, now_ms, false).await?
    {
        attention.retain(|item| item.kind != ProjectAttentionKind::Review as i32);
        attention.push(ProjectAttention {
            kind: ProjectAttentionKind::Blocked as i32,
            message,
            next_actions: vec![format!(
                "supertag project review {id} request-changes --feedback TEXT"
            )],
            ..Default::default()
        });
    }

    // The owner's conversation: its latest turns, oldest first.
    let mut conversation = vec![];
    for row in sqlx::query(&format!("SELECT {TURN_COLUMNS} FROM supertag_v2_runs t LEFT JOIN supertag_v2_project_runs ot ON ot.run_id=t.run_id LEFT JOIN supertag_v2_work_session_runs wt ON wt.run_id=t.run_id WHERE t.tag_id=$1 AND t.session_id=$2 ORDER BY t.accepted_order DESC LIMIT $3"))
            .bind(&project.owner_tag_id).bind(&project.session_id).bind(CONVERSATION_TURNS)
            .fetch_all(&mut **tx).await?
        {
            conversation.push(turn(&row, &project.starting_run_id, now_ms)?);
        }
    conversation.reverse();

    // One page of every Run of the Project's Sessions.
    let total_runs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_runs WHERE project_id=$1")
            .bind(&id)
            .fetch_one(&mut **tx)
            .await?;
    let mut runs = vec![];
    for row in sqlx::query(&format!("SELECT {TURN_COLUMNS} FROM supertag_v2_project_runs ot JOIN supertag_v2_runs t ON t.run_id=ot.run_id LEFT JOIN supertag_v2_work_session_runs wt ON wt.run_id=t.run_id WHERE ot.project_id=$1 ORDER BY t.accepted_order LIMIT $2 OFFSET $3"))
            .bind(&id).bind(i64::from(limit)).bind(i64::from(input.offset))
            .fetch_all(&mut **tx).await?
        {
            runs.push(turn(&row, &project.starting_run_id, now_ms)?);
        }
    let next = u64::from(input.offset) + runs.len() as u64;
    let next_offset = (next < total_runs as u64 && !runs.is_empty()).then_some(next as u32);

    let times = sqlx::query(
        "SELECT created_at_ms, updated_at_ms FROM supertag_v2_projects WHERE project_id=$1",
    )
    .bind(&id)
    .fetch_one(&mut **tx)
    .await?;

    let notices = limits::limit_events(&model)
        .into_iter()
        .map(|notice| ProjectLimitNotice {
            key: notice.key,
            kind: notice_kind(notice.kind).into(),
            at_ms: notice.at.as_millis(),
            message: notice.message,
        })
        .collect();
    let tasks = crate::project_tasks::list_in(tx, &id, false).await?;
    let mut budget = pool(&project, &model);
    if let Some(available) = budget.available_minor.as_mut() {
        let held = crate::projects::delegation::held_in(tx, &id).await?;
        *available = available.saturating_sub(i64::try_from(held).unwrap_or(i64::MAX));
    }
    Ok(ProjectOverview {
        tasks: tasks.tasks,
        done_tasks: tasks.done,
        project_created_at_ms: times.try_get("created_at_ms")?,
        project_updated_at_ms: times.try_get("updated_at_ms")?,
        pool: Some(budget),
        deadline: deadline(&model, now_ms),
        project: Some(project),
        as_of_ms: now_ms,
        attention,
        sessions,
        conversation,
        runs,
        total_runs: total_runs as u32,
        next_offset,
        notices,
        pending_approvals,
        total_sessions: (total_work + 1) as u32,
    })
}

impl ControlPlane {
    pub fn project_overview_service(
        &self,
    ) -> project_overviews_server::ProjectOverviewsServer<Self> {
        project_overviews_server::ProjectOverviewsServer::new(self.clone())
            .max_decoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES)
            .max_encoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl project_overviews_server::ProjectOverviews for ControlPlane {
    async fn get_project_overview(
        &self,
        request: Request<GetProjectOverviewRequest>,
    ) -> std::result::Result<Response<ProjectOverview>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .project_overview(&principal, request.get_ref())
                .await?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_requires_the_current_head_and_the_required_landing_mode() {
        let mut landing = WorkspaceLanding {
            state: WorkspaceLandingState::Landed as i32,
            mode: WorkspaceLandingMode::Branch as i32,
            delivery: Some(WorkspaceDeliveryReference {
                head_commit: "current".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!delivery_landed(None, "current", false));
        assert!(!delivery_landed(Some(&landing), "newer", false));
        assert!(delivery_landed(Some(&landing), "current", false));
        assert!(!delivery_landed(Some(&landing), "current", true));
        landing.mode = WorkspaceLandingMode::Merge as i32;
        assert!(delivery_landed(Some(&landing), "current", true));
        for state in [
            WorkspaceLandingState::Queued,
            WorkspaceLandingState::Claimed,
            WorkspaceLandingState::Held,
            WorkspaceLandingState::Conflict,
        ] {
            landing.state = state as i32;
            assert!(!delivery_landed(Some(&landing), "current", true));
        }
    }

    #[test]
    fn excerpts_are_bounded_by_characters() {
        assert_eq!(excerpt("short", 10), "short");
        let cut = excerpt(&"é".repeat(20), 10);
        assert_eq!(cut.chars().count(), 10);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn a_stage_puts_a_person_first_then_work_then_what_became_of_a_delivery() {
        use ProjectSessionStage as Stage;
        use ProjectSessionStatus as Status;
        use WorkspaceLandingMode as Mode;
        use WorkspaceLandingState as Landing;
        let merged = Some((Landing::Landed, Mode::Merge));
        assert_eq!(
            stage(Status::Running, true, merged, false),
            Stage::WaitingOnPerson
        );
        for at_work in [Status::Queued, Status::Running, Status::Waiting] {
            assert_eq!(stage(at_work, false, merged, true), Stage::Working);
        }
        assert_eq!(stage(Status::Succeeded, false, merged, true), Stage::Landed);
        assert_eq!(
            stage(
                Status::Succeeded,
                false,
                Some((Landing::Landed, Mode::Review)),
                false
            ),
            Stage::InReview
        );
        // An undecided commit review of a delivery that merged nowhere.
        assert_eq!(
            stage(
                Status::Succeeded,
                false,
                Some((Landing::Landed, Mode::Branch)),
                true
            ),
            Stage::InReview
        );
        for nowhere in [
            None,
            Some((Landing::Landed, Mode::Branch)),
            Some((Landing::Conflict, Mode::Merge)),
            Some((Landing::Held, Mode::Review)),
        ] {
            assert_eq!(
                stage(Status::Failed, false, nowhere, false),
                Stage::Unspecified
            );
        }
    }

    #[test]
    fn a_currencyless_limit_is_unmeasured_and_nothing_counts_against_it() {
        let project = Project {
            budget_limit_minor: Some(1000),
            ..Default::default()
        };
        let model = limits::ProjectLimits {
            status: limits::ProjectStatus::Working,
            created_at: None,
            deadline: None,
            budget_limit_minor: Some(1000),
            budget_currency: None,
            paused_at: None,
            state: limits::LimitState::default(),
        };
        let view = pool(&project, &model);
        assert_eq!(view.measure(), ProjectBudgetMeasure::Unmeasured);
        assert_eq!(view.spent_minor, None);
        assert_eq!(view.available_minor, None);
        let priced = Project {
            budget_currency: Some("USD".into()),
            ..project
        };
        let view = pool(&priced, &model);
        // Nothing is spent before the first sweep.
        assert_eq!(view.spent_minor, Some(0));
        assert_eq!(view.available_minor, Some(1000));
    }
}
