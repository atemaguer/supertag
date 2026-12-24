//! Which Session waits for the reply to a message, so the reply can return to it. Each ask is
//! answered at most once.
use sqlx::{Any, Row, Transaction};

use crate::{Result, invalid};

/// A message whose sender waits for the reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub message_id: String,
    pub session_id: String,
    /// The Run that sent it.
    pub run_id: String,
}

/// Records that `run_id`'s Session sent the message and may get its reply.
pub async fn record_in(
    tx: &mut Transaction<'_, Any>,
    message_id: &str,
    tag_id: &str,
    session_id: &str,
    run_id: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO supertag_v2_message_asks (message_id,tag_id,session_id,run_id,asked_at_ms)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(message_id)
    .bind(tag_id)
    .bind(session_id)
    .bind(run_id)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The open ask that `caller`'s message to `to` answers when it names `reply_to`. None when the
/// named message waits for no reply the caller can give: its sender did not ask, came from
/// another Tag than `to`, or is answered. A message `caller` did not receive directly is
/// refused, whether or not it exists.
pub async fn open_in(
    tx: &mut Transaction<'_, Any>,
    caller: &str,
    to: &str,
    reply_to: &str,
) -> Result<Option<Ask>> {
    let row = sqlx::query(
        "SELECT m.sender_id,k.session_id,k.run_id,k.answered_at_ms
         FROM supertag_v2_messages m
         JOIN supertag_v2_conversations c ON c.conversation_id=m.conversation_id AND c.kind=1
         JOIN supertag_v2_message_addressees a
           ON a.conversation_id=m.conversation_id AND a.seq=m.seq AND a.tag_id=$2
         LEFT JOIN supertag_v2_message_asks k ON k.message_id=m.message_id
         WHERE m.message_id=$1 AND m.sender_kind=1",
    )
    .bind(reply_to)
    .bind(caller)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| invalid("replyTo names no direct message this Tag received"))?;
    let session: Option<String> = row.try_get("session_id")?;
    let (Some(session_id), None) = (session, row.try_get::<Option<i64>, _>("answered_at_ms")?)
    else {
        return Ok(None);
    };
    if row.try_get::<String, _>("sender_id")? != to {
        return Ok(None);
    }
    Ok(Some(Ask {
        message_id: reply_to.to_owned(),
        session_id,
        run_id: row.try_get("run_id")?,
    }))
}

/// Records the reply to a message and the Run it starts in the Session that asked.
pub async fn answer_in(
    tx: &mut Transaction<'_, Any>,
    message_id: &str,
    reply_id: &str,
    run_id: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE supertag_v2_message_asks SET answer_message_id=$1,answer_run_id=$2,answered_at_ms=$3
         WHERE message_id=$4 AND answered_at_ms IS NULL",
    )
    .bind(reply_id)
    .bind(run_id)
    .bind(now)
    .bind(message_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The Run a reply started in the Session that asked, if it returned to one.
pub async fn answer_run_in(
    tx: &mut Transaction<'_, Any>,
    reply_id: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT answer_run_id FROM supertag_v2_message_asks
         WHERE answer_message_id=$1 AND answer_run_id IS NOT NULL",
    )
    .bind(reply_id)
    .fetch_optional(&mut **tx)
    .await?)
}

/// The reply `run_id` runs, with its conversation, seq, and recipient.
pub async fn reply_run_by_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
) -> Result<Option<(String, i64, String)>> {
    Ok(sqlx::query_as(
        "SELECT m.conversation_id,m.seq,k.tag_id FROM supertag_v2_message_asks k
         JOIN supertag_v2_messages m ON m.message_id=k.answer_message_id
         WHERE k.answer_run_id=$1",
    )
    .bind(run_id)
    .fetch_optional(&mut **tx)
    .await?)
}
