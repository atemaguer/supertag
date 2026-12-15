//! A Project's Session asks its own Tag. Only a Tag's inbox Session reaches other Tags, so a
//! Project's turn that needs something from outside the Project asks the inbox Session with
//! `ask_tag`, which names no recipient. The ask is a message in the Project's conversation with
//! its Tag ([`messages::project_conversation_in`]) and wakes the inbox Session as a Tag's
//! question does, under the same wake limits and debounce. The inbox turn answers with
//! `send_message` to the Project; the answer is a later message in that conversation and runs as
//! the Project's next turn, like a Work Session report. Asking does not end the asking turn, and
//! an ask is due until it is answered: a turn that ends with nothing else running then waits
//! instead of being woken as idle.
use super::*;
use crate::{messages::OperationScope, messages::wakes::WakeRequest};

/// At most this many asks in one Run.
const ASKS_PER_RUN: i64 = 3;

pub(super) fn untrusted(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn digest(value: &impl serde::Serialize) -> Result<String> {
    use sha2::{Digest, Sha256};
    Ok(format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(value)?)
    ))
}

pub(super) fn message_text(text: &str) -> Result<&str> {
    let text = text.trim();
    if text.is_empty() || text.encode_utf16().count() > MAX_MESSAGE_UTF16 || text.contains('\0') {
        return Err(invalid(
            "message text must contain 1–8,000 UTF-16 units without a NUL",
        ));
    }
    Ok(text)
}

/// The Project whose Session a turn runs in, whatever its kind: such a turn reaches no other
/// Tag.
pub(crate) async fn project_session_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    session_id: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT project_id FROM supertag_v2_project_sessions WHERE tag_id=$1 AND session_id=$2",
    )
    .bind(tag_id)
    .bind(session_id)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Whether the Project asked its Tag something the inbox Session has not answered yet.
pub(crate) async fn waiting_in(tx: &mut Transaction<'_, Any>, project_id: &str) -> Result<bool> {
    let open: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_project_asks
         WHERE project_id=$1 AND answered_at_ms IS NULL",
    )
    .bind(project_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(open > 0)
}

/// The asks in the Project's conversation from `from_seq` on, in seq order.
pub(super) async fn asks_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    from_seq: i64,
    limit: i64,
) -> Result<Vec<AnyRow>> {
    Ok(sqlx::query(
        "SELECT m.* FROM supertag_v2_project_asks k
         JOIN supertag_v2_messages m ON m.message_id=k.message_id
         WHERE m.conversation_id=$1 AND m.seq>=$2 ORDER BY m.seq LIMIT $3",
    )
    .bind(conversation_id)
    .bind(from_seq)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?)
}

/// One rendered ask, as the inbox turn sees it, with how to answer it.
pub(super) fn entry(project_id: &str, row: &AnyRow) -> Result<String> {
    let id: String = row.try_get("message_id")?;
    let text: String = row.try_get("text")?;
    let project = serde_json::to_string(project_id)?
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(format!(
        "<project-message project={project} id=\"{id}\" via=\"ask_tag\">\n{}\n</project-message>\nThis Tag's Project {project} asked this and waits for the answer: answer it with send_message, project {project} and replyTo \"{id}\". The answer runs as the Project's next turn.\n",
        untrusted(&text)
    ))
}

/// The inbox Session's answer to a Project, as a Mailbox entry: it names the Project and no
/// recipient Tag.
async fn answer_message_in(tx: &mut Transaction<'_, Any>, message_id: &str) -> Result<TagMessage> {
    let row = sqlx::query(
        "SELECT m.*,
                (SELECT k.answer_run_id FROM supertag_v2_project_asks k
                 WHERE k.answer_message_id=m.message_id LIMIT 1) AS answer_run_id
         FROM supertag_v2_messages m WHERE m.message_id=$1",
    )
    .bind(message_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| StoreError::NotFound("message was not found".into()))?;
    let run_id: Option<String> = row.try_get("answer_run_id")?;
    let state = match &run_id {
        Some(run) => {
            let state: i64 =
                sqlx::query_scalar("SELECT state FROM supertag_v2_runs WHERE run_id=$1")
                    .bind(run)
                    .fetch_one(&mut **tx)
                    .await?;
            match RunState::try_from(state as i32) {
                Ok(RunState::Succeeded) => TagMessageState::Handled,
                Ok(RunState::Failed | RunState::Cancelled) => TagMessageState::Failed,
                _ => TagMessageState::Pending,
            }
        }
        None => TagMessageState::Pending,
    };
    Ok(TagMessage {
        message_id: row.try_get("message_id")?,
        sender_tag_id: row.try_get("sender_id")?,
        recipient_tag_id: String::new(),
        source_run_id: row
            .try_get::<Option<String>, _>("source_run_id")?
            .unwrap_or_default(),
        workstream_post_id: None,
        project_id: row.try_get("project_id")?,
        text: row.try_get("text")?,
        hops: row.try_get::<i64, _>("hops")? as u32,
        run_id,
        state: state as i32,
        created_at_ms: row.try_get("created_at_ms")?,
        origin: TagMessageOrigin::Direct as i32,
        review: None,
        kind: 0,
    })
}

impl Store {
    /// `ask_tag`: a Project's turn asks its own Tag's inbox Session. The turn goes on.
    pub async fn ask_attempt_tag(
        &self,
        authority: &AttemptAccess,
        input: &AskAttemptTagRequest,
    ) -> Result<AskTagResponse> {
        let _wake = self.hint_after_commit();
        let host = authority.host();
        let attempt = authority.lease();
        name("operation ID", &input.operation_id)?;
        let text = message_text(&input.text)?;
        let digest = digest(&("ask_tag", text))?;
        let (mut tx, _) = self.write().await?;
        let now = self.execution_now_ms();
        let row = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        if row.try_get::<i64, _>("state")? != RunState::Running as i64 || !lease_is_live(&row, now)?
        {
            return Err(StoreError::FailedPrecondition(
                "asking the Tag requires a live running Attempt".into(),
            ));
        }
        let run = crate::store::run_row(&row)?;
        // Every turn of a Project's owner Session may ask its Tag.
        let project = crate::projects::owner_session_project_in(&mut tx, &run)
            .await?
            .ok_or(StoreError::PermissionDenied)?;
        if let Some((prior, message_id)) = messages::operation_in(
            &mut tx,
            OperationScope::Mailbox,
            &run.run_id,
            &input.operation_id,
        )
        .await?
        {
            if prior != digest {
                return Err(StoreError::Conflict(
                    "message operation used different content".into(),
                ));
            }
            tx.rollback().await?;
            return Ok(AskTagResponse {
                message_id,
                duplicate: true,
                wake_deferred: String::new(),
            });
        }
        let asked: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_asks WHERE run_id=$1")
                .bind(&run.run_id)
                .fetch_one(&mut *tx)
                .await?;
        if asked >= ASKS_PER_RUN {
            return Err(StoreError::FailedPrecondition(
                "this Run already asked its Tag three times; finish the turn and wait for the answer"
                    .into(),
            ));
        }
        let conversation =
            messages::project_conversation_in(&mut tx, &run.tag_id, &project, now).await?;
        let stored = messages::insert_message_in(
            &mut tx,
            &messages::NewMessage {
                conversation_id: &conversation,
                sender: Member::Tag(&run.tag_id),
                text,
                hops: 0,
                source_run_id: Some(&run.run_id),
                origin_run_id: Some(&run.run_id),
                project_id: Some(&project),
                run_id: None,
                effect_digest: None,
                addressees: &[],
                now,
            },
        )
        .await?;
        sqlx::query(
            "INSERT INTO supertag_v2_project_asks (message_id,project_id,run_id,asked_at_ms)
             VALUES ($1,$2,$3,$4)",
        )
        .bind(&stored.message_id)
        .bind(&project)
        .bind(&run.run_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        messages::record_operation_in(
            &mut tx,
            OperationScope::Mailbox,
            &run.run_id,
            &input.operation_id,
            &digest,
            &stored.message_id,
        )
        .await?;
        // The limits of the Tag's home Team, as for the messages its inbox Session sends, when
        // it has one.
        let team = crate::tags::home_team_in(&mut tx, &run.tag_id).await?;
        let team = team.as_deref();
        let outcome = wakes::wake_in(
            &mut tx,
            &WakeRequest {
                tag_id: &run.tag_id,
                conversation_id: &conversation,
                sender_tag_id: &run.tag_id,
                seq: stored.seq,
                hops: 0,
                origin_run_id: Some(&run.run_id),
                project_id: Some(&project),
                team_id: team,
                now,
            },
        )
        .await?;
        sweep_in(&mut tx, now).await?;
        tx.commit().await?;
        Ok(AskTagResponse {
            message_id: stored.message_id,
            duplicate: false,
            wake_deferred: outcome.deferred.unwrap_or_default(),
        })
    }

    /// `send_message` with `project`: an inbox turn answers one of its Tag's Projects that
    /// asked it. The answer settles one open ask of that Project and runs as its next turn.
    pub(super) async fn answer_attempt_project(
        &self,
        authority: &AttemptAccess,
        input: &SendAttemptTagMessageRequest,
    ) -> Result<SendTagMessageResponse> {
        let _wake = self.hint_after_commit();
        let host = authority.host();
        let attempt = authority.lease();
        name("operation ID", &input.operation_id)?;
        name("Project ID", &input.recipient_project_id)?;
        if input.review.is_some() {
            return Err(invalid(
                "a commit review goes to a Tag; an answer to a Project takes only text",
            ));
        }
        let text = message_text(&input.text)?;
        let project_id = input.recipient_project_id.as_str();
        let digest = if input.reply_to.is_empty() {
            // Preserve receipts for inbox turns that sent an answer before the upgrade.
            digest(&("project", project_id, text))?
        } else {
            name("replyTo message ID", &input.reply_to)?;
            digest(&("project", project_id, text, &input.reply_to))?
        };
        let (mut tx, _) = self.write().await?;
        let now = self.execution_now_ms();
        let row = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        if row.try_get::<i64, _>("state")? != RunState::Running as i64 || !lease_is_live(&row, now)?
        {
            return Err(StoreError::FailedPrecondition(
                "direct messaging requires a live running Attempt".into(),
            ));
        }
        let run = crate::store::run_row(&row)?;
        // Only the Tag's inbox Session answers its Projects.
        if !private_session(&run.session_id)
            || crate::work_sessions::run_kind_in(&mut tx, &run.run_id)
                .await?
                .is_some()
        {
            return Err(StoreError::PermissionDenied);
        }
        if let Some((prior, message_id)) = messages::operation_in(
            &mut tx,
            OperationScope::Mailbox,
            &run.run_id,
            &input.operation_id,
        )
        .await?
        {
            if prior != digest {
                return Err(StoreError::Conflict(
                    "message operation used different content".into(),
                ));
            }
            let message = answer_message_in(&mut tx, &message_id).await?;
            tx.rollback().await?;
            return Ok(SendTagMessageResponse {
                message: Some(message),
                duplicate: true,
                approval: None,
                review: None,
                wake_deferred: String::new(),
            });
        }
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner_tag_id FROM supertag_v2_projects WHERE project_id=$1")
                .bind(project_id)
                .fetch_optional(&mut *tx)
                .await?;
        if owner.as_deref() != Some(run.tag_id.as_str()) {
            return Err(StoreError::NotFound(format!(
                "this Tag owns no Project {project_id}"
            )));
        }
        let asks: Vec<String> = sqlx::query_scalar(
            "SELECT message_id FROM supertag_v2_project_asks
             WHERE project_id=$1 AND answered_at_ms IS NULL AND ($2='' OR message_id=$2) LIMIT 2",
        )
        .bind(project_id)
        .bind(&input.reply_to)
        .fetch_all(&mut *tx)
        .await?;
        let ask = match asks.as_slice() {
            [id] => id,
            [] => {
                return Err(StoreError::FailedPrecondition(format!(
                    "Project {project_id} has no matching unanswered question"
                )));
            }
            _ => {
                return Err(StoreError::FailedPrecondition(format!(
                    "Project {project_id} has several unanswered questions. Set replyTo to the message ID of the one you are answering."
                )));
            }
        };
        let conversation =
            messages::project_conversation_in(&mut tx, &run.tag_id, project_id, now).await?;
        let stored = messages::insert_message_in(
            &mut tx,
            &messages::NewMessage {
                conversation_id: &conversation,
                sender: Member::Tag(&run.tag_id),
                text,
                hops: 0,
                source_run_id: Some(&run.run_id),
                origin_run_id: Some(&run.run_id),
                project_id: Some(project_id),
                run_id: None,
                effect_digest: None,
                addressees: &[],
                now,
            },
        )
        .await?;
        let turn = crate::projects::answer_turn_in(
            &mut tx,
            project_id,
            ask,
            &stored.message_id,
            text,
            now,
        )
        .await?;
        let changed = sqlx::query(
            "UPDATE supertag_v2_project_asks SET answer_message_id=$1,answer_run_id=$2,
                answered_at_ms=$3
             WHERE project_id=$4 AND message_id=$5 AND answered_at_ms IS NULL",
        )
        .bind(&stored.message_id)
        .bind(&turn)
        .bind(now)
        .bind(project_id)
        .bind(ask)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(StoreError::Conflict(
                "Project question already answered".into(),
            ));
        }
        messages::record_operation_in(
            &mut tx,
            OperationScope::Mailbox,
            &run.run_id,
            &input.operation_id,
            &digest,
            &stored.message_id,
        )
        .await?;
        let message = answer_message_in(&mut tx, &stored.message_id).await?;
        tx.commit().await?;
        Ok(SendTagMessageResponse {
            message: Some(message),
            duplicate: false,
            approval: None,
            review: None,
            wake_deferred: String::new(),
        })
    }
}
