//! One summary per Session: what it is for, what is done, decisions, open issues, and next steps.
//!
//! A turn writes it: a Work Session's own turn with `set_session_summary` for its report, a root
//! turn with the same tool, and a Project's turn when `report_project` records a status.
//! Each write replaces the last. Without a written summary, readers get one SuperTag builds from
//! the Session's record on read, never stored. A summary has its Session's audience: every rule
//! that hides the Session hides it.
use std::collections::HashMap;

use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::{
    ProjectStatus, SessionSummary, SessionSummaryReason, SetTagSessionSummaryRequest,
    SetTagSessionSummaryResponse, Task, TaskState, WorkspaceDeliveryReference,
};

use crate::{
    AttemptAccess, Store, StoreError,
    store::{Result, invalid},
    tag_sessions::Turn,
};

/// What a Work Session's own turn is told: its report carries the summary it writes.
pub(crate) const WORK_SESSION_NOTE: &str = "Before you finish this turn, call set_session_summary with a summary of this Work Session in Markdown: its goal, what is done, decisions and why, open issues, and next steps. Its report to the Session that started it carries the summary ahead of your result, and a later turn that starts fresh reads it first. Replace the whole summary each time; keep it under 4,000 characters.";

/// A written summary's length, in characters.
pub(crate) const MAX_CHARS: usize = 4_000;
/// How much of a turn's request and result a built summary, or the line after a written one,
/// quotes.
const REQUEST_CHARS: usize = 300;
const RESULT_CHARS: usize = 800;
const OUTCOME_CHARS: usize = 300;
const QUESTION_CHARS: usize = 500;

/// The finished turns a summary counts: those `read_session` reads.
const FINISHED: &str = "result IS NOT NULL AND state IN ($3,$4,$5)";

fn cut(text: &str, chars: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= chars {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(chars.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// A written summary as stored.
pub(crate) struct Written {
    pub(crate) text: String,
    reason: i32,
    harness: i32,
    pub(crate) task_id: String,
    pub(crate) through_order: i64,
    written_at_ms: i64,
}

impl Written {
    fn wire(&self, text: String) -> SessionSummary {
        SessionSummary {
            text,
            reason: self.reason,
            harness: self.harness,
            task_id: self.task_id.clone(),
            written_at_ms: Some(self.written_at_ms),
        }
    }
}

/// Replaces the Session summary of `task`'s Session with `text`, written by `task`.
pub(crate) async fn write_in(
    tx: &mut Transaction<'_, Any>,
    task: &Task,
    text: &str,
    reason: SessionSummaryReason,
    now_ms: i64,
) -> Result<()> {
    let order: i64 =
        sqlx::query_scalar("SELECT accepted_order FROM supertag_v2_tasks WHERE task_id=$1")
            .bind(&task.task_id)
            .fetch_one(&mut **tx)
            .await?;
    sqlx::query("INSERT INTO supertag_v2_session_summaries (tag_id,session_id,text,reason,harness_kind,task_id,attempt_id,through_order,written_at_ms) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT (tag_id,session_id) DO UPDATE SET text=excluded.text,reason=excluded.reason,harness_kind=excluded.harness_kind,task_id=excluded.task_id,attempt_id=excluded.attempt_id,through_order=excluded.through_order,written_at_ms=excluded.written_at_ms")
        .bind(&task.tag_id)
        .bind(&task.session_id)
        .bind(cut(text, MAX_CHARS))
        .bind(reason as i64)
        .bind(i64::from(task.harness_kind))
        .bind(&task.task_id)
        .bind(task.attempt_id.as_deref().unwrap_or_default())
        .bind(order)
        .bind(now_ms)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The Session's written summary, if a turn wrote one.
pub(crate) async fn written_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    session: &str,
) -> Result<Option<Written>> {
    sqlx::query("SELECT text,reason,harness_kind,task_id,through_order,written_at_ms FROM supertag_v2_session_summaries WHERE tag_id=$1 AND session_id=$2")
        .bind(tag)
        .bind(session)
        .fetch_optional(&mut **tx)
        .await?
        .map(|row| {
            Ok(Written {
                text: row.try_get("text")?,
                reason: row.try_get::<i64, _>("reason")? as i32,
                harness: row.try_get::<i64, _>("harness_kind")? as i32,
                task_id: row.try_get("task_id")?,
                through_order: row.try_get("through_order")?,
                written_at_ms: row.try_get("written_at_ms")?,
            })
        })
        .transpose()
}

/// The written summary a fresh native session of `task` starts from: only one a turn of the
/// same audience wrote, as the recap's turns are.
pub(crate) async fn for_recap_in(
    tx: &mut Transaction<'_, Any>,
    task: &Task,
) -> Result<Option<SessionSummary>> {
    let Some(written) = written_in(tx, &task.tag_id, &task.session_id).await? else {
        return Ok(None);
    };
    let same: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_task_audience writer JOIN supertag_v2_task_audience current_audience ON current_audience.task_id=$2 WHERE writer.task_id=$1 AND writer.owner=current_audience.owner")
        .bind(&written.task_id)
        .bind(&task.task_id)
        .fetch_one(&mut **tx)
        .await?;
    Ok((same != 0).then(|| written.wire(written.text.clone())))
}

/// Binds `values` in order to `query`.
fn bind_all<'q>(
    mut query: sqlx::query::Query<'q, Any, sqlx::any::AnyArguments<'q>>,
    values: &'q [&'q str],
) -> sqlx::query::Query<'q, Any, sqlx::any::AnyArguments<'q>> {
    for value in values {
        query = query.bind(*value);
    }
    query
}

/// Each Session's latest delivered commit, by Session, and when it was delivered.
pub(crate) async fn latest_deliveries_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    sessions: &[&str],
) -> Result<HashMap<String, (WorkspaceDeliveryReference, i64)>> {
    let mut latest: HashMap<String, (WorkspaceDeliveryReference, i64)> = HashMap::new();
    for chunk in sessions.chunks(crate::store::ID_BATCH) {
        let sql = format!(
            "SELECT h.session_id,d.reference,d.committed_at_ms FROM supertag_v2_workspace_heads h JOIN supertag_v2_workspace_deliveries d ON d.attempt_id=h.attempt_id WHERE h.tag_id=$1 AND d.committed_at_ms IS NOT NULL AND h.session_id IN ({})",
            crate::store::placeholders(2, chunk.len())
        );
        for row in bind_all(sqlx::query(&sql).bind(tag), chunk)
            .fetch_all(&mut **tx)
            .await?
        {
            let session: String = row.try_get("session_id")?;
            let at: i64 = row.try_get("committed_at_ms")?;
            if latest.get(&session).is_some_and(|(_, newer)| *newer >= at) {
                continue;
            }
            let reference = <WorkspaceDeliveryReference as prost::Message>::decode(
                row.try_get::<Vec<u8>, _>("reference")?.as_slice(),
            )
            .map_err(|error| StoreError::from(sqlx::Error::Decode(Box::new(error))))?;
            latest.insert(session, (reference, at));
        }
    }
    Ok(latest)
}

/// The summary a reader of a Session it may see gets: the written one, with a line for the turn
/// that finished after it, or one built from the Session's record.
pub(crate) async fn for_reader_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    session: &str,
) -> Result<SessionSummary> {
    Ok(for_readers_in(tx, tag, &[session])
        .await?
        .remove(session)
        .unwrap_or_default())
}

/// What a built summary says of one Session.
#[derive(Default)]
struct Record {
    title: Option<String>,
    project: Option<String>,
    finished: i64,
    open: bool,
    question: Option<String>,
    /// The latest finished turn: its accepted order, request, and result.
    latest: Option<(i64, String, String)>,
    delivery: Option<String>,
}

/// [`for_reader_in`] for several of a Tag's Sessions at once, in a fixed number of queries.
pub(crate) async fn for_readers_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    sessions: &[&str],
) -> Result<HashMap<String, SessionSummary>> {
    let mut records: HashMap<String, Record> = sessions
        .iter()
        .map(|session| ((*session).to_owned(), Record::default()))
        .collect();
    let mut written: HashMap<String, Written> = HashMap::new();
    let mut latest_orders: Vec<i64> = Vec::new();
    for chunk in sessions.chunks(crate::store::ID_BATCH) {
        let ids = crate::store::placeholders(2, chunk.len());
        let sql = format!(
            "SELECT session_id,text,reason,harness_kind,task_id,through_order,written_at_ms FROM supertag_v2_session_summaries WHERE tag_id=$1 AND session_id IN ({ids})"
        );
        for row in bind_all(sqlx::query(&sql).bind(tag), chunk)
            .fetch_all(&mut **tx)
            .await?
        {
            written.insert(
                row.try_get("session_id")?,
                Written {
                    text: row.try_get("text")?,
                    reason: row.try_get::<i64, _>("reason")? as i32,
                    harness: row.try_get::<i64, _>("harness_kind")? as i32,
                    task_id: row.try_get("task_id")?,
                    through_order: row.try_get("through_order")?,
                    written_at_ms: row.try_get("written_at_ms")?,
                },
            );
        }
        let sql = format!(
            "SELECT work_session_id,title FROM supertag_v2_work_sessions WHERE tag_id=$1 AND work_session_id IN ({ids})"
        );
        for row in bind_all(sqlx::query(&sql).bind(tag), chunk)
            .fetch_all(&mut **tx)
            .await?
        {
            if let Some(record) = records.get_mut(&row.try_get::<String, _>("work_session_id")?) {
                record.title = Some(format!(
                    "Work Session: {}",
                    cut(&row.try_get::<String, _>("title")?, OUTCOME_CHARS)
                ));
            }
        }
        let sql = format!(
            "SELECT session_id,project_id,status,outcome FROM supertag_v2_projects WHERE owner_tag_id=$1 AND session_id IN ({ids})"
        );
        for row in bind_all(sqlx::query(&sql).bind(tag), chunk)
            .fetch_all(&mut **tx)
            .await?
        {
            if let Some(record) = records.get_mut(&row.try_get::<String, _>("session_id")?) {
                let status = ProjectStatus::try_from(row.try_get::<i64, _>("status")? as i32)
                    .unwrap_or_default();
                record.project = Some(format!(
                    "Project {} [{}]: {}",
                    row.try_get::<String, _>("project_id")?,
                    crate::tag_sessions::status_name(status),
                    cut(&row.try_get::<String, _>("outcome")?, OUTCOME_CHARS)
                ));
            }
        }
        // Finished turns, the latest of them, and whether a turn is in progress, in one pass.
        let ids = crate::store::placeholders(8, chunk.len());
        let sql = format!(
            "SELECT session_id,CAST(SUM(CASE WHEN {FINISHED} THEN 1 ELSE 0 END) AS BIGINT) AS finished,MAX(CASE WHEN {FINISHED} THEN accepted_order END) AS latest_order,CAST(MAX(CASE WHEN state IN ($2,$6,$7) THEN 1 ELSE 0 END) AS BIGINT) AS open FROM supertag_v2_tasks WHERE tag_id=$1 AND session_id IN ({ids}) GROUP BY session_id"
        );
        let query = sqlx::query(&sql)
            .bind(tag)
            .bind(TaskState::Queued as i64)
            .bind(TaskState::Succeeded as i64)
            .bind(TaskState::Failed as i64)
            .bind(TaskState::Cancelled as i64)
            .bind(TaskState::Claimed as i64)
            .bind(TaskState::Running as i64);
        for row in bind_all(query, chunk).fetch_all(&mut **tx).await? {
            if let Some(record) = records.get_mut(&row.try_get::<String, _>("session_id")?) {
                record.finished = row.try_get("finished")?;
                record.open = row.try_get::<i64, _>("open")? != 0;
                if let Some(order) = row.try_get::<Option<i64>, _>("latest_order")? {
                    latest_orders.push(order);
                }
            }
        }
    }
    for chunk in latest_orders.chunks(crate::store::ID_BATCH) {
        let sql = format!(
            "SELECT session_id,accepted_order,prompt,result FROM supertag_v2_tasks WHERE accepted_order IN ({})",
            crate::store::placeholders(1, chunk.len())
        );
        let mut query = sqlx::query(&sql);
        for order in chunk {
            query = query.bind(*order);
        }
        for row in query.fetch_all(&mut **tx).await? {
            if let Some(record) = records.get_mut(&row.try_get::<String, _>("session_id")?) {
                record.latest = Some((
                    row.try_get("accepted_order")?,
                    row.try_get("prompt")?,
                    row.try_get::<Option<String>, _>("result")?
                        .unwrap_or_default(),
                ));
            }
        }
    }
    for (session, question) in crate::inbox::open_questions_in(tx, tag, sessions).await? {
        if let Some(record) = records.get_mut(&session) {
            record.question = Some(question.text);
        }
    }
    for (session, (delivery, _)) in latest_deliveries_in(tx, tag, sessions).await? {
        if delivery.head_commit != delivery.base_commit
            && let Some(record) = records.get_mut(&session)
        {
            record.delivery = Some(format!(
                "{LATEST_DELIVERY}commit {} on branch {}.",
                delivery.head_commit,
                supertag_protocol::session_branch(tag, &session)
            ));
        }
    }
    Ok(records
        .into_iter()
        .map(|(session, record)| {
            let summary = match written.remove(&session) {
                Some(written) => {
                    let mut text = written.text.clone();
                    if let Some((order, request, result)) = &record.latest
                        && *order > written.through_order
                    {
                        text.push_str(&format!(
                            "\n\nSince then: {} -> {}",
                            cut(request, REQUEST_CHARS),
                            cut(result, RESULT_CHARS)
                        ));
                    }
                    written.wire(text)
                }
                None => SessionSummary {
                    text: built(record),
                    ..SessionSummary::default()
                },
            };
            (session, summary)
        })
        .collect())
}

const LATEST_RESULT: &str = "Latest result: ";
const LATEST_DELIVERY: &str = "Latest delivery: ";

/// What a summary says beyond the Session's own fields, for a reader that already has its
/// title, state, question, and delivery: a written summary whole, a built one's latest result.
pub(crate) fn brief(summary: &SessionSummary) -> &str {
    if summary.reason() == SessionSummaryReason::Unspecified {
        let Some((_, result)) = summary.text.split_once(LATEST_RESULT) else {
            return "";
        };
        return result
            .rsplit_once(&format!("\n{LATEST_DELIVERY}"))
            .map_or(result, |(result, _)| result);
    }
    &summary.text
}

/// A summary from the Session's record: what kind of Session it is, whether it waits, how many
/// turns finished, the latest request and result, and its latest delivery.
fn built(record: Record) -> String {
    let mut lines: Vec<String> = record.title.into_iter().chain(record.project).collect();
    lines.push(format!(
        "{} finished turn{}{}.",
        record.finished,
        if record.finished == 1 { "" } else { "s" },
        if record.open {
            "; a turn is in progress"
        } else {
            ""
        }
    ));
    if let Some(question) = record.question {
        lines.push(format!(
            "Waiting for an answer to: {}",
            cut(&question, QUESTION_CHARS)
        ));
    }
    if let Some((_, request, result)) = record.latest {
        lines.push(format!("Latest request: {}", cut(&request, REQUEST_CHARS)));
        lines.push(format!("{LATEST_RESULT}{}", cut(&result, RESULT_CHARS)));
    }
    lines.extend(record.delivery);
    lines.join("\n")
}

impl Store {
    /// `set_session_summary`: replaces the summary of the calling turn's own Session.
    pub async fn set_session_summary(
        &self,
        authority: &AttemptAccess,
        input: &SetTagSessionSummaryRequest,
    ) -> Result<SetTagSessionSummaryResponse> {
        let text = input.text.trim();
        if text.is_empty() || text.chars().count() > MAX_CHARS || text.contains('\0') {
            return Err(invalid(&format!(
                "text must be a summary of 1 to {MAX_CHARS} characters"
            )));
        }
        let (mut tx, _) = self.write().await?;
        let viewer = self
            .tag_viewer_in(&mut tx, authority.host(), Some(authority.lease()), true)
            .await?;
        let reason = match viewer.turn {
            Turn::Work => SessionSummaryReason::Report,
            Turn::Review => {
                return Err(StoreError::FailedPrecondition(
                    "a memory review has no Session summary to write".into(),
                ));
            }
            _ => SessionSummaryReason::Tool,
        };
        let now = self.execution_now_ms();
        write_in(&mut tx, &viewer.task, text, reason, now).await?;
        let summary = written_in(&mut tx, &viewer.task.tag_id, &viewer.task.session_id)
            .await?
            .map(|written| written.wire(written.text.clone()));
        tx.commit().await?;
        Ok(SetTagSessionSummaryResponse { summary })
    }
}

#[cfg(test)]
mod tests {
    use super::cut;

    #[test]
    fn cut_trims_and_marks_what_it_drops() {
        assert_eq!(cut("  short  ", 10), "short");
        assert_eq!(cut("abcdef", 4), "abc…");
        assert_eq!(cut("😀😀😀", 2), "😀…");
    }
}
