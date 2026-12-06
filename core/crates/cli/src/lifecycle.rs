//! Local service lifecycle: `up` in the background or under a per-user service unit, `down`,
//! `ps`, and `logs`. One supervisor process per state directory owns the Control Plane, the
//! Gateway, and every configured Worker Host; it records what it runs in `supervisor.json`.
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Read as _, Seek as _, SeekFrom},
    os::unix::{
        fs::{DirBuilderExt as _, OpenOptionsExt as _},
        process::CommandExt as _,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use supertag_protocol::{
    negotiation::{NegotiationError, PROTOCOL_MINOR, PROTOCOL_VERSIONS},
    v2::{GetHostRequest, SetHostDrainingRequest, operator_client::OperatorClient},
};

use crate::{
    local::{self, open_private_file, private_directory, write_private},
    local_config,
    service_manager::{ServiceDefinition, ServiceManager, UnitName},
};

pub const CONTROL_PLANE: &str = "control-plane";
pub const GATEWAY: &str = "gateway";
pub const HOST: &str = "host";
pub const SUPERVISOR: &str = "supervisor";
pub const DEFAULT_INSTANCE: &str = "supertag";
const STATUS: &str = "supervisor.json";
const DRAINED: &str = "drained-hosts";
const MODE_VARIABLE: &str = "SUPERTAG_SUPERVISOR_MODE";
const MAX_STATUS_BYTES: u64 = 256 * 1024;
const READY_TIMEOUT: Duration = Duration::from_secs(120);
const STOP_TIMEOUT: Duration = Duration::from_secs(90);
/// How long `down` waits for a draining host's running Task Attempts, as the TypeScript CLI did.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(300);
const DRAIN_PROGRESS: Duration = Duration::from_secs(10);
/// How the Control Plane's log starts the line that says it migrated the database.
pub const MIGRATED: &str = "Migrated the database schema from version";
/// How much of the end of the Control Plane's log `up` reads for that line.
const MIGRATION_LOG_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SupervisorMode {
    Foreground,
    Background,
    Service,
}

impl SupervisorMode {
    pub fn current() -> Self {
        match std::env::var(MODE_VARIABLE).as_deref() {
            Ok("background") => Self::Background,
            Ok("service") => Self::Service,
            _ => Self::Foreground,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Foreground => "foreground",
            Self::Background => "background",
            Self::Service => "service",
        }
    }
}

/// What a running supervisor runs. Holds no credential.
#[derive(Clone, Serialize, Deserialize)]
pub struct SupervisorStatus {
    pub pid: u32,
    pub mode: String,
    pub version: String,
    pub instance: String,
    pub fingerprint: String,
    /// The configuration's digest without its hosts; see `local_config::Config::plane_digest`.
    #[serde(default)]
    pub plane: String,
    /// Each host's digest without its `concurrency`; see `local_config::Config::host_digests`.
    #[serde(default)]
    pub hosts: BTreeMap<String, String>,
    pub started_at_ms: u64,
    pub endpoint: Option<String>,
    pub services: Vec<ServiceStatus>,
    /// The protocol versions the supervisor's build speaks. Releases through 0.3.0 did not
    /// record them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocols: Vec<u32>,
    /// The supervisor's minor of its newest protocol major. Releases through 0.3.17 did not
    /// record it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_minor: Option<u32>,
    /// The executable the supervisor runs. Releases through 0.3.0 did not record it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<Executable>,
}

/// One build of the `supertag` executable: where it is and which file it was when it started.
/// Two builds of one version differ in their file, so `up` can tell an upgraded binary apart.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Executable {
    pub path: String,
    pub size: u64,
    pub modified_ms: u64,
}

/// This process's executable as it was when first asked, before an upgrade can replace it.
fn this_executable() -> Option<&'static Executable> {
    static EXECUTABLE: OnceLock<Option<Executable>> = OnceLock::new();
    EXECUTABLE
        .get_or_init(|| {
            let path = std::env::current_exe().ok()?;
            let path = path.canonicalize().unwrap_or(path);
            let metadata = fs::metadata(&path).ok()?;
            let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some(Executable {
                path: path.to_string_lossy().into_owned(),
                size: metadata.len(),
                modified_ms: modified.as_millis() as u64,
            })
        })
        .as_ref()
}

/// Called when a supervisor starts, so it records the executable it was started from even if
/// an upgrade replaces the file before it is ready.
pub fn remember_build() {
    let _ = this_executable();
}

/// Whether a supervisor runs this CLI's build: its version, protocols and executable.
pub fn same_build(status: &SupervisorStatus) -> bool {
    status.version == env!("CARGO_PKG_VERSION")
        && status.protocols == PROTOCOL_VERSIONS
        && this_executable().is_none_or(|this| status.executable.as_ref() == Some(this))
}

/// `protocol 3`, or `protocols 2, 3`. A known `minor` belongs to the newest major:
/// `protocol 8.1`.
fn spoken(protocols: &[u32], minor: Option<u32>) -> String {
    let mut items: Vec<String> = protocols.iter().map(u32::to_string).collect();
    if let (Some(newest), Some(minor)) = (items.last_mut(), minor) {
        *newest = format!("{newest}.{minor}");
    }
    match items.as_slice() {
        [one] => format!("protocol {one}"),
        _ => format!("protocols {}", items.join(", ")),
    }
}

/// `0.3.0 (protocol 2)`, `0.3.18 (protocol 8.1)`, or `0.3.0` when the protocols are unknown.
fn release(version: &str, protocols: &[u32], minor: Option<u32>) -> String {
    let version = crate::terminal::text(version);
    if protocols.is_empty() {
        version
    } else {
        format!("{version} ({})", spoken(protocols, minor))
    }
}

/// A supervisor's release and protocol, such as `0.3.18 (protocol 8.1)`.
pub fn supervisor_release(status: &SupervisorStatus) -> String {
    release(&status.version, &status.protocols, status.protocol_minor)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub name: String,
    /// `control-plane`, `gateway` or `host`.
    pub kind: String,
    pub pid: Option<u32>,
    /// Control Plane: its public endpoint. Gateway: its test notification endpoint. Host: its
    /// Control Plane.
    pub address: Option<String>,
    pub host_id: Option<String>,
    /// A host connected to a Control Plane this supervisor does not run.
    pub remote: bool,
    /// A host's Task Attempts at once, across its harnesses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u32>,
    /// A host's state directory, where its Worklet lists the Workers it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_directory: Option<PathBuf>,
    /// Why a host's Worklet stopped for good while the supervisor runs on: the Control Plane
    /// fenced its registration, because another process registered the host, or revoked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fenced: Option<String>,
    /// Why a host's Worklet is not running while the supervisor retries it with a growing
    /// delay, such as a missed readiness; the host's other Worklets keep running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn started_at_ms() -> u64 {
    static STARTED: OnceLock<u64> = OnceLock::new();
    *STARTED.get_or_init(now_ms)
}

/// Record what this supervisor runs. Called when it becomes ready and when a host restarts.
pub fn record(
    directory: &Path,
    fingerprint: &str,
    plane: &str,
    hosts: &BTreeMap<String, String>,
    instance: &str,
    endpoint: Option<&str>,
    services: Vec<ServiceStatus>,
) -> Result<()> {
    let status = SupervisorStatus {
        pid: std::process::id(),
        mode: SupervisorMode::current().as_str().into(),
        version: env!("CARGO_PKG_VERSION").into(),
        instance: instance.into(),
        fingerprint: fingerprint.into(),
        plane: plane.into(),
        hosts: hosts.clone(),
        started_at_ms: started_at_ms(),
        endpoint: endpoint.map(str::to_owned),
        services,
        protocols: PROTOCOL_VERSIONS.to_vec(),
        protocol_minor: Some(PROTOCOL_MINOR),
        executable: this_executable().cloned(),
    };
    write_private(directory, STATUS, &serde_json::to_vec_pretty(&status)?)
}

pub fn forget(directory: &Path) -> Result<()> {
    remove_if_present(&directory.join(STATUS)).context("remove supervisor status")
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Hosts `supertag down` drained; the next supervisor returns them to service.
pub fn drained_hosts(directory: &Path) -> Result<Vec<String>> {
    let path = directory.join(DRAINED);
    if fs::symlink_metadata(&path).is_err() {
        return Ok(Vec::new());
    }
    Ok(read_bounded(&path)?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

pub fn clear_drained_hosts(directory: &Path) -> Result<()> {
    remove_if_present(&directory.join(DRAINED)).context("remove drained host record")
}

fn mark_drained(directory: &Path, hosts: &BTreeSet<String>) -> Result<()> {
    let mut all: BTreeSet<String> = drained_hosts(directory)?.into_iter().collect();
    all.extend(hosts.iter().cloned());
    let text: String = all.iter().map(|host| format!("{host}\n")).collect();
    write_private(directory, DRAINED, text.as_bytes())
}

/// The log file of one service: `logs/NAME.log` for the supervisor, Control Plane and Gateway,
/// `logs/hosts/NAME.log` for a Worker Host.
pub fn log_path(state: &Path, service: &str) -> PathBuf {
    let logs = state.join("logs");
    match service {
        SUPERVISOR | CONTROL_PLANE | GATEWAY => logs.join(format!("{service}.log")),
        host => logs.join("hosts").join(format!("{host}.log")),
    }
}

/// An ISO 8601 UTC time with milliseconds, as every log line starts.
pub fn timestamp(time: SystemTime) -> String {
    let elapsed = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = elapsed.as_secs();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60,
        elapsed.subsec_millis()
    )
}

fn read_bounded(path: &Path) -> Result<String> {
    let mut text = String::new();
    supertag_local_state::open_private_read(path)?
        .take(MAX_STATUS_BYTES + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= MAX_STATUS_BYTES,
        "{} is too large",
        path.display()
    );
    Ok(text)
}

/// What is known about the supervisor of one state directory.
pub enum Supervisor {
    Stopped,
    /// Holds the state lock but has not recorded its services yet.
    Starting,
    Running(Box<SupervisorStatus>),
}

/// Inspect the supervisor without starting anything. The state lock is authoritative; the
/// status file says what the lock holder runs.
pub fn inspect(state: &Path) -> Result<Supervisor> {
    let Ok(directory) = private_directory(state) else {
        return Ok(Supervisor::Stopped);
    };
    let lock = match open_private_file(&directory.join(supertag_local_state::STATE_LOCK), false) {
        Ok(lock) => lock,
        Err(_) => return Ok(Supervisor::Stopped),
    };
    match lock.try_lock() {
        Ok(()) => return Ok(Supervisor::Stopped),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => {
            return Err(error).context("inspect local supervisor lock");
        }
    }
    drop(lock);
    Ok(match read_status(&directory)? {
        Some(status) if alive(status.pid) => Supervisor::Running(Box::new(status)),
        _ => Supervisor::Starting,
    })
}

fn read_status(directory: &Path) -> Result<Option<SupervisorStatus>> {
    let path = directory.join(STATUS);
    if fs::symlink_metadata(&path).is_err() {
        return Ok(None);
    }
    // A stopping supervisor removes its status while it still holds the lock, so the file can
    // go between the look above and the open: `supertag down` reads it in a loop as it waits.
    let text = match read_bounded(&path) {
        Err(error) if missing(&error) => return Ok(None),
        text => text?,
    };
    Ok(Some(
        serde_json::from_str(&text).context("invalid supervisor status")?,
    ))
}

/// Whether `error` says a file was not there.
fn missing(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.kind() == io::ErrorKind::NotFound)
    })
}

pub(crate) fn alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 checks for existence and permission without delivering a signal.
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

/// The `up` arguments that select settings: without `--foreground` and `--force`, which say how
/// to start rather than what runs.
pub fn setting_args(args: &[OsString]) -> Vec<OsString> {
    args.iter()
        .filter(|arg| *arg != "--foreground" && *arg != "--force")
        .cloned()
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `supertag up` without `--foreground`.
pub struct Background {
    pub state: PathBuf,
    pub config: local_config::Config,
    /// The `up` arguments, re-run with `--foreground` by the background process.
    pub args: Vec<OsString>,
    pub force: bool,
}

/// Start the supervisor in the background, or under a per-user service unit when a service
/// sets `restart: unless-stopped`, and return once it is ready. An unchanged running
/// supervisor is left alone. When only hosts changed, it starts the new ones, stops the removed
/// ones, and restarts each changed one once its Task Attempts finish; the others keep running.
/// When the Control Plane, the Gateway or a file-wide setting changed, everything restarts once
/// no Task Attempt runs. `--force` stops and restarts without waiting.
pub async fn up(options: Background) -> Result<()> {
    let config = &options.config;
    let fingerprint = config.digest.clone();
    let unit = if config.service_unit {
        let definition = unit_definition(&options, config)?;
        for warning in local_config::unit_check(config, &definition.environment)? {
            outln!("{}", crate::terminal::text(&warning));
        }
        Some(definition)
    } else {
        None
    };
    let manager = ServiceManager::for_platform();
    // What `up` replaced when the running services were another build: their release.
    let mut upgraded = None;
    match inspect(&options.state)? {
        Supervisor::Running(status) if !same_build(&status) => {
            // Another build, usually the release before an upgrade: stop it whatever protocol it
            // speaks, and start this one under the same settings.
            outln!(
                "SuperTag {} runs in {}, a different build than this CLI, so it restarts with this one.",
                release(&status.version, &status.protocols, status.protocol_minor),
                options.state.display()
            );
            // As `supertag update --wait` does: the restart waits for running Task Attempts
            // rather than cutting them off. `--force` restarts at once.
            if !options.force {
                crate::update::wait_for_attempts(&options.state, |attempts| {
                    format!(
                        "Task Attempts are running ({attempts}); the local services restart on SuperTag {} when they finish.",
                        env!("CARGO_PKG_VERSION")
                    )
                })
                .await?;
            }
            let undrained =
                stop(&options.state, Some(&status), options.force, Restart::Yes).await?;
            if let Some(undrained) = &undrained {
                outln!("{}", undrained.notice(&status));
            }
            // A refusal names the peer's majors only.
            let (protocols, minor) = undrained.and_then(|undrained| undrained.peer).map_or(
                (status.protocols.clone(), status.protocol_minor),
                |(_, protocols)| (protocols, None),
            );
            upgraded = Some(release(&status.version, &protocols, minor));
        }
        Supervisor::Running(status) => {
            let unit_current = match (&unit, &manager) {
                (Some(definition), Ok(manager)) => manager.current(definition)?,
                (None, _) => true,
                (Some(_), Err(_)) => false,
            };
            // A host the Control Plane fenced stays stopped until the supervisor starts again.
            let fenced: Vec<&str> = status
                .services
                .iter()
                .filter(|service| service.kind == HOST && service.fenced.is_some())
                .map(|service| service.name.as_str())
                .collect();
            if !fenced.is_empty() {
                outln!(
                    "Worker Host {} stopped because another process registered it, so SuperTag restarts to start it again.",
                    crate::terminal::text(&fenced.join(", "))
                );
            } else if status.fingerprint == fingerprint && unit_current {
                outln!("SuperTag already runs with these settings, so it was left alone.");
                summary(&options.state, &status);
                retire_removed_hosts(&options.state, config).await;
                return Ok(());
            }
            if fenced.is_empty()
                && unit_current
                && !status.plane.is_empty()
                && status.plane == config.plane_digest
            {
                change_hosts(&options.state, &status, config, options.force).await?;
                retire_removed_hosts(&options.state, config).await;
                return Ok(());
            }
            if fenced.is_empty() {
                outln!(
                    "SuperTag's Control Plane, Gateway or file-wide settings changed, so every service restarts."
                );
                // As `supertag update --wait` does: the restart waits for running Task Attempts
                // rather than cutting them off. `--force` restarts at once.
                if !options.force {
                    let hosts = host_names(&status, |_| true);
                    crate::update::wait_for_attempts(&options.state, |attempts| {
                        format!(
                            "Waiting for {attempts} Task Attempts on {hosts}; SuperTag restarts when they finish. Pass --force to restart now."
                        )
                    })
                    .await?;
                }
            }
            if let Some(undrained) =
                stop(&options.state, Some(&status), options.force, Restart::Yes).await?
            {
                outln!("{}", undrained.notice(&status));
            }
        }
        Supervisor::Starting => {
            bail!(
                "SuperTag is starting or stopping in {}; wait for it, then run supertag up again",
                options.state.display()
            )
        }
        Supervisor::Stopped => {}
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(options.state.join("logs").join("hosts"))?;
    let state = private_directory(&options.state)?;
    let since = now_ms();
    let status = if let Some(definition) = unit {
        let manager = manager?;
        if let Some(other) = manager.other_state(&definition)? {
            bail!(
                "service unit {} already runs SuperTag for {other}; set a different name: in supertag.yaml",
                manager.path(&definition.name).display()
            );
        }
        let log_start = log_length(&state, SUPERVISOR);
        for line in manager.install(&definition)? {
            outln!("{line}");
        }
        wait_ready(
            &state,
            |status| status.started_at_ms >= since.saturating_sub(1_000),
            None,
            log_start,
        )
        .await?
    } else {
        let log = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(log_path(&state, SUPERVISOR))?;
        let log_start = log.metadata()?.len();
        let mut command = Command::new(std::env::current_exe()?);
        // `--force` only governs this command's restart; the supervisor runs in its foreground.
        command
            .args(setting_args(&options.args))
            .arg("--foreground")
            .env(MODE_VARIABLE, "background")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            // Leave this terminal's session so its hangup and Ctrl-C do not reach the services.
            .process_group(0);
        let mut child = command.spawn().context("start the SuperTag supervisor")?;
        let pid = child.id();
        let status = wait_ready(
            &state,
            |status| status.pid == pid,
            Some(&mut child),
            log_start,
        )
        .await?;
        // The supervisor outlives this command; init reaps it after we exit.
        std::mem::forget(child);
        status
    };
    let how = match status.mode.as_str() {
        "service" => "under its service unit",
        _ => "in the background",
    };
    if let Some(previous) = upgraded {
        let this = release(
            env!("CARGO_PKG_VERSION"),
            PROTOCOL_VERSIONS,
            Some(PROTOCOL_MINOR),
        );
        if previous == this {
            let path = this_executable().map_or_else(String::new, |executable| {
                format!(" at {}", crate::terminal::text(&executable.path))
            });
            outln!("Restarted SuperTag {this} with this CLI's build{path}.");
        } else {
            outln!("Restarted SuperTag: {previous} → {this}.");
        }
    }
    outln!("Started SuperTag {how} (process {}).", status.pid);
    for line in migrations(&state, since) {
        outln!("{line}");
    }
    // The directory as given, as the other paths print it, not its resolved form.
    summary(&options.state, &status);
    outln!(
        "Follow the logs with supertag logs -f, list services with supertag ps, and stop with supertag down."
    );
    retire_removed_hosts(&state, config).await;
    // The healthy services keep running and the supervisor keeps retrying the others, but the
    // start this command asked for did not fully happen.
    let failing: Vec<&str> = status
        .services
        .iter()
        .filter(|service| service.kind == HOST && service.failing.is_some())
        .map(|service| service.name.as_str())
        .collect();
    ensure!(
        failing.is_empty(),
        "Worklet {} did not become ready; the other services keep running, and SuperTag starts it again with a growing delay",
        crate::terminal::text(&failing.join(", "))
    );
    Ok(())
}

/// Removes the state of host services supertag.yaml no longer names once their Worker Host is
/// revoked, and says what retires the others. A failure here leaves SuperTag running.
async fn retire_removed_hosts(state: &Path, config: &local_config::Config) {
    let configured = config.hosts.iter().map(|host| host.name.clone()).collect();
    let local = local::connection(state).ok();
    let check = async |host_id: &str| {
        use crate::removed_hosts::Registration;
        let (url, token) = local
            .as_ref()
            .context("the local Control Plane is not running")?;
        let endpoint = crate::network::endpoint(url.clone()).await?;
        let mut client = OperatorClient::new(crate::network::operator_channel(&endpoint).await?);
        match client
            .get_host(crate::request(
                GetHostRequest {
                    host_id: host_id.into(),
                },
                token,
            )?)
            .await
        {
            Ok(host) => {
                let host = host.into_inner();
                Ok(
                    if host.revoked_at_ms.is_some() || host.removed_at_ms.is_some() {
                        Registration::Retired
                    } else {
                        Registration::Active
                    },
                )
            }
            Err(status) if status.code() == tonic::Code::NotFound => Ok(Registration::Retired),
            Err(status) => Err(anyhow::Error::from(status)),
        }
    };
    match crate::removed_hosts::retire(
        state,
        &configured,
        local.as_ref().map(|(url, _)| url.as_str()),
        check,
    )
    .await
    {
        Ok(lines) => {
            for line in lines {
                outln!("{line}");
            }
        }
        Err(error) => outln!(
            "Could not check for host services supertag.yaml no longer names: {}",
            crate::terminal::text(&format!("{error:#}"))
        ),
    }
}

/// A running supervisor's request to bring its hosts to supertag.yaml, written by `supertag up`
/// when the file's Control Plane, Gateway and file-wide settings did not change. The supervisor
/// reads the file again, stops the hosts it no longer names and those in `restart`, starts the
/// new and restarted ones, and resizes the others in place.
#[derive(Serialize, Deserialize)]
pub struct ServicesRequest {
    /// The file digest the supervisor records once it applied the request.
    pub fingerprint: String,
    /// The hosts whose settings changed, beyond their `concurrency`.
    pub restart: BTreeSet<String>,
    /// Each configured host's digest, which the supervisor records with it.
    pub host_digests: BTreeMap<String, String>,
}

pub const SERVICES_REQUEST: &str = "services-request.json";

/// Read and remove a pending request. A request that cannot be read is removed and ignored:
/// the next `supertag up` writes it again.
pub fn take_services_request(directory: &Path) -> Option<ServicesRequest> {
    let path = directory.join(SERVICES_REQUEST);
    fs::symlink_metadata(&path).ok()?;
    let request = read_bounded(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let _ = remove_if_present(&path);
    request
}

/// Remove a request no supervisor applied. A new supervisor starts with its file's settings,
/// so an older request must not change it.
pub fn clear_services_request(directory: &Path) -> io::Result<()> {
    remove_if_present(&directory.join(SERVICES_REQUEST))
}

/// The running hosts `keep` selects, by name, joined for a message.
fn host_names(status: &SupervisorStatus, keep: impl Fn(&str) -> bool) -> String {
    let names: Vec<&str> = status
        .services
        .iter()
        .filter(|service| service.kind == HOST && keep(&service.name))
        .map(|service| service.name.as_str())
        .collect();
    if names.is_empty() {
        "this machine's Worker Hosts".into()
    } else {
        crate::terminal::text(&names.join(", "))
    }
}

/// What `supertag up` does to each host when only hosts changed.
#[derive(Debug, Default, PartialEq, Eq)]
struct HostChanges {
    /// Hosts the file adds.
    start: Vec<String>,
    /// Hosts whose settings changed beyond `concurrency`.
    restart: Vec<String>,
    /// Hosts the file no longer names.
    stop: Vec<String>,
}

fn host_changes(status: &SupervisorStatus, config: &local_config::Config) -> HostChanges {
    let running: Vec<&str> = status
        .services
        .iter()
        .filter(|service| service.kind == HOST)
        .map(|service| service.name.as_str())
        .collect();
    let mut changes = HostChanges::default();
    for host in &config.hosts {
        if !running.contains(&host.name.as_str()) {
            changes.start.push(host.name.clone());
        } else if status.hosts.get(&host.name) != config.host_digests.get(&host.name) {
            changes.restart.push(host.name.clone());
        }
    }
    for name in running {
        if !config.hosts.iter().any(|host| host.name == name) {
            changes.stop.push(name.to_owned());
        }
    }
    changes
}

/// Start, stop, restart and resize hosts in the running supervisor, leaving the unchanged ones
/// and their Task Attempts alone. A host that stops or restarts is drained first, and waited
/// for until its Task Attempts finish, unless `force`.
async fn change_hosts(
    state: &Path,
    status: &SupervisorStatus,
    config: &local_config::Config,
    force: bool,
) -> Result<()> {
    let changes = host_changes(status, config);
    let leaving: BTreeSet<&str> = changes
        .restart
        .iter()
        .chain(&changes.stop)
        .map(String::as_str)
        .collect();
    if !leaving.is_empty() && !force {
        wait_for_hosts(state, status, &leaving).await?;
    }
    let request = ServicesRequest {
        fingerprint: config.digest.clone(),
        restart: changes.restart.iter().cloned().collect(),
        host_digests: config.host_digests.clone(),
    };
    write_private(state, SERVICES_REQUEST, &serde_json::to_vec(&request)?)?;
    let pid = status.pid;
    let log_start = log_length(state, SUPERVISOR);
    let applied = wait_ready(state, |status| status.pid == pid && status.fingerprint == request.fingerprint, None, log_start)
        .await
        .context("the running supervisor did not apply the changed settings; run supertag up --force to restart it")?;
    let mut said = false;
    let running = |name: &str| {
        applied
            .services
            .iter()
            .any(|service| service.kind == HOST && service.name == name && service.pid.is_some())
    };
    for (names, done) in [(&changes.start, "Started"), (&changes.restart, "Restarted")] {
        for name in names {
            said = true;
            if running(name) {
                outln!("{done} Worker Host {}.", crate::terminal::text(name));
            } else {
                outln!(
                    "Worker Host {} did not start; see supertag logs {}.",
                    crate::terminal::text(name),
                    crate::terminal::text(name)
                );
            }
        }
    }
    for name in &changes.stop {
        said = true;
        outln!("Stopped Worker Host {}.", crate::terminal::text(name));
    }
    for host in &config.hosts {
        let before = status
            .services
            .iter()
            .find(|service| service.kind == HOST && service.name == host.name)
            .and_then(|service| service.concurrency);
        if let Some(before) = before
            && before != host.concurrency
            && !changes.restart.contains(&host.name)
        {
            said = true;
            outln!(
                "Worker Host {} runs up to {} Task Attempts at once, changed from {before} without a restart.",
                host.name,
                host.concurrency
            );
        }
    }
    if !said {
        outln!("SuperTag already runs with these settings, so it was left alone.");
    } else {
        outln!("The other services kept running.");
    }
    summary(state, &applied);
    Ok(())
}

/// Drain the local hosts in `names` and wait until they run no Task Attempt; a host of a remote
/// Control Plane is waited for through its slot journal. The other hosts keep taking work.
async fn wait_for_hosts(
    state: &Path,
    status: &SupervisorStatus,
    names: &BTreeSet<&str>,
) -> Result<()> {
    let mut selected = status.clone();
    selected
        .services
        .retain(|service| service.kind == HOST && names.contains(service.name.as_str()));
    if let Some(error) = drain(state, &selected, false, Restart::Yes).await? {
        return Err(error.context(
            "could not drain the changed Worker Hosts; run supertag up --force to restart them now",
        ));
    }
    let remote: Vec<&ServiceStatus> = selected
        .services
        .iter()
        .filter(|service| service.remote)
        .collect();
    let started = Instant::now();
    let mut announced = false;
    loop {
        let mut running = Vec::new();
        for service in &remote {
            let directory = service
                .state_directory
                .clone()
                .unwrap_or_else(|| state.join("hosts").join(&service.name));
            let attempts = crate::update::host_journal_attempts(&directory)?;
            if attempts > 0 {
                running.push(format!("{} ({attempts} Task Attempts)", service.name));
            }
        }
        if running.is_empty() {
            return Ok(());
        }
        ensure!(
            started.elapsed() < drain_timeout(),
            "Worker Hosts still run Task Attempts: {}. They keep running with their earlier settings; restart them now with supertag up --force",
            crate::terminal::text(&running.join(", "))
        );
        if !announced {
            outln!(
                "Waiting for running Task Attempts before restarting: {}. Pass --force to restart now.",
                crate::terminal::text(&running.join(", "))
            );
            announced = true;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The Control Plane's lines since `since` that say it migrated the database, so `up` can
/// report an upgrade's schema change.
fn migrations(state: &Path, since: u64) -> Vec<String> {
    let Ok(mut file) = File::open(log_path(state, CONTROL_PLANE)) else {
        return Vec::new();
    };
    let length = file.metadata().map_or(0, |metadata| metadata.len());
    if file
        .seek(SeekFrom::Start(length.saturating_sub(MIGRATION_LOG_BYTES)))
        .is_err()
    {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let since = timestamp(UNIX_EPOCH + Duration::from_millis(since));
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(at, line)| *at >= since.as_str() && line.starts_with(MIGRATED))
        .map(|(_, line)| crate::terminal::text(line))
        .collect()
}

fn summary(state: &Path, status: &SupervisorStatus) {
    if let Some(endpoint) = &status.endpoint {
        outln!("Control Plane: {endpoint}");
    }
    for service in status
        .services
        .iter()
        .filter(|service| service.kind == HOST)
    {
        outln!(
            "Worker Host {}: {}",
            service.name,
            service
                .address
                .as_deref()
                .unwrap_or("unknown Control Plane")
        );
        // The other services run, and the supervisor retries this one.
        if let Some(reason) = &service.failing {
            outln!(
                "  Not ready: {}. SuperTag starts it again with a growing delay; check supertag ps.",
                crate::terminal::text(reason)
            );
        }
    }
    outln!("State: {}", state.display());
}

/// The state directory as a service unit records it.
fn unit_state(state: &Path) -> String {
    state
        .canonicalize()
        .unwrap_or_else(|_| state.to_owned())
        .to_string_lossy()
        .into_owned()
}

fn unit_definition(
    options: &Background,
    config: &local_config::Config,
) -> Result<ServiceDefinition> {
    let state = PathBuf::from(unit_state(&options.state));
    let executable = std::env::current_exe()?;
    let command = vec![
        executable.into_os_string(),
        "up".into(),
        "--foreground".into(),
        "--state-directory".into(),
        state.clone().into_os_string(),
        "--file".into(),
        config.path.clone().into_os_string(),
    ];
    let command = command
        .into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| anyhow::anyhow!("service unit paths must be UTF-8"))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut environment = vec![(MODE_VARIABLE.to_owned(), "service".to_owned())];
    for name in local_config::UNIT_VARIABLES {
        if let Ok(value) = std::env::var(name) {
            environment.push((name.into(), value));
        }
    }
    environment.sort();
    Ok(ServiceDefinition {
        name: UnitName::new(&config.name),
        description: format!("SuperTag services for {}", state.display()),
        working_directory: state.to_string_lossy().into_owned(),
        command,
        log_file: log_path(&state, SUPERVISOR).to_string_lossy().into_owned(),
        environment,
        state: state.to_string_lossy().into_owned(),
    })
}

async fn wait_ready(
    state: &Path,
    ours: impl Fn(&SupervisorStatus) -> bool,
    mut child: Option<&mut std::process::Child>,
    log_start: u64,
) -> Result<SupervisorStatus> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(child) = child.as_deref_mut()
            && let Some(exit) = child.try_wait()?
        {
            bail!(
                "the SuperTag supervisor exited with {exit} before it was ready:\n{}",
                log_tail(state, SUPERVISOR, log_start)
            );
        }
        if let Some(status) = read_status(state).ok().flatten()
            && ours(&status)
            && alive(status.pid)
        {
            return Ok(status);
        }
        ensure!(
            Instant::now() < deadline,
            "SuperTag did not become ready within {} seconds:\n{}",
            READY_TIMEOUT.as_secs(),
            log_tail(state, SUPERVISOR, log_start)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn log_length(state: &Path, service: &str) -> u64 {
    fs::metadata(log_path(state, service)).map_or(0, |metadata| metadata.len())
}

/// The last lines `service` logged since `start`, its log's length before this start, so an
/// earlier run's errors are not reported as this one's; with a hint for a port in use.
fn log_tail(state: &Path, service: &str, start: u64) -> String {
    let text = fs::read(log_path(state, service)).unwrap_or_default();
    let text = String::from_utf8_lossy(text.get(start as usize..).unwrap_or_default());
    let lines: Vec<_> = text.lines().collect();
    let mut tail = lines[lines.len().saturating_sub(20)..].join("\n");
    tail.push_str(&port_taken_hint(&text));
    tail
}

/// For a service that could not listen because another program holds its port, which address
/// that is and what to do; empty otherwise.
fn port_taken_hint(log: &str) -> String {
    if !log.contains("Address already in use") {
        return String::new();
    }
    let taken = log
        .split("could not listen on ")
        .nth(1)
        .and_then(|rest| rest.split(|c: char| c.is_whitespace() || c == ',').next())
        .map(|address| address.trim_end_matches(':'))
        .filter(|address| !address.is_empty());
    let which = match taken {
        Some(address) => format!("Another program is using {address}, which SuperTag listens on."),
        None => "Another program is using a port SuperTag listens on.".to_owned(),
    };
    format!(
        "\n{which} Stop it and run supertag up again. (Before the first supertag up, you can instead choose another port under services.control-plane.ports in supertag.yaml.)"
    )
}

/// Why `stop` stopped a supervisor without draining its hosts through its Control Plane.
struct Undrained {
    /// The Control Plane's release and protocols, when it refused this CLI's protocol.
    peer: Option<(String, Vec<u32>)>,
    error: anyhow::Error,
}

impl Undrained {
    fn new(error: anyhow::Error) -> Self {
        let peer = match error.downcast_ref::<NegotiationError>() {
            Some(NegotiationError::Mismatch(mismatch)) => mismatch
                .peer_build()
                .zip(mismatch.peer_versions())
                .map(|(build, versions)| (build.to_owned(), versions.to_vec())),
            _ => None,
        };
        Self { peer, error }
    }

    /// What `down` or `up` says after stopping the services this way.
    fn notice(&self, status: &SupervisorStatus) -> String {
        let why = match (&self.peer, self.error.downcast_ref::<NegotiationError>()) {
            (Some((build, protocols)), _) => {
                return format!(
                    "Stopped SuperTag {} services ({}) without draining through the Control Plane, because this CLI speaks {}. Their Worklets stopped gracefully; Task Attempts they were running follow the recovery rules.",
                    crate::terminal::text(build),
                    spoken(protocols, None),
                    spoken(PROTOCOL_VERSIONS, Some(PROTOCOL_MINOR))
                );
            }
            (None, Some(NegotiationError::Mismatch(_))) => {
                format!(
                    "this CLI speaks {}",
                    spoken(PROTOCOL_VERSIONS, Some(PROTOCOL_MINOR))
                )
            }
            _ => "this CLI could not reach it".to_owned(),
        };
        format!(
            "Stopped SuperTag {} services without draining through the Control Plane, because {why}: {}. Their Worklets stopped gracefully; Task Attempts they were running follow the recovery rules.",
            release(&status.version, &status.protocols, status.protocol_minor),
            crate::terminal::text(&format!("{:#}", self.error)).trim_end_matches('.')
        )
    }
}

/// Drain this supervisor's local Worker Hosts, then stop it and wait for its state lock. When
/// its Control Plane cannot be reached or speaks another protocol, as after an upgrade, the
/// supervisor is stopped without draining and the reason is returned: it still stops its Worker
/// Hosts gracefully, as it does for every stop. Fails when a host still runs work after the
/// drain timeout and `force` was not given.
async fn stop(
    state: &Path,
    status: Option<&SupervisorStatus>,
    force: bool,
    restart: Restart,
) -> Result<Option<Undrained>> {
    let directory = private_directory(state)?;
    let undrained = match status {
        Some(status) => drain(&directory, status, force, restart)
            .await?
            .map(Undrained::new),
        None => None,
    };
    let manager = ServiceManager::for_platform().ok();
    let unit = status
        .filter(|status| status.mode == "service")
        .map(|status| UnitName::new(&status.instance));
    match (&manager, &unit) {
        (Some(manager), Some(unit))
            if manager.installed(unit) && manager.serves(unit, &unit_state(state)) =>
        {
            manager.stop(unit)?
        }
        _ => {
            if let Some(status) = status {
                let pid = i32::try_from(status.pid)?;
                // SAFETY: the PID belongs to the process holding this state's lock.
                if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
                    let error = io::Error::last_os_error();
                    ensure!(
                        error.raw_os_error() == Some(libc::ESRCH),
                        "stop SuperTag: {error}"
                    );
                }
            }
        }
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        if matches!(inspect(&directory)?, Supervisor::Stopped) {
            return Ok(undrained);
        }
        ensure!(
            Instant::now() < deadline,
            "SuperTag did not stop within {} seconds; see supertag logs supervisor",
            STOP_TIMEOUT.as_secs()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Take no new Task Attempts on this supervisor's local hosts and wait for running ones.
/// Returns why the Control Plane could not drain them, when it could not be reached or
/// refused this CLI's protocol; fails only when running work outlasts the drain timeout.
/// Whether the stop is part of a restart. When the drain gives up, a restart's Worker Hosts take
/// work again, since SuperTag keeps running; a stop's stay drained, so their running Task
/// Attempts finish and the next `supertag down` stops at once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Restart {
    Yes,
    No,
}

async fn drain(
    directory: &Path,
    status: &SupervisorStatus,
    force: bool,
    restart: Restart,
) -> Result<Option<anyhow::Error>> {
    let hosts: BTreeSet<String> = status
        .services
        .iter()
        .filter(|service| service.kind == HOST && !service.remote)
        .filter_map(|service| service.host_id.clone())
        .collect();
    if hosts.is_empty() || status.endpoint.is_none() {
        return Ok(None);
    }
    let connected = async {
        let (endpoint, token) = local::connection(directory)?;
        let target = crate::network::endpoint(endpoint).await?;
        // Keep the negotiation error unwrapped, so the caller can name the peer's release.
        let channel = crate::network::operator_channel(&target).await?;
        Ok::<_, anyhow::Error>((OperatorClient::new(channel), token))
    };
    let (mut client, token) = match connected.await {
        Ok(connected) => connected,
        Err(error) => return Ok(Some(error)),
    };
    for host_id in &hosts {
        match client
            .set_host_draining(crate::request(
                SetHostDrainingRequest {
                    host_id: host_id.clone(),
                    draining: true,
                },
                &token,
            )?)
            .await
        {
            // Recorded at once, so the next supervisor returns it to service even if a later
            // host cannot be drained.
            Ok(_) => mark_drained(directory, &BTreeSet::from([host_id.clone()]))?,
            Err(error) if error.code() == tonic::Code::NotFound => continue,
            Err(error) => {
                return Ok(Some(
                    anyhow::Error::from(error).context(format!("drain Worker Host {host_id}")),
                ));
            }
        }
    }
    if force {
        return Ok(None);
    }
    let started = Instant::now();
    let mut reported: Option<Instant> = None;
    // Ctrl-C while waiting stops waiting, not the command, as the TypeScript CLI did. The
    // handler exists before the first message, so an interrupt after it is never lost.
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    loop {
        let mut running = Vec::new();
        for host_id in &hosts {
            let attempts = match client
                .get_host(crate::request(
                    GetHostRequest {
                        host_id: host_id.clone(),
                    },
                    &token,
                )?)
                .await
            {
                Ok(host) => host.into_inner().active_attempts,
                Err(error) if error.code() == tonic::Code::NotFound => 0,
                Err(error) => {
                    return Ok(Some(
                        anyhow::Error::from(error).context(format!("read Worker Host {host_id}")),
                    ));
                }
            };
            if attempts > 0 {
                running.push(format!("{host_id} ({attempts} Task Attempts)"));
            }
        }
        if running.is_empty() {
            return Ok(None);
        }
        if started.elapsed() >= drain_timeout() && restart == Restart::No {
            bail!(
                "Worker Hosts still run Task Attempts: {}. SuperTag remains running; stop now with supertag down --force",
                running.join(", ")
            );
        }
        if started.elapsed() >= drain_timeout() {
            // SuperTag keeps running, so its Worker Hosts take work again rather than stay
            // drained until the next restart.
            for host_id in &hosts {
                match client
                    .set_host_draining(crate::request(
                        SetHostDrainingRequest {
                            host_id: host_id.clone(),
                            draining: false,
                        },
                        &token,
                    )?)
                    .await
                {
                    Ok(_) => {}
                    Err(error) if error.code() == tonic::Code::NotFound => {}
                    Err(error) => {
                        return Err(anyhow::Error::from(error)
                            .context(format!("resume Worker Host {host_id}")));
                    }
                }
            }
            clear_drained_hosts(directory)?;
            bail!(
                "Worker Hosts still run Task Attempts: {}. SuperTag remains running and its Worker Hosts take work again; stop now with supertag down --force",
                running.join(", ")
            );
        }
        if reported.is_none_or(|at| at.elapsed() >= DRAIN_PROGRESS) {
            let before = match restart {
                Restart::Yes => "restarting",
                Restart::No => "stopping",
            };
            outln!(
                "Waiting for running Task Attempts before {before}: {}. Press Ctrl-C or pass --force to stop waiting.",
                running.join(", ")
            );
            reported = Some(Instant::now());
        }
        tokio::select! {
            _ = interrupt.recv() => {
                outln!(
                    "Stopped waiting for {}; running Task Attempts follow the recovery rules.",
                    running.join(", ")
                );
                return Ok(None);
            }
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
    }
}

fn drain_timeout() -> Duration {
    #[cfg(feature = "test-fixtures")]
    if let Some(seconds) = std::env::var("SUPERTAG_TEST_DOWN_DRAIN_SECONDS")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return Duration::from_secs(seconds);
    }
    DRAIN_TIMEOUT
}

#[derive(Args)]
pub struct DownArgs {
    /// Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
    /// supertag.yaml, or a directory that holds one, naming the service unit to remove.
    #[arg(short = 'f', long = "file")]
    file: Option<PathBuf>,
    /// Also uninstall the per-user service unit.
    #[arg(long)]
    remove_services: bool,
    /// Do not wait for running Task Attempts.
    #[arg(long)]
    force: bool,
}

/// `supertag down`: drain local hosts, stop the supervisor, and with `--remove-services`
/// uninstall its service unit.
pub async fn down(args: DownArgs) -> Result<()> {
    let state = local_config::state_directory(args.state_directory)?;
    let status = inspect(&state)?;
    let instance = match &status {
        Supervisor::Running(status) => status.instance.clone(),
        _ => local_config::load(args.file, &state)
            .ok()
            .flatten()
            .map_or_else(|| DEFAULT_INSTANCE.to_owned(), |config| config.name),
    };
    let manager = ServiceManager::for_platform().ok();
    let unit = UnitName::new(&instance);
    let present = manager
        .as_ref()
        .is_some_and(|manager| manager.installed(&unit));
    // A unit of this name may serve another state directory; it is never ours to stop.
    let installed = present
        && manager
            .as_ref()
            .is_some_and(|manager| manager.serves(&unit, &unit_state(&state)));
    if present
        && !installed
        && let Some(manager) = &manager
    {
        outln!(
            "Service unit {} runs SuperTag for another state directory, so it was left alone.",
            manager.path(&unit).display()
        );
    }
    let stopped = match &status {
        Supervisor::Running(status) => {
            match stop(&state, Some(status), args.force, Restart::No).await? {
                None => outln!("Stopped SuperTag (process {}).", status.pid),
                Some(undrained) => outln!("{}", undrained.notice(status)),
            }
            true
        }
        Supervisor::Starting => {
            bail!("SuperTag is starting; wait for it, then run supertag down again")
        }
        Supervisor::Stopped => false,
    };
    if let Some(manager) = manager.as_ref().filter(|_| installed) {
        if args.remove_services {
            manager.uninstall(&unit)?;
            outln!("Removed service unit {}.", manager.path(&unit).display());
        } else {
            if manager.loaded(&unit) {
                manager.stop(&unit)?;
            }
            if stopped {
                outln!(
                    "Its service unit starts it again when you log in; supertag down --remove-services removes it."
                );
            }
        }
    }
    let removed = installed && args.remove_services;
    if !stopped && !removed {
        outln!("SuperTag is not running on this machine.");
    }
    Ok(())
}

#[derive(Clone, Copy, Default, ValueEnum)]
pub enum Output {
    #[default]
    Text,
    Json,
}

#[derive(Args)]
pub struct PsArgs {
    /// Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
    /// supertag.yaml, or a directory that holds one.
    #[arg(short = 'f', long = "file")]
    file: Option<PathBuf>,
    /// Print readable text, or JSON for scripts.
    #[arg(long, value_enum, default_value_t)]
    output: Output,
}

#[derive(Serialize)]
struct Row {
    service: String,
    #[serde(rename = "type")]
    kind: String,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worker_host_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    connected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draining: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capacity: Option<u32>,
    /// Attempts that may have executed and keep a slot until an operator resolves them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    uncertain_attempts: Vec<UncertainAttempt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uncertain_total: Option<u32>,
    /// A laptop power risk to the host's running Task Attempts.
    #[serde(skip_serializing_if = "Option::is_none")]
    power_warning: Option<String>,
    /// Why a host stopped for good: the Control Plane fenced or revoked its registration.
    #[serde(skip_serializing_if = "Option::is_none")]
    fenced: Option<String>,
    /// Why the host's Worklet is not running while the supervisor starts it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    failing: Option<String>,
    /// The host's running Worker processes, one per Task Attempt, as its Worklet lists them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    workers: Vec<WorkerRow>,
}

#[derive(Serialize)]
struct WorkerRow {
    pid: u32,
    harness: String,
    slot: String,
    task_id: String,
    attempt_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    tag_id: String,
    /// `starting`, `executing`, or `finalizing`.
    state: &'static str,
    started_at: String,
    running_seconds: u64,
}

impl WorkerRow {
    fn from(worker: supertag_worker_host::RunningWorker, now_ms: u64) -> Self {
        Self {
            started_at: timestamp(UNIX_EPOCH + Duration::from_millis(worker.started_at_ms)),
            running_seconds: now_ms.saturating_sub(worker.started_at_ms) / 1_000,
            state: worker.state.as_str(),
            pid: worker.pid,
            harness: worker.harness,
            slot: worker.slot,
            task_id: worker.task_id,
            attempt_id: worker.attempt_id,
            tag_id: worker.tag_id,
        }
    }
}

/// The Workers a local host's Worklet runs: none when it is stopped, or when its status file
/// names no live Worker of it.
fn worker_rows(service: &ServiceStatus, running: bool) -> Vec<WorkerRow> {
    let (Some(pid), Some(directory), true) = (service.pid, &service.state_directory, running)
    else {
        return Vec::new();
    };
    let now = now_ms();
    supertag_worker_host::running_workers(directory, pid)
        .into_iter()
        .map(|worker| WorkerRow::from(worker, now))
        .collect()
}

/// `90` as `1m 30s`: the largest two units.
fn running_for(seconds: u64) -> String {
    let (days, hours, minutes, seconds) = (
        seconds / 86_400,
        seconds / 3_600 % 24,
        seconds / 60 % 60,
        seconds % 60,
    );
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, _) => format!("{minutes}m {seconds}s"),
        (0, _, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

#[derive(Serialize)]
struct UncertainAttempt {
    task_id: String,
    attempt_id: String,
    reason: String,
    since: Option<String>,
    cancelled: bool,
    cleanup_observed: bool,
    /// The command that records the operator's decision once execution is known to have stopped.
    recover: String,
}

impl UncertainAttempt {
    fn from(attempt: &supertag_protocol::v2::HostUncertainAttempt) -> Self {
        // A cancelled Task can only be marked failed; the host's own report of stopped
        // execution stands in for the operator's confirmation.
        let decision = if attempt.cancelled { "failed" } else { "retry" };
        let confirm = if attempt.cleanup_observed {
            ""
        } else {
            " --confirmed-stopped"
        };
        Self {
            recover: format!(
                "supertag task resolve-attempt {} {} --decision {decision} --evidence TEXT{confirm}",
                attempt.task_id, attempt.attempt_id
            ),
            task_id: attempt.task_id.clone(),
            attempt_id: attempt.attempt_id.clone(),
            reason: attempt.reason.clone(),
            since: (attempt.since_ms > 0)
                .then(|| timestamp(UNIX_EPOCH + Duration::from_millis(attempt.since_ms as u64))),
            cancelled: attempt.cancelled,
            cleanup_observed: attempt.cleanup_observed,
        }
    }
}

#[derive(Serialize)]
struct PsReport {
    state_directory: String,
    supervisor: Option<SupervisorRow>,
    services: Vec<Row>,
}

#[derive(Serialize)]
struct SupervisorRow {
    pid: u32,
    mode: String,
    version: String,
    /// Whether it runs this CLI's build; `supertag up` restarts it with this one when not.
    matches_cli: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
}

/// `supertag ps`: the supervisor and each service it runs, or the configured services as stopped.
pub async fn ps(args: PsArgs) -> Result<()> {
    let state = local_config::state_directory(args.state_directory)?;
    let named_file = args.file.is_some();
    let supervisor = inspect(&state)?;
    let mut services = Vec::new();
    let mut supervisor_row = None;
    match &supervisor {
        Supervisor::Running(status) => {
            let unit = (status.mode == "service")
                .then(|| ServiceManager::for_platform().ok())
                .flatten()
                .map(|manager| {
                    manager
                        .path(&UnitName::new(&status.instance))
                        .display()
                        .to_string()
                });
            supervisor_row = Some(SupervisorRow {
                pid: status.pid,
                mode: status.mode.clone(),
                version: status.version.clone(),
                matches_cli: same_build(status),
                unit,
            });
            let hosts = host_states(&state, status).await;
            for service in &status.services {
                let running = service.pid.is_some_and(alive);
                let host = service
                    .host_id
                    .as_ref()
                    .and_then(|id| hosts.iter().find(|(host, _)| host == id))
                    .map(|(_, host)| host);
                let connected = host.map(|host| {
                    use supertag_protocol::v2::HostPhase;
                    matches!(
                        host.phase(),
                        HostPhase::Ready | HostPhase::Busy | HostPhase::Draining
                    )
                });
                services.push(Row {
                    service: service.name.clone(),
                    kind: service.kind.clone(),
                    state: match (running, connected) {
                        // Its Worklet stopped for good; the Control Plane's status, if any, is
                        // the other registration's.
                        (false, _) if service.fenced.is_some() => "fenced",
                        (false, _) if service.failing.is_some() => "failing",
                        (false, _) => "stopped",
                        (true, Some(false)) => "unhealthy",
                        (true, _) => "running",
                    },
                    address: service.address.clone(),
                    pid: service.pid.filter(|_| running),
                    worker_host_id: service.host_id.clone(),
                    connected,
                    draining: host.map(|host| host.draining),
                    attempts: host.map(|host| host.active_attempts),
                    capacity: host.map(|host| host.capacity),
                    uncertain_attempts: host
                        .map(|host| {
                            host.uncertain_attempts
                                .iter()
                                .map(UncertainAttempt::from)
                                .collect()
                        })
                        .unwrap_or_default(),
                    uncertain_total: host
                        .map(|host| host.total_uncertain_attempts)
                        .filter(|total| *total > 0),
                    power_warning: None,
                    fenced: service.fenced.clone().filter(|_| !running),
                    failing: service.failing.clone().filter(|_| !running),
                    workers: if service.kind == HOST {
                        worker_rows(service, running)
                    } else {
                        Vec::new()
                    },
                });
            }
            if services
                .iter()
                .any(|row| row.kind == HOST && row.attempts.is_some_and(|count| count > 0))
            {
                let warning = crate::power::warning(crate::power::read().await);
                for row in &mut services {
                    if row.kind == HOST && row.attempts.is_some_and(|count| count > 0) {
                        row.power_warning.clone_from(&warning);
                    }
                }
            }
        }
        Supervisor::Starting | Supervisor::Stopped => {
            let starting = matches!(supervisor, Supervisor::Starting);
            let state_label = if starting { "starting" } else { "stopped" };
            if let Ok(Some(config)) = local_config::load(args.file, &state) {
                if config.plane.is_some() {
                    for name in [CONTROL_PLANE, GATEWAY] {
                        services.push(stopped_row(name, name, state_label));
                    }
                }
                for host in &config.hosts {
                    services.push(stopped_row(&host.name, HOST, state_label));
                }
            }
        }
    }
    let report = PsReport {
        state_directory: state.display().to_string(),
        supervisor: supervisor_row,
        services,
    };
    match args.output {
        Output::Json => crate::terminal::print_json_pretty(&report)?,
        // Nothing runs and nothing is set up: say how to set SuperTag up, not that it stopped.
        Output::Text
            if matches!(supervisor, Supervisor::Stopped)
                && !named_file
                && !supertag_local_state::set_up(&state) =>
        {
            outln!("{}", supertag_local_state::not_set_up(&state))
        }
        Output::Text => out!("{}", format_ps(&report, &supervisor)),
    }
    Ok(())
}

fn stopped_row(name: &str, kind: &str, state: &'static str) -> Row {
    Row {
        service: name.into(),
        kind: kind.into(),
        state,
        address: None,
        pid: None,
        worker_host_id: None,
        connected: None,
        draining: None,
        attempts: None,
        capacity: None,
        uncertain_attempts: Vec::new(),
        uncertain_total: None,
        power_warning: None,
        fenced: None,
        failing: None,
        workers: Vec::new(),
    }
}

async fn host_states(
    state: &Path,
    status: &SupervisorStatus,
) -> Vec<(String, supertag_protocol::v2::WorkerHostStatus)> {
    let mut hosts = Vec::new();
    if status.endpoint.is_none() {
        return hosts;
    }
    let Ok((endpoint, token)) = local::connection(state) else {
        return hosts;
    };
    let Ok(endpoint) = crate::network::endpoint(endpoint).await else {
        return hosts;
    };
    let Ok(channel) = crate::network::operator_channel(&endpoint).await else {
        return hosts;
    };
    let mut client = OperatorClient::new(channel);
    for service in status.services.iter().filter(|service| !service.remote) {
        let Some(host_id) = &service.host_id else {
            continue;
        };
        let Ok(request) = crate::request(
            GetHostRequest {
                host_id: host_id.clone(),
            },
            &token,
        ) else {
            continue;
        };
        if let Ok(host) = client.get_host(request).await {
            hosts.push((host_id.clone(), host.into_inner()));
        }
    }
    hosts
}

/// Each field goes through [`crate::terminal::text`], so a path, name, or address that holds a line
/// break cannot add a line to the table.
fn format_ps(report: &PsReport, supervisor: &Supervisor) -> String {
    use crate::terminal::text;
    let mut out = String::new();
    let state_directory = text(&report.state_directory);
    match (&report.supervisor, supervisor) {
        (Some(row), _) => {
            let how = match (row.mode.as_str(), &row.unit) {
                ("service", Some(unit)) => format!("service unit {}", text(unit)),
                (mode, _) => text(mode),
            };
            out.push_str(&format!(
                "SuperTag {} runs in {state_directory} as process {} ({how}).\n",
                text(&row.version),
                row.pid
            ));
            if !row.matches_cli {
                out.push_str(
                    "It runs a different build than this CLI; supertag up restarts it with this one.\n",
                );
            }
        }
        (None, Supervisor::Starting) => {
            out.push_str(&format!("SuperTag is starting in {state_directory}.\n"));
        }
        _ => out.push_str("SuperTag is not running on this machine.\n"),
    }
    if report.services.is_empty() {
        return out;
    }
    let rows: Vec<[String; 5]> = report
        .services
        .iter()
        .map(|row| {
            let mut detail = Vec::new();
            if let Some(connected) = row.connected {
                detail.push(
                    if connected {
                        "connected"
                    } else {
                        "not connected"
                    }
                    .to_owned(),
                );
            }
            if row.draining == Some(true) {
                detail.push("draining".into());
            }
            if let (Some(attempts), Some(capacity)) = (row.attempts, row.capacity) {
                detail.push(format!("{attempts}/{capacity} Task Attempts"));
            }
            if let Some(total) = row.uncertain_total {
                detail.push(format!("{total} uncertain"));
            }
            [
                text(&row.service),
                text(&row.kind),
                row.state.to_owned(),
                row.address.as_deref().map_or_else(|| "-".into(), text),
                [
                    row.pid.map_or_else(|| "-".into(), |pid| pid.to_string()),
                    detail.join(", "),
                ]
                .join("  ")
                .trim_end()
                .to_owned(),
            ]
        })
        .collect();
    let header = ["SERVICE", "TYPE", "STATE", "ADDRESS", "PROCESS"];
    let widths: Vec<usize> = (0..4)
        .map(|column| {
            rows.iter()
                .map(|row| row[column].len())
                .chain([header[column].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: [&str; 5]| {
        format!(
            "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {}\n",
            cells[0],
            cells[1],
            cells[2],
            cells[3],
            cells[4],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3]
        )
    };
    out.push_str(&line(header));
    for (row, service) in rows.iter().zip(&report.services) {
        out.push_str(&line([&row[0], &row[1], &row[2], &row[3], &row[4]]));
        if let Some(warning) = &service.power_warning {
            out.push_str(&format!("  {}\n", text(warning)));
        }
        if let Some(reason) = &service.fenced {
            out.push_str(&format!(
                "  Stopped for good: {}. Another process registered this Worker Host with its credential, or it was revoked. Stop the other process, then run supertag up.\n",
                text(reason)
            ));
        }
        if let Some(reason) = &service.failing {
            out.push_str(&format!(
                "  Not ready: {}. The supervisor starts it again with a growing delay; see supertag logs.\n",
                text(reason)
            ));
        }
        for worker in &service.workers {
            let tag = if worker.tag_id.is_empty() {
                String::new()
            } else {
                format!(" of Tag {}", text(&worker.tag_id))
            };
            out.push_str(&format!(
                "  Worker {}  {}  slot {}  {} for {}  Task {} Attempt {}{tag}\n",
                worker.pid,
                text(&worker.harness),
                text(&worker.slot),
                worker.state,
                running_for(worker.running_seconds),
                text(&worker.task_id),
                text(&worker.attempt_id),
            ));
        }
    }
    // A slot held by an uncertain Attempt counts as occupied, so a host can look full while
    // nothing runs. Each one is named with the command that frees it.
    for row in &report.services {
        for attempt in &row.uncertain_attempts {
            out.push_str(&format!(
                "{}: Task {} Attempt {} may have executed and keeps a slot ({}{}).\n",
                text(&row.service),
                text(&attempt.task_id),
                text(&attempt.attempt_id),
                text(&attempt.reason),
                attempt
                    .since
                    .as_deref()
                    .map_or_else(String::new, |since| format!(", since {since}")),
            ));
            out.push_str(&format!(
                "  Once you confirm its execution stopped: {}\n",
                text(&attempt.recover)
            ));
        }
        if let Some(total) = row.uncertain_total
            && total as usize > row.uncertain_attempts.len()
        {
            out.push_str(&format!(
                "{}: {} more uncertain Task Attempts; list them with supertag get tasks.\n",
                text(&row.service),
                total as usize - row.uncertain_attempts.len()
            ));
        }
    }
    out
}

#[derive(Args)]
pub struct LogsArgs {
    /// Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
    /// Keep printing new lines until interrupted.
    #[arg(short = 'f', long)]
    follow: bool,
    /// supertag.yaml, or a directory that holds one.
    #[arg(long = "file")]
    file: Option<PathBuf>,
    /// Services to show: supervisor, control-plane, gateway, or a host (default: all).
    services: Vec<String>,
}

/// `supertag logs`: print each service's log, prefixed with its name when several are shown.
pub async fn logs(args: LogsArgs) -> Result<()> {
    let state = local_config::state_directory(args.state_directory)?;
    let mut known: Vec<String> = [SUPERVISOR, CONTROL_PLANE, GATEWAY]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut hosts = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(state.join("logs").join("hosts")) {
        for entry in entries.flatten() {
            if let Some(name) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".log"))
            {
                hosts.insert(name.to_owned());
            }
        }
    }
    if let Ok(Some(config)) = local_config::load(args.file, &state) {
        hosts.extend(config.hosts.into_iter().map(|host| host.name));
    }
    known.extend(hosts);
    for name in &args.services {
        ensure!(
            known.contains(name),
            "{name} is not a service in supertag.yaml or on this machine"
        );
    }
    let chosen: Vec<String> = known
        .into_iter()
        .filter(|name| args.services.is_empty() || args.services.contains(name))
        .collect();
    let prefixed = chosen.len() > 1;
    let mut sources: Vec<LogSource> = chosen
        .into_iter()
        .map(|name| LogSource {
            path: log_path(&state, &name),
            name,
            offset: 0,
            partial: Vec::new(),
        })
        .collect();
    if !args.follow && !sources.iter().any(|source| source.path.exists()) {
        outln!("No logs yet in {}.", state.display());
        return Ok(());
    }
    // Handle interruption before printing anything, so a signal never kills a follower
    // between its first line and its loop.
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    // terminal-safe: LogSource::write_line filters each line.
    let mut stdout = io::stdout().lock();
    for source in &mut sources {
        source.drain(&mut stdout, prefixed)?;
    }
    if !args.follow {
        for source in &mut sources {
            source.finish(&mut stdout, prefixed)?;
        }
        return Ok(());
    }
    drop(stdout);
    loop {
        tokio::select! {
            _ = terminate.recv() => return Ok(()),
            _ = interrupt.recv() => return Ok(()),
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        // terminal-safe: LogSource::write_line filters each line.
        let mut stdout = io::stdout().lock();
        for source in &mut sources {
            source.drain(&mut stdout, prefixed)?;
        }
    }
}

struct LogSource {
    name: String,
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
}

impl LogSource {
    fn drain(&mut self, out: &mut impl io::Write, prefixed: bool) -> Result<()> {
        let Ok(mut file) = File::open(&self.path) else {
            return Ok(());
        };
        let size = file.metadata()?.len();
        if size < self.offset {
            self.offset = 0;
        }
        if size == self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        (&mut file)
            .take(size - self.offset)
            .read_to_end(&mut bytes)?;
        self.offset += bytes.len() as u64;
        self.partial.extend_from_slice(&bytes);
        while let Some(end) = self.partial.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            self.write_line(out, &line[..end], prefixed)?;
        }
        // A service that never ends its line still shows up in bounded pieces.
        if self.partial.len() >= MAX_PARTIAL_LOG_LINE {
            let line = std::mem::take(&mut self.partial);
            self.write_line(out, &line, prefixed)?;
        }
        Ok(out.flush()?)
    }

    fn finish(&mut self, out: &mut impl io::Write, prefixed: bool) -> Result<()> {
        if !self.partial.is_empty() {
            let line = std::mem::take(&mut self.partial);
            self.write_line(out, &line, prefixed)?;
        }
        Ok(out.flush()?)
    }

    /// Logs record text from surfaces, harnesses and remote services, so filter each line.
    fn write_line(&self, out: &mut impl io::Write, line: &[u8], prefixed: bool) -> Result<()> {
        let line = String::from_utf8_lossy(line);
        let line = crate::terminal::text(line.strip_suffix('\r').unwrap_or(&line));
        if prefixed {
            out.write_all(format!("{} | ", crate::terminal::text(&self.name)).as_bytes())?;
        }
        out.write_all(line.as_bytes())?;
        Ok(out.write_all(b"\n")?)
    }
}

/// Longest unterminated log line held back before it is printed anyway.
const MAX_PARTIAL_LOG_LINE: usize = 64 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_port_is_named() {
        let hint = port_taken_hint(
            "Error: could not listen on 127.0.0.1:3434: Address already in use (os error 48)",
        );
        assert!(
            hint.starts_with(
                "\nAnother program is using 127.0.0.1:3434, which SuperTag listens on."
            ),
            "{hint}"
        );
        let hint = port_taken_hint(
            "Error: could not listen on [::1]:3435\n\nCaused by:\n    Address already in use (os error 48)",
        );
        assert!(hint.contains("using [::1]:3435, which"), "{hint}");
        assert!(
            port_taken_hint("Error: bind: Address already in use")
                .contains("a port SuperTag listens on")
        );
        assert_eq!(port_taken_hint("Error: something else"), "");
    }

    #[test]
    fn a_status_removed_while_it_is_read_counts_as_absent() {
        // `supertag down` reads the status in a loop while the supervisor removes it.
        let directory = tempfile::tempdir().unwrap();
        let gone = read_bounded(&directory.path().join(STATUS)).unwrap_err();
        assert!(missing(&gone), "{gone:#}");
        assert!(!missing(&anyhow::anyhow!("invalid supervisor status")));
        assert!(read_status(directory.path()).unwrap().is_none());
    }

    #[test]
    fn ps_fields_cannot_add_a_line() {
        let hostile = "x\nfake line\x1b[2J";
        let row = |service: &str| Row {
            service: service.into(),
            kind: hostile.into(),
            state: "running",
            address: Some(hostile.into()),
            pid: Some(7),
            worker_host_id: None,
            connected: Some(true),
            draining: None,
            attempts: None,
            capacity: None,
            uncertain_attempts: Vec::new(),
            uncertain_total: None,
            power_warning: None,
            fenced: None,
            failing: None,
            workers: Vec::new(),
        };
        let report = PsReport {
            state_directory: format!("/tmp/{hostile}"),
            supervisor: Some(SupervisorRow {
                pid: 1,
                mode: "service".into(),
                version: hostile.into(),
                matches_cli: true,
                unit: Some(hostile.into()),
            }),
            services: vec![row(hostile), row("gateway")],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        assert_eq!(text.lines().count(), 4, "{text}");
        assert!(
            !text.lines().any(|line| line.starts_with("fake line")),
            "{text}"
        );
        assert!(!text.contains('\x1b'), "{text}");
        assert!(text.contains("x fake line [2J"), "{text}");
    }

    #[test]
    fn ps_lists_uncertain_attempts_with_the_command_that_frees_their_slot() {
        use supertag_protocol::v2::HostUncertainAttempt;
        let uncertain = |task: &str, cancelled: bool, cleanup_observed: bool| {
            UncertainAttempt::from(&HostUncertainAttempt {
                task_id: task.into(),
                attempt_id: format!("{task}-attempt"),
                reason: "its lease lapsed".into(),
                since_ms: 1_791_000_000_000,
                cancelled,
                cleanup_observed,
                ..Default::default()
            })
        };
        let host = Row {
            service: "laptop".into(),
            kind: HOST.into(),
            state: "running",
            address: None,
            pid: Some(42),
            worker_host_id: Some("laptop".into()),
            connected: Some(true),
            draining: Some(false),
            attempts: Some(2),
            capacity: Some(2),
            uncertain_attempts: vec![
                uncertain("task-1", false, false),
                uncertain("task-2", true, true),
            ],
            uncertain_total: Some(3),
            power_warning: None,
            fenced: None,
            failing: None,
            workers: Vec::new(),
        };
        let report = PsReport {
            state_directory: "/tmp/state".into(),
            supervisor: None,
            services: vec![host],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        // A full host with nothing running names what holds its slots.
        assert!(text.contains("2/2 Task Attempts, 3 uncertain"), "{text}");
        assert!(
            text.contains(
                "laptop: Task task-1 Attempt task-1-attempt may have executed and keeps a slot (its lease lapsed, since 2026-10-03T"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "  Once you confirm its execution stopped: supertag task resolve-attempt task-1 task-1-attempt --decision retry --evidence TEXT --confirmed-stopped\n"
            ),
            "{text}"
        );
        // A cancelled Task is only marked failed, and the host's report confirms it stopped.
        assert!(
            text.contains(
                "supertag task resolve-attempt task-2 task-2-attempt --decision failed --evidence TEXT\n"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "laptop: 1 more uncertain Task Attempts; list them with supertag get tasks."
            ),
            "{text}"
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json["services"][0]["uncertain_attempts"][0]["recover"],
            "supertag task resolve-attempt task-1 task-1-attempt --decision retry --evidence TEXT --confirmed-stopped"
        );
    }

    #[test]
    fn host_without_uncertain_attempts_shows_nothing_extra() {
        let report = PsReport {
            state_directory: "/tmp/state".into(),
            supervisor: None,
            services: vec![Row {
                service: "laptop".into(),
                kind: HOST.into(),
                state: "running",
                address: None,
                pid: Some(42),
                worker_host_id: Some("laptop".into()),
                connected: Some(true),
                draining: Some(false),
                attempts: Some(0),
                capacity: Some(2),
                uncertain_attempts: Vec::new(),
                uncertain_total: None,
                power_warning: None,
                fenced: None,
                failing: None,
                workers: Vec::new(),
            }],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        assert!(!text.contains("ncertain"), "{text}");
        assert!(
            serde_json::to_value(&report).unwrap()["services"][0]
                .get("uncertain_attempts")
                .is_none()
        );
    }

    #[test]
    fn ps_prints_the_power_warning_under_the_host_row() {
        let report = PsReport {
            state_directory: "/tmp/state".into(),
            supervisor: None,
            services: vec![Row {
                service: "laptop".into(),
                kind: HOST.into(),
                state: "running",
                address: None,
                pid: Some(7),
                worker_host_id: Some("laptop".into()),
                connected: Some(true),
                draining: None,
                attempts: Some(2),
                capacity: Some(4),
                uncertain_attempts: Vec::new(),
                uncertain_total: None,
                power_warning: Some(
                    "warning: Task Attempts are running, but closing the lid will sleep it.".into(),
                ),
                fenced: None,
                failing: None,
                workers: Vec::new(),
            }],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        assert!(
            text.ends_with(
                "7  connected, 2/4 Task Attempts\n  warning: Task Attempts are running, but closing the lid will sleep it.\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn ps_says_why_a_fenced_host_stopped_and_what_to_do() {
        let mut row = stopped_row("laptop", HOST, "fenced");
        row.fenced =
            Some("Worker Host registration generation 2 is no longer current: \x1b[31mred".into());
        let report = PsReport {
            state_directory: "/tmp/state".into(),
            supervisor: None,
            services: vec![row],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        assert!(text.contains("laptop   host  fenced"), "{text}");
        assert!(
            text.contains(
                "  Stopped for good: Worker Host registration generation 2 is no longer current: "
            ),
            "{text}"
        );
        assert!(
            text.contains("Stop the other process, then run supertag up."),
            "{text}"
        );
        assert!(!text.contains('\x1b'), "{text}");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["services"][0]["state"], "fenced");
        assert!(json["services"][0]["fenced"].is_string());
    }

    #[test]
    fn ps_says_why_a_failing_host_is_not_running() {
        let mut row = stopped_row("laptop", HOST, "failing");
        row.failing = Some("Worklet laptop did not become ready".into());
        let report = PsReport {
            state_directory: "/tmp/state".into(),
            supervisor: None,
            services: vec![row],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        assert!(text.contains("laptop   host  failing"), "{text}");
        assert!(
            text.contains(
                "  Not ready: Worklet laptop did not become ready. The supervisor starts it again"
            ),
            "{text}"
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["services"][0]["state"], "failing");
    }

    #[test]
    fn ps_lists_each_worker_under_its_host_row() {
        let worker = supertag_worker_host::RunningWorker {
            pid: 4242,
            harness: "claude-code".into(),
            slot: "0".into(),
            task_id: "task_1".into(),
            attempt_id: "attempt_1".into(),
            tag_id: "tag_1".into(),
            state: supertag_worker_host::RunningState::Executing,
            started_at_ms: 1_000,
        };
        let report = PsReport {
            state_directory: "/tmp/state".into(),
            supervisor: None,
            services: vec![Row {
                service: "laptop".into(),
                kind: HOST.into(),
                state: "running",
                address: None,
                pid: Some(7),
                worker_host_id: Some("laptop".into()),
                connected: Some(true),
                draining: None,
                attempts: Some(1),
                capacity: Some(6),
                uncertain_attempts: Vec::new(),
                uncertain_total: None,
                power_warning: None,
                fenced: None,
                failing: None,
                workers: vec![WorkerRow::from(worker, 1_000 + 754_000)],
            }],
        };
        let text = format_ps(&report, &Supervisor::Stopped);
        assert!(
            text.ends_with(
                "7  connected, 1/6 Task Attempts\n  Worker 4242  claude-code  slot 0  executing for 12m 34s  Task task_1 Attempt attempt_1 of Tag tag_1\n"
            ),
            "{text}"
        );
        let json = serde_json::to_value(&report).unwrap();
        let listed = &json["services"][0]["workers"][0];
        assert_eq!(listed["pid"], 4242);
        assert_eq!(listed["state"], "executing");
        assert_eq!(listed["running_seconds"], 754);
        assert_eq!(listed["started_at"], "1970-01-01T00:00:01.000Z");
    }

    #[test]
    fn worker_run_times_name_their_two_largest_units() {
        assert_eq!(running_for(9), "9s");
        assert_eq!(running_for(90), "1m 30s");
        assert_eq!(running_for(3_725), "1h 2m");
        assert_eq!(running_for(90_000), "1d 1h");
    }

    #[test]
    fn timestamps_are_iso_8601_utc() {
        let time = UNIX_EPOCH + Duration::from_millis(1_762_905_600_123);
        assert_eq!(timestamp(time), "2025-11-12T00:00:00.123Z");
        assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400);
        assert_eq!(timestamp(leap), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn host_logs_live_apart_from_fixed_service_logs() {
        let state = Path::new("/state");
        assert_eq!(
            log_path(state, GATEWAY),
            Path::new("/state/logs/gateway.log")
        );
        assert_eq!(
            log_path(state, "laptop"),
            Path::new("/state/logs/hosts/laptop.log")
        );
    }
}
