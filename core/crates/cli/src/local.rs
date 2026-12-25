use std::{
    ffi::OsString,
    fmt::Write as _,
    fs::{self, DirBuilder, File, OpenOptions},
    future::Future,
    io::{self, Write as _},
    net::SocketAddr,
    os::unix::{
        fs::{DirBuilderExt as _, OpenOptionsExt as _},
        process::ExitStatusExt as _,
    },
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::Arc,
    time::Duration,
};

use crate::{
    lifecycle::{self, ServiceStatus},
    local_config::{Environment, surfaces::Surface},
};
use std::collections::{BTreeMap, BTreeSet};
use supertag_local_state::{
    CREDENTIALS, Credentials, ENDPOINT, GATEWAY_ENDPOINT, STATE_LOCK, loopback_address,
};
pub(crate) use supertag_local_state::{open_private_file, private_directory, read_private};

use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, ChildStdin, Command},
    time,
};
use uuid::Uuid;

const START_TIMEOUT: Duration = Duration::from_secs(15);
// A Worklet registers, reports capacity, and recovers its journal before signaling readiness.
const WORKLET_START_TIMEOUT: Duration = Duration::from_secs(90);
// How long `up` waits for a Control Plane that is migrating its database.
const MIGRATION_TIMEOUT: Duration = Duration::from_secs(3600);
const STOP_TIMEOUT: Duration = Duration::from_secs(12);
const KILL_TIMEOUT: Duration = Duration::from_secs(3);
/// The Control Plane address an enrolled installation keeps across restarts.
const CONTROL_PLANE_ADDRESS: &str = "control-plane-address";
/// The local Gateway's last address, kept across `supertag down` so it comes back on the same
/// port and a desktop app left open reconnects.
const GATEWAY_ADDRESS: &str = "gateway-address";
/// Where the Control Plane tells Worker Hosts their Workers send Attempts' data calls.
const DATA_ENDPOINT: &str = "SUPERTAG_DATA_ENDPOINT";
/// The operator's opt-in bootstrap directory. Only the Control Plane gets it, and only from the
/// environment `supertag up` was launched with, never from `env_file`.
const INITIAL_WORK_DIR: &str = "SUPERTAG_INITIAL_WORK_DIR";
/// The Workspace IDs the operator says name one local repository, for Project recovery. It goes
/// where [`INITIAL_WORK_DIR`] does, from the same place.
const RECOVERY_WORKSPACE_ALIASES: &str = "SUPERTAG_RECOVERY_WORKSPACE_ALIASES";
/// Non-secret variables every local service inherits from the supervisor.
const BASE_ENVIRONMENT: [&str; 8] = [
    "PATH", "HOME", "USER", "LOGNAME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE",
];
/// The HTTP proxy every local service reaches a remote service through, from the process
/// environment, then `env_file`, so a service unit can name it too.
const PROXY_ENVIRONMENT: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy"];
/// The credential vault selection the Gateway's Surface connectors and git delivery's Workspace
/// Credentials use.
pub(crate) const CREDENTIAL_VAULT_ENVIRONMENT: [&str; 6] = [
    "SUPERTAG_CREDENTIAL_VAULT",
    "VAULT_ADDR",
    "VAULT_TOKEN",
    "SUPERTAG_VAULT_MOUNT",
    "SUPERTAG_VAULT_PATH_PREFIX",
    "VAULT_NAMESPACE",
];
/// TLS files a Worker Host uses to reach a remote Control Plane. The supervisor's own enrollment reads
/// the same process variables, so these never come from `env_file`.
const HOST_TLS_ENVIRONMENT: [&str; 3] = [
    "SUPERTAG_SERVER_CA_FILE",
    "SUPERTAG_CLIENT_CERT_FILE",
    "SUPERTAG_CLIENT_KEY_FILE",
];
pub const LOCAL_SERVICE_LIFELINE: &str = "SUPERTAG_LOCAL_SERVICE_LIFELINE";
/// Names the descriptor of the state lock a managed service inherits from its supervisor.
pub const LOCAL_SERVICE_LOCK: &str = "SUPERTAG_LOCAL_SERVICE_LOCK";

/// The state lock's descriptor while this process supervises, or -1. Every service it starts
/// inherits the lock, so the state directory stays locked until the supervisor and every service
/// it started have exited: a Worklet still stopping after its supervisor died keeps the next
/// supervisor from registering its host beside it.
static SUPERVISOR_LOCK: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// Clears [`SUPERVISOR_LOCK`] when supervision ends, however it ends.
struct SupervisorLock;

impl SupervisorLock {
    fn hold(lock: &std::fs::File) -> Self {
        use std::os::fd::AsRawFd as _;
        SUPERVISOR_LOCK.store(lock.as_raw_fd(), std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for SupervisorLock {
    fn drop(&mut self) {
        SUPERVISOR_LOCK.store(-1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// In a managed service, keep the inherited state lock open for this process's lifetime but out
/// of every process it starts, such as a Worklet's harnesses. Runs first in `main`, before any
/// thread starts.
pub fn keep_supervisor_lock() {
    let Some(fd) = std::env::var_os(LOCAL_SERVICE_LOCK)
        .and_then(|value| value.to_str().and_then(|value| value.parse::<i32>().ok()))
    else {
        return;
    };
    // SAFETY: fcntl only sets close-on-exec on a descriptor number; an invalid one fails.
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    // SAFETY: called at the start of `main`, while this process has one thread.
    unsafe { std::env::remove_var(LOCAL_SERVICE_LOCK) };
}

/// Where each managed process writes its timestamped log, and whether its lines also reach this
/// supervisor's terminal, prefixed with the service, as `supertag up --foreground` shows them.
#[derive(Clone)]
struct Logs {
    state: PathBuf,
    echo: bool,
}

impl Logs {
    fn new(state: &Path) -> Result<Self> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(state.join("logs").join("hosts"))?;
        Ok(Self {
            state: state.to_owned(),
            echo: lifecycle::SupervisorMode::current() == lifecycle::SupervisorMode::Foreground,
        })
    }
}

/// One timestamped line in the supervisor's own log, which is its standard error.
fn supervisor_log(line: &str) {
    errln!(
        "{} {line}",
        lifecycle::timestamp(std::time::SystemTime::now())
    );
}

/// Read the endpoint and operator credential for a local CLI invocation.
pub fn connection(state_directory: &Path) -> Result<(String, String)> {
    let local = supertag_local_state::control_plane(state_directory)?
        .context("local SuperTag services are not running")?;
    Ok((local.url, local.token))
}

/// Read the local Gateway's endpoint and the operator credential.
pub fn gateway_connection(state_directory: &Path) -> Result<(String, String)> {
    let local = supertag_local_state::gateway(state_directory)?
        .context("local SuperTag services are not running")?;
    Ok((local.url, local.token))
}

/// What the local services run beyond the Control Plane's API.
struct Extras<'a> {
    /// The environment git delivery's credential vault selection comes from.
    vault: &'a Environment,
    /// Configured Surface connectors and the environment their credential vault comes from.
    surfaces: Option<(&'a BTreeMap<String, Surface>, &'a Environment)>,
}

struct Children {
    logs: Logs,
    control_plane: Option<Service>,
    /// The local Gateway: the endpoint clients connect to, and any configured surfaces.
    gateway: Option<Service>,
    gateway_address: Option<String>,
    /// The Gateway's `--notify` values and the environment their webhook secrets reach it in.
    notify: (Vec<String>, Vec<(String, String)>),
    /// The Control Plane's database: the state directory's SQLite file unless set.
    database: Option<PostgresDatabase>,
    /// What every service gets from [`PROXY_ENVIRONMENT`].
    proxy: Vec<(String, OsString)>,
    /// The Control Plane's `--audit-log`.
    audit_log: Option<String>,
    /// The Control Plane's `--traces`.
    traces: Option<String>,
    /// The Control Plane's time zone for Schedules.
    time_zone: Option<String>,
    /// The Control Plane's partition grace in seconds.
    partition_grace_seconds: Option<u64>,
}

/// A PostgreSQL database for the local Control Plane, and the password it connects with.
struct PostgresDatabase {
    url: String,
    password: Option<String>,
}

/// `SUPERTAG_DATABASE_URL` (the process environment, then `env_file`) wins over the
/// control-plane service's `database`; neither means the state directory's SQLite file.
/// A password secret becomes `PGPASSWORD` unless the environment already sets one.
fn postgres_database(
    configured: Option<&crate::local_config::Database>,
    environment: &Environment,
) -> Result<Option<PostgresDatabase>> {
    let variable = |name: &str| {
        environment
            .variable(name)
            .and_then(|value| value.into_string().ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let url = match (variable("SUPERTAG_DATABASE_URL"), configured) {
        (Some(url), _) => url,
        (None, Some(database)) => database.url.clone(),
        (None, None) => return Ok(None),
    };
    ensure!(
        url.starts_with("postgres://") || url.starts_with("postgresql://"),
        "the local Control Plane database must be a postgresql:// URL"
    );
    let password = match variable("PGPASSWORD") {
        Some(password) => Some(password),
        None => configured
            .and_then(|database| database.password.as_ref())
            .map(|secret| secret.read(environment))
            .transpose()
            .context("read the database password")?,
    };
    Ok(Some(PostgresDatabase { url, password }))
}

struct Service {
    process: Child,
    // Child::wait closes its own stdin handle. Keep the close-on-exec writer
    // separately so only supervisor exit or drop signals EOF to the service.
    _lifeline: ChildStdin,
}

impl Children {
    fn new(directory: &Path) -> Result<Self> {
        Ok(Self {
            logs: Logs::new(directory)?,
            control_plane: None,
            gateway: None,
            gateway_address: None,
            notify: crate::local_config::Notifications::default().resolve(&Environment::default()),
            database: None,
            proxy: proxy_environment(&Environment::default()),
            audit_log: None,
            traces: None,
            time_zone: None,
            partition_grace_seconds: None,
        })
    }

    /// Starts the Control Plane on `listen`, then the Gateway that clients connect to, and returns
    /// the Control Plane's endpoint.
    async fn start_base(
        &mut self,
        executable: &Path,
        directory: &Path,
        credentials: &Credentials,
        listen: SocketAddr,
        extras: Extras<'_>,
    ) -> Result<String> {
        let Extras { vault, surfaces } = extras;
        // The Gateway's listener is bound first: the Control Plane names its address to Worker
        // Hosts as their Workers' data endpoint, and the Gateway serves on this same socket.
        let gateway_listener = gateway_listener(directory)?;
        let gateway_listen = gateway_listener.local_addr()?;
        let mut plane = command(executable, "control-plane");
        plane
            .envs(self.proxy.iter().cloned())
            .args(["--listen", &listen.to_string()])
            .env(
                "SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL",
                &credentials.gateway,
            )
            .env("SUPERTAG_OPERATOR_TOKEN", &credentials.operator);
        pass_initial_work_dir(&mut plane, std::env::var_os(INITIAL_WORK_DIR));
        pass_recovery_aliases(&mut plane, std::env::var_os(RECOVERY_WORKSPACE_ALIASES));
        // A test build's Control Plane clock may run ahead, so a daily review falls due at once.
        #[cfg(feature = "test-fixtures")]
        if let Some(value) = std::env::var_os("SUPERTAG_TEST_CLOCK_OFFSET_FILE") {
            plane.env("SUPERTAG_TEST_CLOCK_OFFSET_FILE", value);
        }
        match &self.database {
            None => {
                let database = directory.join("runtime.sqlite3");
                open_private_file(&database, true)?;
                plane.env("SUPERTAG_DATABASE_URL", sqlite_url(&database)?);
            }
            Some(database) => {
                plane.env("SUPERTAG_DATABASE_URL", &database.url);
                if let Some(password) = &database.password {
                    plane.env("PGPASSWORD", password);
                }
            }
        }
        // Git delivery reads remote Workspaces with the Workspace Credentials in this machine's
        // credential vault.
        plane
            .arg("--git-delivery-directory")
            .arg(directory.join("git-delivery"))
            .env("SUPERTAG_STATE_DIR", directory)
            .envs(vault.selected(CREDENTIAL_VAULT_ENVIRONMENT));
        if let Some(audit_log) = &self.audit_log {
            plane.arg("--audit-log").arg(audit_log);
        }
        if let Some(traces) = &self.traces {
            plane.arg("--traces").arg(traces);
        }
        if let Some(zone) = &self.time_zone {
            plane.env("SUPERTAG_TIME_ZONE", zone);
        }
        if let Some(seconds) = self.partition_grace_seconds {
            plane.env("SUPERTAG_PARTITION_GRACE_SECONDS", seconds.to_string());
        }
        let gateway_url = format!("http://{gateway_listen}");
        if let Some(endpoint) = data_endpoint(vault, Some(&gateway_url)) {
            plane.env(DATA_ENDPOINT, endpoint);
        }
        let address = start_child(
            &mut self.control_plane,
            &mut plane,
            "Control Plane",
            &self.logs,
            lifecycle::CONTROL_PLANE,
            START_TIMEOUT,
        )
        .await?;
        let endpoint = format!("http://{}", loopback_address(&address)?);

        let mut gateway = command(executable, "gateway");
        gateway
            .envs(self.proxy.iter().cloned())
            .args(["--control-plane", &endpoint])
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &credentials.gateway);
        hand_over(&mut gateway, gateway_listener)?;
        for destination in &self.notify.0 {
            gateway.arg("--notify").arg(destination);
        }
        gateway.envs(self.notify.1.iter().map(|(name, value)| (name, value)));
        #[cfg(feature = "test-fixtures")]
        for name in ["SUPERTAG_TEST_NOTIFY_LOOPBACK_HTTP"] {
            if let Some(value) = std::env::var_os(name) {
                gateway.env(name, value);
            }
        }
        // Configured Surface connectors read their secrets from the credential vault that
        // `supertag setup surface` wrote: this state directory's file, unless Vault is selected.
        if let Some((surfaces, environment)) = surfaces {
            let mut connected = false;
            for (name, surface) in surfaces {
                if let Some((args, variables)) = surface.gateway(name, directory)? {
                    gateway.args(args).envs(variables);
                    connected = true;
                }
            }
            // Slack notify destinations post as a Slack Surface Account. Without a Slack
            // location the Gateway runs no Slack connector, so name the account to post as.
            if let Some(variables) =
                crate::local_config::surfaces::notify_slack_account(surfaces, &self.notify.0)?
            {
                gateway.envs(variables);
                connected = true;
            }
            if connected {
                gateway
                    .env("SUPERTAG_STATE_DIR", directory)
                    .envs(environment.selected(CREDENTIAL_VAULT_ENVIRONMENT));
                #[cfg(feature = "test-fixtures")]
                for name in [
                    "SUPERTAG_TEST_SLACK_API_URL",
                    "SUPERTAG_TEST_GITHUB_API_URL",
                    "SUPERTAG_TEST_LINEAR_API_URL",
                    "SUPERTAG_TEST_LARK_ORIGIN",
                    "SUPERTAG_TEST_MICROSOFT_TEAMS_ORIGIN",
                ] {
                    if let Some(value) = std::env::var_os(name) {
                        gateway.env(name, value);
                    }
                }
            }
        }
        let address = start_child(
            &mut self.gateway,
            &mut gateway,
            "Gateway",
            &self.logs,
            lifecycle::GATEWAY,
            START_TIMEOUT,
        )
        .await?;
        // The Gateway holds its listener now; this process's copy closes with the command.
        drop(gateway);
        let gateway_address = loopback_address(&address)?;
        ensure!(
            gateway_address == gateway_listen,
            "the local Gateway listens on {gateway_address}, not on {gateway_listen}, which the Control Plane names as the data endpoint"
        );
        let gateway_endpoint = format!("http://{gateway_address}");
        write_private(
            directory,
            GATEWAY_ADDRESS,
            gateway_address.to_string().as_bytes(),
        )?;
        write_private(directory, GATEWAY_ENDPOINT, gateway_endpoint.as_bytes())?;
        self.gateway_address = Some(gateway_endpoint);
        Ok(endpoint)
    }

    /// The Control Plane and Gateway rows of the supervisor status file.
    fn base_status(&self, endpoint: &str) -> Vec<ServiceStatus> {
        let mut services = Vec::new();
        if let Some(service) = &self.control_plane {
            services.push(ServiceStatus {
                name: lifecycle::CONTROL_PLANE.into(),
                kind: lifecycle::CONTROL_PLANE.into(),
                pid: service.process.id(),
                address: Some(endpoint.to_owned()),
                host_id: None,
                remote: false,
                concurrency: None,
                state_directory: None,
                fenced: None,
                failing: None,
            });
        }
        if let Some(service) = &self.gateway {
            services.push(ServiceStatus {
                name: lifecycle::GATEWAY.into(),
                kind: lifecycle::GATEWAY.into(),
                pid: service.process.id(),
                address: self.gateway_address.clone(),
                host_id: None,
                remote: false,
                concurrency: None,
                state_directory: None,
                fenced: None,
                failing: None,
            });
        }
        services
    }

    async fn stop(&mut self) -> Result<()> {
        let mut failures = Vec::new();
        for (name, child) in [
            ("Gateway", self.gateway.as_mut()),
            ("Control Plane", self.control_plane.as_mut()),
        ] {
            if let Some(child) = child
                && let Err(error) = stop_child(&mut child.process, name).await
            {
                failures.push(format!("{name}: {error:#}"));
            }
        }
        ensure!(
            failures.is_empty(),
            "failed to stop local services: {}",
            failures.join("; ")
        );
        Ok(())
    }
}

/// The proxy variables a service gets: the process environment's, then `env_file`'s.
fn proxy_environment(environment: &Environment) -> Vec<(String, OsString)> {
    environment
        .selected(PROXY_ENVIRONMENT)
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

/// Hands the Control Plane the process environment's [`INITIAL_WORK_DIR`]; empty counts as unset.
fn pass_initial_work_dir(plane: &mut Command, directory: Option<OsString>) {
    if let Some(directory) = directory.filter(|directory| !directory.is_empty()) {
        plane.env(INITIAL_WORK_DIR, directory);
    }
}

/// Hands the Control Plane the process environment's [`RECOVERY_WORKSPACE_ALIASES`] as it is, for
/// the Control Plane to check; empty counts as unset.
fn pass_recovery_aliases(plane: &mut Command, aliases: Option<OsString>) {
    if let Some(aliases) = aliases.filter(|aliases| !aliases.is_empty()) {
        plane.env(RECOVERY_WORKSPACE_ALIASES, aliases);
    }
}

fn command(executable: &Path, mode: &str) -> Command {
    let mut command = Command::new(executable);
    command
        .arg(mode)
        .env_clear()
        .envs(
            BASE_ENVIRONMENT
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
        )
        .env(LOCAL_SERVICE_LIFELINE, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let lock = SUPERVISOR_LOCK.load(std::sync::atomic::Ordering::SeqCst);
    if lock >= 0 {
        command.env(LOCAL_SERVICE_LOCK, lock.to_string());
        // SAFETY: the closure only clears close-on-exec with fcntl, which is async-signal-safe,
        // so it is sound between fork and exec. The supervisor holds the descriptor open.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(lock, libc::F_SETFD, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    command
}

async fn start_child(
    slot: &mut Option<Service>,
    command: &mut Command,
    name: &str,
    logs: &Logs,
    service: &str,
    startup_timeout: Duration,
) -> Result<String> {
    let log = lifecycle::log_path(&logs.state, service);
    let logged_before = fs::metadata(&log).map_or(0, |metadata| metadata.len());
    let mut process = command.spawn().with_context(|| format!("start {name}"))?;
    capture_log(&mut process, logs, service)?;
    let lifeline = process
        .stdin
        .take()
        .context("child lifeline pipe missing")?;
    let child = &mut slot
        .insert(Service {
            process,
            _lifeline: lifeline,
        })
        .process;
    let stdout = child
        .stdout
        .take()
        .context("child readiness pipe missing")?;
    let mut stdout = BufReader::new(stdout);
    let mut line = String::new();
    let mut waited = Duration::ZERO;
    let read = loop {
        let read = time::timeout(
            startup_timeout,
            (&mut stdout).take(256).read_line(&mut line),
        )
        .await;
        waited += startup_timeout;
        // A Control Plane migrating a large database takes longer than any start; stopping it
        // would roll the migration back and the next start would begin it again, so wait for it
        // while it runs, up to an hour.
        let migrating = read.is_err()
            && waited < MIGRATION_TIMEOUT
            && matches!(child.try_wait(), Ok(None))
            && log_since(&log, logged_before).is_some_and(|logged| {
                logged.contains(supertag_control_plane::MIGRATING)
                    && !logged.contains(lifecycle::MIGRATED)
            });
        if !migrating {
            break read;
        }
    };
    if read.is_err() {
        time::sleep(Duration::from_millis(200)).await;
        let reason = last_error_since(&log, logged_before)
            .map(|reason| format!(": {reason}"))
            .unwrap_or_default();
        bail!("{name} did not become ready{reason}");
    }
    read??;
    if !line.ends_with('\n') {
        // Say why when it exited, such as a database a newer release migrated.
        let exited = time::timeout(Duration::from_secs(5), child.wait())
            .await
            .is_ok();
        time::sleep(Duration::from_millis(200)).await;
        let reason = exited
            .then(|| last_error(&lifecycle::log_path(&logs.state, service)))
            .flatten()
            .map(|reason| format!(": {reason}"))
            .unwrap_or_default();
        bail!("{name} did not report readiness{reason}");
    }
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
    });
    Ok(line.trim().to_owned())
}

/// The last error a service logged, without its timestamp.
fn last_error(log: &Path) -> Option<String> {
    last_error_since(log, 0)
}

/// The last `Error: ` line written to `log` after its first `offset` bytes.
/// What the service logged after `offset`.
fn log_since(log: &Path, offset: u64) -> Option<String> {
    let text = fs::read(log).ok()?;
    Some(String::from_utf8_lossy(text.get(usize::try_from(offset).ok()?..)?).into_owned())
}

fn last_error_since(log: &Path, offset: u64) -> Option<String> {
    let text = fs::read(log).ok()?;
    let text = String::from_utf8_lossy(text.get(usize::try_from(offset).ok()?..)?);
    text.lines().rev().take(50).find_map(|line| {
        line.split_once("Error: ")
            .map(|(_, error)| error.to_owned())
    })
}

/// Append a child's stderr to the named service's log.
fn capture_log(process: &mut tokio::process::Child, logs: &Logs, service: &str) -> Result<()> {
    if let Some(stderr) = process.stderr.take() {
        let path = lifecycle::log_path(&logs.state, service);
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .with_context(|| format!("open {}", path.display()))?;
        tokio::spawn(copy_log(
            stderr,
            tokio::fs::File::from_std(file),
            logs.echo.then(|| service.to_owned()),
        ));
    }
    Ok(())
}

/// Append one timestamped line to a service's log, and with `echo` also to this terminal.
fn note_line(logs: &Logs, service: &str, line: &str) -> Result<()> {
    let path = lifecycle::log_path(&logs.state, service);
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    let line = line.replace('\n', " ");
    writeln!(
        file,
        "{} {line}",
        lifecycle::timestamp(std::time::SystemTime::now())
    )?;
    if logs.echo {
        errln!("{service} | {}", crate::terminal::text(&line));
    }
    Ok(())
}

/// Copy a child's stderr into its log, one ISO 8601 timestamp per line, and with `echo` also to
/// this terminal prefixed by the service name.
async fn copy_log(
    stderr: tokio::process::ChildStderr,
    mut file: tokio::fs::File,
    echo: Option<String>,
) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(64 * 1024)
            .read_until(b'\n', &mut line)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if !line.ends_with(b"\n") {
            line.push(b'\n');
        }
        let mut stamped = lifecycle::timestamp(std::time::SystemTime::now()).into_bytes();
        stamped.push(b' ');
        stamped.extend_from_slice(&line);
        let _ = file.write_all(&stamped).await;
        if let Some(service) = &echo {
            // Service output records text from surfaces and harnesses; filter it for the terminal.
            let text = String::from_utf8_lossy(&line);
            errln!(
                "{service} | {}",
                crate::terminal::text(text.trim_end_matches('\n').trim_end_matches('\r'))
            );
        }
    }
    let _ = file.flush().await;
}

/// Stop a service: SIGTERM, then SIGKILL once it has had [`STOP_TIMEOUT`] to stop. A service
/// killed this way still counts as stopped, since nothing of it runs; the supervisor's log says so.
async fn stop_child(child: &mut Child, name: &str) -> Result<()> {
    stop_child_within(child, name, STOP_TIMEOUT).await
}

async fn stop_child_within(child: &mut Child, name: &str, deadline: Duration) -> Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    let pid = i32::try_from(child.id().context("child PID missing")?)?;
    // SAFETY: the positive PID comes from a child whose wait handle we hold.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            force_reap(child)
                .await
                .context("kill child after SIGTERM failed")?;
            return Err(error).context("send SIGTERM");
        }
    }
    match time::timeout(deadline, child.wait()).await {
        Ok(exit) => successful_exit(exit?),
        Err(_) => {
            force_reap(child)
                .await
                .context("kill child after shutdown timeout")?;
            supervisor_log(&format!(
                "{name} did not stop within {} seconds of SIGTERM, so it was killed",
                deadline.as_secs_f32()
            ));
            Ok(())
        }
    }
}

async fn force_reap(child: &mut Child) -> Result<()> {
    child.start_kill()?;
    time::timeout(KILL_TIMEOUT, child.wait())
        .await
        .context("killed child did not exit")??;
    Ok(())
}

fn successful_exit(exit: ExitStatus) -> Result<()> {
    ensure!(
        exit.success() || exit.signal() == Some(libc::SIGTERM),
        "child exited with {exit}"
    );
    Ok(())
}

/// The local services' credential bundle, created on first start.
fn load_or_create_credentials(directory: &Path) -> Result<Credentials> {
    let path = directory.join(CREDENTIALS);
    match fs::symlink_metadata(&path) {
        Ok(_) => Credentials::load(directory),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let enrolled =
                || supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
            let credentials = Credentials {
                gateway: enrolled(),
                operator: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
                host: enrolled(),
            };
            let bytes = serde_json::to_vec(&json!({
                "gateway_credential": credentials.gateway,
                "operator_token": credentials.operator,
                "host_credential": credentials.host,
            }))?;
            write_private(directory, CREDENTIALS, &bytes)?;
            Ok(credentials)
        }
        Err(error) => Err(error).context("inspect local credential bundle"),
    }
}

fn announce(directory: &Path, endpoint: &str) -> Result<()> {
    let endpoint = format!("{endpoint}\n");
    write_private(directory, ENDPOINT, endpoint.as_bytes())?;
    // terminal-safe: the endpoint this process bound, read by the parent as a handshake.
    let mut stdout = io::stdout().lock();
    stdout.write_all(endpoint.as_bytes())?;
    stdout.flush()?;
    Ok(())
}

fn remove_endpoint(directory: &Path) -> Result<()> {
    for name in [ENDPOINT, GATEWAY_ENDPOINT] {
        match fs::remove_file(directory.join(name)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("remove local {name}")),
        }
    }
    Ok(())
}

/// A Worker Host harness's provider variables: paths such as `HOME` for its environment, and keys
/// and tokens in a private file its Worklet reads and deletes at start, so they never sit in an
/// initial environment for `ps eww` or `/proc/<pid>/environ` to show. That closes accidental
/// leaks, not a boundary: the env_file and the host's memory stay readable to its user.
fn provider_credentials(
    directory: &Path,
    name: &str,
    environment: &Environment,
    variables: &[&str],
) -> Result<(Variables, Option<PathBuf>)> {
    let mut secrets = BTreeMap::new();
    let mut plain = Vec::new();
    for (variable, value) in environment.selected(variables.iter().copied()) {
        if supertag_worker_host::is_provider_secret(variable) {
            let value = value
                .into_string()
                .map_err(|_| anyhow::anyhow!("{variable} is not valid UTF-8"))?;
            secrets.insert(variable, value);
        } else {
            plain.push((variable.to_owned(), value));
        }
    }
    if secrets.is_empty() {
        return Ok((plain, None));
    }
    let file = format!(".{name}.provider-credentials.json");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    write_private(directory, &file, &serde_json::to_vec(&secrets)?)
        .context("write the Worker Host's provider credentials")?;
    Ok((plain, Some(directory.join(file))))
}

pub(crate) fn write_private(directory: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let temporary = directory.join(format!(".{name}.{}.tmp", Uuid::new_v4().simple()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let written = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, directory.join(name))?;
        File::open(directory)?.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(temporary);
    }
    written.with_context(|| format!("write local {name}"))
}

pub(crate) fn sqlite_url(database: &Path) -> Result<String> {
    let mut url = String::from("sqlite://");
    let path = database
        .to_str()
        .context("local database path must be UTF-8")?;
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            write!(url, "%{byte:02X}")?;
        }
    }
    url.push_str("?mode=rw");
    Ok(url)
}

/// One configured Worker Host: its enrollment and its Worklet process, which registers the host
/// once, reports its presence, and runs `concurrency` Worker slots for each of its harnesses.
struct ManagedHost {
    logs: Logs,
    definition: crate::local_config::Host,
    environment: Arc<Environment>,
    endpoint: String,
    directory: PathBuf,
    service: Option<Service>,
    /// Where the running Worklet's output starts in the host's log.
    log_offset: u64,
    /// Why the host stopped for good: the Control Plane fenced or revoked its registration.
    fenced: Option<String>,
    /// Unexpected exits since the Worklet last ran for [`STABLE_RUN`], which space out restarts.
    failures: u32,
    /// When the Worklet last became ready.
    started_at: Option<time::Instant>,
    /// When a Worklet that exited unexpectedly starts again.
    restart_at: Option<time::Instant>,
    /// Why the Worklet is not running while it waits to start again, which status reports.
    failing: Option<String>,
    /// How long a start waits for the Worklet's readiness.
    start_timeout: Duration,
}

impl ManagedHost {
    fn new(
        logs: Logs,
        definition: crate::local_config::Host,
        environment: Arc<Environment>,
        endpoint: String,
        directory: PathBuf,
    ) -> Self {
        Self {
            logs,
            definition,
            environment,
            endpoint,
            directory,
            service: None,
            log_offset: 0,
            fenced: None,
            failures: 0,
            started_at: None,
            restart_at: None,
            failing: None,
            start_timeout: WORKLET_START_TIMEOUT,
        }
    }

    /// One harness's `supertag worklet` arguments, and the variables its Workers need.
    fn harness_arguments(
        &self,
        adapter: &crate::harness::AdapterOptions,
    ) -> Result<(Vec<OsString>, Variables)> {
        let mut args: Vec<OsString> = vec![
            "--control-plane".into(),
            self.endpoint.clone().into(),
            "--state-directory".into(),
            self.directory.clone().into_os_string(),
            // Every Worker of the host keeps its artifacts and Workspace deliveries in the host's
            // one storage directory, which its Worklet serves.
            "--artifact-directory".into(),
            self.directory.join("artifacts").into_os_string(),
            "--attempt-timeout-seconds".into(),
            self.definition.attempt_timeout_seconds.to_string().into(),
        ];
        args.extend(adapter.worker_args());
        for (volume, path) in &self.definition.volumes {
            args.push("--volume".into());
            args.push(format!("{volume}={}", path.display()).into());
        }
        if let Some(path) = &self.definition.skills
            && loads_skills(adapter.harness_kind())
        {
            args.push("--skill-catalog".into());
            args.push(path.clone().into_os_string());
        }
        let mut environment = Vec::new();
        if self.definition.local_vm {
            let names: Vec<&str> =
                supertag_worker_host::ProviderAuthority::local_vm_variables().collect();
            args.push("--local-vm".into());
            environment.extend(
                self.environment
                    .selected(names.iter().copied())
                    .map(|(name, value)| (name.to_owned(), value)),
            );
        }
        // Only this harness's provider credentials, from the shell or env_file: its keys and
        // tokens in a file the Worklet reads and deletes, which only this harness's Workers are
        // assigned. Service tokens and other harnesses' credentials never reach them.
        let (variables, file) = provider_credentials(
            &self.directory,
            &harness_name(adapter.harness_kind()),
            &self.environment,
            adapter.provider_environment()?,
        )?;
        environment.extend(variables);
        if let Some(file) = file {
            args.push("--provider-credentials-file".into());
            args.push(file.into_os_string());
        }
        // Network credentials reach only the Worklet, which assigns them only to the Workers whose
        // egress proxy injects them (Codex, or every Worker of a local-vm host), never a harness.
        for (name, variable) in adapter.network_credentials()? {
            let (_, secret) = self
                .definition
                .network_credentials
                .iter()
                .find(|(configured, _)| *configured == name)
                .with_context(|| format!("network credential {name} has no secret"))?;
            let value = secret
                .read(&self.environment)
                .with_context(|| format!("read network credential {name} ({variable})"))?;
            environment.push((
                supertag_worker_host::egress::credential_source_variable(&name),
                value.into(),
            ));
        }
        Ok((args, environment))
    }

    /// Start the host's Worklet, and wait until it is ready.
    async fn start(&mut self, executable: &Path) -> Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)?;
        let mut harnesses = Vec::new();
        let mut environment = Vec::new();
        for (index, adapter) in self.definition.harnesses.iter().enumerate() {
            let (mut args, variables) = self.harness_arguments(adapter)?;
            if let Some(limit) = self.definition.harness_limits.get(index).copied().flatten() {
                args.extend(["--harness-limit".into(), limit.to_string().into()]);
            }
            harnesses.push(
                args.into_iter()
                    .map(|arg| {
                        arg.into_string()
                            .map_err(|_| anyhow::anyhow!("a Worklet argument is not UTF-8"))
                    })
                    .collect::<Result<Vec<_>>>()?,
            );
            environment.extend(variables);
        }
        write_private(
            &self.directory,
            HARNESS_SET,
            &serde_json::to_vec(&json!({ "harnesses": harnesses }))?,
        )?;
        write_private(
            &self.directory,
            crate::worker_host::CONCURRENCY_FILE,
            self.definition.concurrency.to_string().as_bytes(),
        )?;
        let mut host = command(executable, "worklet");
        host.envs(proxy_environment(&self.environment))
            .args(["--control-plane", &self.endpoint, "--state-directory"])
            .arg(&self.directory)
            .arg("--wait-for-recovery")
            .arg("--concurrency")
            .arg(self.definition.concurrency.to_string())
            .arg("--harness-set")
            .arg(self.directory.join(HARNESS_SET))
            .envs(environment);
        for label in &self.definition.labels {
            host.arg("--label").arg(label);
        }
        host.envs(host_tls_environment(
            self.definition.control_plane_ca.as_deref(),
            |name| std::env::var_os(name),
        ));
        // The Worklet presents the host credential, which it reads from the host's enrollment;
        // its Workers never receive it.
        let name = format!("Worklet {}", self.definition.name);
        let log = lifecycle::log_path(&self.logs.state, &self.definition.name);
        // Where this start's output begins in the host's log, so a failure names its own error.
        let logged_before = fs::metadata(&log).map_or(0, |metadata| metadata.len());
        self.log_offset = logged_before;
        let started = start_child(
            &mut self.service,
            &mut host,
            &name,
            &self.logs,
            &self.definition.name,
            self.start_timeout,
        )
        .await;
        match started {
            Ok(ready) => {
                ensure!(ready == "ready", "invalid Worklet readiness signal");
                self.started_at = Some(time::Instant::now());
                self.failing = None;
                Ok(())
            }
            Err(error) => {
                // Say why, from the error it logged, such as a harness it can't start. The copy
                // into the log may lag the exit by a moment.
                time::sleep(Duration::from_millis(200)).await;
                match last_error_since(&log, logged_before) {
                    Some(reason) => bail!("{name} did not report readiness: {reason}"),
                    None => Err(error),
                }
            }
        }
    }

    /// Start the Worklet, or stop what a failed start left and schedule the next try with a
    /// growing delay. The host's other Worklets keep running either way.
    async fn start_or_retry(&mut self, executable: &Path) {
        let Err(error) = self.start(executable).await else {
            return;
        };
        let name = self.definition.name.clone();
        // Whatever stopped it, such as a full disk or an unreachable Control Plane, may pass.
        if let Some(mut service) = self.service.take() {
            let _ = stop_child(&mut service.process, &format!("Worklet {name}")).await;
        }
        self.schedule_retry(format!("{error:#}"), "could not start");
    }

    /// Record why the Worklet is not running, and when it starts again.
    fn schedule_retry(&mut self, reason: String, what: &str) {
        let name = &self.definition.name;
        self.failures += 1;
        let delay = restart_delay(self.failures);
        let line = format!(
            "Worklet {name} {what}, so it starts again in {} seconds: {reason}",
            delay.as_secs()
        );
        supervisor_log(&line);
        let _ = note_line(&self.logs, name, &line);
        self.failing = Some(reason);
        self.restart_at = Some(time::Instant::now() + delay);
    }

    /// Run `concurrency` Worker slots, shared by the host's harnesses, without a restart: the
    /// Worklet starts raised slots at once, and lets lowered ones finish their running Attempt
    /// before it retires them.
    fn resize(&mut self, concurrency: u32) -> Result<()> {
        write_private(
            &self.directory,
            crate::worker_host::CONCURRENCY_FILE,
            concurrency.to_string().as_bytes(),
        )?;
        if let Some(pid) = self
            .service
            .as_ref()
            .and_then(|service| service.process.id())
        {
            // SAFETY: the PID belongs to a child whose wait handle we hold.
            unsafe { libc::kill(pid as i32, libc::SIGUSR1) };
        }
        self.definition.concurrency = concurrency;
        Ok(())
    }
}

/// Environment variables a service is started with.
type Variables = Vec<(String, OsString)>;

/// The file in a host's state directory that names its harnesses for its Worklet.
const HARNESS_SET: &str = "harness-set.json";

fn harness_name(kind: supertag_protocol::v2::HarnessKind) -> String {
    match kind {
        supertag_protocol::v2::HarnessKind::Unspecified => "adapter".into(),
        kind => kind
            .as_str_name()
            .trim_start_matches("HARNESS_KIND_")
            .to_ascii_lowercase()
            .replace('_', "-"),
    }
}

fn loads_skills(kind: supertag_protocol::v2::HarnessKind) -> bool {
    use supertag_protocol::v2::HarnessKind;
    !matches!(
        kind,
        HarnessKind::OpenaiAgents | HarnessKind::Opencode | HarnessKind::Cursor
    )
}

/// Take the state directory's lock, which allows one supervisor per state directory. A running
/// supervisor makes this one refuse; services a stopped supervisor left still stopping make it
/// wait until they have exited.
async fn lock_state(directory: &Path) -> Result<std::fs::File> {
    let lock = open_private_file(&directory.join(STATE_LOCK), true)?;
    match lock.try_lock() {
        Ok(()) => return Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => {}
        Err(std::fs::TryLockError::Error(error)) => {
            return Err(error).context("lock local state");
        }
    }
    if let lifecycle::Supervisor::Running(status) = lifecycle::inspect(directory)? {
        bail!(
            "SuperTag already runs in {} (process {}), so this supervisor does not start beside it; run supertag up to apply supertag.yaml to it, or supertag down to stop it",
            directory.display(),
            status.pid
        );
    }
    supervisor_log(
        "Another supervisor or the services it started still run on this state directory, so SuperTag starts once they have stopped.",
    );
    let waiting = lock.try_clone()?;
    tokio::task::spawn_blocking(move || waiting.lock())
        .await
        .context("wait for the local state lock")?
        .context("lock local state")?;
    Ok(lock)
}

/// Supervise explicitly configured services. Each named Host owns one credential and journal.
pub async fn configured(
    config: crate::local_config::Config,
    state: PathBuf,
    shutdown: impl Future<Output = ()>,
) -> Result<()> {
    lifecycle::remember_build();
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)?;
    let directory = private_directory(&state)?;
    let lock = lock_state(&directory).await?;
    let _held = SupervisorLock::hold(&lock);
    remove_endpoint(&directory)?;
    // A crashed supervisor leaves its status behind; it must not describe a reused PID.
    lifecycle::forget(&directory)?;
    // A request a previous supervisor never applied would change this one away from the file
    // it starts with.
    lifecycle::clear_services_request(&directory)?;
    let executable = std::env::current_exe()?;
    let environment = Arc::new(config.environment);
    let mut base = Children::new(&directory)?;
    let logs = base.logs.clone();
    let fingerprint = config.digest.clone();
    let plane_digest = config.plane_digest.clone();
    let mut host_digests = config.host_digests.clone();
    let path = config.path.clone();
    let instance = config.name.clone();
    let mut announced: Option<String> = None;
    let mut hosts = Vec::new();
    let mut followers = Vec::new();
    let mut updater = None;
    let updates = config.updates.clone();
    // Checked before anything starts.
    landings(&config.hosts, &environment)?;
    let remote_workspaces: Vec<String> = config
        .hosts
        .iter()
        .flat_map(|host| host.remote_workspaces.clone())
        .collect();
    tokio::pin!(shutdown);
    let credentials = config
        .plane
        .as_ref()
        .map(|_| load_or_create_credentials(&directory))
        .transpose()?;
    let startup = async {
        let endpoint = if let Some(plane) = config.plane {
            // An enrolled installation pins its Control Plane origin. Reuse an initially selected
            // random loopback port on restart instead of silently retargeting credentials.
            let listen = stable_listen(&directory, plane.listen)?;
            base.notify = plane.notify.resolve(&environment);
            base.database = postgres_database(plane.database.as_ref(), &environment)?;
            base.proxy = proxy_environment(&environment);
            base.audit_log.clone_from(&plane.audit_log);
            base.traces.clone_from(&plane.traces);
            base.time_zone.clone_from(&plane.time_zone);
            base.partition_grace_seconds = plane.partition_grace_seconds;
            let endpoint = base
                .start_base(
                    &executable,
                    &directory,
                    credentials.as_ref().expect("local credentials"),
                    listen,
                    Extras {
                        vault: &environment,
                        surfaces: Some((&config.surfaces, &*environment)),
                    },
                )
                .await?;
            write_private(
                &directory,
                CONTROL_PLANE_ADDRESS,
                endpoint
                    .strip_prefix("http://")
                    .expect("loopback origin")
                    .as_bytes(),
            )?;
            if !plane.provision.is_empty() {
                let channel = crate::network::operator_channel(
                    &crate::network::endpoint(endpoint.clone()).await?,
                )
                .await?;
                let differing = crate::manifests::provision(
                    channel,
                    &credentials.as_ref().expect("local credentials").operator,
                    plane.provision,
                )
                .await?;
                // An edit to a provisioned manifest is not applied by `up`: say which ones wait.
                if let Some(line) = crate::manifests::provision_differs(&differing) {
                    supervisor_log(&line);
                }
            }
            Some(endpoint)
        } else {
            None
        };
        // Before any host registers or takes work: a Codex CLI that cannot run Runs, or a
        // configured model its provider does not offer, stops startup here. Every host's checks
        // run together, so they fit within `up`'s readiness wait however many hosts there are.
        let services = HostServices {
            executable: &executable,
            directory: &directory,
            logs: &logs,
            endpoint: endpoint.as_deref(),
            credentials: credentials.as_ref(),
        };
        let definitions = config.hosts;
        followers = services.followers(&definitions, &environment)?;
        hosts = services.start(definitions, &environment).await?;
        if let (Some(endpoint), Some(credentials)) = (&endpoint, &credentials) {
            undrain(&directory, endpoint, &credentials.operator).await?;
            warn_missing_workspaces(endpoint, &credentials.operator, &remote_workspaces).await;
        }
        if let Some(updates) = &updates {
            updater = Some(tokio::spawn(crate::update::follow_releases(
                directory.clone(),
                updates.verify.clone(),
            )));
        }
        if let Some(endpoint) = &endpoint {
            announce(&directory, endpoint)?;
        } else {
            // Host-only machines hold no operator credential and cannot use --state-directory
            // to impersonate an operator on the remote Control Plane.
            // terminal-safe: a fixed readiness line for the parent.
            let mut stdout = io::stdout().lock();
            stdout.write_all(b"ready\n")?;
            stdout.flush()?;
        }
        announced = endpoint;
        Ok::<_, anyhow::Error>(())
    };
    let started = tokio::select! {result=startup=>result.map(|()|true),_=&mut shutdown=>Ok(false)};
    let status = |base: &Children,
                  hosts: &[ManagedHost],
                  fingerprint: &str,
                  host_digests: &BTreeMap<String, String>| {
        let mut services = announced
            .as_deref()
            .map(|endpoint| base.base_status(endpoint))
            .unwrap_or_default();
        for host in hosts {
            services.push(ServiceStatus {
                name: host.definition.name.clone(),
                kind: lifecycle::HOST.into(),
                // The host's Worklet; its Workers are its children.
                pid: host
                    .service
                    .as_ref()
                    .and_then(|service| service.process.id()),
                address: Some(host.endpoint.clone()),
                host_id: Some(host.definition.name.clone()),
                remote: host.definition.control_plane.is_some(),
                concurrency: Some(host.definition.concurrency),
                state_directory: Some(host.directory.clone()),
                fenced: host.fenced.clone(),
                failing: host.failing.clone(),
            });
        }
        lifecycle::record(
            &directory,
            fingerprint,
            &plane_digest,
            host_digests,
            &instance,
            announced.as_deref(),
            services,
        )
    };
    let result = match started.and_then(|started| {
        if started {
            status(&base, &hosts, &fingerprint, &host_digests)?;
        }
        Ok(started)
    }) {
        Ok(true) => {
            let services = HostServices {
                executable: &executable,
                directory: &directory,
                logs: &logs,
                endpoint: announced.as_deref(),
                credentials: credentials.as_ref(),
            };
            let running = Running {
                fingerprint: fingerprint.clone(),
                host_digests: &mut host_digests,
                followers: &mut followers,
            };
            tokio::select! {result=wait_configured(&mut base,&mut hosts,&services,&path,running,&status)=>result,_=&mut shutdown=>Ok(())}
        }
        Ok(false) => Ok(()),
        Err(error) => Err(error),
    };
    if let Some(updater) = updater.take() {
        updater.abort();
    }
    for follower in followers.drain(..) {
        follower.abort();
    }
    let mut failures = Vec::new();
    let mut stops = tokio::task::JoinSet::new();
    for host in &mut hosts {
        if let Some(mut service) = host.service.take() {
            let name = host.definition.name.clone();
            stops.spawn(async move {
                stop_child(&mut service.process, &format!("Worklet {name}"))
                    .await
                    .with_context(|| format!("stop Worklet {name}"))
            });
        }
    }
    while let Some(stopped) = stops.join_next().await {
        if let Err(error) = stopped
            .context("Worklet shutdown task failed")
            .and_then(|r| r)
        {
            failures.push(format!("{error:#}"));
        }
    }
    // Each Worklet reported its host as stopping under its own registration as it stopped.
    if let Err(error) = base.stop().await {
        failures.push(format!("{error:#}"));
    }
    if let Err(error) = remove_endpoint(&directory).and(lifecycle::forget(&directory)) {
        failures.push(format!("{error:#}"));
    }
    drop(lock);
    if !failures.is_empty() {
        return Err(anyhow::anyhow!(
            "local service cleanup failed: {}",
            failures.join("; ")
        ))
        .context(
            result
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| "stopping local services".into()),
        );
    }
    result
}
/// The Control Plane's `SUPERTAG_DATA_ENDPOINT`: the operator's own value (the process
/// environment, then `env_file`) when set, otherwise the URL of the local Gateway the same
/// supervisor runs, so local Workers send their data calls through it. Neither leaves it unset:
/// the Control Plane then names itself.
fn data_endpoint(environment: &Environment, gateway: Option<&str>) -> Option<OsString> {
    environment
        .variable(DATA_ENDPOINT)
        .or_else(|| gateway.map(OsString::from))
}

/// The local Gateway's listener: on its last loopback address when that port is free, otherwise
/// on a new port. `supertag up` binds it and hands it to the Gateway, so no other program can take
/// the port between choosing it and the Gateway serving on it.
fn gateway_listener(directory: &Path) -> Result<std::net::TcpListener> {
    if let Some(address) = read_private(&directory.join(GATEWAY_ADDRESS))
        .ok()
        .and_then(|address| loopback_address(address.trim()).ok())
        // Another program may have taken the port meanwhile; then the Gateway takes a new one.
        && let Ok(listener) = std::net::TcpListener::bind(address)
    {
        return Ok(listener);
    }
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .context("listen for the local Gateway")
}

/// Has the process `command` starts inherit `listener` and name it with `--listen-fd`.
fn hand_over(command: &mut Command, listener: std::net::TcpListener) -> Result<()> {
    use std::os::fd::{AsRawFd as _, OwnedFd};
    let mut socket = OwnedFd::from(listener);
    // The child's standard streams replace descriptors 0 to 2 before the handover runs.
    if socket.as_raw_fd() <= 2 {
        // SAFETY: F_DUPFD_CLOEXEC returns a new descriptor or -1, and touches no memory.
        let duplicate = unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        ensure!(
            duplicate >= 0,
            "keep the local Gateway's listener: {}",
            io::Error::last_os_error()
        );
        // SAFETY: fcntl just returned this open descriptor, which nothing else owns.
        socket = unsafe { std::os::fd::FromRawFd::from_raw_fd(duplicate) };
    }
    let fd = socket.as_raw_fd();
    command.arg("--listen-fd").arg(fd.to_string());
    // SAFETY: the closure only clears close-on-exec with fcntl, which is async-signal-safe, so it
    // is sound between fork and exec. It owns the descriptor, which stays open until then.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(socket.as_raw_fd(), libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

/// The TLS files a Worklet reaches its Control Plane with: the process's TLS variables, with
/// the host's `control-plane-ca` in place of `SUPERTAG_SERVER_CA_FILE` when it sets one.
fn host_tls_environment(
    control_plane_ca: Option<&Path>,
    variable: impl Fn(&str) -> Option<OsString>,
) -> Vec<(&'static str, OsString)> {
    HOST_TLS_ENVIRONMENT
        .into_iter()
        .filter_map(|name| match control_plane_ca {
            Some(ca) if name == "SUPERTAG_SERVER_CA_FILE" => Some((name, ca.into())),
            _ => variable(name).map(|value| (name, value)),
        })
        .collect()
}

fn stable_listen(directory: &Path, configured: SocketAddr) -> Result<SocketAddr> {
    let path = directory.join(CONTROL_PLANE_ADDRESS);
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let address = loopback_address(read_private(&path)?.trim())?;
            ensure!(
                address.ip() == configured.ip()
                    && (configured.port() == 0 || configured.port() == address.port()),
                "the local Control Plane listens on {address}, which its Worker Hosts were enrolled \
                 with, but supertag.yaml now names {configured} in the control-plane service's \
                 ports; set them back to {address}"
            );
            Ok(address)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(configured),
        Err(error) => Err(error.into()),
    }
}
async fn enroll_configured(
    definition: &crate::local_config::Host,
    environment: &Environment,
    endpoint: &str,
    state: &Path,
    local: Option<&Credentials>,
) -> Result<()> {
    let control_plane =
        crate::network::host_endpoint(endpoint.into(), definition.control_plane_ca.clone()).await?;
    match supertag_worker_host::enroll(
        control_plane.clone(),
        state,
        supertag_worker_host::EnrolledRole::Host,
        definition.name.clone(),
        None,
    )
    .await
    {
        Ok(_) => return Ok(()),
        // The enrollment helper checks any stored receipt before asking for an Auth Key.
        // A consumed key is intentionally not required again after a confirmed enrollment.
        Err(error) if error.to_string() == "Auth Key required" => {}
        Err(error) => return Err(error),
    }
    let key = if let Some(credentials) = local {
        use sha2::{Digest, Sha256};
        use supertag_protocol::v2::{
            CreateAuthKeyRequest, PrincipalRole, operator_client::OperatorClient,
        };
        let key = supertag_protocol::new_secret(supertag_protocol::AUTH_KEY_SECRET_PREFIX);
        OperatorClient::new(crate::network::operator_channel(&control_plane).await?)
            .create_auth_key(crate::request(
                CreateAuthKeyRequest {
                    name: join_key_name(&definition.name),
                    role: PrincipalRole::Host.into(),
                    operation_id: Uuid::new_v4().to_string(),
                    key_digest: Sha256::digest(key.as_bytes()).to_vec(),
                    expires_in_ms: 600_000,
                    allowed_tag_ids: vec![],
                    all_tags: true,
                    ..Default::default()
                },
                &credentials.operator,
            )?)
            .await?;
        key
    } else {
        definition
            .key
            .as_ref()
            .context("remote Worker Host needs an Auth Key secret for its first enrollment")?
            .read(environment)?
    };
    supertag_worker_host::enroll(
        control_plane,
        state,
        supertag_worker_host::EnrolledRole::Host,
        definition.name.clone(),
        Some(&key),
    )
    .await?;
    Ok(())
}
/// A fresh name for the one-time key that joins a configured host, since names are never reused.
fn join_key_name(host: &str) -> String {
    let mut name: String = host
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '-') => c,
            _ => '-',
        })
        .take(40)
        .collect();
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        name.insert(0, 'h');
    }
    format!("{name}-join-{}", &Uuid::new_v4().simple().to_string()[..12])
}
async fn wait_configured(
    base: &mut Children,
    hosts: &mut Vec<ManagedHost>,
    services: &HostServices<'_>,
    path: &Path,
    running: Running<'_>,
    status: &impl Fn(&Children, &[ManagedHost], &str, &BTreeMap<String, String>) -> Result<()>,
) -> Result<()> {
    let Running {
        mut fingerprint,
        host_digests,
        followers,
    } = running;
    loop {
        let mut restarted = false;
        // `supertag up` asks to start, stop, restart or resize hosts when only they changed.
        if let Some(request) = lifecycle::take_services_request(services.directory) {
            match crate::local_config::load(Some(path.to_owned()), services.directory)
                .and_then(|config| config.context("supertag.yaml disappeared"))
            {
                Ok(config) => {
                    services
                        .reconfigure(hosts, config, &request.restart, followers)
                        .await?;
                    fingerprint = request.fingerprint;
                    *host_digests = request.host_digests;
                }
                Err(error) => supervisor_log(&format!(
                    "could not apply the changed supertag.yaml; run supertag up --force to restart: {error:#}"
                )),
            }
            restarted = true;
        }
        for (name, service) in [
            ("Control Plane", base.control_plane.as_mut()),
            ("Gateway", base.gateway.as_mut()),
        ] {
            if let Some(service) = service
                && let Some(status) = service.process.try_wait()?
            {
                bail!("{name} exited unexpectedly with {status}");
            }
        }
        for host in hosts.iter_mut() {
            restarted |= supervise_host(host, services.executable).await?;
        }
        if restarted {
            status(base, hosts, &fingerprint, host_digests)?;
        }
        time::sleep(Duration::from_millis(100)).await;
    }
}

/// What a running supervisor changes when `supertag up` asks it to.
struct Running<'a> {
    fingerprint: String,
    host_digests: &'a mut BTreeMap<String, String>,
    followers: &'a mut Vec<tokio::task::JoinHandle<()>>,
}

/// Where the supervisor starts Worker Hosts: at startup, and when `supertag up` adds or
/// changes one.
struct HostServices<'a> {
    executable: &'a Path,
    directory: &'a Path,
    logs: &'a Logs,
    endpoint: Option<&'a str>,
    credentials: Option<&'a Credentials>,
}

/// The repositories this machine lands Sessions into: the local Control Plane's, and those of
/// each remote one, which its hosts land with their Operator Token.
type Landings = (
    crate::delivery_branches::Repositories,
    BTreeMap<(String, Option<PathBuf>, String), crate::delivery_branches::Repositories>,
);

fn landings(
    definitions: &[crate::local_config::Host],
    environment: &Environment,
) -> Result<Landings> {
    let local: crate::delivery_branches::Repositories = definitions
        .iter()
        .filter(|host| host.control_plane.is_none())
        .flat_map(|host| host.session_branches.clone())
        .collect();
    let mut remote: BTreeMap<_, crate::delivery_branches::Repositories> = BTreeMap::new();
    for host in definitions {
        if let (Some(url), Some(token)) = (&host.control_plane, &host.operator_token)
            && !host.session_branches.is_empty()
        {
            let token = token
                .read(environment)
                .with_context(|| format!("read host {}'s operator-token", host.name))?;
            remote
                .entry((url.clone(), host.control_plane_ca.clone(), token))
                .or_default()
                .extend(host.session_branches.clone());
        }
    }
    // Each Control Plane keeps one landing state, named after its URL.
    let urls: BTreeSet<&str> = remote.keys().map(|(url, _, _)| url.as_str()).collect();
    ensure!(
        urls.len() == remote.len(),
        "hosts that land Sessions for one Control Plane name the same control-plane-ca and operator-token"
    );
    Ok((local, remote))
}

impl HostServices<'_> {
    /// Follow each Control Plane whose Sessions the hosts land here, each with its own state.
    fn followers(
        &self,
        definitions: &[crate::local_config::Host],
        environment: &Environment,
    ) -> Result<Vec<tokio::task::JoinHandle<()>>> {
        let (local, remote) = landings(definitions, environment)?;
        crate::delivery_branches::remove_single_state(self.directory);
        let mut followers = Vec::new();
        if let (Some(endpoint), Some(credentials)) = (self.endpoint, self.credentials)
            && !local.is_empty()
        {
            followers.push(tokio::spawn(crate::delivery_branches::follow(
                endpoint.to_owned(),
                None,
                credentials.operator.clone(),
                crate::delivery_branches::state_directory(self.directory, None),
                local,
                supervisor_log,
            )));
        }
        for ((url, server_ca, token), branches) in remote {
            let directory = crate::delivery_branches::state_directory(self.directory, Some(&url));
            followers.push(tokio::spawn(crate::delivery_branches::follow(
                url,
                server_ca,
                token,
                directory,
                branches,
                supervisor_log,
            )));
        }
        Ok(followers)
    }

    /// Check, enroll and start these hosts. Before any host registers or takes work: a Codex
    /// CLI that cannot run Runs, or a configured model its provider does not offer, stops the
    /// start here. Every host's checks run together, so they fit within `up`'s readiness wait
    /// however many hosts there are.
    async fn start(
        &self,
        definitions: Vec<crate::local_config::Host>,
        environment: &Arc<Environment>,
    ) -> Result<Vec<ManagedHost>> {
        let checks = futures_util::future::join_all(definitions.iter().map(async |definition| {
            let host = crate::harness_checks::host_harnesses(definition)?;
            crate::harness_checks::check_host(&host, environment).await
        }))
        .await;
        let mut host_notes: Vec<Vec<String>> = Vec::new();
        for checked in checks {
            host_notes.push(checked?);
        }
        let mut hosts = Vec::new();
        for (definition, notes) in definitions.into_iter().zip(host_notes) {
            let target = definition
                .control_plane
                .clone()
                .or_else(|| self.endpoint.map(str::to_owned))
                .context("host Control Plane is unavailable")?;
            for note in notes {
                note_line(self.logs, &definition.name, &note)?;
            }
            let host_directory = self.directory.join("hosts").join(&definition.name);
            enroll_configured(
                &definition,
                environment,
                &target,
                &host_directory,
                self.credentials
                    .filter(|_| definition.control_plane.is_none()),
            )
            .await?;
            let mut host = ManagedHost::new(
                self.logs.clone(),
                definition,
                environment.clone(),
                target,
                host_directory,
            );
            // A Worklet that misses its readiness does not stop the others: it starts again
            // with a growing delay, and status reports why it is not running.
            host.start_or_retry(self.executable).await;
            hosts.push(host);
        }
        Ok(hosts)
    }

    /// Bring the running hosts to `config`, whose Control Plane and Gateway settings did not
    /// change: stop the hosts it no longer names and those in `restart`, start those it adds
    /// and the restarted ones with their new settings, and resize the others in place. The
    /// unchanged hosts keep running their Attempts; `supertag up` drained the others first.
    async fn reconfigure(
        &self,
        hosts: &mut Vec<ManagedHost>,
        config: crate::local_config::Config,
        restart: &BTreeSet<String>,
        followers: &mut Vec<tokio::task::JoinHandle<()>>,
    ) -> Result<()> {
        let environment = Arc::new(config.environment);
        let named: BTreeSet<&str> = config.hosts.iter().map(|host| host.name.as_str()).collect();
        let mut kept = Vec::new();
        for mut host in std::mem::take(hosts) {
            let name = host.definition.name.clone();
            if named.contains(name.as_str()) && !restart.contains(&name) {
                kept.push(host);
                continue;
            }
            let line = if named.contains(name.as_str()) {
                "settings changed, so the Worklet restarts"
            } else {
                "supertag.yaml no longer names this host, so the Worklet stops"
            };
            let _ = note_line(self.logs, &name, line);
            if let Some(mut service) = host.service.take()
                && let Err(error) =
                    stop_child(&mut service.process, &format!("Worklet {name}")).await
            {
                supervisor_log(&format!("could not stop Worklet {name}: {error:#}"));
            }
        }
        let mut added = Vec::new();
        for definition in &config.hosts {
            match kept
                .iter_mut()
                .find(|host| host.definition.name == definition.name)
            {
                Some(host) if host.definition.concurrency != definition.concurrency => {
                    let _ = note_line(
                        &host.logs,
                        &definition.name,
                        &format!(
                            "concurrency changes from {} to {} without a restart",
                            host.definition.concurrency, definition.concurrency
                        ),
                    );
                    if let Err(error) = host.resize(definition.concurrency) {
                        supervisor_log(&format!(
                            "could not resize Worker Host {}: {error:#}",
                            definition.name
                        ));
                    }
                }
                Some(_) => {}
                None => added.push(definition.clone()),
            }
        }
        // The landing followers follow the hosts' settings as they are now.
        match self.followers(&config.hosts, &environment) {
            Ok(started) => {
                for follower in followers.drain(..) {
                    follower.abort();
                }
                *followers = started;
            }
            Err(error) => supervisor_log(&format!(
                "kept landing Sessions with the earlier settings: {error:#}"
            )),
        }
        // One host that cannot start, such as one whose harness check fails, leaves the others.
        for definition in added {
            let name = definition.name.clone();
            match self.start(vec![definition], &environment).await {
                Ok(started) => kept.extend(started),
                Err(error) => {
                    let line = format!("Worker Host {name} did not start: {error:#}");
                    supervisor_log(&line);
                    let _ = note_line(self.logs, &name, &line);
                }
            }
        }
        // Keep the file's order, as a fresh start does.
        kept.sort_by_key(|host| {
            config
                .hosts
                .iter()
                .position(|definition| definition.name == host.definition.name)
        });
        *hosts = kept;
        if let (Some(endpoint), Some(credentials)) = (self.endpoint, self.credentials) {
            undrain(self.directory, endpoint, &credentials.operator).await?;
        }
        Ok(())
    }
}

/// A Worklet that ran this long counts as healthy again, so its next exit restarts it at once.
const STABLE_RUN: Duration = Duration::from_secs(60);
/// The longest wait before a Worklet that keeps exiting starts again.
const MAX_RESTART_DELAY: Duration = Duration::from_secs(60);

/// The wait before the restart that follows `failures` unexpected exits in a row: one second,
/// doubling up to [`MAX_RESTART_DELAY`].
fn restart_delay(failures: u32) -> Duration {
    Duration::from_secs(1u64 << failures.saturating_sub(1).min(6)).min(MAX_RESTART_DELAY)
}

/// The words a Worklet's error starts with when the Control Plane fenced or revoked its
/// registration.
const FENCED: &str = "is no longer current";

/// One pass over a configured host: notice that its Worklet exited, and start it again when
/// that is due. Returns whether the host's status changed. A fenced or revoked registration
/// stops only this host; any other exit stops the supervisor unless the host restarts.
async fn supervise_host(host: &mut ManagedHost, executable: &Path) -> Result<bool> {
    let name = host.definition.name.clone();
    if let Some(due) = host.restart_at {
        if time::Instant::now() < due {
            return Ok(false);
        }
        host.restart_at = None;
        host.start_or_retry(executable).await;
        return Ok(true);
    }
    let Some(service) = host.service.as_mut() else {
        return Ok(false);
    };
    let Some(status) = service.process.try_wait()? else {
        if host
            .started_at
            .is_some_and(|started| started.elapsed() >= STABLE_RUN)
        {
            host.failures = 0;
        }
        return Ok(false);
    };
    host.service.take();
    // The copy of its output into the log may lag the exit by a moment.
    time::sleep(Duration::from_millis(200)).await;
    let log = lifecycle::log_path(&host.logs.state, &name);
    let reason = last_error_since(&log, host.log_offset);
    if let Some(reason) = reason.as_ref().filter(|reason| reason.contains(FENCED)) {
        // Another registration of this host is current now, or the host was revoked. Starting
        // the Worklet again would fence that registration in turn, and the two would keep
        // replacing each other: only this host stops, and the other services keep running.
        let line = format!(
            "Worker Host {name} stopped: {reason}. Another process registered this Worker Host with its credential, or the host was revoked, so it does not start again. Stop the other process, then run supertag up"
        );
        supervisor_log(&line);
        let _ = note_line(&host.logs, &name, &line);
        host.fenced = Some(reason.clone());
        return Ok(true);
    }
    let reason = reason
        .map(|reason| format!(": {reason}"))
        .unwrap_or_default();
    // The Worklet's Workers died with it; its next start recovers their Attempts.
    ensure!(
        host.definition.restart == crate::local_config::Restart::UnlessStopped,
        "Worklet {name} exited unexpectedly with {status}{reason}"
    );
    host.schedule_retry(
        format!("exited with {status}{reason}"),
        "exited unexpectedly",
    );
    Ok(true)
}

/// Return Worker Hosts that `supertag down` drained to service. An operator's own drain, made
/// with `supertag host drain`, is not recorded here and survives a restart.
/// Says which remote Workspaces a host serves that this Control Plane does not define: such a
/// host waits for Runs it can never be given until one is created with `supertag workspace put`.
async fn warn_missing_workspaces(endpoint: &str, operator: &str, ids: &[String]) {
    use supertag_protocol::v2::{GetWorkspaceRequest, workspaces_client::WorkspacesClient};
    if ids.is_empty() {
        return;
    }
    let Ok(channel) = async {
        crate::network::operator_channel(&crate::network::endpoint(endpoint.into()).await?).await
    }
    .await
    else {
        return;
    };
    let mut client = WorkspacesClient::new(channel);
    for id in ids {
        let Ok(request) = crate::request(
            GetWorkspaceRequest {
                workspace_id: id.clone(),
            },
            operator,
        ) else {
            continue;
        };
        if let Err(status) = client.get(request).await
            && status.code() == tonic::Code::NotFound
        {
            supervisor_log(&format!(
                "remote Workspace {id} is not defined on this Control Plane; create it with supertag workspace put {id} --remote URL"
            ));
        }
    }
}

async fn undrain(directory: &Path, endpoint: &str, operator: &str) -> Result<()> {
    let hosts = lifecycle::drained_hosts(directory)?;
    if hosts.is_empty() {
        return Ok(());
    }
    use supertag_protocol::v2::{SetHostDrainingRequest, operator_client::OperatorClient};
    let channel =
        crate::network::operator_channel(&crate::network::endpoint(endpoint.into()).await?).await?;
    let mut client = OperatorClient::new(channel);
    for host_id in hosts {
        match client
            .set_host_draining(crate::request(
                SetHostDrainingRequest {
                    host_id: host_id.clone(),
                    draining: false,
                },
                operator,
            )?)
            .await
        {
            Ok(_) => {}
            Err(status) if status.code() == tonic::Code::NotFound => {}
            Err(status) => {
                return Err(status).with_context(|| format!("resume Worker Host {host_id}"));
            }
        }
    }
    lifecycle::clear_drained_hosts(directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_unit_carries_the_tls_files_a_remote_host_uses() {
        // These never come from env_file, so a host under a service unit sees them only when the
        // unit carries them from the shell that installed it.
        for name in HOST_TLS_ENVIRONMENT {
            assert!(
                crate::local_config::UNIT_VARIABLES.contains(&name),
                "{name}"
            );
        }
    }

    #[test]
    fn the_initial_work_dir_reaches_only_a_control_plane_it_is_set_for() {
        let passed = |directory: Option<&str>| {
            let mut plane = command(Path::new("supertag"), "control-plane");
            pass_initial_work_dir(&mut plane, directory.map(OsString::from));
            plane
                .as_std()
                .get_envs()
                .find(|(name, _)| *name == INITIAL_WORK_DIR)
                .and_then(|(_, value)| value.map(OsString::from))
        };
        assert_eq!(passed(Some("/srv/work")), Some("/srv/work".into()));
        assert_eq!(passed(Some("")), None);
        assert_eq!(passed(None), None);
        // Every service starts from a cleared environment, so the Gateway and Worker Hosts would
        // see it only through one of these lists.
        for names in [
            &BASE_ENVIRONMENT[..],
            &PROXY_ENVIRONMENT,
            &CREDENTIAL_VAULT_ENVIRONMENT,
            &HOST_TLS_ENVIRONMENT,
        ] {
            assert!(!names.contains(&INITIAL_WORK_DIR));
        }
    }

    #[test]
    fn recovery_aliases_reach_only_a_control_plane_they_are_set_for() {
        let passed = |aliases: Option<&str>| {
            let mut plane = command(Path::new("supertag"), "control-plane");
            pass_recovery_aliases(&mut plane, aliases.map(OsString::from));
            plane
                .as_std()
                .get_envs()
                .find(|(name, _)| *name == RECOVERY_WORKSPACE_ALIASES)
                .and_then(|(_, value)| value.map(OsString::from))
        };
        let group = r#"["repo-a","repo-b"]"#;
        assert_eq!(passed(Some(group)), Some(group.into()));
        assert_eq!(passed(Some("")), None);
        assert_eq!(passed(None), None);
        // The lists other services take their environment from.
        for names in [
            &BASE_ENVIRONMENT[..],
            &PROXY_ENVIRONMENT,
            &CREDENTIAL_VAULT_ENVIRONMENT,
            &HOST_TLS_ENVIRONMENT,
        ] {
            assert!(!names.contains(&RECOVERY_WORKSPACE_ALIASES));
        }
    }

    #[test]
    fn a_host_control_plane_ca_wins_over_the_server_ca_variable() {
        let variable = |name: &str| (name != "SUPERTAG_CLIENT_KEY_FILE").then(|| name.into());
        let ca = |environment: Vec<(&str, OsString)>| {
            environment
                .into_iter()
                .find(|(name, _)| *name == "SUPERTAG_SERVER_CA_FILE")
                .map(|(_, value)| value)
        };
        assert_eq!(
            ca(host_tls_environment(Some(Path::new("/c/ca.pem")), variable)),
            Some("/c/ca.pem".into())
        );
        assert_eq!(
            ca(host_tls_environment(None, variable)),
            Some("SUPERTAG_SERVER_CA_FILE".into())
        );
        assert_eq!(ca(host_tls_environment(None, |_| None)), None);
        assert_eq!(
            ca(host_tls_environment(Some(Path::new("/c/ca.pem")), |_| None)),
            Some("/c/ca.pem".into())
        );
        let names: Vec<_> = host_tls_environment(None, variable)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            ["SUPERTAG_SERVER_CA_FILE", "SUPERTAG_CLIENT_CERT_FILE"]
        );
    }

    #[tokio::test]
    async fn a_service_that_ignores_sigterm_is_killed_and_counts_as_stopped() {
        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                "trap '' TERM; echo ready; while :; do sleep 0.05; done",
            ])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        // Its trap is set once it says so.
        let mut ready = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .await
            .unwrap();
        assert_eq!(ready, "ready\n");
        stop_child_within(&mut child, "Gateway", Duration::from_millis(300))
            .await
            .unwrap();
        assert!(child.try_wait().unwrap().is_some());
        // A service that stops on SIGTERM stops within the deadline as before.
        let mut quick = Command::new("/bin/sleep")
            .arg("60")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        stop_child_within(&mut quick, "Control Plane", Duration::from_secs(5))
            .await
            .unwrap();
    }

    #[test]
    fn a_worklet_that_keeps_exiting_restarts_ever_later_up_to_a_minute() {
        let delays: Vec<u64> = (1..=9).map(|n| restart_delay(n).as_secs()).collect();
        assert_eq!(delays, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(restart_delay(u32::MAX), MAX_RESTART_DELAY);
    }

    /// One Worklet that never becomes ready leaves the supervisor's other Worklets running: it
    /// is reported as failing and started again, each time after a longer delay.
    #[tokio::test]
    async fn a_worklet_that_misses_readiness_retries_while_the_others_keep_running() {
        let directory = tempfile::tempdir().unwrap();
        let logs = Logs::new(directory.path()).unwrap();
        let script = |name: &str, body: &str| {
            let path = directory.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .unwrap();
            path
        };
        let healthy = script("healthy", "echo ready; exec sleep 30");
        let silent = script("silent", "exec sleep 30");
        let host = |name: &str| {
            let mut host = ManagedHost::new(
                logs.clone(),
                crate::local_config::Host {
                    name: name.into(),
                    control_plane: None,
                    key: None,
                    operator_token: None,
                    harnesses: Vec::new(),
                    harness_limits: Vec::new(),
                    concurrency: 1,
                    attempt_timeout_seconds: 60,
                    labels: Vec::new(),
                    skills: None,
                    control_plane_ca: None,
                    restart: crate::local_config::Restart::No,
                    network_credentials: Vec::new(),
                    volumes: BTreeMap::new(),
                    session_branches: BTreeMap::new(),
                    remote_workspaces: Vec::new(),
                    local_vm: false,
                },
                Arc::new(Environment::default()),
                "http://127.0.0.1:1".into(),
                directory.path().join("hosts").join(name),
            );
            host.start_timeout = Duration::from_millis(200);
            host
        };
        let mut good = host("good");
        // Only the silent Worklet's wait is cut short; a loaded machine may start the other slowly.
        good.start_timeout = Duration::from_secs(10);
        let mut bad = host("bad");
        good.start_or_retry(&healthy).await;
        bad.start_or_retry(&silent).await;
        assert!(
            good.failing.is_none() && good.service.is_some(),
            "{:?}",
            good.failing
        );
        let reason = bad
            .failing
            .clone()
            .expect("the failing Worklet is reported");
        assert!(
            reason.contains("Worklet bad did not become ready"),
            "{reason}"
        );
        assert!(bad.service.is_none(), "a failed start leaves no process");
        let log = fs::read_to_string(lifecycle::log_path(&logs.state, "bad")).unwrap();
        assert!(
            log.contains("Worklet bad could not start, so it starts again in 1 seconds"),
            "{log}"
        );
        // Each retry that fails waits twice as long as the one before.
        let mut delays = Vec::new();
        for _ in 0..3 {
            let due = bad.restart_at.expect("a retry is scheduled");
            delays.push((due - time::Instant::now()).as_millis().div_ceil(1000) as u64);
            bad.restart_at = Some(time::Instant::now());
            assert!(supervise_host(&mut bad, &silent).await.unwrap());
            assert!(!supervise_host(&mut good, &healthy).await.unwrap());
        }
        assert_eq!(delays, [1, 2, 4]);
        assert_eq!(bad.failures, 4);
        // The healthy Worklet ran throughout; the failing one comes up once it can.
        let pid = good.service.as_ref().unwrap().process.id();
        assert!(
            pid.is_some()
                && good
                    .service
                    .as_mut()
                    .unwrap()
                    .process
                    .try_wait()
                    .unwrap()
                    .is_none()
        );
        bad.start_timeout = Duration::from_secs(10);
        bad.restart_at = Some(time::Instant::now());
        assert!(supervise_host(&mut bad, &healthy).await.unwrap());
        assert!(bad.failing.is_none() && bad.service.is_some());
        for host in [&mut good, &mut bad] {
            let mut service = host.service.take().unwrap();
            stop_child(&mut service.process, "Worklet").await.unwrap();
        }
    }

    #[test]
    fn a_lane_failure_names_only_the_error_it_logged() {
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("host.log");
        fs::write(&log, "host | Error: an earlier run's failure\n").unwrap();
        let before = fs::metadata(&log).unwrap().len();
        assert_eq!(last_error_since(&log, before), None);
        let mut file = OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(file, "host | 2026-11-18T14:40:26Z Error: packaged Node bridge interpreter is unavailable on PATH").unwrap();
        assert_eq!(
            last_error_since(&log, before).as_deref(),
            Some("packaged Node bridge interpreter is unavailable on PATH")
        );
        assert_eq!(
            last_error(&log).as_deref(),
            Some("packaged Node bridge interpreter is unavailable on PATH")
        );
    }
    #[tokio::test]
    async fn a_worklet_timeout_names_the_error_logged_since_start() {
        let directory = tempfile::tempdir().unwrap();
        let logs = Logs::new(directory.path()).unwrap();
        let log = lifecycle::log_path(&logs.state, "laptop");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, "Error: old failure\n").unwrap();
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("echo 'Error: invalid peer certificate: UnknownIssuer' >&2; sleep 2");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let error = start_child(
            &mut None,
            &mut command,
            "Worklet laptop",
            &logs,
            "laptop",
            Duration::from_millis(100),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains(
                "Worklet laptop did not become ready: invalid peer certificate: UnknownIssuer"
            ),
            "{error}"
        );
    }
    /// A Control Plane migrating a large database outlasts the start timeout; `up` waits for it
    /// instead of stopping it mid-migration, and still gives up on one that only stays silent.
    #[tokio::test]
    async fn a_migrating_control_plane_is_waited_for_past_the_start_timeout() {
        let directory = tempfile::tempdir().unwrap();
        let logs = Logs::new(directory.path()).unwrap();
        let start = |script: String| {
            let mut command = Command::new("/bin/sh");
            command
                .arg("-c")
                .arg(script)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            command
        };
        let mut migrating = start(format!(
            "echo '{} 135 to 139.' >&2; sleep 1; echo '{} 135 to 139.' >&2; echo 127.0.0.1:4000; sleep 5",
            supertag_control_plane::MIGRATING,
            lifecycle::MIGRATED
        ));
        let mut slot = None;
        let address = start_child(
            &mut slot,
            &mut migrating,
            "Control Plane",
            &logs,
            lifecycle::CONTROL_PLANE,
            Duration::from_millis(200),
        )
        .await
        .unwrap();
        assert_eq!(address, "127.0.0.1:4000");
        let mut silent = start("sleep 5".into());
        let error = start_child(
            &mut None,
            &mut silent,
            "Control Plane",
            &logs,
            lifecycle::CONTROL_PLANE,
            Duration::from_millis(200),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("did not become ready"),
            "{error}"
        );
    }

    #[test]
    fn the_local_gateway_comes_back_on_its_last_port_when_free() {
        let temp = tempfile::tempdir().unwrap();
        let fresh = gateway_listener(temp.path()).unwrap();
        let address = fresh.local_addr().unwrap();
        assert!(address.ip().is_loopback() && address.port() != 0);
        // The listener holds the port: nothing else can take it before the Gateway serves on it.
        assert!(std::net::TcpListener::bind(address).is_err());
        write_private(temp.path(), GATEWAY_ADDRESS, address.to_string().as_bytes()).unwrap();
        // Another program holds the port: the Gateway takes a new one instead of failing.
        let other = gateway_listener(temp.path()).unwrap().local_addr().unwrap();
        assert_ne!(other, address);
        drop(fresh);
        let again = gateway_listener(temp.path()).unwrap();
        assert_eq!(again.local_addr().unwrap(), address);
        write_private(temp.path(), GATEWAY_ADDRESS, b"10.0.0.1:80").unwrap();
        let elsewhere = gateway_listener(temp.path()).unwrap().local_addr().unwrap();
        assert!(elsewhere.ip().is_loopback() && elsewhere.port() != address.port());
    }

    #[test]
    fn local_workers_send_data_through_the_local_gateway_unless_the_operator_names_another() {
        // The process environment would override `env_file`; this test needs it unset.
        assert!(std::env::var_os(DATA_ENDPOINT).is_none());
        let gateway = "http://127.0.0.1:3434";
        let unset = Environment::default();
        assert_eq!(
            data_endpoint(&unset, Some(gateway)),
            Some(OsString::from(gateway))
        );
        // No local Gateway: the Control Plane names itself.
        assert_eq!(data_endpoint(&unset, None), None);
        let named = Environment::from_file(BTreeMap::from([(
            DATA_ENDPOINT.to_owned(),
            "https://gateway.example:3434".to_owned(),
        )]));
        for gateway in [Some(gateway), None] {
            assert_eq!(
                data_endpoint(&named, gateway),
                Some(OsString::from("https://gateway.example:3434"))
            );
        }
        // Blank counts as unset.
        let blank =
            Environment::from_file(BTreeMap::from([(DATA_ENDPOINT.to_owned(), " ".to_owned())]));
        assert_eq!(
            data_endpoint(&blank, Some(gateway)),
            Some(OsString::from(gateway))
        );
    }

    #[test]
    fn enrolled_control_plane_origin_cannot_be_retargeted_by_config() {
        let temp = tempfile::tempdir().unwrap();
        write_private(temp.path(), CONTROL_PLANE_ADDRESS, b"127.0.0.1:19876").unwrap();
        assert_eq!(
            stable_listen(temp.path(), "127.0.0.1:0".parse().unwrap()).unwrap(),
            "127.0.0.1:19876".parse::<SocketAddr>().unwrap()
        );
        assert!(stable_listen(temp.path(), "127.0.0.1:19877".parse().unwrap()).is_err());
        assert_eq!(
            read_private(&temp.path().join(CONTROL_PLANE_ADDRESS)).unwrap(),
            "127.0.0.1:19876"
        );
    }
}
