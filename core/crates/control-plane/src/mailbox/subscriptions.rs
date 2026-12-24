//! A running turn receives its Tag's direct messages as they are accepted, without waiting for
//! the inbox turn they wake, and says which it has.
//!
//! The stream is at least once and resumable: it sends what the Tag was sent and has not been
//! given (`supertag_messaging::deliveries`), and only [`Store::acknowledge_messages`] or a turn
//! that is given a message ends that. An acknowledged message starts no turn of its own: its
//! wake, or the turn its reply would start in this Session, is taken back in the transaction that
//! acknowledges it. A subscriber that vanishes changes nothing, and the inbox turn still delivers.
//!
//! Every second, and before each message, the stream resolves its Attempt credential again. It
//! ends when the Attempt ends, its lease lapses, or its host is revoked, whichever process serves
//! it, since what grants the authority is only the lease the Control Plane renewed.
use std::{pin::Pin, time::Duration};

use tokio_stream::Stream;

use super::*;
use crate::store::AttemptCall;

/// The most messages in one response. Each is at most 8,000 UTF-16 units of text.
const PAGE: i64 = 16;
/// How often an open stream checks its authority, and reads whatever the bus did not announce.
const CHECK: Duration = Duration::from_secs(1);
/// The most time between responses.
const HEARTBEAT: Duration = Duration::from_secs(15);

pub type Messages =
    Pin<Box<dyn Stream<Item = std::result::Result<SubscribeMessagesResponse, Status>> + Send>>;

impl Store {
    /// Streams the direct messages waiting for the Tag of the Attempt `credential` names, by the
    /// SHA-256 of its secret; see `AttemptMessaging.Subscribe`.
    pub async fn subscribe_messages(
        &self,
        credential: Vec<u8>,
        input: SubscribeMessagesRequest,
    ) -> std::result::Result<Messages, Status> {
        let mut after = i64::try_from(input.after_sequence)
            .map_err(|_| Status::invalid_argument("invalid message position"))?;
        // Listen before the first read, so nothing accepted between the two is missed.
        let (tag, mut page) = self.waiting_messages(&credential, after).await?;
        let mut feed = self
            .watch_feed(move |notice| {
                notice.change.kind == WatchKind::MailboxMessage as i32
                    && notice.change.tag_id == tag
            })
            .await?;
        let store = self.clone();
        let closing = self.live.closing.clone();
        Ok(Box::pin(async_stream::try_stream! {
            let mut opened = false;
            let mut last = tokio::time::Instant::now();
            loop {
                let more = page.through > after;
                after = after.max(page.through);
                if !opened || !page.messages.is_empty() || last.elapsed() >= HEARTBEAT {
                    opened = true;
                    last = tokio::time::Instant::now();
                    yield SubscribeMessagesResponse {
                        messages: std::mem::take(&mut page.messages),
                        through_sequence: after as u64,
                    };
                }
                if !more {
                    let draining = tokio::select! {
                        biased;
                        _ = closing.cancelled() => true,
                        _ = feed.next() => false,
                        _ = tokio::time::sleep(CHECK) => false,
                    };
                    if draining {
                        Err(Status::unavailable("the messaging service is draining"))?;
                    }
                }
                page = store.waiting_messages(&credential, after).await?.1;
            }
        }))
    }

    /// The Tag the credential acts for, and the next page of messages waiting for it.
    async fn waiting_messages(
        &self,
        credential: &[u8],
        after: i64,
    ) -> std::result::Result<(String, Waiting), Status> {
        let authority = self
            .resolve_attempt_credential(credential, AttemptCall::Data)
            .await?
            .ok_or_else(|| Status::unauthenticated("valid bearer credential required"))?;
        let mut tx = self.pool.begin().await.map_err(StoreError::from)?;
        let (tag, session) = self.mailbox_reader_in(&mut tx, &authority).await?;
        let mut waiting = Waiting {
            messages: Vec::new(),
            through: after,
        };
        for delivery in deliveries::undelivered_in(&mut tx, &tag, &session, after, PAGE)
            .await
            .map_err(StoreError::from)?
        {
            waiting.through = delivery.delivery_seq;
            let entry = deliveries::HistoryEntry {
                delivery,
                addressee: tag.clone(),
            };
            let message = tag_message_in(&mut tx, &entry).await?;
            // Only the inbox turn a review request is assigned to can record its verdict.
            if message.review.is_none() {
                waiting.messages.push(message);
            }
        }
        tx.commit().await.map_err(StoreError::from)?;
        Ok((tag, waiting))
    }

    /// Records that the Attempt's Tag has the messages; see `AttemptMessaging.Acknowledge`.
    pub async fn acknowledge_messages(
        &self,
        authority: &AttemptAccess,
        input: &AcknowledgeMessagesRequest,
    ) -> Result<AcknowledgeMessagesResponse> {
        let _wake = self.hint_after_commit();
        let (mut tx, _) = self.write().await?;
        let now = self.execution_now_ms();
        let (tag, session) = self.mailbox_reader_in(&mut tx, authority).await?;
        let acknowledged =
            deliveries::acknowledge_in(&mut tx, &tag, &input.message_ids, input.read, now).await?;
        let mut receipts = Vec::with_capacity(acknowledged.len());
        for message in &acknowledged {
            if message.delivered_now {
                if crate::commit_reviews::for_message_in(&mut tx, &message.message_id)
                    .await?
                    .is_some()
                {
                    return Err(StoreError::FailedPrecondition(
                        "a commit review request is handled by the inbox turn it starts".into(),
                    ));
                }
                take_back_in(&mut tx, &tag, &session, message, now).await?;
            }
            let receipt =
                deliveries::receipt_in(&mut tx, &message.conversation_id, message.seq, &tag)
                    .await?
                    .unwrap_or_default();
            receipts.push(MessageReceipt {
                message_id: message.message_id.clone(),
                delivered_at_ms: receipt.delivered_at_ms.unwrap_or_default(),
                read_at_ms: receipt.read_at_ms,
                delivered_now: message.delivered_now,
            });
        }
        supertag_protocol::crash_point("control-plane.message-acknowledge", "before-commit");
        tx.commit().await?;
        Ok(AcknowledgeMessagesResponse { receipts })
    }

    /// A direct message the Attempt's Tag sent or was sent; see `AttemptMessaging.GetMessage`.
    pub async fn attempt_message(
        &self,
        authority: &AttemptAccess,
        input: &GetTagMessageRequest,
    ) -> Result<TagMessage> {
        name("message ID", &input.message_id)?;
        let mut tx = self.pool.begin().await?;
        let (tag, _) = self.mailbox_reader_in(&mut tx, authority).await?;
        let entry = deliveries::entry_in(&mut tx, &input.message_id)
            .await?
            .filter(|entry| {
                entry.delivery.conversation_kind == ConversationKind::Direct
                    && (entry.addressee == tag || entry.delivery.message.sender_id == tag)
            })
            .ok_or_else(|| StoreError::NotFound("message was not found".into()))?;
        let message = tag_message_in(&mut tx, &entry).await?;
        tx.commit().await?;
        Ok(message)
    }
}

struct Waiting {
    messages: Vec<TagMessage>,
    /// The number of the last message read, sent or skipped.
    through: i64,
}

/// Takes back what would have delivered a message its Tag acknowledged: the queued turn its reply
/// started in this Session, or the wake that waits for it when nothing else in the conversation
/// does.
async fn take_back_in(
    tx: &mut Transaction<'_, Any>,
    tag: &str,
    session: &str,
    message: &deliveries::Acknowledged,
    now: i64,
) -> Result<()> {
    if let Some(run) = messages::asks::answer_run_in(tx, &message.message_id).await? {
        let asked: Option<String> =
            sqlx::query_scalar("SELECT session_id FROM supertag_v2_runs WHERE run_id=$1")
                .bind(&run)
                .fetch_optional(&mut **tx)
                .await?;
        if asked.as_deref() != Some(session) {
            return Err(StoreError::FailedPrecondition(
                "this reply runs as the next turn of the Session that asked".into(),
            ));
        }
        return withdraw_in(tx, &run).await;
    }
    let me = Member::Tag(tag);
    let next = deliveries::first_waiting_in(tx, &message.conversation_id, tag).await?;
    let position = next.map_or(message.seq, |next| next - 1);
    if messages::member_in(tx, &message.conversation_id, me)
        .await?
        .is_some()
    {
        messages::advance_in(tx, &message.conversation_id, me, None, Some(position), now).await?;
    }
    if next.is_some() {
        return Ok(());
    }
    let wake: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT input_id,admitted_run_id FROM supertag_v2_session_inputs
         WHERE tag_id=$1 AND conversation_id=$2 AND run_id IS NULL",
    )
    .bind(tag)
    .bind(&message.conversation_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((input_id, reserved)) = wake else {
        return Ok(());
    };
    if let Some(run) = &reserved {
        let state: i64 = sqlx::query_scalar("SELECT state FROM supertag_v2_runs WHERE run_id=$1")
            .bind(run)
            .fetch_one(&mut **tx)
            .await?;
        // A claimed inbox turn is about to start and says there is nothing left.
        if state != RunState::Queued as i64 {
            return Ok(());
        }
    }
    sqlx::query("DELETE FROM supertag_v2_session_inputs WHERE input_id=$1")
        .bind(&input_id)
        .execute(&mut **tx)
        .await?;
    if let Some(run) = &reserved {
        let others: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM supertag_v2_session_inputs
             WHERE admitted_run_id=$1",
        )
        .bind(run)
        .fetch_one(&mut **tx)
        .await?;
        if others == 0 {
            withdraw_in(tx, run).await?;
        }
    }
    Ok(())
}

/// Cancels a queued turn whose message was taken elsewhere. Nobody asked for the turn and nobody
/// waits for it, so it is quiet.
async fn withdraw_in(tx: &mut Transaction<'_, Any>, run_id: &str) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_runs SET state=$1,quiet=1 WHERE run_id=$2 AND state=$3")
        .bind(RunState::Cancelled as i64)
        .bind(run_id)
        .bind(RunState::Queued as i64)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[tonic::async_trait]
impl attempt_messaging_server::AttemptMessaging for ControlPlane {
    type SubscribeStream = Messages;

    async fn subscribe(
        &self,
        request: Request<SubscribeMessagesRequest>,
    ) -> std::result::Result<Response<Messages>, Status> {
        let credential = self.attempt_digest(&request)?;
        Ok(Response::new(
            self.store
                .subscribe_messages(credential, request.into_inner())
                .await?,
        ))
    }

    async fn acknowledge(
        &self,
        request: Request<AcknowledgeMessagesRequest>,
    ) -> std::result::Result<Response<AcknowledgeMessagesResponse>, Status> {
        let authority = self.attempt(&request).await?;
        Ok(Response::new(
            self.store
                .acknowledge_messages(&authority, request.get_ref())
                .await?,
        ))
    }

    async fn get_message(
        &self,
        request: Request<GetTagMessageRequest>,
    ) -> std::result::Result<Response<TagMessage>, Status> {
        let authority = self.attempt(&request).await?;
        Ok(Response::new(
            self.store
                .attempt_message(&authority, request.get_ref())
                .await?,
        ))
    }
}
