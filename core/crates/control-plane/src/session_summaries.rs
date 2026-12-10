//! One summary per Session: what it is for, what is done, decisions, open issues, and next steps.
//!
//! A turn writes it: a Work Session's own turn with `set_session_summary` for its report, a root
//! turn with the same tool, and an Objective's turn when `report_objective` records a status.
//! Each write replaces the last. Without a written summary, readers get one SuperTag builds from
//! the Session's record on read, never stored. A summary has its Session's audience: every rule
//! that hides the Session hides it.
use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::{
    ObjectiveStatus, SessionSummary, SessionSummaryReason, SetTagSessionSummaryRequest,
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

/// The Session's latest finished turn: its accepted order, request, and result.
async fn latest_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    session: &str,
) -> Result<Option<(i64, String, String)>> {
    sqlx::query(&format!("SELECT accepted_order,prompt,result FROM supertag_v2_tasks WHERE tag_id=$1 AND session_id=$2 AND {FINISHED} ORDER BY accepted_order DESC LIMIT 1"))
        .bind(tag)
        .bind(session)
        .bind(TaskState::Succeeded as i64)
        .bind(TaskState::Failed as i64)
        .bind(TaskState::Cancelled as i64)
        .fetch_optional(&mut **tx)
        .await?
        .map(|row| {
            Ok((
                row.try_get("accepted_order")?,
                row.try_get("prompt")?,
                row.try_get::<Option<String>, _>("result")?.unwrap_or_default(),
            ))
        })
        .transpose()
}

/// The summary a reader of a Session it may see gets: the written one, with a line for the turn
/// that finished after it, or one built from the Session's record.
pub(crate) async fn for_reader_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    session: &str,
) -> Result<SessionSummary> {
    let latest = latest_in(tx, tag, session).await?;
    if let Some(written) = written_in(tx, tag, session).await? {
        let mut text = written.text.clone();
        if let Some((order, request, result)) = &latest
            && *order > written.through_order
        {
            text.push_str(&format!(
                "\n\nSince then: {} -> {}",
                cut(request, REQUEST_CHARS),
                cut(result, RESULT_CHARS)
            ));
        }
        return Ok(written.wire(text));
    }
    Ok(SessionSummary {
        text: built_in(tx, tag, session, latest).await?,
        ..SessionSummary::default()
    })
}

/// A summary from the Session's record: what kind of Session it is, whether it waits, how many
/// turns finished, the latest request and result, and its latest delivery.
async fn built_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    session: &str,
    latest: Option<(i64, String, String)>,
) -> Result<String> {
    let mut lines = Vec::new();
    let title: Option<String> = sqlx::query_scalar(
        "SELECT title FROM supertag_v2_work_sessions WHERE work_session_id=$1 AND tag_id=$2",
    )
    .bind(session)
    .bind(tag)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(title) = title {
        lines.push(format!("Work Session: {}", cut(&title, OUTCOME_CHARS)));
    }
    let objective = sqlx::query(
        "SELECT objective_id,status,outcome FROM supertag_v2_objectives WHERE owner_tag_id=$1 AND session_id=$2",
    )
    .bind(tag)
    .bind(session)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(row) = objective {
        let status =
            ObjectiveStatus::try_from(row.try_get::<i64, _>("status")? as i32).unwrap_or_default();
        lines.push(format!(
            "Objective {} [{}]: {}",
            row.try_get::<String, _>("objective_id")?,
            crate::tag_sessions::status_name(status),
            cut(&row.try_get::<String, _>("outcome")?, OUTCOME_CHARS)
        ));
    }
    let finished: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM supertag_v2_tasks WHERE tag_id=$1 AND session_id=$2 AND {FINISHED}"
    ))
    .bind(tag)
    .bind(session)
    .bind(TaskState::Succeeded as i64)
    .bind(TaskState::Failed as i64)
    .bind(TaskState::Cancelled as i64)
    .fetch_one(&mut **tx)
    .await?;
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_tasks WHERE tag_id=$1 AND session_id=$2 AND state IN ($3,$4,$5)")
        .bind(tag)
        .bind(session)
        .bind(TaskState::Queued as i64)
        .bind(TaskState::Claimed as i64)
        .bind(TaskState::Running as i64)
        .fetch_one(&mut **tx)
        .await?;
    lines.push(format!(
        "{finished} finished turn{}{}.",
        if finished == 1 { "" } else { "s" },
        if open > 0 {
            "; a turn is in progress"
        } else {
            ""
        }
    ));
    if let Some(question) = crate::inbox::open_question_in(tx, tag, session).await? {
        lines.push(format!(
            "Waiting for an answer to: {}",
            cut(&question.text, QUESTION_CHARS)
        ));
    }
    if let Some((_, request, result)) = latest {
        lines.push(format!("Latest request: {}", cut(&request, REQUEST_CHARS)));
        lines.push(format!("Latest result: {}", cut(&result, RESULT_CHARS)));
    }
    let delivered: Option<Vec<u8>> = sqlx::query_scalar("SELECT d.reference FROM supertag_v2_workspace_heads h JOIN supertag_v2_workspace_deliveries d ON d.attempt_id=h.attempt_id WHERE h.tag_id=$1 AND h.session_id=$2 AND d.committed_at_ms IS NOT NULL ORDER BY d.committed_at_ms DESC LIMIT 1")
        .bind(tag)
        .bind(session)
        .fetch_optional(&mut **tx)
        .await?;
    if let Some(reference) = delivered {
        let delivery = <WorkspaceDeliveryReference as prost::Message>::decode(reference.as_slice())
            .map_err(|error| StoreError::from(sqlx::Error::Decode(Box::new(error))))?;
        if delivery.head_commit != delivery.base_commit {
            lines.push(format!(
                "Latest delivery: commit {} on branch {}.",
                delivery.head_commit,
                supertag_protocol::session_branch(tag, session)
            ));
        }
    }
    Ok(lines.join("\n"))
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
