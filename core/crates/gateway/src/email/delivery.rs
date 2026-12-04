//! Journaled delivery of the Tag's replies as plain-text email.
use super::{Connector, DELIVERY_TIMEOUT, message, threads::Thread};
use crate::delivery_journal::{
    Claim, Entry, Hold, Outcome, claim_call, settle_call, with_claim_lease,
};
use anyhow::{Result, ensure};
use lettre::{
    AsyncTransport as _, Message,
    message::{
        Mailbox,
        header::{ContentType, HeaderName, HeaderValue},
    },
};
use std::time::Duration;
use supertag_protocol::v2::{ClaimReplyRequest, Reply, ReplyState, SettleReplyRequest};
use tokio::time::Instant;
use uuid::Uuid;

/// How long after a temporary SMTP refusal the same reply is offered again.
const RETRY_INTERVAL: Duration = Duration::from_secs(60);
/// How long a reply the SMTP server keeps refusing for now is retried before it fails.
const RETRY_LIMIT: Duration = Duration::from_secs(3600);

/// A reply the SMTP server refused with a temporary (4xx) answer. Kept in memory: a restart
/// starts the hour again.
pub(super) struct Retry {
    pub(super) reply_id: String,
    pub(super) since: Instant,
    pub(super) next: Instant,
}

/// The last line of every message the mailbox sends.
pub(super) const FOOTER: &str =
    "Written by an AI agent (a SuperTag Tag) on behalf of the organization that runs this mailbox.";

impl Connector {
    pub(super) async fn advance_delivery(&self, owner: &str, hold: &Hold) -> Result<bool> {
        let entry = match self.journal.load()? {
            Some(entry) => entry,
            None => {
                let entry = Entry::Claim {
                    operation_id: Uuid::new_v4().to_string(),
                };
                self.journal.save(&entry)?;
                entry
            }
        };
        match entry {
            Entry::Claim { operation_id } => {
                let request = self.request(
                    ClaimReplyRequest {
                        operation_id: operation_id.clone(),
                        connector_lease_token: owner.into(),
                        wait_ms: hold.wait_ms(),
                    },
                    hold.deadline(),
                )?;
                let Some(claim) = claim_call(
                    self.control_plane.clone().claim_reply(request),
                    hold,
                    "claim email reply",
                )
                .await?
                else {
                    return Ok(false);
                };
                let claim = claim.into_inner();
                let Some(reply) = claim.reply else {
                    self.journal.clear()?;
                    return Ok(false);
                };
                ensure!(
                    !reply.reply_id.is_empty() && !claim.lease_token.is_empty(),
                    "invalid email reply claim"
                );
                if reply.state() != ReplyState::Claimed {
                    self.journal.clear()?;
                    return Ok(false);
                }
                let target = Claim {
                    reply_id: reply.reply_id.clone(),
                    lease_token: claim.lease_token,
                };
                supertag_protocol::crash_point("gateway.email-reply", "claimed");
                let result = with_claim_lease(
                    self.control_plane.clone(),
                    &self.gateway_token,
                    &self.account,
                    &target,
                    async {
                        let Some((message, receipt)) = self.prepare(&reply) else {
                            // Nothing can be sent, so nothing is uncertain.
                            self.journal.save(&Entry::Settle {
                                target: target.clone(),
                                outcome: Outcome::Failed,
                            })?;
                            return Ok(true);
                        };
                        // After a temporary refusal the claim is replayed, which keeps its
                        // lease alive, and the server is asked again once a minute.
                        if self.waiting(&reply.reply_id) {
                            return Ok(false);
                        }
                        let smtp = self.smtp()?;
                        // An unreachable server has received nothing. The journal still holds
                        // the claim, so the same reply is claimed and tried again.
                        if !smtp.test_connection().await.unwrap_or(false) {
                            self.log("the SMTP server is unreachable or refused the login");
                            return Ok(false);
                        }
                        // Persist the last pre-effect state. A restart in this state cannot
                        // prove that the server did not take the message, and must not send it
                        // again.
                        self.journal.save(&Entry::Sending {
                            target: target.clone(),
                        })?;
                        supertag_protocol::crash_point("gateway.email-reply", "sending-journaled");
                        let outcome = match smtp.send(message).await {
                            Ok(_) => Outcome::Delivered {
                                provider_receipt: receipt,
                            },
                            // The server answered "not now": it did not take the message, so
                            // the journal goes back to the claim and the reply is offered
                            // again, for at most an hour.
                            Err(error) if error.is_transient() && self.retry(&reply.reply_id) => {
                                self.log(&format!(
                                    "the SMTP server refused a reply for now, will retry: {error}"
                                ));
                                self.journal.save(&Entry::Claim {
                                    operation_id: operation_id.clone(),
                                })?;
                                return Ok(false);
                            }
                            // The server answered no: it did not take the message.
                            Err(error) if error.is_permanent() || error.is_transient() => {
                                self.log(&format!("the SMTP server refused a reply: {error}"));
                                Outcome::Failed
                            }
                            Err(_) => Outcome::Uncertain,
                        };
                        self.retry.lock().expect("email retry state").take();
                        supertag_protocol::crash_point("gateway.email-reply", "provider-answered");
                        self.journal.save(&Entry::Settle {
                            target: target.clone(),
                            outcome,
                        })?;
                        supertag_protocol::crash_point("gateway.email-reply", "settle-journaled");
                        Ok(true)
                    },
                )
                .await?;
                if let Some(result) = result {
                    return Ok(result);
                }
                return self.journal.lapsed(target);
            }
            Entry::Sending { target } => {
                self.journal.save(&Entry::Settle {
                    target,
                    outcome: Outcome::Uncertain,
                })?;
            }
            Entry::Settle { target, outcome } => {
                let (state, provider_receipt) = match outcome {
                    Outcome::Delivered { provider_receipt } => {
                        (ReplyState::Delivered, Some(provider_receipt))
                    }
                    Outcome::Failed => (ReplyState::Failed, None),
                    Outcome::Uncertain => (ReplyState::Uncertain, None),
                };
                let request = self.request(
                    SettleReplyRequest {
                        reply_id: target.reply_id,
                        lease_token: target.lease_token,
                        state: state.into(),
                        provider_receipt,
                    },
                    DELIVERY_TIMEOUT,
                )?;
                if !settle_call(
                    self.control_plane.clone().settle_reply(request),
                    "settle email reply",
                )
                .await?
                {
                    return Ok(false);
                }
                supertag_protocol::crash_point("gateway.email-reply", "settled");
                self.journal.clear()?;
                // Leave time before claiming another provider write.
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `reply_id` was refused for now and its next attempt is not due.
    fn waiting(&self, reply_id: &str) -> bool {
        self.retry
            .lock()
            .expect("email retry state")
            .as_ref()
            .is_some_and(|retry| retry.reply_id == reply_id && Instant::now() < retry.next)
    }

    /// Notes a temporary refusal of `reply_id`. `false` once it has been refused for an hour:
    /// a server that never accepts must not hold every later reply back.
    fn retry(&self, reply_id: &str) -> bool {
        let mut retry = self.retry.lock().expect("email retry state");
        let now = Instant::now();
        let since = match retry.as_ref() {
            Some(current) if current.reply_id == reply_id => current.since,
            _ => now,
        };
        if now.duration_since(since) >= RETRY_LIMIT {
            return false;
        }
        *retry = Some(Retry {
            reply_id: reply_id.to_owned(),
            since,
            next: now + RETRY_INTERVAL,
        });
        true
    }

    /// The message for a claimed reply and its Message-ID, or `None`, with the reason logged,
    /// when the reply must not be sent. The recipient comes only from the thread's stored
    /// record, never from the reply, and must still be an allowed sender.
    fn prepare(&self, reply: &Reply) -> Option<(Message, String)> {
        let refuse = |reason: &str| {
            self.log(&format!("reply {} failed: {reason}", reply.reply_id));
            None
        };
        let Some(destination) = &reply.destination else {
            return refuse("it names no destination");
        };
        let Some(thread) = destination
            .thread_id
            .as_deref()
            .filter(|key| message::valid_thread_key(key))
        else {
            return refuse("it names no email thread");
        };
        if reply.account_id != self.account
            || destination.conversation_id != self.policy.address
            || reply.state() != ReplyState::Claimed
            || reply.text.trim().is_empty()
        {
            return refuse("it is empty or belongs to another mailbox");
        }
        let thread = match self.threads.load(thread) {
            Ok(Some(thread)) => thread,
            Ok(None) => return refuse("this Gateway has no record of its email thread"),
            Err(_) => return refuse("the record of its email thread is unreadable"),
        };
        if !self.policy.allows(&thread.recipient) {
            return refuse("its recipient is no longer on allowed-senders");
        }
        let id = format!(
            "{}@{}",
            Uuid::new_v4(),
            message::domain(&self.policy.address)
        );
        match compose(
            &self.policy.address,
            &self.tag_id,
            &thread,
            &reply.text,
            &id,
        ) {
            Ok(message) => Some((message, id)),
            Err(_) => refuse("it could not be written as an email"),
        }
    }
}

/// `Re: ` and the original subject, unless it already starts that way.
pub(super) fn reply_subject(original: &str) -> String {
    let original = original.trim();
    if original
        .get(..3)
        .is_some_and(|start| start.eq_ignore_ascii_case("re:"))
    {
        original.to_owned()
    } else if original.is_empty() {
        "Re: your message".to_owned()
    } else {
        format!("Re: {original}")
    }
}

/// A plain-text reply from the mailbox's own address, named after the Tag, to the thread's one
/// recipient. It threads under the message it answers, marks itself automatic so that no
/// autoresponder answers it, and ends with the AI footer.
pub(super) fn compose(
    address: &str,
    tag_id: &str,
    thread: &Thread,
    text: &str,
    message_id: &str,
) -> Result<Message> {
    let mut builder = Message::builder()
        .from(Mailbox::new(Some(tag_id.to_owned()), address.parse()?))
        .to(Mailbox::new(None, thread.recipient.parse()?))
        .subject(reply_subject(&thread.subject))
        .message_id(Some(format!("<{message_id}>")))
        .date_now()
        .raw_header(HeaderValue::new(
            HeaderName::new_from_ascii_str("Auto-Submitted"),
            "auto-replied".to_owned(),
        ))
        // Asks Exchange and Outlook not to answer with an out-of-office or other automatic
        // reply. No `Precedence` header: `bulk` and its relatives can send a reply to spam.
        .raw_header(HeaderValue::new(
            HeaderName::new_from_ascii_str("X-Auto-Response-Suppress"),
            "All".to_owned(),
        ))
        .header(ContentType::TEXT_PLAIN);
    if let Some(original) = &thread.message_id {
        let chain: Vec<String> = thread
            .references
            .iter()
            .map(|id| format!("<{id}>"))
            .collect();
        builder = builder
            .in_reply_to(format!("<{original}>"))
            .references(chain.join(" "));
    }
    Ok(builder.body(format!("{}\n\n-- \n{FOOTER}\n", text.trim_end()))?)
}
