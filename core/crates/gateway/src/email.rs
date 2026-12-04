//! A Tag's mailbox: mail from allowed, authenticated senders in over IMAP, and plain-text
//! replies out over SMTP. The Gateway dials both servers, so it needs no public endpoint.
//!
//! The connector uses the generic `AcceptEvent` call. Each admitted message is one event, named
//! by the mailbox's `UIDVALIDITY` and the message's `UID`, and one turn of the Tag.
mod auth;
mod delivery;
mod limits;
mod mailbox;
mod message;
#[cfg(test)]
mod tests;
mod threads;

use crate::delivery_journal::Journal;
use anyhow::{Context, Result, ensure};
use lettre::{
    AsyncSmtpTransport, Tokio1Executor,
    transport::smtp::{authentication::Credentials, extension::ClientId},
};
use message::{Decision, Inbound, Policy};
use sha2::{Digest as _, Sha256};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES, connector_request,
    v2::{AcceptEventRequest, ReplyDestination, connector_client::ConnectorClient},
};
use threads::{Thread, Threads};
use tokio::time::{self, Instant};
use tokio_util::sync::CancellationToken;
use tonic::Request;

const ACCEPT_TIMEOUT: Duration = Duration::from_secs(5);
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(5);
const SMTP_TIMEOUT: Duration = Duration::from_secs(20);
/// Bound on one visit to the mailbox, after which the connection is dropped.
const POLL_TIMEOUT: Duration = Duration::from_secs(60);
/// A visit starts no further message after this long, so the account's delivery ownership,
/// which is renewed between visits, does not lapse. The rest waits for the next visit.
const POLL_BUDGET: Duration = Duration::from_secs(6);
/// The largest raw message read from the mailbox. Larger ones are ignored.
const MAX_MESSAGE_BYTES_RAW: u32 = 8 * 1024 * 1024;
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(30);

pub struct EmailConfig {
    /// Configured human-readable ID; qualified internally as email/<ID>.
    pub account_id: String,
    pub tag_id: String,
    /// The mailbox's address. It is also the IMAP and SMTP user name.
    pub address: String,
    pub password: String,
    /// `HOST:PORT` of the IMAP server, which must speak TLS from the first byte.
    pub imap: String,
    /// `HOST:PORT` of the SMTP submission server: TLS from the first byte on port 465,
    /// STARTTLS on any other port.
    pub smtp: String,
    /// The authserv-id the mailbox provider writes `Authentication-Results` under.
    pub authentication_results: String,
    /// `local@domain` addresses and `@domain` entries.
    pub allowed_senders: Vec<String>,
    pub poll_interval: Duration,
    pub state_directory: PathBuf,
}

#[derive(Clone)]
pub struct Email(Arc<Connector>);

struct Connector {
    account: String,
    tag_id: String,
    password: String,
    imap: (String, u16),
    smtp: (String, u16),
    policy: Policy,
    poll_interval: Duration,
    /// Unencrypted connections, which only this crate's tests can select, and only to loopback.
    plaintext: bool,
    control_plane: ConnectorClient<ProtocolChannel>,
    gateway_token: String,
    journal: Journal,
    threads: Threads,
    limits: limits::Limits,
    /// A reply the SMTP server refused for now, and when to offer it again.
    retry: Mutex<Option<delivery::Retry>>,
    /// The open IMAP session, kept between visits and dropped on any failure.
    session: tokio::sync::Mutex<Option<mailbox::Session>>,
    next_poll: Mutex<Instant>,
}

fn server(value: &str, what: &str) -> Result<(String, u16)> {
    let (host, port) = value
        .rsplit_once(':')
        .with_context(|| format!("{what} must be HOST:PORT"))?;
    let port: u16 = port
        .parse()
        .ok()
        .filter(|port| *port != 0)
        .with_context(|| format!("{what} must be HOST:PORT"))?;
    ensure!(
        !host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')),
        "{what} must name a host"
    );
    Ok((host.to_ascii_lowercase(), port))
}

/// The checked, normalized form of a configuration's mailbox settings.
struct Settings {
    policy: Policy,
    imap: (String, u16),
    smtp: (String, u16),
}

impl Settings {
    fn new(config: &EmailConfig) -> Result<Self> {
        ensure!(
            !config.account_id.is_empty()
                && config.account_id.len() <= 128
                && config
                    .account_id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')),
            "invalid email account ID"
        );
        ensure!(
            !config.tag_id.trim().is_empty() && config.tag_id.len() <= 256,
            "email Tag ID is required"
        );
        let address = config.address.trim().to_ascii_lowercase();
        ensure!(
            message::valid_address(&address),
            "the email address must be a plain ASCII local@domain address"
        );
        let allowed_senders: Vec<String> = config
            .allowed_senders
            .iter()
            .map(|entry| entry.trim().to_ascii_lowercase())
            .collect();
        ensure!(
            !allowed_senders.is_empty()
                && allowed_senders
                    .iter()
                    .all(|entry| message::valid_allowed_sender(entry)),
            "email allowed senders must be addresses or @domain entries"
        );
        let authentication_results = config.authentication_results.trim().to_owned();
        ensure!(
            !authentication_results.is_empty()
                && authentication_results.len() <= 253
                && authentication_results
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_')),
            "email authentication-results must be the mailbox provider's authserv-id, such as mx.google.com"
        );
        ensure!(
            !config.password.is_empty() && !config.password.chars().any(char::is_control),
            "the email password is required"
        );
        ensure!(
            config.poll_interval <= Duration::from_secs(3600),
            "the email poll interval is at most one hour"
        );
        Ok(Self {
            policy: Policy {
                address,
                authentication_results,
                allowed_senders,
            },
            imap: server(&config.imap, "the email IMAP server")?,
            smtp: server(&config.smtp, "the email SMTP server")?,
        })
    }
}

/// Logs in to the mailbox over IMAP and to the submission server over SMTP, with the same
/// checks and TLS the connector uses. Setup calls this before it saves anything.
pub async fn verify(config: &EmailConfig) -> Result<()> {
    let settings = Settings::new(config)?;
    let address = &settings.policy.address;
    let mut session = mailbox::open(&settings.imap, address, &config.password, false).await?;
    mailbox::unread(&mut session).await?;
    let _ = session.logout().await;
    ensure!(
        smtp(&settings.smtp, address, &config.password, false)?
            .test_connection()
            .await
            .context("SMTP login failed")?,
        "the SMTP server did not answer"
    );
    Ok(())
}

fn smtp(
    (host, port): &(String, u16),
    address: &str,
    password: &str,
    plaintext: bool,
) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
    let builder = if plaintext {
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host.as_str())
    } else if *port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(host)?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)?
    };
    Ok(builder
        .port(*port)
        .credentials(Credentials::new(address.to_owned(), password.to_owned()))
        .hello_name(ClientId::Domain(message::domain(address).to_owned()))
        .timeout(Some(SMTP_TIMEOUT))
        .build())
}

impl Email {
    pub fn new(
        config: EmailConfig,
        channel: ProtocolChannel,
        gateway_token: String,
    ) -> Result<Self> {
        let Settings { policy, imap, smtp } = Settings::new(&config)?;
        let account = format!("email/{}", config.account_id);
        connector_request((), &gateway_token, &account)
            .context("invalid email connector credential")?;
        let journal = Journal::open(&config.state_directory, &account, "email")?;
        let threads = Threads::open(&config.state_directory)?;
        let limits = limits::Limits::open(&config.state_directory, &account);
        Ok(Self(Arc::new(Connector {
            account,
            tag_id: config.tag_id,
            password: config.password,
            imap,
            smtp,
            policy,
            poll_interval: config.poll_interval,
            plaintext: false,
            control_plane: ConnectorClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES),
            gateway_token,
            journal,
            threads,
            limits,
            retry: Mutex::new(None),
            session: tokio::sync::Mutex::new(None),
            next_poll: Mutex::new(Instant::now()),
        })))
    }

    /// Reads the mailbox and delivers replies until `shutdown`, then settles what it sent.
    /// Both happen only while this Gateway owns the account's delivery, so replicas that share
    /// a mailbox do not read it at once.
    pub async fn run(self, shutdown: CancellationToken) -> Result<()> {
        let stop = shutdown.child_token();
        let connector = &self.0;
        let result = crate::ownership::Owner {
            control_plane: &connector.control_plane,
            gateway_token: &connector.gateway_token,
            account: &connector.account,
            journal: &connector.journal,
        }
        .drive(&stop, |owner, hold| {
            let stop = &stop;
            async move {
                if !owner.is_empty() && !stop.is_cancelled() {
                    connector.poll_if_due().await;
                }
                connector.advance_delivery(&owner, &hold).await
            }
        })
        .await;
        connector.session.lock().await.take();
        result
    }
}

/// One line on standard error, which reaches only the Gateway log. Text from a mail server or
/// the Control Plane loses its control characters first.
fn log(account: &str, text: &str) {
    let text: String = text.chars().filter(|c| !c.is_control()).take(300).collect();
    // terminal-safe: control characters are removed above.
    eprintln!("{account}: {text}");
}

impl Connector {
    fn request<T>(&self, input: T, deadline: Duration) -> Result<Request<T>> {
        let mut request = connector_request(input, &self.gateway_token, &self.account)?;
        request.set_timeout(deadline);
        Ok(request)
    }

    fn log(&self, text: &str) {
        log(&self.account, text);
    }

    fn smtp(&self) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
        smtp(
            &self.smtp,
            &self.policy.address,
            &self.password,
            self.plaintext,
        )
    }

    /// Visits the mailbox when the poll interval has passed. A failure is logged and the next
    /// visit starts from a new connection: a mail server outage never stops the Gateway.
    async fn poll_if_due(&self) {
        {
            let mut next = self.next_poll.lock().expect("email poll clock");
            if Instant::now() < *next {
                return;
            }
            *next = Instant::now() + self.poll_interval;
        }
        let mut session = self.session.lock().await;
        match time::timeout(POLL_TIMEOUT, self.poll(&mut session)).await {
            // More unread mail is waiting: come back without waiting out the interval.
            Ok(Ok(true)) => *self.next_poll.lock().expect("email poll clock") = Instant::now(),
            Ok(Ok(false)) => {}
            Ok(Err(error)) => {
                session.take();
                self.log(&format!("reading the mailbox failed: {error:#}"));
            }
            Err(_) => {
                session.take();
                self.log("reading the mailbox timed out");
            }
        }
    }

    /// Reads unread messages in UID order. Each is marked read only after the Control Plane
    /// accepted it or it was ignored for good, so a crash in between reads it again and the
    /// event ID deduplicates it. Returns whether unread mail remains for an immediate visit.
    async fn poll(&self, session: &mut Option<mailbox::Session>) -> Result<bool> {
        if session.is_none() {
            *session = Some(
                mailbox::open(
                    &self.imap,
                    &self.policy.address,
                    &self.password,
                    self.plaintext,
                )
                .await?,
            );
        }
        let session = session.as_mut().expect("an open mailbox");
        let (uid_validity, unread) = mailbox::unread(session).await?;
        let started = Instant::now();
        let prefix = hex::encode(&Sha256::digest(&self.policy.address)[..4]);
        for uid in unread {
            if started.elapsed() > POLL_BUDGET {
                return Ok(true);
            }
            let event_id = format!("{prefix}-{uid_validity}-{uid}");
            let decision = if mailbox::size(session, uid).await? > MAX_MESSAGE_BYTES_RAW {
                Decision::Drop("it is larger than 8 MiB")
            } else {
                let raw = mailbox::fetch(session, uid).await?;
                message::decide(&self.policy, &raw, &event_id)
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            match decision {
                // A sender that answers every answer is stopped here, whatever it calls itself.
                Decision::Admit(inbound)
                    if !self
                        .limits
                        .admit(now, &event_id, &inbound.sender, &inbound.thread)? =>
                {
                    self.log(&format!(
                        "ignored message {event_id}: its conversation, its sender, or the mailbox reached the hourly limit"
                    ));
                }
                Decision::Admit(inbound) => {
                    // The reply reads this record, so it must exist before a new event can.
                    // A message read again never replaces a later message's record.
                    self.threads.save(
                        &inbound.thread,
                        &Thread {
                            recipient: inbound.sender.clone(),
                            subject: inbound.subject.clone(),
                            message_id: inbound.message_id.clone(),
                            references: inbound.references.clone(),
                            uid_validity,
                            uid,
                        },
                    )?;
                    supertag_protocol::crash_point("gateway.email-event", "thread-saved");
                    if !self.accept(event_id, &inbound).await? {
                        // Left unread: the next visit offers it again.
                        return Ok(false);
                    }
                    supertag_protocol::crash_point("gateway.email-event", "accepted");
                }
                Decision::Drop(reason) => {
                    self.log(&format!("ignored message {event_id}: {reason}"));
                }
            }
            mailbox::mark_read(session, uid).await?;
        }
        Ok(false)
    }

    /// Offers one admitted message to the Control Plane. `true` when it is settled: accepted,
    /// or refused in a way no retry can change. `false` when it should be offered again.
    async fn accept(&self, event_id: String, inbound: &Inbound) -> Result<bool> {
        let request = self.request(
            AcceptEventRequest {
                account_id: self.account.clone(),
                event_id: event_id.clone(),
                tag_id: self.tag_id.clone(),
                session_id: format!("email-{}", inbound.thread),
                prompt: inbound.prompt.clone(),
                destination: Some(ReplyDestination {
                    conversation_id: self.policy.address.clone(),
                    thread_id: Some(inbound.thread.clone()),
                }),
                requested_execution: None,
            },
            ACCEPT_TIMEOUT,
        )?;
        let answer = time::timeout(
            ACCEPT_TIMEOUT,
            self.control_plane.clone().accept_event(request),
        )
        .await;
        match answer {
            Ok(Ok(_)) => Ok(true),
            Ok(Err(status)) if crate::settled_without_admission("Email", &status) => Ok(true),
            // The thread takes no new work, for example because its Objective is closed.
            Ok(Err(status)) if status.code() == tonic::Code::FailedPrecondition => {
                self.log(&format!(
                    "message {event_id} refused by the Control Plane: {}",
                    status.message()
                ));
                Ok(true)
            }
            Ok(Err(status)) => {
                self.log(&format!(
                    "message {event_id} not accepted, will retry ({})",
                    status.code()
                ));
                Ok(false)
            }
            Err(_) => Ok(false),
        }
    }
}
