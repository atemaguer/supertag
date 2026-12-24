//! The artifacts a message refers to. A reference is an artifact's ID: its files stay where they
//! were captured, and whether a reader may open one is decided when it does, from the messages
//! that reader was sent ([`shared_with_in`]).
use sqlx::{Any, Transaction};

use crate::{Result, invalid, name};

/// The most artifacts one message refers to.
pub const MAX_PER_MESSAGE: usize = 8;

/// Checks and orders the references of a message: each once, as they were named.
pub fn normalize(artifact_ids: &[String]) -> Result<Vec<String>> {
    if artifact_ids.len() > MAX_PER_MESSAGE {
        return Err(invalid(format!(
            "a message refers to at most {MAX_PER_MESSAGE} artifacts"
        )));
    }
    let mut seen: Vec<String> = Vec::with_capacity(artifact_ids.len());
    for id in artifact_ids {
        name("artifact ID", id)?;
        if !seen.contains(id) {
            seen.push(id.clone());
        }
    }
    Ok(seen)
}

/// Records what a message refers to, in the transaction that stores it.
pub async fn attach_in(
    tx: &mut Transaction<'_, Any>,
    message_id: &str,
    artifact_ids: &[String],
) -> Result<()> {
    for (position, artifact_id) in artifact_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO supertag_v2_message_artifacts (message_id,position,artifact_id)
             VALUES ($1,$2,$3)",
        )
        .bind(message_id)
        .bind(position as i64)
        .bind(artifact_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// The artifacts a message refers to, in order.
pub async fn of_in(tx: &mut Transaction<'_, Any>, message_id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT artifact_id FROM supertag_v2_message_artifacts
         WHERE message_id=$1 ORDER BY position",
    )
    .bind(message_id)
    .fetch_all(&mut **tx)
    .await?)
}

/// The Tags that sent `tag_id` a direct message referring to the artifact.
pub async fn shared_with_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    artifact_id: &str,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT a.sender_tag_id FROM supertag_v2_message_artifacts r
         JOIN supertag_v2_messages m ON m.message_id=r.message_id
         JOIN supertag_v2_conversations c ON c.conversation_id=m.conversation_id AND c.kind=1
         JOIN supertag_v2_message_addressees a
           ON a.conversation_id=m.conversation_id AND a.seq=m.seq AND a.tag_id=$1
         WHERE r.artifact_id=$2 ORDER BY 1",
    )
    .bind(tag_id)
    .bind(artifact_id)
    .fetch_all(&mut **tx)
    .await?)
}
