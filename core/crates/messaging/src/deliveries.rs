//! Who has a message. Each recipient of a Tag's message has one delivery, numbered in the order
//! the recipient was sent them (`delivery_seq`), and it moves through three states, each a time:
//!
//! - **accepted** when the message is stored (the message's `created_at_ms`);
//! - **delivered** once a turn of the recipient was given it, or the recipient acknowledged
//!   that it has it;
//! - **read** once the recipient says so, or the turn that was given it succeeded.
//!
//! A state is set once and never cleared, so acknowledging twice changes nothing, and none of them
//! says that anything the message asks for was done.
//!
//! A subscription is a position in that numbering. What a recipient has not acknowledged is what
//! is not delivered, on the row itself, so a subscriber that comes back without its position
//! starts from the oldest message it never acknowledged.
use sqlx::{Any, Row, Transaction, any::AnyRow};

use crate::{ConversationKind, Error, MessageRow, NewMessage, Result, message_row, name};

/// The most messages one acknowledgement names.
pub const MAX_ACKNOWLEDGED: usize = 64;

/// One recipient's delivery of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub delivery_seq: i64,
    /// Without its addressees.
    pub message: MessageRow,
    pub conversation_kind: ConversationKind,
    pub delivered_at_ms: Option<i64>,
    pub read_at_ms: Option<i64>,
}

/// When a recipient's delivery of a message was made and read, and its number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    pub delivery_seq: i64,
    pub delivered_at_ms: Option<i64>,
    pub read_at_ms: Option<i64>,
}

/// A message an acknowledgement named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acknowledged {
    pub message_id: String,
    pub conversation_id: String,
    pub seq: i64,
    /// False when it was delivered before.
    pub delivered_now: bool,
}

/// Accepts a message for one recipient, as the next of its deliveries.
pub(crate) async fn accept_in(
    tx: &mut Transaction<'_, Any>,
    message: &NewMessage<'_>,
    seq: i64,
    addressee: &str,
    sender: &str,
) -> Result<()> {
    // Its own writers wait on this row until they commit, so a recipient never sees a delivery
    // numbered below one it was already sent.
    let delivery_seq: i64 = sqlx::query_scalar(
        "INSERT INTO supertag_v2_message_inboxes (tag_id,next_seq) VALUES ($1,2)
         ON CONFLICT(tag_id) DO UPDATE SET next_seq=supertag_v2_message_inboxes.next_seq+1
         RETURNING next_seq-1",
    )
    .bind(addressee)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO supertag_v2_message_addressees
            (conversation_id,seq,tag_id,sender_tag_id,created_at_ms,delivery_seq)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(message.conversation_id)
    .bind(seq)
    .bind(addressee)
    .bind(sender)
    .bind(message.now)
    .bind(delivery_seq)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn delivery_row(row: &AnyRow) -> Result<Delivery> {
    Ok(Delivery {
        delivery_seq: row.try_get("delivery_seq")?,
        message: message_row(row)?,
        conversation_kind: ConversationKind::from_stored(row.try_get("conversation_kind")?)?,
        delivered_at_ms: row.try_get("delivered_at_ms")?,
        read_at_ms: row.try_get("read_at_ms")?,
    })
}

/// The direct messages `tag_id` has not been given, after `after`, oldest first. A reply that
/// waits to run as the next turn of another Session of the Tag than `session_id` is that
/// Session's and is left out.
pub async fn undelivered_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    session_id: &str,
    after: i64,
    limit: i64,
) -> Result<Vec<Delivery>> {
    sqlx::query(
        "SELECT m.*,a.delivery_seq,a.delivered_at_ms,a.read_at_ms,c.kind AS conversation_kind
         FROM supertag_v2_message_addressees a
         JOIN supertag_v2_messages m ON m.conversation_id=a.conversation_id AND m.seq=a.seq
         JOIN supertag_v2_conversations c ON c.conversation_id=a.conversation_id AND c.kind=1
         WHERE a.tag_id=$1 AND a.delivered_at_ms IS NULL AND a.delivery_seq>$2
           AND NOT EXISTS (SELECT 1 FROM supertag_v2_message_asks k
             WHERE k.answer_message_id=m.message_id AND k.answer_run_id IS NOT NULL
               AND k.session_id<>$3)
         ORDER BY a.delivery_seq LIMIT $4",
    )
    .bind(tag_id)
    .bind(after)
    .bind(session_id)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?
    .iter()
    .map(delivery_row)
    .collect()
}

/// Records that `tag_id` has the messages it names, and, with `read`, that it read them. Every
/// one must have been sent to it; naming any other message changes nothing, and does not say
/// whether that message exists. Acknowledging again changes nothing.
pub async fn acknowledge_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    message_ids: &[String],
    read: bool,
    now: i64,
) -> Result<Vec<Acknowledged>> {
    if message_ids.is_empty() || message_ids.len() > MAX_ACKNOWLEDGED {
        return Err(crate::invalid(format!(
            "acknowledge between 1 and {MAX_ACKNOWLEDGED} messages"
        )));
    }
    let mut acknowledged: Vec<Acknowledged> = Vec::with_capacity(message_ids.len());
    for message_id in message_ids {
        name("message ID", message_id)?;
        if acknowledged
            .iter()
            .any(|seen| seen.message_id == *message_id)
        {
            continue;
        }
        let row = sqlx::query(
            "SELECT a.conversation_id,a.seq,a.delivered_at_ms FROM supertag_v2_messages m
             JOIN supertag_v2_message_addressees a
               ON a.conversation_id=m.conversation_id AND a.seq=m.seq AND a.tag_id=$2
             WHERE m.message_id=$1",
        )
        .bind(message_id)
        .bind(tag_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| Error::NotFound("this Tag was sent no such message".into()))?;
        acknowledged.push(Acknowledged {
            message_id: message_id.clone(),
            conversation_id: row.try_get("conversation_id")?,
            seq: row.try_get("seq")?,
            delivered_now: row.try_get::<Option<i64>, _>("delivered_at_ms")?.is_none(),
        });
    }
    for message in &acknowledged {
        delivered_in(tx, &message.conversation_id, tag_id, message.seq, now).await?;
        if read {
            let only = (message.seq, message.seq);
            read_in(tx, &message.conversation_id, tag_id, only, now).await?;
        }
    }
    Ok(acknowledged)
}

/// Records that `tag_id` was given the message sent to it at `seq` of the conversation. A time
/// already set is kept.
pub async fn delivered_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    tag_id: &str,
    seq: i64,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE supertag_v2_message_addressees SET delivered_at_ms=$1
         WHERE conversation_id=$2 AND tag_id=$3 AND seq=$4 AND delivered_at_ms IS NULL",
    )
    .bind(now)
    .bind(conversation_id)
    .bind(tag_id)
    .bind(seq)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Records that `tag_id` was shown every post sent to it in the channel through `last`.
pub async fn shown_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    tag_id: &str,
    last: i64,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE supertag_v2_message_addressees SET delivered_at_ms=$1
         WHERE conversation_id=$2 AND tag_id=$3 AND seq<=$4 AND delivered_at_ms IS NULL",
    )
    .bind(now)
    .bind(conversation_id)
    .bind(tag_id)
    .bind(last)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Records that `tag_id` read what it was given of the messages sent to it at `first..=last` of
/// the conversation. A message it was not given stays unread.
pub async fn read_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    tag_id: &str,
    (first, last): (i64, i64),
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE supertag_v2_message_addressees SET read_at_ms=$1
         WHERE conversation_id=$2 AND tag_id=$3 AND seq BETWEEN $4 AND $5
           AND delivered_at_ms IS NOT NULL AND read_at_ms IS NULL",
    )
    .bind(now)
    .bind(conversation_id)
    .bind(tag_id)
    .bind(first)
    .bind(last)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The first message sent to `tag_id` in the conversation that it has not been given, if any.
/// A reply that returned to the Session that asked for it is not waiting here.
pub async fn first_waiting_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    tag_id: &str,
) -> Result<Option<i64>> {
    Ok(waiting_in(tx, conversation_id, tag_id, 0, 1)
        .await?
        .first()
        .map(|message| message.seq))
}

/// The messages sent to `tag_id` in the conversation from `from_seq` on that it has not been
/// given, in seq order.
pub async fn waiting_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    tag_id: &str,
    from_seq: i64,
    limit: i64,
) -> Result<Vec<MessageRow>> {
    sqlx::query(
        "SELECT m.* FROM supertag_v2_message_addressees a
         JOIN supertag_v2_messages m ON m.conversation_id=a.conversation_id AND m.seq=a.seq
         WHERE a.conversation_id=$1 AND a.tag_id=$2 AND a.seq>=$3 AND a.delivered_at_ms IS NULL
           AND NOT EXISTS (SELECT 1 FROM supertag_v2_message_asks k
             WHERE k.answer_message_id=m.message_id AND k.answer_run_id IS NOT NULL)
         ORDER BY a.seq LIMIT $4",
    )
    .bind(conversation_id)
    .bind(tag_id)
    .bind(from_seq)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?
    .iter()
    .map(message_row)
    .collect()
}

/// The recipient's receipt for a message, if it was sent to it.
pub async fn receipt_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    seq: i64,
    tag_id: &str,
) -> Result<Option<Receipt>> {
    sqlx::query(
        "SELECT delivery_seq,delivered_at_ms,read_at_ms FROM supertag_v2_message_addressees
         WHERE conversation_id=$1 AND seq=$2 AND tag_id=$3",
    )
    .bind(conversation_id)
    .bind(seq)
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?
    .map(|row| {
        Ok(Receipt {
            delivery_seq: row.try_get("delivery_seq")?,
            delivered_at_ms: row.try_get("delivered_at_ms")?,
            read_at_ms: row.try_get("read_at_ms")?,
        })
    })
    .transpose()
}

/// Where a page of a Tag's messages ended: the last entry's time, conversation, seq and recipient.
pub type HistoryPosition = (i64, String, i64, String);

/// One recipient's entry of a message in a Tag's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub delivery: Delivery,
    pub addressee: String,
}

/// The messages a Tag sent or was sent, newest first, after `before`. A post addressed to three
/// Tags is three entries.
pub async fn history_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    before: &HistoryPosition,
    limit: i64,
) -> Result<Vec<HistoryEntry>> {
    // Each side reads its own index; a Tag is never both sender and addressee of one entry.
    let side = |column: &str| {
        format!(
            "SELECT m.*,a.tag_id AS addressee,a.delivery_seq,a.delivered_at_ms,a.read_at_ms,
                    c.kind AS conversation_kind
             FROM supertag_v2_message_addressees a
             JOIN supertag_v2_messages m ON m.conversation_id=a.conversation_id AND m.seq=a.seq
             JOIN supertag_v2_conversations c ON c.conversation_id=a.conversation_id
             WHERE a.{column}=$1 AND c.kind IN (1,2)
               AND (a.created_at_ms<$2 OR (a.created_at_ms=$2 AND (a.conversation_id<$3
                 OR (a.conversation_id=$3 AND (a.seq<$4 OR (a.seq=$4 AND a.tag_id<$5))))))"
        )
    };
    sqlx::query(&format!(
        "SELECT * FROM ({} UNION ALL {}) entries
         ORDER BY created_at_ms DESC,conversation_id DESC,seq DESC,addressee DESC LIMIT $6",
        side("tag_id"),
        side("sender_tag_id")
    ))
    .bind(tag_id)
    .bind(before.0)
    .bind(&before.1)
    .bind(before.2)
    .bind(&before.3)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?
    .iter()
    .map(history_entry)
    .collect()
}

/// A message by its ID, with the recipient first in name order.
pub async fn entry_in(
    tx: &mut Transaction<'_, Any>,
    message_id: &str,
) -> Result<Option<HistoryEntry>> {
    sqlx::query(
        "SELECT m.*,a.tag_id AS addressee,a.delivery_seq,a.delivered_at_ms,a.read_at_ms,
                c.kind AS conversation_kind
         FROM supertag_v2_messages m
         JOIN supertag_v2_message_addressees a ON a.conversation_id=m.conversation_id AND a.seq=m.seq
         JOIN supertag_v2_conversations c ON c.conversation_id=m.conversation_id
         WHERE m.message_id=$1 ORDER BY a.tag_id LIMIT 1",
    )
    .bind(message_id)
    .fetch_optional(&mut **tx)
    .await?
    .as_ref()
    .map(history_entry)
    .transpose()
}

fn history_entry(row: &AnyRow) -> Result<HistoryEntry> {
    Ok(HistoryEntry {
        delivery: delivery_row(row)?,
        addressee: row.try_get("addressee")?,
    })
}
