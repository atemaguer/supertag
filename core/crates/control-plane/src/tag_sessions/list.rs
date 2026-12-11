//! `list_sessions`: what each of the Tag's other Sessions is, where it stands, what this turn may
//! do with it, and what it produced.
//!
//! A page costs a fixed number of queries, whatever its size: the grouped Task rows, then, for
//! each round of [`CHUNK`] candidates, their Work Sessions, Projects, latest Tasks, approvals,
//! and questions; then, for the page, its first Tasks, deliveries, landings, and summaries. Only
//! each candidate's audience is read one Session at a time, as every read of these Sessions does,
//! and only once its state and kind already match the filters.
use std::collections::HashMap;

use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::*;

use super::{
    Audience, Audiences, FIRST_REQUEST_CHARS, HIDDEN_CONVERSATIONS, Turn, Viewer, origin,
    session_group, shorten,
};
use crate::{
    AttemptAccess, Store,
    store::{ID_BATCH, Result, invalid, placeholders, task_row},
    work_sessions::{REPORT, WorkSessionTaskScope},
};

/// Candidates whose kind and state one round of queries reads.
const CHUNK: usize = 64;
/// Grouped Session rows one query reads.
const BATCH: i64 = 500;
const SUMMARY_CHARS: usize = 600;
const WAITING_CHARS: usize = 500;

/// One of the Tag's Sessions, from its grouped Task rows.
pub(super) struct Candidate {
    pub(super) session_id: String,
    first_order: i64,
    last_order: i64,
    last_activity_ms: i64,
    /// A Task is queued.
    queued: bool,
    /// A Task is claimed or at work.
    busy: bool,
}

impl Candidate {
    pub(super) fn from_row(row: &sqlx::any::AnyRow) -> Result<Self> {
        let accepted: Option<i64> = row.try_get("accepted_ms")?;
        let completed: Option<i64> = row.try_get("completed_ms")?;
        Ok(Self {
            session_id: row.try_get("session_id")?,
            first_order: row.try_get("first_order")?,
            last_order: row.try_get("last_order")?,
            last_activity_ms: accepted.max(completed).unwrap_or_default(),
            queued: row.try_get::<i64, _>("queued")? != 0,
            busy: row.try_get::<i64, _>("busy")? != 0,
        })
    }
}

/// A Work Session as a listing reads it: what `continue_session` and `close_session` check.
#[derive(Clone)]
struct Work {
    title: String,
    parent_tag: String,
    parent_session: String,
    project: Option<String>,
    /// Why it closed, when it did.
    closed: Option<i64>,
    /// The Tag it runs on.
    target: String,
    child_state: TaskState,
    child_cleanup: bool,
    starter_order: Option<i64>,
    report_task: Option<String>,
    report_state: TaskState,
    report_cleanup: bool,
    /// Its published question its parent has not answered.
    question: Option<String>,
}

#[derive(Clone)]
struct Project {
    project_id: String,
    status: ProjectStatus,
    outcome: String,
    /// The Session whose `/goal` created it.
    home_session: Option<String>,
    /// Paused or at a limit: its queued turns wait.
    held: bool,
}

/// What a round of candidates' kinds and states need.
#[derive(Default)]
struct Facts {
    work: HashMap<String, Work>,
    projects: HashMap<String, Project>,
    /// Each candidate's latest Task, by accepted order: its ID and harness.
    latest: HashMap<i64, (String, i32)>,
    /// A pending approval's summary, by the Task that asked for it.
    approvals: HashMap<String, String>,
    /// An open question a person must answer, by Session.
    questions: HashMap<String, String>,
}

fn state_of(value: Option<i64>) -> TaskState {
    value
        .and_then(|value| TaskState::try_from(value as i32).ok())
        .unwrap_or_default()
}

async fn facts_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    candidates: &[Candidate],
) -> Result<Facts> {
    let mut facts = Facts::default();
    if candidates.is_empty() {
        return Ok(facts);
    }
    let sessions: Vec<&str> = candidates.iter().map(|c| c.session_id.as_str()).collect();
    for chunk in sessions.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT w.work_session_id,w.title,w.parent_tag_id,w.parent_session_id,w.project_id,w.closed_at_ms,w.close_reason,w.tag_id AS target,
                    c.state AS child_state,c.cleanup_pending AS child_cleanup,starter.accepted_order AS starter_order,
                    r.report_task_id,rt.state AS report_state,rt.cleanup_pending AS report_cleanup,q.text AS question
             FROM supertag_v2_work_sessions w
             LEFT JOIN supertag_v2_tasks c ON c.task_id=w.latest_task_id
             LEFT JOIN supertag_v2_work_session_tasks k ON k.task_id=w.latest_task_id AND k.kind=$2
             LEFT JOIN supertag_v2_tasks starter ON starter.task_id=k.starter_task_id
             LEFT JOIN supertag_v2_work_session_reports r ON r.child_task_id=w.latest_task_id
             LEFT JOIN supertag_v2_tasks rt ON rt.task_id=r.report_task_id
             LEFT JOIN supertag_v2_work_session_questions q ON q.task_id=c.task_id AND q.attempt_id=c.attempt_id
                  AND q.published_at_ms IS NOT NULL AND q.answer_task_id IS NULL
             WHERE w.tag_id=$1 AND w.work_session_id IN ({})",
            placeholders(3, chunk.len())
        );
        let mut query = sqlx::query(&sql)
            .bind(tag)
            .bind(crate::work_sessions::CHILD);
        for session in chunk {
            query = query.bind(*session);
        }
        for row in query.fetch_all(&mut **tx).await? {
            facts.work.insert(
                row.try_get("work_session_id")?,
                Work {
                    title: row.try_get("title")?,
                    parent_tag: row.try_get("parent_tag_id")?,
                    parent_session: row.try_get("parent_session_id")?,
                    project: row.try_get("project_id")?,
                    closed: row
                        .try_get::<Option<i64>, _>("closed_at_ms")?
                        .map(|_| row.try_get::<i64, _>("close_reason"))
                        .transpose()?,
                    target: row.try_get("target")?,
                    child_state: state_of(row.try_get("child_state")?),
                    child_cleanup: row.try_get::<Option<i64>, _>("child_cleanup")?.unwrap_or(1)
                        != 0,
                    starter_order: row.try_get("starter_order")?,
                    report_task: row.try_get("report_task_id")?,
                    report_state: state_of(row.try_get("report_state")?),
                    report_cleanup: row
                        .try_get::<Option<i64>, _>("report_cleanup")?
                        .unwrap_or(1)
                        != 0,
                    question: row.try_get("question")?,
                },
            );
        }
        let sql = format!(
            "SELECT s.session_id,o.project_id,o.status,o.outcome,o.paused_at_ms,h.session_id AS home_session
             FROM supertag_v2_project_sessions s JOIN supertag_v2_projects o ON o.project_id=s.project_id
             LEFT JOIN supertag_v2_tasks h ON h.task_id=o.home_task_id AND h.tag_id=$1
             WHERE s.tag_id=$1 AND s.session_id IN ({})",
            placeholders(2, chunk.len())
        );
        let mut query = sqlx::query(&sql).bind(tag);
        for session in chunk {
            query = query.bind(*session);
        }
        for row in query.fetch_all(&mut **tx).await? {
            let status = ProjectStatus::try_from(row.try_get::<i64, _>("status")? as i32)
                .unwrap_or_default();
            facts.projects.insert(
                row.try_get("session_id")?,
                Project {
                    project_id: row.try_get("project_id")?,
                    status,
                    outcome: row.try_get("outcome")?,
                    home_session: row.try_get("home_session")?,
                    held: row.try_get::<Option<i64>, _>("paused_at_ms")?.is_some()
                        || status == ProjectStatus::Limited,
                },
            );
        }
    }
    let orders: Vec<i64> = candidates.iter().map(|c| c.last_order).collect();
    for chunk in orders.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT task_id,accepted_order,harness_kind FROM supertag_v2_tasks WHERE accepted_order IN ({})",
            placeholders(1, chunk.len())
        );
        let mut query = sqlx::query(&sql);
        for order in chunk {
            query = query.bind(*order);
        }
        for row in query.fetch_all(&mut **tx).await? {
            facts.latest.insert(
                row.try_get("accepted_order")?,
                (
                    row.try_get("task_id")?,
                    row.try_get::<i64, _>("harness_kind")? as i32,
                ),
            );
        }
    }
    // A pending approval of a Session's latest Task: asked by its running Attempt, or by an
    // Attempt that ended to wait for it.
    let latest: Vec<&str> = facts.latest.values().map(|(id, _)| id.as_str()).collect();
    let mut approvals = HashMap::new();
    for chunk in latest.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT a.task_id,a.summary FROM supertag_v2_approvals a JOIN supertag_v2_tasks t ON t.task_id=a.task_id AND t.attempt_id=a.attempt_id
             WHERE a.state=$1 AND NOT EXISTS (SELECT 1 FROM supertag_v2_approval_coverage c WHERE c.approval_id=a.approval_id)
               AND (t.state=$2 OR EXISTS (SELECT 1 FROM supertag_v2_approval_waits w WHERE w.task_id=t.task_id AND w.continuation_task_id IS NULL))
               AND a.task_id IN ({}) ORDER BY a.requested_order",
            placeholders(3, chunk.len())
        );
        let mut query = sqlx::query(&sql)
            .bind(ApprovalState::Pending as i64)
            .bind(TaskState::Running as i64);
        for id in chunk {
            query = query.bind(*id);
        }
        for row in query.fetch_all(&mut **tx).await? {
            approvals
                .entry(row.try_get::<String, _>("task_id")?)
                .or_insert(row.try_get::<String, _>("summary")?);
        }
    }
    facts.approvals = approvals;
    facts.questions = crate::inbox::open_questions_in(tx, tag, &sessions)
        .await?
        .into_iter()
        .map(|(session, question)| (session, question.text))
        .collect();
    Ok(facts)
}

/// Where a Session stands.
struct Standing {
    state: TagSessionState,
    waiting_on: TagSessionWaitingOn,
    waiting_for: String,
    closed_reason: String,
}

impl Standing {
    fn plain(state: TagSessionState) -> Self {
        Self {
            state,
            waiting_on: TagSessionWaitingOn::Unspecified,
            waiting_for: String::new(),
            closed_reason: String::new(),
        }
    }

    fn waiting(on: TagSessionWaitingOn, text: &str) -> Self {
        Self {
            state: TagSessionState::Waiting,
            waiting_on: on,
            waiting_for: shorten(text.trim(), WAITING_CHARS),
            closed_reason: String::new(),
        }
    }

    fn closed(reason: &str) -> Self {
        Self {
            closed_reason: reason.to_owned(),
            ..Self::plain(TagSessionState::Closed)
        }
    }
}

impl Facts {
    fn standing(&self, candidate: &Candidate) -> Standing {
        let session = &candidate.session_id;
        let approval = self
            .latest
            .get(&candidate.last_order)
            .and_then(|(task, _)| self.approvals.get(task));
        let work = self.work.get(session);
        if let Some(summary) = approval {
            return Standing::waiting(TagSessionWaitingOn::Approval, summary);
        }
        // A paused or limited Project's queued turn waits for it.
        let held = self
            .projects
            .get(session)
            .is_some_and(|project| project.held);
        if candidate.busy || (candidate.queued && !held) {
            return Standing::plain(TagSessionState::Running);
        }
        if let Some(question) = self.questions.get(session) {
            return Standing::waiting(TagSessionWaitingOn::Person, question);
        }
        if let Some(question) = work.and_then(|work| work.question.as_deref()) {
            return Standing::waiting(TagSessionWaitingOn::Tag, question);
        }
        if let Some(reason) = work.and_then(|work| work.closed) {
            return Standing::closed(crate::work_sessions::close_words(reason));
        }
        match self.projects.get(session).map(|project| project.status) {
            Some(ProjectStatus::Completed) => Standing::closed("completed"),
            Some(ProjectStatus::Cancelled) => Standing::closed("cancelled"),
            _ => Standing::plain(TagSessionState::Open),
        }
    }

    /// The kind its records alone decide: a Work Session, the inbox, or a Project's. A
    /// conversation and a thread differ only by audience.
    fn known_kind(&self, session: &str) -> Option<TagSessionKind> {
        if self.work.contains_key(session) {
            Some(TagSessionKind::Work)
        } else if crate::mailbox::private_session(session) {
            Some(TagSessionKind::Inbox)
        } else if self.projects.contains_key(session) {
            Some(TagSessionKind::Project)
        } else {
            None
        }
    }

    /// Whether the viewer's Session started it: a Work Session it started, or a Project its
    /// `/goal` created.
    fn started_by(&self, session: &str, viewer: &Viewer) -> bool {
        self.work.get(session).is_some_and(|work| {
            work.parent_tag == viewer.task.tag_id && work.parent_session == viewer.task.session_id
        }) || self.projects.get(session).is_some_and(|project| {
            project.home_session.as_deref() == Some(viewer.task.session_id.as_str())
        })
    }
}

/// What the viewing turn may do with the Work Sessions it lists: the checks `continue_session`
/// and `close_session` make, apart from spend and per-turn limits.
struct Authority {
    may_start: bool,
    may_continue: bool,
    scope: Option<WorkSessionTaskScope>,
    owner_project: bool,
    /// The Work Session this turn reports, when it is a report.
    reports: Option<String>,
    order: i64,
    /// The Tag is at its open Work Session limit, so an idle-closed one cannot reopen.
    at_limit: bool,
    inbox: bool,
}

impl Authority {
    async fn of(tx: &mut Transaction<'_, Any>, viewer: &Viewer) -> Result<Self> {
        let task = &viewer.task;
        if viewer.turn == Turn::Work {
            return Ok(Self {
                may_start: false,
                may_continue: false,
                scope: None,
                owner_project: false,
                reports: None,
                order: 0,
                at_limit: true,
                inbox: false,
            });
        }
        let scope = crate::work_sessions::task_scope_in(tx, &task.task_id).await?;
        let may_start = crate::work_sessions::may_start_in(tx, task).await?;
        let may_continue =
            crate::work_sessions::continuation::may_continue_in(tx, task, scope.as_ref()).await?;
        let owner_project = crate::projects::owner_session_project_in(tx, task)
            .await?
            .is_some();
        let reports: Option<String> = sqlx::query_scalar(
            "SELECT work_session_id FROM supertag_v2_work_session_reports WHERE report_task_id=$1",
        )
        .bind(&task.task_id)
        .fetch_optional(&mut **tx)
        .await?;
        let order: i64 =
            sqlx::query_scalar("SELECT accepted_order FROM supertag_v2_tasks WHERE task_id=$1")
                .bind(&task.task_id)
                .fetch_one(&mut **tx)
                .await?;
        let (open, max) = crate::work_sessions::open_count_in(tx, &task.tag_id).await?;
        Ok(Self {
            may_start,
            may_continue,
            scope,
            owner_project,
            reports,
            order,
            at_limit: open >= max,
            inbox: crate::mailbox::private_session(&task.session_id),
        })
    }

    fn may_close(&self, viewer: &Viewer, id: &str, work: &Work) -> bool {
        work.parent_tag == viewer.task.tag_id
            && work.closed.is_none()
            && (self.may_start || self.reports.as_deref() == Some(id))
    }

    fn may_continue(&self, viewer: &Viewer, id: &str, work: &Work) -> bool {
        let confined = if self.owner_project {
            None
        } else {
            self.scope.as_ref()
        };
        if confined.is_some_and(|scope| scope.work_session_id != id) || !self.may_continue {
            return false;
        }
        if work.parent_tag != viewer.task.tag_id
            || work.target != viewer.task.tag_id
            || (work.parent_session != viewer.task.session_id
                && (self.scope.is_some() || !self.inbox))
        {
            return false;
        }
        match work.closed {
            Some(reason) if reason != WorkSessionCloseReason::Idle as i64 || self.at_limit => {
                return false;
            }
            _ => {}
        }
        let running = work.child_state == TaskState::Running;
        if !running
            && (!matches!(work.child_state, TaskState::Succeeded | TaskState::Failed)
                || work.child_cleanup
                || work.report_task.is_none())
        {
            return false;
        }
        if work
            .starter_order
            .is_none_or(|starter| self.order <= starter)
        {
            return false;
        }
        let project_report = !running
            && work.project.is_some()
            && self.scope.as_ref().is_some_and(|scope| {
                scope.kind == REPORT && work.report_task.as_deref() == Some(scope.task_id.as_str())
            });
        if confined.is_some() && !project_report {
            return false;
        }
        running
            || project_report
            || (matches!(
                work.report_state,
                TaskState::Succeeded | TaskState::Failed | TaskState::Cancelled
            ) && !work.report_cleanup)
    }
}

/// A Session chosen for the page, with what its entry needs.
pub(super) struct Picked {
    candidate: Candidate,
    audience: Audience,
    kind: TagSessionKind,
    standing: Standing,
    work: Option<Work>,
    project: Option<Project>,
    harness: i32,
}

impl Facts {
    fn pick(
        &self,
        candidate: Candidate,
        audience: Audience,
        kind: TagSessionKind,
        standing: Standing,
    ) -> Picked {
        let harness = self
            .latest
            .get(&candidate.last_order)
            .map_or(0, |(_, harness)| *harness);
        Picked {
            work: self.work.get(&candidate.session_id).cloned(),
            project: self.projects.get(&candidate.session_id).cloned(),
            candidate,
            audience,
            kind,
            standing,
            harness,
        }
    }
}

/// The kind of a Session whose records leave it to its audience.
fn kind_by_audience(known: Option<TagSessionKind>, audience: &Audience) -> TagSessionKind {
    known.unwrap_or(match audience {
        Audience::Shared => TagSessionKind::Thread,
        Audience::Private(_) => TagSessionKind::Conversation,
    })
}

/// The page's entries, in its order. With `summaries`, each carries its Session's summary.
async fn entries_in(
    tx: &mut Transaction<'_, Any>,
    viewer: &Viewer,
    picked: Vec<Picked>,
    summaries: bool,
) -> Result<Vec<TagSessionSummary>> {
    if picked.is_empty() {
        return Ok(Vec::new());
    }
    let tag = viewer.tag().to_owned();
    let authority = Authority::of(tx, viewer).await?;
    let sessions: Vec<&str> = picked
        .iter()
        .map(|p| p.candidate.session_id.as_str())
        .collect();
    let mut firsts = HashMap::new();
    let orders: Vec<i64> = picked.iter().map(|p| p.candidate.first_order).collect();
    for chunk in orders.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT * FROM supertag_v2_tasks WHERE accepted_order IN ({})",
            placeholders(1, chunk.len())
        );
        let mut query = sqlx::query(&sql);
        for order in chunk {
            query = query.bind(*order);
        }
        for row in query.fetch_all(&mut **tx).await? {
            let task = task_row(&row)?;
            firsts.insert(task.session_id.clone(), task);
        }
    }
    let deliveries = crate::session_summaries::latest_deliveries_in(tx, &tag, &sessions).await?;
    let mut landings: HashMap<String, (i64, String)> = HashMap::new();
    for chunk in sessions.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT session_id,state,payload,created_order FROM supertag_v2_workspace_landings WHERE tag_id=$1 AND state<>$2 AND session_id IN ({})",
            placeholders(3, chunk.len())
        );
        let mut query = sqlx::query(&sql)
            .bind(&tag)
            .bind(WorkspaceLandingState::Superseded as i64);
        for session in chunk {
            query = query.bind(*session);
        }
        for row in query.fetch_all(&mut **tx).await? {
            let session: String = row.try_get("session_id")?;
            let order: i64 = row.try_get("created_order")?;
            if landings
                .get(&session)
                .is_some_and(|(newer, _)| *newer > order)
            {
                continue;
            }
            let landing: WorkspaceLanding =
                crate::policy::decode(&row.try_get::<Vec<u8>, _>("payload")?)?;
            landings.insert(
                session,
                (order, super::landing_words(row.try_get("state")?, &landing)),
            );
        }
    }
    let mut summaries = if summaries {
        crate::session_summaries::for_readers_in(tx, &tag, &sessions).await?
    } else {
        HashMap::new()
    };
    let mut entries = Vec::with_capacity(picked.len());
    for picked in picked {
        let id = picked.candidate.session_id;
        let (provider, scope, first_request) = match firsts.get(&id) {
            Some(first) => {
                let (provider, scope) = origin(first);
                (
                    provider,
                    scope,
                    shorten(first.prompt.trim(), FIRST_REQUEST_CHARS),
                )
            }
            None => Default::default(),
        };
        let title = match (&picked.work, &picked.project) {
            (Some(work), _) => shorten(work.title.trim(), FIRST_REQUEST_CHARS),
            (None, Some(project)) => shorten(project.outcome.trim(), FIRST_REQUEST_CHARS),
            (None, None) => first_request.clone(),
        };
        let deliveries = deliveries
            .get(&id)
            .filter(|(delivery, _)| delivery.head_commit != delivery.base_commit)
            .map(|(delivery, at)| TagSessionDelivery {
                workspace_id: delivery.workspace_id.clone(),
                branch: supertag_protocol::session_branch(&tag, &id),
                commit: delivery.head_commit.clone(),
                delivered_at_ms: *at,
                landing: landings
                    .get(&id)
                    .map(|(_, words)| words.clone())
                    .unwrap_or_default(),
            })
            .into_iter()
            .collect();
        let summary = summaries.remove(&id).map(|mut summary| {
            summary.text = shorten(&summary.text, SUMMARY_CHARS);
            summary
        });
        let work = picked.work.as_ref();
        entries.push(TagSessionSummary {
            audience: picked.audience.wire() as i32,
            provider,
            scope,
            first_request,
            last_interaction_at_ms: picked.candidate.last_activity_ms,
            kind: picked.kind as i32,
            parent_session_id: work
                .filter(|work| work.parent_tag == tag)
                .map(|work| work.parent_session.clone())
                .unwrap_or_default(),
            project_id: picked
                .project
                .as_ref()
                .map(|project| project.project_id.clone())
                .or_else(|| work.and_then(|work| work.project.clone()))
                .unwrap_or_default(),
            title,
            state: picked.standing.state as i32,
            waiting_on: picked.standing.waiting_on as i32,
            waiting_for: picked.standing.waiting_for,
            closed_reason: picked.standing.closed_reason,
            may_continue: work.is_some_and(|work| authority.may_continue(viewer, &id, work)),
            may_close: work.is_some_and(|work| authority.may_close(viewer, &id, work)),
            harness: picked.harness,
            deliveries,
            summary,
            session_id: id,
        });
    }
    Ok(entries)
}

/// The filters a request names, checked.
struct Filter {
    kinds: Vec<TagSessionKind>,
    states: Vec<TagSessionState>,
    started_here: bool,
}

impl Filter {
    fn new(input: &ListTagSessionsRequest) -> Result<Self> {
        let kinds = input
            .kinds
            .iter()
            .map(|kind| match TagSessionKind::try_from(*kind) {
                Ok(TagSessionKind::Unspecified) | Err(_) => Err(invalid(
                    "kind must be conversation, thread, project, work, or inbox",
                )),
                Ok(kind) => Ok(kind),
            })
            .collect::<Result<_>>()?;
        let states = input
            .states
            .iter()
            .map(|state| match TagSessionState::try_from(*state) {
                Ok(TagSessionState::Unspecified) | Err(_) => {
                    Err(invalid("state must be running, waiting, open, or closed"))
                }
                Ok(state) => Ok(state),
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            kinds,
            states,
            started_here: input.started_here,
        })
    }

    fn kind(&self, kind: TagSessionKind) -> bool {
        self.kinds.is_empty() || self.kinds.contains(&kind)
    }

    fn state(&self, state: TagSessionState) -> bool {
        self.states.is_empty() || self.states.contains(&state)
    }
}

/// One visible Session's entry, without its summary: `read_session`'s `session`.
pub(super) async fn one_in(
    tx: &mut Transaction<'_, Any>,
    viewer: &Viewer,
    row: &sqlx::any::AnyRow,
    audience: Audience,
) -> Result<TagSessionSummary> {
    let candidate = Candidate::from_row(row)?;
    let facts = facts_in(tx, viewer.tag(), std::slice::from_ref(&candidate)).await?;
    let standing = facts.standing(&candidate);
    let kind = kind_by_audience(facts.known_kind(&candidate.session_id), &audience);
    let picked = facts.pick(candidate, audience, kind, standing);
    Ok(entries_in(tx, viewer, vec![picked], false)
        .await?
        .pop()
        .unwrap_or_default())
}

impl Store {
    /// `list_sessions`: visible Sessions other than the caller's own, most recent first, that
    /// match the request's filters. A turn of a Project's conversation lists its Project's
    /// Work Sessions unless it asks for all: the scope narrows what the turn may see, and
    /// never adds to it.
    pub async fn list_tag_sessions(
        &self,
        authority: &AttemptAccess,
        input: &ListTagSessionsRequest,
    ) -> Result<ListTagSessionsResponse> {
        let host = authority.host();
        let limit = super::page_limit(input.limit)?;
        let offset = i64::from(input.offset);
        let filter = Filter::new(input)?;
        let mut tx = self.pool.begin().await?;
        let viewer = self
            .tag_viewer_in(&mut tx, host, Some(authority.lease()), false)
            .await?;
        let project = viewer.project.as_deref().filter(|_| !input.all);
        let scope = if project.is_some() {
            " AND session_id IN (SELECT work_session_id FROM supertag_v2_work_sessions WHERE project_id=$9 AND tag_id=$1)"
        } else {
            ""
        };
        let sql = format!(
            "{} WHERE tag_id=$1 AND session_id<>$2 AND {HIDDEN_CONVERSATIONS}{scope} GROUP BY session_id ORDER BY MAX(accepted_order) DESC LIMIT $3 OFFSET $4",
            session_group(6)
        );
        let mut audiences = Audiences::new();
        let mut picked = Vec::new();
        let mut skipped = 0;
        let mut read = 0;
        'batches: loop {
            let mut query = sqlx::query(&sql)
                .bind(viewer.tag())
                .bind(viewer.session())
                .bind(BATCH)
                .bind(read)
                .bind(viewer.requester.as_deref().unwrap_or_default())
                .bind(TaskState::Queued as i64)
                .bind(TaskState::Claimed as i64)
                .bind(TaskState::Running as i64);
            if let Some(project) = project {
                query = query.bind(project);
            }
            let rows = query.fetch_all(&mut *tx).await?;
            let last = (rows.len() as i64) < BATCH;
            read += rows.len() as i64;
            // A memory review is no Session of the Tag's work: it posts nothing.
            let candidates = rows
                .iter()
                .map(Candidate::from_row)
                .filter(|candidate| {
                    candidate.as_ref().map_or(true, |candidate| {
                        !crate::memories::review_session(&candidate.session_id)
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let mut candidates = candidates.into_iter().peekable();
            while candidates.peek().is_some() {
                let round: Vec<Candidate> = candidates.by_ref().take(CHUNK).collect();
                let facts = facts_in(&mut tx, viewer.tag(), &round).await?;
                for candidate in round {
                    let session = candidate.session_id.as_str();
                    let standing = facts.standing(&candidate);
                    let known = facts.known_kind(session);
                    if !filter.state(standing.state)
                        || (filter.started_here && !facts.started_by(session, &viewer))
                        || known.is_some_and(|kind| !filter.kind(kind))
                        || (known.is_none()
                            && !filter.kind(TagSessionKind::Conversation)
                            && !filter.kind(TagSessionKind::Thread))
                    {
                        continue;
                    }
                    let Some(audience) = audiences.visible(&mut tx, &viewer, session).await? else {
                        continue;
                    };
                    let kind = kind_by_audience(known, &audience);
                    if !filter.kind(kind) {
                        continue;
                    }
                    if skipped < offset {
                        skipped += 1;
                        continue;
                    }
                    picked.push(facts.pick(candidate, audience, kind, standing));
                    if picked.len() as i64 == limit {
                        break 'batches;
                    }
                }
            }
            if last {
                break;
            }
        }
        let sessions = entries_in(&mut tx, &viewer, picked, true).await?;
        tx.commit().await?;
        Ok(ListTagSessionsResponse { sessions })
    }
}
