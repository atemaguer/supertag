//! Crash-safe provider delivery intent and receipt storage shared by connectors.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    future::Future,
    io::{self, Read as _, Write as _},
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    time::Duration,
};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    connector_request,
    v2::{RenewReplyRequest, connector_client::ConnectorClient},
};
use tempfile::NamedTempFile;
use tokio::time;
use tokio_util::sync::CancellationToken;
const REPLY_FILE: &str = "reply.json";
const OWNER_FILE: &str = "connector-owner";
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(5);
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Claim {
    pub(crate) reply_id: String,
    pub(crate) lease_token: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Outcome {
    Delivered { provider_receipt: String },
    Failed,
    Uncertain,
}

/// A provider's refusal of a reply write that proves nothing was written, and that sending
/// again may cure.
#[derive(Debug)]
pub(crate) enum Refused {
    /// The provider's rate limit, with the wait it asks for.
    RateLimited(Duration),
    /// The provider no longer accepts the credential, which the connector has dropped.
    Unauthorized,
}

/// Rate-limit retries stay well inside a reply claim's 30-second lease.
const RATE_LIMIT_ATTEMPTS: usize = 3;
const RATE_LIMIT_WAIT: Duration = Duration::from_secs(1);
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(3);

/// The rate-limit refusal in `response`, if it is one, with the wait its `Retry-After` asks for.
pub(crate) fn rate_limited(response: &reqwest::Response) -> Option<Refused> {
    (response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS).then(|| {
        let wait = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok()?.trim().parse::<u64>().ok())
            .map_or(RATE_LIMIT_WAIT, Duration::from_secs);
        Refused::RateLimited(wait.min(MAX_RATE_LIMIT_WAIT))
    })
}

/// Sends a reply with `token`, and again when the provider refused it without writing: after
/// the wait a rate limit asks for, up to [`RATE_LIMIT_ATTEMPTS`] sends, and once with a `fresh`
/// credential after the provider refused a cached one. Any other refusal fails the reply.
pub(crate) async fn paced<T, Sending, Minting>(
    token: T,
    send: impl Fn(T) -> Sending,
    fresh: impl Fn() -> Minting,
) -> Outcome
where
    Sending: Future<Output = Result<Outcome, Refused>>,
    Minting: Future<Output = Option<T>>,
{
    let mut token = Some(token);
    let mut attempts = 1;
    let mut reauthorized = false;
    loop {
        let current = match token.take() {
            Some(token) => token,
            None => match fresh().await {
                Some(token) => token,
                None => return Outcome::Failed,
            },
        };
        match send(current).await {
            Ok(outcome) => return outcome,
            Err(Refused::RateLimited(wait)) if attempts < RATE_LIMIT_ATTEMPTS => {
                attempts += 1;
                time::sleep(wait).await;
            }
            Err(Refused::Unauthorized) if !reauthorized => reauthorized = true,
            Err(_) => return Outcome::Failed,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub(crate) enum Entry {
    Claim { operation_id: String },
    Sending { target: Claim },
    Settle { target: Claim, outcome: Outcome },
}

#[derive(Deserialize, Serialize)]
struct Record {
    account_id: String,
    provider: String,
    entry: Entry,
}

pub(crate) struct Journal {
    directory: PathBuf,
    account_id: String,
    provider: String,
    owner_id: String,
    _lock: File,
}

impl Journal {
    pub(crate) fn open(directory: &Path, account_id: &str, provider: &str) -> Result<Self> {
        ensure!(
            matches!(
                provider,
                "slack" | "github" | "linear" | "lark" | "microsoft-teams" | "email"
            ),
            "unknown delivery provider"
        );
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(directory)?;
        let metadata = fs::symlink_metadata(directory)?;
        ensure!(
            metadata.is_dir() && private(&metadata),
            "Surface state must be an owner-only directory"
        );
        let lock = open_private(&directory.join("delivery.lock"), true)?;
        lock.try_lock()
            .context("Surface delivery state is already in use")?;
        let directory = directory.canonicalize()?;
        let owner_id = owner_id(&directory)?;
        let journal = Self {
            directory,
            account_id: account_id.into(),
            provider: provider.into(),
            owner_id,
            _lock: lock,
        };
        journal.load()?;
        Ok(journal)
    }

    /// Stable connector owner identity of this private state directory. A
    /// restarted Gateway with the same state reclaims its ownership at once.
    pub(crate) fn owner_id(&self) -> &str {
        &self.owner_id
    }

    pub(crate) fn load(&self) -> Result<Option<Entry>> {
        let file = match open_private(&self.directory.join(REPLY_FILE), false) {
            Ok(file) => file,
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error).context("open Surface delivery journal"),
        };
        let mut bytes = Vec::new();
        file.take(8193).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 8192, "Surface delivery journal is too large");
        let record: Record = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid Surface delivery journal"))?;
        ensure!(
            record.account_id == self.account_id && record.provider == self.provider,
            "Surface delivery journal belongs to another provider or account"
        );
        Ok(Some(record.entry))
    }

    pub(crate) fn save(&self, entry: &Entry) -> Result<()> {
        let mut staged = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(
            staged.as_file_mut(),
            &Record {
                account_id: self.account_id.clone(),
                provider: self.provider.clone(),
                entry: entry.clone(),
            },
        )?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        staged.persist(self.directory.join(REPLY_FILE))?;
        File::open(&self.directory)?.sync_all()?;
        Ok(())
    }

    /// The claim lease lapsed and dropped the provider work. Until the send intent is
    /// journaled nothing has reached the provider, so the journal keeps the claim: replaying
    /// its operation hands back the same lease once the Control Plane answers again, or the
    /// reply's settled state if the lease expired meanwhile. After the intent the request may
    /// have been sent, so the reply settles uncertain. Returns whether the journal advanced.
    pub(crate) fn lapsed(&self, target: Claim) -> Result<bool> {
        if matches!(self.load()?, Some(Entry::Claim { .. })) {
            return Ok(false);
        }
        self.save(&Entry::Settle {
            target,
            outcome: Outcome::Uncertain,
        })?;
        Ok(true)
    }

    pub(crate) fn clear(&self) -> Result<()> {
        fs::remove_file(self.directory.join(REPLY_FILE))?;
        File::open(&self.directory)?.sync_all()?;
        Ok(())
    }
}

fn owner_id(directory: &Path) -> Result<String> {
    let path = directory.join(OWNER_FILE);
    match open_private(&path, false) {
        Ok(file) => {
            let mut value = String::new();
            file.take(65).read_to_string(&mut value)?;
            let value = value.trim().to_owned();
            ensure!(
                uuid::Uuid::parse_str(&value).is_ok(),
                "invalid connector owner identity"
            );
            Ok(value)
        }
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            let value = uuid::Uuid::new_v4().to_string();
            let mut staged = NamedTempFile::new_in(directory)?;
            staged.write_all(value.as_bytes())?;
            staged.as_file().sync_all()?;
            staged.persist(&path)?;
            File::open(directory)?.sync_all()?;
            Ok(value)
        }
        Err(error) => Err(error).context("open connector owner identity"),
    }
}

/// How long a reply claim may wait at the Control Plane for a reply to become ready, and what
/// ends that wait early. The default answers at once.
#[derive(Clone, Default)]
pub(crate) struct Hold {
    pub(crate) wait: Duration,
    pub(crate) shutdown: CancellationToken,
}

impl Hold {
    pub(crate) fn wait_ms(&self) -> u32 {
        self.wait.as_millis().try_into().unwrap_or(u32::MAX)
    }

    /// The claim call's deadline: its wait, then the time to answer.
    pub(crate) fn deadline(&self) -> Duration {
        DELIVERY_TIMEOUT + self.wait
    }
}

/// Claim a reply, held for up to `hold.wait` until one is ready. A lost ownership lease is not
/// an error: the driver reclaims or waits. A shutdown ends a held claim without its answer; the
/// journal keeps the claim's operation, which drain replays without a wait.
pub(crate) async fn claim_call<T>(
    call: impl Future<Output = Result<T, tonic::Status>>,
    hold: &Hold,
    operation: &str,
) -> Result<Option<T>> {
    let answered = tokio::select! {
        biased;
        _ = hold.shutdown.cancelled(), if !hold.wait.is_zero() => return Ok(None),
        answered = time::timeout(hold.deadline(), call) => answered,
    };
    match answered {
        Ok(Err(error)) if error.code() == tonic::Code::FailedPrecondition => Ok(None),
        Ok(result) => private_call(async { result }, operation).await,
        Err(_) => Ok(None),
    }
}

fn open_private(path: &Path, create: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(create)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.nlink() == 1 && private(&metadata),
        "Surface state file must be private"
    );
    Ok(file)
}

fn private(metadata: &fs::Metadata) -> bool {
    // SAFETY: geteuid reads the current process's effective user ID.
    metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0
}

pub(crate) async fn private_call<T>(
    call: impl Future<Output = Result<T, tonic::Status>>,
    operation: &str,
) -> Result<Option<T>> {
    match time::timeout(DELIVERY_TIMEOUT, call).await {
        Ok(Ok(value)) => Ok(Some(value)),
        Ok(Err(error))
            if matches!(
                error.code(),
                tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
            ) || supertag_protocol::local_transport_failure(&error) =>
        {
            Ok(None)
        }
        Ok(Err(error)) => anyhow::bail!("{operation} rejected by Control Plane ({})", error.code()),
        Err(_) => Ok(None),
    }
}

/// A conflicting settlement is durably audited by the Control Plane. Retire the
/// local receipt, retaining the authoritative outcome, so it cannot poison later replies.
pub(crate) async fn settle_call(
    call: impl Future<Output = Result<tonic::Response<supertag_protocol::v2::Reply>, tonic::Status>>,
    operation: &str,
) -> Result<bool> {
    match time::timeout(DELIVERY_TIMEOUT, call).await {
        Ok(Ok(_)) => Ok(true),
        Ok(Err(error)) if error.code() == tonic::Code::AlreadyExists => Ok(true),
        Ok(Err(error))
            if matches!(
                error.code(),
                tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
            ) || supertag_protocol::local_transport_failure(&error) =>
        {
            Ok(false)
        }
        Err(_) => Ok(false),
        Ok(Err(error)) => anyhow::bail!("{operation} rejected by Control Plane ({})", error.code()),
    }
}

enum Renewal {
    Granted(time::Instant),
    Transient,
    Revoked,
}

async fn renew_claim(
    client: &mut ConnectorClient<ProtocolChannel>,
    gateway_token: &str,
    account: &str,
    target: &Claim,
) -> Result<Renewal> {
    let requested_at = time::Instant::now();
    let mut request = connector_request(
        RenewReplyRequest {
            reply_id: target.reply_id.clone(),
            lease_token: target.lease_token.clone(),
        },
        gateway_token,
        account,
    )?;
    request.set_timeout(DELIVERY_TIMEOUT);
    match time::timeout(DELIVERY_TIMEOUT, client.renew_reply(request)).await {
        Ok(Ok(response)) => {
            let duration = response.into_inner().valid_for_ms;
            Ok(if (10_000..=60_000).contains(&duration) {
                Renewal::Granted(requested_at + Duration::from_millis(duration))
            } else {
                Renewal::Revoked
            })
        }
        Ok(Err(error)) if error.code() == tonic::Code::FailedPrecondition => Ok(Renewal::Revoked),
        Ok(Err(error))
            if matches!(
                error.code(),
                tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
            ) || supertag_protocol::local_transport_failure(&error) =>
        {
            Ok(Renewal::Transient)
        }
        Err(_) => Ok(Renewal::Transient),
        Ok(Err(error)) => {
            anyhow::bail!("renew reply rejected by Control Plane ({})", error.code())
        }
    }
}

/// This future stays pending while ownership is valid. Its deadline also bounds
/// an in-flight renewal, and only a successful renewal can extend that deadline.
async fn maintain_claim_lease(
    client: &mut ConnectorClient<ProtocolChannel>,
    gateway_token: &str,
    account: &str,
    target: &Claim,
    mut valid_until: time::Instant,
) -> Result<()> {
    loop {
        tokio::select! {
            biased;
            _ = time::sleep_until(valid_until) => return Ok(()),
            _ = time::sleep(Duration::from_secs(2)) => {},
        }
        let renewal = tokio::select! {
            biased;
            _ = time::sleep_until(valid_until) => return Ok(()),
            result = renew_claim(client, gateway_token, account, target) => result?,
        };
        match renewal {
            Renewal::Granted(deadline) => valid_until = deadline,
            Renewal::Transient => {}
            Renewal::Revoked => return Ok(()),
        }
    }
}

/// Prove ownership before credential preparation or provider I/O, then poll lease
/// maintenance alongside that work. Transient renewal failures retain the last
/// proven deadline; expiry or explicit revocation drops the possibly sent request.
pub(crate) async fn with_claim_lease<T>(
    mut client: ConnectorClient<ProtocolChannel>,
    gateway_token: &str,
    account: &str,
    target: &Claim,
    work: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    let Renewal::Granted(valid_until) =
        renew_claim(&mut client, gateway_token, account, target).await?
    else {
        return Ok(None);
    };
    tokio::select! {
        biased;
        result = maintain_claim_lease(&mut client, gateway_token, account, target, valid_until) => result.map(|()| None),
        result = work => result.map(Some),
    }
}

#[cfg(test)]
pub(crate) mod tests;
