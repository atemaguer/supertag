//! Transport at scale between the shipped Control Plane, Gateway, and Worker Host
//! processes: injected partitions and reconnects across independently enrolled
//! Worker Hosts, a stalled event consumer, TLS and mTLS between the Control Plane
//! and every client role, and protocol version negotiation.
//!
//! Ports `tests/worklet-transport-adoption-gates.test.ts` (16 hosts, partition,
//! reconnect, no repeated accepted work) to the Rust services.
#[path = "support/children.rs"]
mod children;
#[path = "../../../test-support/executables.rs"]
mod executables;
use children::reaped;
#[path = "support/database.rs"]
mod database;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[path = "support/protocol.rs"]
mod protocol;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_transport::{KEEPALIVE_INTERVAL, KEEPALIVE_TIMEOUT};

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{ConnectOptions, Connection, PgConnection, postgres::PgConnectOptions};
use supertag_protocol::{
    authenticated_request,
    negotiation::{
        LEGACY_PROTOCOL_MAJOR, LEGACY_PROTOCOL_MINOR, LegacyVersion, NegotiationError, Negotiator,
        PROTOCOL, negotiate, negotiate_versions,
    },
    v2::{
        AcceptEventRequest, ClaimOperatorNotificationRequest, CreateAuthKeyRequest, GetTaskRequest,
        GetWorkSessionRequest, ListEventsRequest, ListHostsRequest, ListNativeUsageRequest,
        ListWorkSessionsRequest, PrincipalRole, PutTagRequest, SendMessageRequest, ServiceRole,
        SubmitTaskRequest, TaskState, WatchChange, WatchEvent, WatchKind, WatchRequest,
        WhoAmIRequest, WorkSession, connector_client::ConnectorClient,
        conversations_client::ConversationsClient, enrollments_client::EnrollmentsClient,
        operator_client::OperatorClient, operator_events_client::OperatorEventsClient,
        operator_notifications_client::OperatorNotificationsClient, watch_event::Update,
        work_sessions_client::WorkSessionsClient,
    },
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    task::{AbortHandle, JoinHandle},
    time::{sleep, timeout},
};
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{
    Code, Request, Status,
    transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity, Server},
};
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const STARTUP: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// Processes

/// A test-owned SuperTag process. Dropping it asks the process to stop, then kills it.
struct Service {
    child: Child,
    log: PathBuf,
}

impl Service {
    fn spawn(mut command: Command, directory: &Path, name: &str) -> Result<Self> {
        let log = directory.join(format!("{name}-{}.log", Uuid::new_v4().simple()));
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&log)?)
            .kill_on_drop(true);
        Ok(Self {
            child: command.spawn().with_context(|| format!("spawn {name}"))?,
            log,
        })
    }

    /// Reads the bound address a server reports on its first stdout line.
    async fn address(&mut self) -> Result<SocketAddr> {
        let stdout = self.child.stdout.take().context("server stdout missing")?;
        let mut line = String::new();
        let read = timeout(STARTUP, BufReader::new(stdout).read_line(&mut line)).await;
        match read {
            Ok(Ok(bytes)) if bytes > 0 => {}
            _ => return Err(anyhow!("server did not report an address: {}", self.logs())),
        }
        let address: SocketAddr = line
            .trim()
            .parse()
            .with_context(|| format!("invalid address line {line:?}: {}", self.logs()))?;
        ensure!(address.ip().is_loopback() && address.port() != 0);
        Ok(address)
    }

    fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Waits for a process that must fail and returns its diagnostics.
    async fn failure(&mut self) -> Result<String> {
        let status = timeout(STARTUP, self.child.wait())
            .await
            .with_context(|| format!("process did not exit: {}", self.logs()))??;
        ensure!(
            !status.success(),
            "process unexpectedly succeeded: {}",
            self.logs()
        );
        Ok(self.logs())
    }

    fn running(&mut self) -> Result<bool> {
        Ok(self.child.try_wait()?.is_none())
    }

    fn logs(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let Some(pid) = self.child.id() else {
            return;
        };
        // A Worker Host stops its adapter on SIGTERM; anything still alive is killed.
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.start_kill();
    }
}

fn binary(args: &[&str]) -> Command {
    let mut command = reaped(Command::new(BINARY));
    // Never inherit an operator's credentials, TLS settings, or state location.
    command.args(args).env_clear();
    command
}

async fn run(mut command: Command) -> Result<std::process::Output> {
    command.stdin(Stdio::null()).kill_on_drop(true);
    Ok(timeout(STARTUP, command.output())
        .await
        .context("SuperTag command did not exit")??)
}

async fn run_json(command: Command) -> Result<Value> {
    let output = run(command).await?;
    ensure!(
        output.status.success(),
        "SuperTag command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[derive(Clone)]
struct Tokens {
    gateway: String,
    operator: String,
}

impl Tokens {
    fn new() -> Self {
        Self {
            gateway: supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            operator: Uuid::new_v4().to_string(),
        }
    }

    fn request<T>(&self, message: T) -> Result<Request<T>> {
        let mut request = authenticated_request(message, &self.operator, None)?;
        request.set_timeout(Duration::from_secs(15));
        Ok(request)
    }

    /// A call with the bootstrap Gateway's enrolled credential, `gateway:local`.
    fn gateway_request<T>(&self, message: T) -> Result<Request<T>> {
        let mut request = authenticated_request(message, &self.gateway, None)?;
        request.set_timeout(Duration::from_secs(15));
        Ok(request)
    }
}

/// A Control Plane in its own process.
struct Services {
    control_plane: Service,
    address: SocketAddr,
}

impl Services {
    async fn start(database: &str, directory: &Path, tokens: &Tokens) -> Result<Self> {
        let mut command = binary(&["control-plane"]);
        command
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &tokens.gateway)
            .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator)
            .env("SUPERTAG_DATABASE_URL", database);
        let mut control_plane = Service::spawn(command, directory, "control-plane")?;
        let address = control_plane.address().await?;
        Ok(Self {
            control_plane,
            address,
        })
    }

    async fn channel(&self) -> Result<ProtocolChannel> {
        protocol::negotiated(connect(self.address).await?).await
    }

    /// Stops the Control Plane and starts it again on the same address and database,
    /// leaving every client and Worker Host to reconnect. Returns how long it was down.
    async fn restart_control_plane(
        &mut self,
        database: &str,
        directory: &Path,
        tokens: &Tokens,
    ) -> Result<Duration> {
        let pid = self.control_plane.pid().context("Control Plane exited")?;
        let stopped = Instant::now();
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
        let _ = timeout(STARTUP, self.control_plane.child.wait()).await?;
        let listen = self.address.to_string();
        let deadline = Instant::now() + STARTUP;
        loop {
            let mut command = binary(&["control-plane", "--listen", &listen]);
            command
                .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
                .env("SUPERTAG_GATEWAY_CREDENTIAL", &tokens.gateway)
                .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator)
                .env("SUPERTAG_DATABASE_URL", database);
            let mut restarted = Service::spawn(command, directory, "control-plane")?;
            match restarted.address().await {
                Ok(address) => {
                    ensure!(address == self.address);
                    self.control_plane = restarted;
                    return Ok(stopped.elapsed());
                }
                // The port can still be held briefly by the killed process.
                Err(error) => {
                    ensure!(Instant::now() < deadline, "{error:#}");
                    sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }

    /// A Control Plane channel that has not negotiated.
    async fn raw_channel(&self) -> Result<Channel> {
        connect(self.address).await
    }
}

async fn connect(address: SocketAddr) -> Result<Channel> {
    Ok(Endpoint::from_shared(format!("http://{address}"))?
        .connect_timeout(Duration::from_secs(3))
        .connect()
        .await?)
}

/// Runs a scenario against a disposable PostgreSQL database and always drops it.
async fn with_postgres<F, Fut>(label: &str, scenario: F) -> Result<()>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .context("PostgreSQL process tests require SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")?;
    let admin_url = std::fs::read_to_string(path)?;
    let options = PgConnectOptions::from_str(admin_url.trim())?;
    let mut admin = PgConnection::connect_with(&options).await?;
    let name = format!("supertag_rust_{label}_{}", Uuid::new_v4().simple());
    database::create_migrated_postgres(&mut admin, &options, &name).await?;
    let database = options.database(&name).to_url_lossy().to_string();
    // Isolate panics so the database is dropped after every process is reaped.
    let result = tokio::spawn(scenario(database)).await;
    // A Control Plane the scenario left behind may still hold connections: terminate them
    // and wait, rather than fail the case on its cleanup.
    let cleanup = database::drop_database(&mut admin, &name).await;
    admin.close().await?;
    cleanup?;
    result.context("PostgreSQL scenario panicked")?
}

/// A Control Plane SQLite store in `directory`, already migrated.
async fn sqlite(directory: &Path) -> Result<String> {
    database::migrated_sqlite(directory, "control.db").await
}

// ---------------------------------------------------------------------------
// Partition proxy

#[derive(Default)]
struct ProxyState {
    partitioned: AtomicBool,
    /// Set by [`Proxy::silence`]: new connections are held open and never forwarded.
    silent: AtomicBool,
    accepted: AtomicU64,
    refused: AtomicU64,
    links: Mutex<Vec<Link>>,
}

/// One relayed connection. A dead link keeps both sockets open and forwards nothing.
struct Link {
    task: AbortHandle,
    dead: Arc<AtomicBool>,
}

/// A TCP relay in front of the Control Plane for one Worker Host. A partition severs every
/// open connection and refuses new ones until it is restored; a silent drop leaves
/// every connection open but forwards nothing on it again, as a proxy or NAT that lost
/// its state does.
struct Proxy {
    address: SocketAddr,
    state: Arc<ProxyState>,
    task: JoinHandle<()>,
}

impl Proxy {
    async fn start(target: SocketAddr) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let state = Arc::new(ProxyState::default());
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((downstream, _)) = listener.accept().await {
                let mut links = shared.links.lock().unwrap();
                if shared.partitioned.load(Ordering::SeqCst) {
                    shared.refused.fetch_add(1, Ordering::SeqCst);
                    drop(downstream);
                    continue;
                }
                let dead = Arc::new(AtomicBool::new(shared.silent.load(Ordering::SeqCst)));
                if !dead.load(Ordering::SeqCst) {
                    shared.accepted.fetch_add(1, Ordering::SeqCst);
                }
                let task = tokio::spawn(relay(downstream, target, dead.clone()));
                links.retain(|link| !link.task.is_finished());
                links.push(Link {
                    task: task.abort_handle(),
                    dead,
                });
            }
        });
        Ok(Self {
            address,
            state,
            task,
        })
    }

    fn partition(&self) {
        let mut links = self.state.links.lock().unwrap();
        self.state.partitioned.store(true, Ordering::SeqCst);
        for link in links.drain(..) {
            link.task.abort();
        }
    }

    /// Stops forwarding on every open connection, without closing any, until
    /// [`Proxy::restore`]; connections opened meanwhile are held open and never forwarded.
    /// Only a new connection after the restore reaches the Control Plane again.
    fn silence(&self) {
        let links = self.state.links.lock().unwrap();
        self.state.silent.store(true, Ordering::SeqCst);
        for link in links.iter() {
            link.dead.store(true, Ordering::SeqCst);
        }
    }

    fn restore(&self) {
        let _links = self.state.links.lock().unwrap();
        self.state.partitioned.store(false, Ordering::SeqCst);
        self.state.silent.store(false, Ordering::SeqCst);
    }

    fn accepted(&self) -> u64 {
        self.state.accepted.load(Ordering::SeqCst)
    }

    fn refused(&self) -> u64 {
        self.state.refused.load(Ordering::SeqCst)
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.partition();
        self.task.abort();
    }
}

/// Relays one connection until either side closes it, or, once `dead`, holds both sockets
/// open and discards whatever arrives.
async fn relay(downstream: TcpStream, target: SocketAddr, dead: Arc<AtomicBool>) {
    let upstream = if dead.load(Ordering::SeqCst) {
        None
    } else {
        TcpStream::connect(target).await.ok()
    };
    let Some(upstream) = upstream else {
        if dead.load(Ordering::SeqCst) {
            // Dropping either half would close the connection; hold both until aborted.
            let (read, _write) = downstream.into_split();
            discard(read).await;
            std::future::pending::<()>().await;
        }
        return;
    };
    let (down_read, down_write) = downstream.into_split();
    let (up_read, up_write) = upstream.into_split();
    tokio::join!(
        pump(down_read, up_write, dead.clone()),
        pump(up_read, down_write, dead)
    );
}

/// Copies `from` to `to` while the link lives. On end of stream it closes `to`, unless
/// the link is dead: then nothing, not even a close, crosses it.
async fn pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    dead: Arc<AtomicBool>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buffer = vec![0_u8; 16 * 1024];
    loop {
        let read = match from.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if dead.load(Ordering::SeqCst) {
            continue;
        }
        if to.write_all(&buffer[..read]).await.is_err() {
            return;
        }
    }
    if dead.load(Ordering::SeqCst) {
        // Dropping the write half would send a close; keep it until the link is aborted.
        std::future::pending::<()>().await;
    }
    let _ = to.shutdown().await;
}

async fn discard(mut from: tokio::net::tcp::OwnedReadHalf) {
    use tokio::io::AsyncReadExt;
    let mut buffer = vec![0_u8; 16 * 1024];
    while matches!(from.read(&mut buffer).await, Ok(read) if read > 0) {}
}

// ---------------------------------------------------------------------------
// Seeded fault schedule

/// SplitMix64: a small, reproducible generator for the fault schedule.
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    /// A nonempty random subset of `0..count`.
    fn subset(&mut self, count: usize) -> Vec<usize> {
        let chosen: Vec<_> = (0..count)
            .filter(|_| self.next().is_multiple_of(2))
            .collect();
        if chosen.is_empty() {
            vec![self.below(count)]
        } else {
            chosen
        }
    }
}

#[derive(Clone, Copy)]
struct Workload {
    name: &'static str,
    hosts: usize,
    tags: usize,
    waves: usize,
    /// Extra partitions of a random host subset while each execution wave runs.
    rounds: usize,
    partition: Duration,
    /// Queue latency bound from submission, or from restoring a partitioned host.
    queue_latency: Duration,
    reconnect: Duration,
}

const FAST: Workload = Workload {
    name: "fast",
    hosts: 4,
    tags: 2,
    waves: 2,
    rounds: 0,
    partition: Duration::from_millis(1500),
    queue_latency: Duration::from_secs(10),
    reconnect: Duration::from_secs(5),
};

const HEAVY: Workload = Workload {
    name: "heavy",
    hosts: 16,
    tags: 4,
    waves: 4,
    rounds: 2,
    partition: Duration::from_secs(4),
    queue_latency: Duration::from_secs(10),
    reconnect: Duration::from_secs(5),
};

fn seed() -> Result<u64> {
    match std::env::var("SUPERTAG_TRANSPORT_SEED") {
        Ok(value) => value
            .parse()
            .context("SUPERTAG_TRANSPORT_SEED must be an unsigned integer"),
        Err(_) => Ok(0x5eed_2026_1112),
    }
}

// ---------------------------------------------------------------------------
// Partition and reconnect workload

struct Host {
    id: String,
    proxy: Proxy,
    release: PathBuf,
    launches: PathBuf,
    process: Service,
    /// The `worklet` arguments, so the same host can be started again.
    arguments: Vec<std::ffi::OsString>,
    directory: PathBuf,
}

impl Host {
    /// Stops the Worklet process and starts it again on the same state directory.
    async fn restart(&mut self) -> Result<()> {
        if let Some(pid) = self.process.pid() {
            // A Worker Host stops its adapter and exits on SIGTERM.
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
        timeout(STARTUP, self.process.child.wait()).await??;
        let mut command = binary(&[]);
        command.args(&self.arguments);
        self.process = Service::spawn(command, &self.directory, &self.id)?;
        Ok(())
    }

    fn launches(&self) -> Result<usize> {
        Ok(std::fs::read_to_string(&self.launches)
            .unwrap_or_default()
            .lines()
            .count())
    }
}

struct Submitted {
    task_id: String,
    tag: usize,
    instructions: String,
    prompt: String,
    queued_from: Instant,
    attempt_id: Option<String>,
}

#[derive(Default)]
struct Report {
    faults: Vec<Value>,
    queue_latencies: Vec<u128>,
    reconnects: Vec<u128>,
    partitions: usize,
    observed_states: BTreeSet<String>,
}

fn recording_adapter(directory: &Path, host: &str) -> Result<(PathBuf, PathBuf)> {
    let script = directory.join(format!("{host}-adapter"));
    let launches = directory.join(format!("{host}-launches"));
    executables::write_executable(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$$\" >> '{}'\n'{}' \"$@\" 2>> '{2}'\nstatus=$?\nprintf 'adapter %s exited %s at %s\\n' \"$$\" \"$status\" \"$(date +%s)\" >> '{2}'\nexit $status\n",
            launches.display(),
            ADAPTER,
            launches.with_extension("stderr").display()
        ),
        0o700,
    )?;
    Ok((script, launches))
}

async fn start_host(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    gateway: SocketAddr,
    directory: &Path,
    index: usize,
    tag: &str,
    adapter_args: &[&str],
) -> Result<Host> {
    start_host_with(
        operator,
        tokens,
        (gateway, directory),
        index,
        tag,
        adapter_args,
        false,
    )
    .await
}

/// [`start_host`]; with `once`, the Worker Host exits after its first Task.
async fn start_host_with(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    (gateway, directory): (SocketAddr, &Path),
    index: usize,
    tag: &str,
    adapter_args: &[&str],
    once: bool,
) -> Result<Host> {
    let id = format!("scale-host-{index:02}");
    let proxy = Proxy::start(gateway).await?;
    let secret = supertag_protocol::new_secret(supertag_protocol::AUTH_KEY_SECRET_PREFIX);
    operator
        .create_auth_key(tokens.request(CreateAuthKeyRequest {
            name: id.clone(),
            role: PrincipalRole::Host.into(),
            operation_id: Uuid::new_v4().to_string(),
            key_digest: Sha256::digest(secret.as_bytes()).to_vec(),
            expires_in_ms: 600_000,
            allowed_tag_ids: vec![tag.into()],
            work_session_tag_ids: vec![],
            all_tags: false,
            reusable: false,
            ephemeral: false,
            labels: vec![],
        })?)
        .await?;
    let state = directory.join(&id);
    let key = directory.join(format!("{id}.key"));
    std::fs::write(&key, &secret)?;
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
    let mut enroll = binary(&["host", "enroll", &id, "--control-plane", &proxy.url()]);
    enroll
        .arg("--state-directory")
        .arg(&state)
        .arg("--auth-key")
        .arg(format!("file:{}", key.display()));
    let enrolled = run_json(enroll).await?;
    ensure!(enrolled["host_id"] == id.as_str(), "unexpected enrollment");
    std::fs::remove_file(key)?;
    let (adapter, launches) = recording_adapter(directory, &id)?;
    let release = directory.join(format!("{id}.release"));
    let mut arguments: Vec<std::ffi::OsString> = vec![
        "worklet".into(),
        "--control-plane".into(),
        proxy.url().into(),
        "--state-directory".into(),
        state.into(),
        "--adapter".into(),
        adapter.into(),
        format!("--adapter-arg=--wait-for-file={}", release.display()).into(),
    ];
    for argument in adapter_args {
        arguments.push(format!("--adapter-arg={argument}").into());
    }
    if once {
        arguments.push("--once".into());
    }
    let mut command = binary(&[]);
    command.args(&arguments);
    let process = Service::spawn(command, directory, &id)?;
    Ok(Host {
        id,
        proxy,
        release,
        launches,
        process,
        arguments,
        directory: directory.to_owned(),
    })
}

/// How long a workload's Worker Hosts may take to start and report ready.
const HOSTS_READY: Duration = Duration::from_secs(60);

/// Waits until every named Worker Host reports ready to claim work.
async fn hosts_ready(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    ids: &[&str],
    bound: Duration,
) -> Result<()> {
    let started = Instant::now();
    loop {
        let listed = operator
            .list_hosts(tokens.request(ListHostsRequest {
                limit: 500,
                cursor: String::new(),
            })?)
            .await?
            .into_inner()
            .hosts;
        let waiting: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|id| {
                !listed.iter().any(|host| {
                    host.host_id == *id && host.phase() == supertag_protocol::v2::HostPhase::Ready
                })
            })
            .collect();
        if waiting.is_empty() {
            timing("hosts-ready", started.elapsed());
            return Ok(());
        }
        ensure!(
            started.elapsed() <= bound,
            "Worker Hosts {waiting:?} were not ready within {bound:?}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

async fn task_state(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    id: &str,
) -> Result<supertag_protocol::v2::Task> {
    let sent = Instant::now();
    let task = operator
        .get_task(tokens.request(GetTaskRequest { task_id: id.into() })?)
        .await
        .with_context(|| format!("read Task {id} after {:?}", sent.elapsed()))?
        .into_inner();
    SLOWEST_READ_MS.fetch_max(sent.elapsed().as_millis() as u64, Ordering::SeqCst);
    Ok(task)
}

/// Appends `label elapsed_ms` to the file named by SUPERTAG_TEST_TIMINGS, when set.
fn timing(label: &str, elapsed: Duration) {
    if let Some(path) = std::env::var_os("SUPERTAG_TEST_TIMINGS") {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = file.write_all(format!("{label}\t{}\n", elapsed.as_millis()).as_bytes());
        }
    }
}

/// The slowest operator read during a workload, reported with its invariants.
static SLOWEST_READ_MS: AtomicU64 = AtomicU64::new(0);

/// Polls until every Task reaches `expected`, recording each Task's queue latency
/// when it first leaves the queue.
async fn wait_for_all(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    tasks: &mut [Submitted],
    expected: TaskState,
    bound: Duration,
    report: &mut Report,
) -> Result<()> {
    let deadline = Instant::now() + bound;
    let mut pending: BTreeSet<usize> = (0..tasks.len()).collect();
    while !pending.is_empty() {
        for index in pending.clone() {
            let task = &mut tasks[index];
            let observed = task_state(operator, tokens, &task.task_id).await?;
            report
                .observed_states
                .insert(observed.state().as_str_name().to_owned());
            ensure!(
                !matches!(
                    observed.state(),
                    TaskState::Uncertain | TaskState::Failed | TaskState::Cancelled
                ),
                "Task {} ({}) entered {:?} under transport faults: {:?}",
                task.task_id,
                task.prompt,
                observed.state(),
                observed.result
            );
            if observed.state() != TaskState::Queued && task.attempt_id.is_none() {
                timing("queue-observed", task.queued_from.elapsed());
                report
                    .queue_latencies
                    .push(task.queued_from.elapsed().as_millis());
                ensure!(
                    task.queued_from.elapsed() <= bound,
                    "Task {} ({}) waited {:?} in the queue",
                    task.task_id,
                    task.prompt,
                    task.queued_from.elapsed()
                );
                task.attempt_id = Some(observed.attempt_id.clone().context("Attempt missing")?);
            }
            if let Some(attempt) = &task.attempt_id {
                ensure!(
                    observed.attempt_id.as_deref() == Some(attempt.as_str()),
                    "Task {} moved from Attempt {attempt} to {:?}",
                    task.task_id,
                    observed.attempt_id
                );
            }
            if observed.state() == expected {
                pending.remove(&index);
            }
        }
        if pending.is_empty() {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "{} Tasks did not reach {expected:?} within {bound:?}",
            pending.len()
        );
        sleep(Duration::from_millis(25)).await;
    }
    Ok(())
}

/// Partitions the selected hosts, proves each one noticed by retrying, holds the
/// partition, and restores it while measuring how quickly each host reconnects.
async fn partition_round(
    hosts: &[Host],
    selected: &[usize],
    hold: Duration,
    release_during: &[usize],
    reconnect_bound: Duration,
    report: &mut Report,
) -> Result<()> {
    let refused: Vec<_> = selected
        .iter()
        .map(|index| hosts[*index].proxy.refused())
        .collect();
    for index in selected {
        hosts[*index].proxy.partition();
    }
    report.partitions += selected.len();
    let started = Instant::now();
    let deadline = started + Duration::from_secs(15);
    while selected
        .iter()
        .zip(&refused)
        .any(|(index, before)| hosts[*index].proxy.refused() == *before)
    {
        ensure!(
            Instant::now() < deadline,
            "partitioned Worker Hosts never retried their Control Plane connection"
        );
        sleep(Duration::from_millis(20)).await;
    }
    // Completing during the partition forces the host to retry its result report.
    for index in release_during {
        std::fs::write(&hosts[*index].release, b"release")?;
    }
    if let Some(remaining) = hold.checked_sub(started.elapsed()) {
        sleep(remaining).await;
    }
    let accepted: Vec<_> = selected
        .iter()
        .map(|index| hosts[*index].proxy.accepted())
        .collect();
    let restored = Instant::now();
    for index in selected {
        hosts[*index].proxy.restore();
    }
    let mut waiting: BTreeMap<usize, u64> = selected.iter().copied().zip(accepted).collect();
    while !waiting.is_empty() {
        waiting.retain(|index, before| {
            if hosts[*index].proxy.accepted() > *before {
                report.reconnects.push(restored.elapsed().as_millis());
                false
            } else {
                true
            }
        });
        ensure!(
            restored.elapsed() <= reconnect_bound || waiting.is_empty(),
            "Worker Hosts {:?} did not reconnect within {reconnect_bound:?}",
            waiting
                .keys()
                .map(|index| format!("{}: {}", hosts[*index].id, hosts[*index].process.logs()))
                .collect::<Vec<_>>()
        );
        sleep(Duration::from_millis(10)).await;
    }
    Ok(())
}

async fn submit_one(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    workload: &Workload,
    wave: usize,
    index: usize,
) -> Result<Submitted> {
    let tag = index % workload.tags;
    let prompt = format!("wave {wave} item {index}");
    let accepted = operator
        .submit_task(tokens.request(SubmitTaskRequest {
            output_policy: None,
            execution_limits: None,
            tag_id: format!("scale-tag-{tag}"),
            session_id: format!("scale-{wave}-{index}"),
            operation_id: format!("scale-{wave}-{index}"),
            prompt: prompt.clone(),
            input_artifacts: vec![],
        })?)
        .await?
        .into_inner();
    Ok(Submitted {
        task_id: accepted.task_id,
        tag,
        instructions: format!("Finish scale item for tag {tag}"),
        prompt,
        queued_from: Instant::now(),
        attempt_id: None,
    })
}

/// Submits a wave to serving hosts and measures each Task's queue latency from its own
/// acceptance. A watcher polls each Task from the moment it is accepted, so a slow later
/// submission (one SQLite writer, sixteen of them in a row) does not count as queue time for the
/// Tasks before it.
async fn submit_watched(
    operator: &OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    workload: &Workload,
    wave: usize,
    report: &mut Report,
) -> Result<Vec<Submitted>> {
    let bound = workload.queue_latency;
    let (accepted, mut incoming) =
        tokio::sync::mpsc::unbounded_channel::<(usize, String, Instant)>();
    let mut reader = operator.clone();
    let watch_tokens = tokens.clone();
    let watcher = tokio::spawn(async move {
        let mut pending: Vec<(usize, String, Instant)> = Vec::new();
        let mut placed: Vec<(usize, String, u128)> = Vec::new();
        let mut open = true;
        while open || !pending.is_empty() {
            loop {
                match incoming.try_recv() {
                    Ok(task) => pending.push(task),
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        open = false;
                        break;
                    }
                }
            }
            let mut still = Vec::new();
            for (index, id, queued_from) in pending.drain(..) {
                let observed = task_state(&mut reader, &watch_tokens, &id).await?;
                if observed.state() == TaskState::Queued {
                    ensure!(
                        queued_from.elapsed() <= bound,
                        "Task {id} (wave {wave} item {index}) waited {:?} in the queue",
                        queued_from.elapsed()
                    );
                    still.push((index, id, queued_from));
                } else {
                    timing("queue-observed submit", queued_from.elapsed());
                    let attempt = observed.attempt_id.context("Attempt missing")?;
                    placed.push((index, attempt, queued_from.elapsed().as_millis()));
                }
            }
            pending = still;
            sleep(Duration::from_millis(25)).await;
        }
        anyhow::Ok(placed)
    });
    let mut operator = operator.clone();
    let mut tasks = Vec::new();
    for index in 0..workload.hosts {
        let task = submit_one(&mut operator, tokens, workload, wave, index).await?;
        if accepted
            .send((index, task.task_id.clone(), task.queued_from))
            .is_err()
        {
            // The watcher stopped on an error; it says which.
            break;
        }
        tasks.push(task);
    }
    drop(accepted);
    for (index, attempt, latency) in watcher.await?? {
        report.queue_latencies.push(latency);
        tasks[index].attempt_id = Some(attempt);
    }
    Ok(tasks)
}

async fn submit_wave(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    workload: &Workload,
    wave: usize,
) -> Result<Vec<Submitted>> {
    let mut submitted = Vec::new();
    for index in 0..workload.hosts {
        submitted.push(submit_one(operator, tokens, workload, wave, index).await?);
    }
    Ok(submitted)
}

async fn exercise_workload(workload: Workload, database: String, label: &str) -> Result<Value> {
    let mut directory = tempfile::tempdir()?;
    // Keep process logs and host journals for a failing seed when asked.
    if std::env::var_os("SUPERTAG_TRANSPORT_KEEP").is_some() {
        directory.disable_cleanup(true);
        eprintln!(
            "transport workload directory: {}",
            directory.path().display()
        );
    }
    let root = directory.path();
    let seed = seed()?;
    let mut random = Seeded(seed);
    let started = Instant::now();
    let tokens = Tokens::new();
    let services = Services::start(&database, root, &tokens).await?;
    let channel = services.channel().await?;
    let mut operator = OperatorClient::new(channel.clone());
    for tag in 0..workload.tags {
        operator
            .put_tag(tokens.request(PutTagRequest {
                tag_id: format!("scale-tag-{tag}"),
                instructions: format!("Finish scale item for tag {tag}"),
                allowed_actions: vec![],
                workspace: None,
                harness_kind: 0,
                approval_rules: vec![],
                execution: None,
                name: None,
                expected_revision: None,
                lead: None,
                max_work_sessions: None,
                work_session_harness: None,
                memory: None,
                start_rate: None,
                volume: None,
                sponsor: None,
                ..Default::default()
            })?)
            .await?;
    }
    // A watcher that never reads must not slow the workload or lose changes.
    let mut stalled_watch = stalled_watch_client(services.address, &tokens).await?;

    let mut hosts = Vec::new();
    for index in 0..workload.hosts {
        let tag = format!("scale-tag-{}", index % workload.tags);
        hosts.push(
            start_host(
                &mut operator,
                &tokens,
                services.address,
                root,
                index,
                &tag,
                &[],
            )
            .await?,
        );
    }
    // Queue latency is measured from submission to hosts that are already serving. Starting
    // sixteen hosts is its own, load-bound step, with its own bound.
    let ids: Vec<&str> = hosts.iter().map(|host| host.id.as_str()).collect();
    hosts_ready(&mut operator, &tokens, &ids, HOSTS_READY).await?;

    let mut report = Report::default();
    let mut all_tasks = Vec::new();
    for wave in 0..workload.waves {
        for host in &hosts {
            let _ = std::fs::remove_file(&host.release);
        }
        let everyone: Vec<usize> = (0..hosts.len()).collect();
        let mut tasks;
        if wave % 2 == 0 {
            // Execution partition: every Attempt is running when its host loses the Control Plane.
            tasks = submit_watched(&operator, &tokens, &workload, wave, &mut report).await?;
            wait_for_all(
                &mut operator,
                &tokens,
                &mut tasks,
                TaskState::Running,
                workload.queue_latency,
                &mut report,
            )
            .await?;
            for round in 0..workload.rounds {
                let selected = random.subset(hosts.len());
                report.faults.push(json!({
                    "wave": wave, "round": round, "kind": "execution",
                    "hosts": selected.iter().map(|index| &hosts[*index].id).collect::<Vec<_>>(),
                }));
                partition_round(
                    &hosts,
                    &selected,
                    workload.partition,
                    &[],
                    workload.reconnect,
                    &mut report,
                )
                .await?;
            }
            let release_during = random.subset(hosts.len());
            report.faults.push(json!({
                "wave": wave, "kind": "execution-all",
                "released_during_partition": release_during
                    .iter()
                    .map(|index| &hosts[*index].id)
                    .collect::<Vec<_>>(),
            }));
            partition_round(
                &hosts,
                &everyone,
                workload.partition,
                &release_during,
                workload.reconnect,
                &mut report,
            )
            .await?;
        } else {
            // Queue partition: work is accepted while no host can reach the Control Plane.
            for host in &hosts {
                host.proxy.partition();
            }
            report.partitions += hosts.len();
            tasks = submit_wave(&mut operator, &tokens, &workload, wave).await?;
            report
                .faults
                .push(json!({"wave": wave, "kind": "queued-all"}));
            sleep(workload.partition).await;
            for task in &tasks {
                let observed = task_state(&mut operator, &tokens, &task.task_id).await?;
                ensure!(
                    observed.state() == TaskState::Queued,
                    "a partitioned Worker Host claimed {}",
                    task.task_id
                );
            }
            let accepted: Vec<_> = hosts.iter().map(|host| host.proxy.accepted()).collect();
            let restored = Instant::now();
            for host in &hosts {
                host.proxy.restore();
            }
            for task in &mut tasks {
                task.queued_from = restored;
            }
            wait_for_all(
                &mut operator,
                &tokens,
                &mut tasks,
                TaskState::Running,
                workload.queue_latency,
                &mut report,
            )
            .await?;
            for (host, before) in hosts.iter().zip(accepted) {
                ensure!(
                    host.proxy.accepted() > before,
                    "{} never reconnected",
                    host.id
                );
            }
        }
        for host in &hosts {
            std::fs::write(&host.release, b"release")?;
        }
        wait_for_all(
            &mut operator,
            &tokens,
            &mut tasks,
            TaskState::Succeeded,
            Duration::from_secs(30),
            &mut report,
        )
        .await?;
        for host in &hosts {
            ensure!(
                host.launches()? == wave + 1,
                "{} launched {} adapters after {} waves",
                host.id,
                host.launches()?,
                wave + 1
            );
        }
        all_tasks.extend(tasks);
    }

    // Audit every accepted Task: one Attempt, one execution, one result, no lost events.
    let mut attempts = BTreeSet::new();
    for task in &all_tasks {
        let observed = task_state(&mut operator, &tokens, &task.task_id).await?;
        let attempt = task.attempt_id.clone().context("Task never ran")?;
        ensure!(observed.attempt_id.as_deref() == Some(attempt.as_str()));
        let expected = format!("{}: {} []", task.instructions, task.prompt);
        ensure!(
            observed.result.as_deref() == Some(expected.as_str()),
            "Task {} lost its result: {:?}",
            task.task_id,
            observed.result
        );
        ensure!(observed.tag_id == format!("scale-tag-{}", task.tag));
        let events = operator
            .list_events(tokens.request(ListEventsRequest {
                task_id: task.task_id.clone(),
                after_sequence: 0,
                limit: 100,
            })?)
            .await?
            .into_inner()
            .events;
        let history: Vec<_> = events
            .iter()
            .map(|event| (event.sequence, event.text.as_str()))
            .collect();
        ensure!(
            history == [(1, format!("{attempt} started").as_str()), (2, &expected)],
            "Task {} history was {history:?}",
            task.task_id
        );
        ensure!(attempts.insert(attempt), "Attempt shared between Tasks");
    }
    let launches: usize = hosts
        .iter()
        .map(Host::launches)
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .sum();
    ensure!(
        launches == all_tasks.len(),
        "{launches} adapter launches for {} Tasks",
        all_tasks.len()
    );

    // The stalled watcher resumes from its stream and still sees every Task.
    let watched = drain_task_changes(&mut stalled_watch, &all_tasks).await?;
    ensure!(watched == all_tasks.len());
    for host in &mut hosts {
        ensure!(
            host.process.running()?,
            "{} exited during the workload: {}",
            host.id,
            host.process.logs()
        );
    }

    let mut latencies = report.queue_latencies.clone();
    latencies.sort_unstable();
    let percentile = |p: usize| latencies[(latencies.len() - 1) * p / 100];
    let retries: u64 = hosts.iter().map(|host| host.proxy.refused()).sum();
    let connections: u64 = hosts.iter().map(|host| host.proxy.accepted()).sum();
    let summary = json!({
        "workload": workload.name,
        "database": label,
        "seed": seed,
        "worker_hosts": hosts.len(),
        "tags": workload.tags,
        "tasks": all_tasks.len(),
        "attempts": attempts.len(),
        "attempt_retries": attempts.len() - all_tasks.len(),
        "adapter_launches": launches,
        "duplicate_executions": launches - all_tasks.len(),
        "lost_results": 0,
        "host_partitions": report.partitions,
        "refused_reconnect_attempts": retries,
        "control_plane_connections": connections,
        "max_reconnect_ms": report.reconnects.iter().max(),
        "slowest_operator_read_ms": SLOWEST_READ_MS.load(Ordering::SeqCst),
        "queue_latency_ms": {"p50": percentile(50), "p95": percentile(95), "max": percentile(100)},
        "queue_latency_bound_ms": workload.queue_latency.as_millis(),
        "observed_task_states": report.observed_states,
        "faults": report.faults,
        "elapsed_ms": started.elapsed().as_millis(),
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    if let Some(path) = std::env::var_os("SUPERTAG_TRANSPORT_REPORT") {
        std::fs::write(path, serde_json::to_vec_pretty(&summary)?)?;
    }
    drop(services);
    Ok(summary)
}

async fn stalled_watch_client(
    gateway: SocketAddr,
    tokens: &Tokens,
) -> Result<tonic::Streaming<WatchEvent>> {
    let channel = protocol::negotiated(
        Endpoint::from_shared(format!("http://{gateway}"))?
            .initial_stream_window_size(16 * 1024)
            .initial_connection_window_size(16 * 1024)
            .connect()
            .await?,
    )
    .await?;
    let request = authenticated_request(
        WatchRequest {
            resume_token: String::new(),
            kinds: vec![WatchKind::Task as i32],
        },
        &tokens.operator,
        None,
    )?;
    Ok(OperatorEventsClient::new(channel)
        .watch(request)
        .await?
        .into_inner())
}

async fn drain_task_changes(
    watch: &mut tonic::Streaming<WatchEvent>,
    tasks: &[Submitted],
) -> Result<usize> {
    let wanted: BTreeSet<&str> = tasks.iter().map(|task| task.task_id.as_str()).collect();
    let mut seen = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while seen.len() < wanted.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = timeout(remaining, watch.message())
            .await
            .context("stalled watcher never caught up")??
            .context("Watch ended")?;
        match event.update {
            Some(Update::Change(WatchChange { id, .. })) if wanted.contains(id.as_str()) => {
                seen.insert(id);
            }
            Some(Update::Resync(_)) => return Err(anyhow!("Watch lost its cursor")),
            _ => {}
        }
    }
    Ok(seen.len())
}

fn check_summary(summary: &Value, workload: &Workload) {
    let tasks = workload.hosts * workload.waves;
    assert_eq!(summary["worker_hosts"], workload.hosts);
    assert_eq!(summary["tasks"], tasks);
    assert_eq!(summary["attempts"], tasks);
    assert_eq!(summary["duplicate_executions"], 0);
    assert!(summary["refused_reconnect_attempts"].as_u64().unwrap() >= workload.hosts as u64);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sqlite_partitioned_worker_hosts_reconnect_without_repeating_work() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let summary = exercise_workload(FAST, sqlite(directory.path()).await?, "sqlite").await?;
    check_summary(&summary, &FAST);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_partitioned_worker_hosts_reconnect_without_repeating_work() -> Result<()> {
    with_postgres("transport_fast", |database| async move {
        let summary = exercise_workload(FAST, database, "postgresql").await?;
        check_summary(&summary, &FAST);
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "heavy 16-host workload; opt in with --ignored (SUPERTAG_TRANSPORT_SEED replays a schedule)"]
async fn sqlite_sixteen_host_partition_storm_preserves_invariants() -> Result<()> {
    let mut directory = tempfile::tempdir()?;
    if std::env::var_os("SUPERTAG_TRANSPORT_KEEP").is_some() {
        directory.disable_cleanup(true);
        eprintln!(
            "transport database directory: {}",
            directory.path().display()
        );
    }
    let summary = exercise_workload(HEAVY, sqlite(directory.path()).await?, "sqlite").await?;
    check_summary(&summary, &HEAVY);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "heavy 16-host workload on PostgreSQL via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_sixteen_host_partition_storm_preserves_invariants() -> Result<()> {
    with_postgres("transport_heavy", |database| async move {
        let summary = exercise_workload(HEAVY, database, "postgresql").await?;
        check_summary(&summary, &HEAVY);
        Ok(())
    })
    .await
}

// ---------------------------------------------------------------------------
// Soak: sustained work across a partition and service restarts

/// How long the soak runs its steady workload: `SUPERTAG_TRANSPORT_SOAK_SECONDS`, at
/// least 30, default 120 (the TypeScript Docker soak's default).
fn soak_seconds() -> Result<u64> {
    let seconds = match std::env::var("SUPERTAG_TRANSPORT_SOAK_SECONDS") {
        Ok(value) => value
            .parse()
            .context("SUPERTAG_TRANSPORT_SOAK_SECONDS must be an unsigned integer")?,
        Err(_) => 120,
    };
    ensure!(
        seconds >= 30,
        "SUPERTAG_TRANSPORT_SOAK_SECONDS must be at least 30"
    );
    Ok(seconds)
}

async fn submit_soak_task(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    tag: usize,
    name: &str,
) -> Result<Submitted> {
    let prompt = format!("soak {name}");
    let accepted = operator
        .submit_task(tokens.request(SubmitTaskRequest {
            output_policy: None,
            execution_limits: None,
            tag_id: format!("soak-tag-{tag}"),
            session_id: format!("soak-{name}"),
            operation_id: format!("soak-{name}"),
            prompt: prompt.clone(),
            input_artifacts: vec![],
        })?)
        .await?
        .into_inner();
    Ok(Submitted {
        task_id: accepted.task_id,
        tag,
        instructions: format!("Finish soak item for tag {tag}"),
        prompt,
        queued_from: Instant::now(),
        attempt_id: None,
    })
}

/// Waits until `host` has opened a new Control Plane connection since `accepted`.
async fn reconnected(host: &Host, accepted: u64, bound: Duration) -> Result<Duration> {
    let started = Instant::now();
    while host.proxy.accepted() == accepted {
        ensure!(
            started.elapsed() <= bound,
            "{} did not reconnect within {bound:?}: {}",
            host.id,
            host.process.logs()
        );
        sleep(Duration::from_millis(10)).await;
    }
    Ok(started.elapsed())
}

/// Ports `scripts/worklet-grpc-docker-soak.ts` (`tests/worklet-grpc-docker-soak.test.ts`
/// checks its report) to the shipped Rust processes: two Worker Hosts, each the only
/// host of its Tag and enrolled with its own Auth Key, behind TCP relays to the Control
/// Plane. Four faults come first: a Worker Host's connection
/// is severed while its Task runs and the Task finishes during the partition; a Worker
/// Host's connections go silent (nothing forwarded, nothing closed, as `docker network
/// disconnect` or a proxy that lost its state does) while its Task runs, so only HTTP/2
/// keepalive can notice; the Control Plane is killed and restarted while work runs; a
/// Worker Host is restarted and then runs new work. A steady workload of two concurrent
/// Tasks then runs for the soak duration.
///
/// The report is measured, not assumed: per Task, the Attempt the Control Plane recorded,
/// the side effect the adapter wrote (`duplicate_task_ids`, `missing_effect_task_ids`),
/// and the durable event journal (sequences 1 and 2: the Attempt start and the result);
/// whether the two hosts hold distinct credentials; and whether each fault's Task
/// `recovered` with one Attempt and one effect. `gates.passed` is their conjunction and
/// fails the test. `SUPERTAG_TRANSPORT_REPORT` writes the report to a file.
///
/// Deliberate difference: TypeScript ran each service in its own Docker container. Here
/// faults are injected at a TCP relay and restarts are process restarts.
async fn exercise_soak(database: String) -> Result<Value> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let seconds = soak_seconds()?;
    let tokens = Tokens::new();
    let mut services = Services::start(&database, root, &tokens).await?;
    let mut operator = OperatorClient::new(services.channel().await?);
    let effects = root.join("soak-effects.log");
    let effects_arg = format!("--effects-log={}", effects.display());
    let mut hosts = Vec::new();
    for tag in 0..2 {
        operator
            .put_tag(tokens.request(PutTagRequest {
                tag_id: format!("soak-tag-{tag}"),
                instructions: format!("Finish soak item for tag {tag}"),
                allowed_actions: vec![],
                workspace: None,
                harness_kind: 0,
                approval_rules: vec![],
                execution: None,
                name: None,
                expected_revision: None,
                lead: None,
                max_work_sessions: None,
                work_session_harness: None,
                memory: None,
                start_rate: None,
                volume: None,
                sponsor: None,
                ..Default::default()
            })?)
            .await?;
        hosts.push(
            start_host(
                &mut operator,
                &tokens,
                services.address,
                root,
                tag,
                &format!("soak-tag-{tag}"),
                &[&effects_arg],
            )
            .await?,
        );
    }
    let bound = Duration::from_secs(45);
    // A silent drop is noticed only by an unanswered keepalive ping.
    let silent_bound = KEEPALIVE_INTERVAL + KEEPALIVE_TIMEOUT + bound;
    let mut report = Report::default();
    let mut tasks = Vec::new();
    // Each fault and the Task that ran through it.
    let mut faults: Vec<(Value, String)> = Vec::new();

    // A partition while a Task runs; the Task finishes while partitioned.
    let mut partitioned = vec![submit_soak_task(&mut operator, &tokens, 0, "partition").await?];
    wait_for_all(
        &mut operator,
        &tokens,
        &mut partitioned,
        TaskState::Running,
        bound,
        &mut report,
    )
    .await?;
    let refused = hosts[0].proxy.refused();
    let disconnected = Instant::now();
    hosts[0].proxy.partition();
    std::fs::write(&hosts[0].release, b"release")?;
    sleep(Duration::from_millis(2500)).await;
    ensure!(
        hosts[0].proxy.refused() > refused,
        "the partitioned Worker Host never retried"
    );
    let accepted = hosts[0].proxy.accepted();
    let restored = Instant::now();
    hosts[0].proxy.restore();
    let reconnect = reconnected(&hosts[0], accepted, bound).await?;
    wait_for_all(
        &mut operator,
        &tokens,
        &mut partitioned,
        TaskState::Succeeded,
        bound,
        &mut report,
    )
    .await?;
    faults.push((
        json!({
            "kind": "control-network-partition", "target": hosts[0].id,
            "downtime_ms": restored.duration_since(disconnected).as_millis(),
            "reconnect_latency_ms": reconnect.as_millis(),
            "recovery_latency_ms": restored.elapsed().as_millis(),
        }),
        partitioned[0].task_id.clone(),
    ));
    tasks.append(&mut partitioned);

    // A silent drop while a Task runs: every open connection stops forwarding without a
    // close, and connections opened meanwhile hang, until the drop ends. Only keepalive
    // can tell the Worker Host and the Control Plane that the connections they hold are gone.
    let mut silenced = vec![submit_soak_task(&mut operator, &tokens, 1, "silent").await?];
    wait_for_all(
        &mut operator,
        &tokens,
        &mut silenced,
        TaskState::Running,
        bound,
        &mut report,
    )
    .await?;
    let accepted = hosts[1].proxy.accepted();
    let dropped = Instant::now();
    hosts[1].proxy.silence();
    std::fs::write(&hosts[1].release, b"release")?;
    sleep(Duration::from_secs(3)).await;
    let restored = Instant::now();
    hosts[1].proxy.restore();
    let reconnect = reconnected(&hosts[1], accepted, silent_bound).await?;
    wait_for_all(
        &mut operator,
        &tokens,
        &mut silenced,
        TaskState::Succeeded,
        silent_bound,
        &mut report,
    )
    .await?;
    faults.push((
        json!({
            "kind": "control-network-silent-drop", "target": hosts[1].id,
            "downtime_ms": restored.duration_since(dropped).as_millis(),
            "reconnect_latency_ms": reconnect.as_millis(),
            "recovery_latency_ms": restored.elapsed().as_millis(),
        }),
        silenced[0].task_id.clone(),
    ));
    tasks.append(&mut silenced);

    // A Control Plane restart while a Task runs.
    let _ = std::fs::remove_file(&hosts[1].release);
    let mut restarting = vec![submit_soak_task(&mut operator, &tokens, 1, "restart").await?];
    wait_for_all(
        &mut operator,
        &tokens,
        &mut restarting,
        TaskState::Running,
        bound,
        &mut report,
    )
    .await?;
    let downtime = services
        .restart_control_plane(&database, root, &tokens)
        .await?;
    let back = Instant::now();
    std::fs::write(&hosts[1].release, b"release")?;
    operator = OperatorClient::new(services.channel().await?);
    wait_for_all(
        &mut operator,
        &tokens,
        &mut restarting,
        TaskState::Succeeded,
        bound,
        &mut report,
    )
    .await?;
    faults.push((
        json!({
            "kind": "control-plane-restart", "target": "control-plane",
            "downtime_ms": downtime.as_millis(),
            "recovery_latency_ms": back.elapsed().as_millis(),
        }),
        restarting[0].task_id.clone(),
    ));
    tasks.append(&mut restarting);

    // A Worker Host restart, then new work on it.
    let accepted = hosts[0].proxy.accepted();
    let stopped = Instant::now();
    hosts[0].restart().await?;
    let reconnect = reconnected(&hosts[0], accepted, bound).await?;
    let mut after = vec![submit_soak_task(&mut operator, &tokens, 0, "postrestart").await?];
    wait_for_all(
        &mut operator,
        &tokens,
        &mut after,
        TaskState::Succeeded,
        bound,
        &mut report,
    )
    .await?;
    faults.push((
        json!({
            "kind": "worker-host-restart", "target": hosts[0].id,
            "reconnect_latency_ms": reconnect.as_millis(),
            "recovery_latency_ms": stopped.elapsed().as_millis(),
        }),
        after[0].task_id.clone(),
    ));
    tasks.append(&mut after);

    // Steady work: one Task per host at a time until the duration runs out.
    let started = Instant::now();
    let mut completion = Vec::new();
    let mut sequence = 0;
    while started.elapsed() < Duration::from_secs(seconds) {
        let mut batch = Vec::new();
        for tag in 0..2 {
            batch.push(
                submit_soak_task(&mut operator, &tokens, tag, &format!("steady-{sequence}"))
                    .await?,
            );
            sequence += 1;
        }
        let submitted = Instant::now();
        wait_for_all(
            &mut operator,
            &tokens,
            &mut batch,
            TaskState::Succeeded,
            bound,
            &mut report,
        )
        .await?;
        completion.push(submitted.elapsed().as_millis());
        tasks.append(&mut batch);
    }

    // Audit every Task against what the Control Plane recorded and what the adapter did.
    let mut effect_counts: BTreeMap<String, usize> = BTreeMap::new();
    for line in std::fs::read_to_string(&effects)?.lines() {
        *effect_counts.entry(line.to_owned()).or_default() += 1;
    }
    let mut attempts = BTreeSet::new();
    let mut attempt_failures = Vec::new();
    let mut journal_failures = Vec::new();
    for task in &tasks {
        let observed = task_state(&mut operator, &tokens, &task.task_id).await?;
        let expected = format!("{}: {} []", task.instructions, task.prompt);
        let attempt = observed.attempt_id.clone().unwrap_or_default();
        if observed.state() != TaskState::Succeeded
            || task.attempt_id.as_deref() != Some(attempt.as_str())
            || observed.result.as_deref() != Some(expected.as_str())
            || !attempts.insert(attempt.clone())
        {
            attempt_failures.push(task.task_id.clone());
        }
        let events = operator
            .list_events(tokens.request(ListEventsRequest {
                task_id: task.task_id.clone(),
                after_sequence: 0,
                limit: 100,
            })?)
            .await?
            .into_inner()
            .events;
        let history: Vec<_> = events
            .iter()
            .map(|event| (event.sequence, event.text.as_str()))
            .collect();
        if history != [(1, format!("{attempt} started").as_str()), (2, &expected)] {
            journal_failures.push(task.task_id.clone());
        }
    }
    let duplicate_task_ids: Vec<_> = effect_counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(task, _)| task.clone())
        .collect();
    let missing_effect_task_ids: Vec<_> = tasks
        .iter()
        .filter(|task| !effect_counts.contains_key(&task.task_id))
        .map(|task| task.task_id.clone())
        .collect();
    let unknown_effects = effect_counts
        .keys()
        .filter(|id| !tasks.iter().any(|task| &task.task_id == *id))
        .count();
    let credentials = hosts
        .iter()
        .map(|host| {
            let enrollment: Value = serde_json::from_slice(&std::fs::read(
                host.directory.join(&host.id).join("enrollment.json"),
            )?)?;
            Ok(Sha256::digest(
                enrollment["token"]
                    .as_str()
                    .context("enrollment credential missing")?
                    .as_bytes(),
            )
            .to_vec())
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let credentials_distinct = credentials.len() == hosts.len();
    let faults: Vec<Value> = faults
        .into_iter()
        .map(|(mut fault, task)| {
            fault["task_id"] = json!(task);
            fault["recovered"] = json!(
                !attempt_failures.contains(&task)
                    && !journal_failures.contains(&task)
                    && effect_counts.get(&task) == Some(&1)
            );
            fault
        })
        .collect();
    let launches: usize = hosts.iter().map(Host::launches).sum::<Result<_>>()?;
    let passed = attempt_failures.is_empty()
        && journal_failures.is_empty()
        && duplicate_task_ids.is_empty()
        && missing_effect_task_ids.is_empty()
        && unknown_effects == 0
        && launches == tasks.len()
        && credentials_distinct
        && faults.iter().all(|fault| fault["recovered"] == true);
    completion.sort_unstable();
    let percentile = |values: &[u128], rank: usize| {
        values
            .get((values.len() * rank).div_ceil(100).saturating_sub(1))
            .copied()
            .unwrap_or_default()
    };
    let summary = json!({
        "database": if database.starts_with("postgres") { "postgresql" } else { "sqlite" },
        "duration_seconds": seconds,
        "tasks": tasks.len(),
        "attempts": attempts.len(),
        "attempt_failure_task_ids": attempt_failures,
        "adapter_launches": launches,
        "duplicate_task_ids": duplicate_task_ids,
        "missing_effect_task_ids": missing_effect_task_ids,
        "unknown_effects": unknown_effects,
        "durable_journal_failure_task_ids": journal_failures,
        "independent_worker_credentials": credentials_distinct,
        "batch_completion_ms": {"p50": percentile(&completion, 50), "p95": percentile(&completion, 95)},
        "faults": faults,
        "gates": {"passed": passed},
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    if let Some(path) = std::env::var_os("SUPERTAG_TRANSPORT_REPORT") {
        std::fs::write(path, serde_json::to_vec_pretty(&summary)?)?;
    }
    ensure!(passed, "soak gates failed: {summary}");
    Ok(summary)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "soak; opt in with --ignored (SUPERTAG_TRANSPORT_SOAK_SECONDS, default 120)"]
async fn sqlite_soak_survives_partition_and_service_restarts() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_soak(sqlite(directory.path()).await?)
        .await
        .map(drop)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "soak on PostgreSQL via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE (SUPERTAG_TRANSPORT_SOAK_SECONDS, default 120)"]
async fn postgres_soak_survives_partition_and_service_restarts() -> Result<()> {
    with_postgres("soak", |database| async move {
        exercise_soak(database).await.map(drop)
    })
    .await
}

// ---------------------------------------------------------------------------
// Adapter calls relayed through a partition

/// The steps `--partition-steps` makes, in order (see the fixture's
/// `partition_calls` module). `take` runs connected: a take is never repeated.
const PARTITION_STEPS: [&str; 6] = [
    "usage",
    "ask-tag",
    "question",
    "work-session-start",
    "take",
    "settle",
];

fn step_marker(base: &Path, step: &str, suffix: &str) -> PathBuf {
    let mut path = base.as_os_str().to_owned();
    path.push(format!(".{step}.{suffix}"));
    PathBuf::from(path)
}

async fn wait_for_marker(path: &Path, host: &Host) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !path.exists() {
        ensure!(
            Instant::now() < deadline,
            "{} never appeared\n{}\nadapter: {}",
            path.display(),
            host.process.logs(),
            std::fs::read_to_string(host.launches.with_extension("stderr")).unwrap_or_default()
        );
        sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

async fn operator_cli(services: &Services, tokens: &Tokens, args: &[&str]) -> Result<Value> {
    let gateway = format!("http://{}", services.address);
    let mut full = vec![args[0], "--gateway", gateway.as_str()];
    full.extend_from_slice(&args[1..]);
    let mut command = binary(&full);
    command.env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
    run_json(command).await
}

/// Every adapter-facing call the Worker Host may repeat starts while its host
/// cannot reach the Control Plane: usage, Mailbox read and send, Workstream read and
/// post, an Objective question, a Work Session start, and a live-input
/// settlement. The first partition lasts 18 seconds: longer than a host
/// channel holds one call (15 seconds) and shorter than the 30-second
/// execution lease; the rest last 4 seconds, inside the live input's
/// 10-second acknowledgement window, and the host reconnects and renews its
/// lease between partitions. Each call is still outstanding when its
/// partition heals, the Attempt succeeds, the adapter runs once, and every
/// effect the Control Plane deduplicates is recorded exactly once.
async fn exercise_adapter_calls_through_partition(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();
    let services = Services::start(&database, root, &tokens).await?;
    let mut operator = OperatorClient::new(services.channel().await?);
    let tag = "partition-calls";
    operator_cli(
        &services,
        &tokens,
        &["tag", "put", tag, "--instructions", "Relay calls"],
    )
    .await?;
    let objective = operator_cli(
        &services,
        &tokens,
        &[
            "objective",
            "create",
            "partition-objective",
            "--owner",
            tag,
            "Relay through the partition",
        ],
    )
    .await?;
    let task_id = objective["starting_task_id"]
        .as_str()
        .context("Objective starting Task")?
        .to_owned();
    let steps = root.join("partition-steps");
    let steps_argument = format!("--partition-steps={}", steps.display());
    // The host runs only the Objective's turn: its Work Session and the inbox turn its ask
    // wakes stay queued, so the adapter runs once.
    let host = start_host_with(
        &mut operator,
        &tokens,
        (services.address, root),
        0,
        tag,
        &[&steps_argument],
        true,
    )
    .await?;
    std::fs::write(&host.release, "")?;
    let mut input_id = String::new();
    for (index, step) in PARTITION_STEPS.iter().enumerate() {
        wait_for_marker(&step_marker(&steps, step, "ready"), &host).await?;
        if *step == "take" {
            let queued = operator_cli(
                &services,
                &tokens,
                &[
                    "task",
                    "input",
                    &task_id,
                    "Check the partition",
                    "--operation-id",
                    "partition-input",
                ],
            )
            .await?;
            input_id = queued["input_id"]
                .as_str()
                .context("live input ID")?
                .to_owned();
            std::fs::write(step_marker(&steps, step, "go"), "")?;
            continue;
        }
        let refused = host.proxy.refused();
        host.proxy.partition();
        std::fs::write(step_marker(&steps, step, "go"), "")?;
        sleep(if index == 0 {
            Duration::from_secs(18)
        } else {
            Duration::from_secs(4)
        })
        .await;
        // The call cannot have finished: the fixture would have moved on.
        if let Some(next) = PARTITION_STEPS.get(index + 1) {
            ensure!(
                !step_marker(&steps, next, "ready").exists(),
                "{step} finished while its Worker Host was partitioned"
            );
        }
        let current = task_state(&mut operator, &tokens, &task_id).await?;
        ensure!(
            current.state() == TaskState::Running,
            "the Attempt did not ride out the {step} partition: {:?} {:?}\n{}\nadapter: {}",
            current.state(),
            current.result,
            host.process.logs(),
            std::fs::read_to_string(host.launches.with_extension("stderr")).unwrap_or_default()
        );
        ensure!(
            host.proxy.refused() > refused,
            "the {step} partition refused no reconnect"
        );
        let accepted = host.proxy.accepted();
        host.proxy.restore();
        // Let the host reconnect and renew its lease before the next partition,
        // so partitions never add up to more than one lease.
        let reconnected = Instant::now() + Duration::from_secs(20);
        while host.proxy.accepted() == accepted {
            ensure!(
                Instant::now() < reconnected,
                "the Worker Host never reconnected after the {step} partition"
            );
            sleep(Duration::from_millis(20)).await;
        }
        sleep(Duration::from_secs(3)).await;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let finished = loop {
        let current = task_state(&mut operator, &tokens, &task_id).await?;
        if !matches!(current.state(), TaskState::Queued | TaskState::Running) {
            break current;
        }
        ensure!(Instant::now() < deadline, "Task never finished");
        sleep(Duration::from_millis(50)).await;
    };
    ensure!(
        finished.state() == TaskState::Succeeded,
        "Task ended {:?}: {:?}\n{}",
        finished.state(),
        finished.result,
        host.process.logs()
    );
    ensure!(
        finished
            .result
            .as_deref()
            .is_some_and(|result| result.contains(&format!(
                "Relayed through partition: {}; input Check the partition",
                PARTITION_STEPS.join(", ")
            ))),
        "unexpected result {:?}",
        finished.result
    );
    let usage = operator
        .list_native_usage(tokens.request(ListNativeUsageRequest {
            task_id: task_id.clone(),
            attempt_id: finished.attempt_id.clone().unwrap_or_default(),
            after_sequence: 0,
            limit: 10,
        })?)
        .await?
        .into_inner();
    ensure!(
        usage.reports.len() == 1
            && usage.reports[0]
                .native_usage
                .as_ref()
                .is_some_and(|native| native.total_tokens == Some(5)),
        "usage was not recorded exactly once: {:?}",
        usage.reports
    );
    // The live input's follower Task is newer in the same Session, so the
    // question is not listed as actionable; it is still published once.
    let question = operator_cli(&services, &tokens, &["get", "question", &task_id]).await?;
    ensure!(
        question["text"] == "Which route survives the partition?",
        "the question was not published: {question}"
    );
    let session = finished.session_id.clone();
    let sessions = operator_cli(
        &services,
        &tokens,
        &[
            "get",
            "sessions",
            "--parent-tag",
            tag,
            "--parent-session",
            &session,
        ],
    )
    .await?;
    ensure!(
        sessions["work_sessions"]
            .as_array()
            .context("Work Sessions")?
            .len()
            == 1,
        "the Work Session was not started exactly once: {sessions}"
    );
    let receipt = operator_cli(&services, &tokens, &["get", "input", &input_id]).await?;
    ensure!(
        receipt["state"] == "LIVE_INPUT_STATE_ACCEPTED",
        "live input was not settled: {receipt}"
    );
    ensure!(host.launches()? == 1, "the adapter ran more than once");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sqlite_adapter_calls_ride_out_a_control_plane_partition() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_adapter_calls_through_partition(sqlite(directory.path()).await?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_adapter_calls_ride_out_a_control_plane_partition() -> Result<()> {
    with_postgres("partition_calls", exercise_adapter_calls_through_partition).await
}

// ---------------------------------------------------------------------------
// Work Session continue and ask through a partition

async fn work_session(
    work: &mut WorkSessionsClient<ProtocolChannel>,
    tokens: &Tokens,
    id: &str,
) -> Result<WorkSession> {
    Ok(work
        .get(tokens.request(GetWorkSessionRequest {
            work_session_id: id.into(),
            report_task_id: None,
        })?)
        .await?
        .into_inner())
}

async fn wait_for_work_session(
    work: &mut WorkSessionsClient<ProtocolChannel>,
    tokens: &Tokens,
    id: &str,
    host: &Host,
    predicate: impl Fn(&WorkSession) -> bool,
) -> Result<WorkSession> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let current = work_session(work, tokens, id).await?;
        if predicate(&current) {
            return Ok(current);
        }
        ensure!(
            Instant::now() < deadline,
            "Work Session never reached the expected state: {current:?}\n{}\nadapter: {}",
            host.process.logs(),
            std::fs::read_to_string(host.launches.with_extension("stderr")).unwrap_or_default()
        );
        sleep(Duration::from_millis(50)).await;
    }
}

/// Holds `host` partitioned from its Control Plane while the fixture makes one gated Work
/// Session call, checks the call is still outstanding and its Task still running when
/// the partition heals, and waits for the host to reconnect.
async fn partition_work_call(
    operator: &mut OperatorClient<ProtocolChannel>,
    tokens: &Tokens,
    host: &Host,
    base: &Path,
    step: &str,
    task_id: &str,
) -> Result<()> {
    wait_for_marker(&step_marker(base, step, "ready"), host).await?;
    let refused = host.proxy.refused();
    host.proxy.partition();
    std::fs::write(step_marker(base, step, "go"), "")?;
    sleep(Duration::from_secs(4)).await;
    ensure!(
        !step_marker(base, step, "done").exists(),
        "{step} finished while its Worker Host was partitioned"
    );
    let current = task_state(operator, tokens, task_id).await?;
    ensure!(
        current.state() == TaskState::Running,
        "the {step} Task did not ride out the partition: {:?} {:?}",
        current.state(),
        current.result
    );
    ensure!(
        host.proxy.refused() > refused,
        "the {step} partition refused no reconnect"
    );
    host.proxy.restore();
    wait_for_marker(&step_marker(base, step, "done"), host).await
}

/// A child Task's question to its starter (`HarnessWorkSessions.Ask`) and a later parent
/// Task's answer (`HarnessWorkSessions.Continue`) each start while their Worker Host
/// cannot reach the Control Plane. Both ride out the partition: the question is published
/// once and answered by the continuation, the Work Session continues once with one new
/// child turn, and every Task's adapter runs once.
async fn exercise_work_session_calls_through_partition(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();
    let services = Services::start(&database, root, &tokens).await?;
    let channel = services.channel().await?;
    let mut operator = OperatorClient::new(channel.clone());
    let mut conversations = ConversationsClient::new(channel.clone());
    let mut work = WorkSessionsClient::new(channel);
    let tag = "partition-work";
    operator_cli(
        &services,
        &tokens,
        &[
            "tag",
            "put",
            tag,
            "--instructions",
            "Inspect the requested region",
        ],
    )
    .await?;
    let started = root.join("work-session.json");
    let gates = root.join("work-calls");
    let host = start_host(
        &mut operator,
        &tokens,
        services.address,
        root,
        0,
        tag,
        &[
            &format!("--work-session-question-flow={}", started.display()),
            &format!("--partition-work-calls={}", gates.display()),
        ],
    )
    .await?;
    std::fs::write(&host.release, "")?;
    let send = |text: &str, operation: &str| SendMessageRequest {
        output_policy: None,
        execution_limits: None,
        tag_id: tag.into(),
        text: text.into(),
        operation_id: operation.into(),
    };
    let first_parent = conversations
        .send_message(tokens.request(send("Investigate the release region", "first"))?)
        .await?
        .into_inner()
        .task
        .context("first parent Task")?;

    // The child asks its starter while partitioned.
    wait_for_marker(&step_marker(&gates, "ask", "ready"), &host).await?;
    let marker: Value = serde_json::from_slice(&std::fs::read(&started)?)?;
    let id = marker["work_session_id"]
        .as_str()
        .context("Work Session ID")?
        .to_owned();
    let child = marker["child_task_id"]
        .as_str()
        .context("child Task ID")?
        .to_owned();
    partition_work_call(&mut operator, &tokens, &host, &gates, "ask", &child).await?;
    let asked = wait_for_work_session(&mut work, &tokens, &id, &host, |current| {
        current.report_task_state() == TaskState::Succeeded
    })
    .await?;
    let question = asked.question.clone().context("published question")?;
    ensure!(
        question.task_id == child && question.published_at_ms.is_some(),
        "the question was not published for the child: {question:?}"
    );
    let first_report = asked.report_task_id.clone().context("first report")?;

    // A later parent Task answers by continuing the Work Session while partitioned.
    let next_parent = conversations
        .send_message(tokens.request(send("Use us-east-1", "answer"))?)
        .await?
        .into_inner()
        .task
        .context("answer parent Task")?;
    partition_work_call(
        &mut operator,
        &tokens,
        &host,
        &gates,
        "continue",
        &next_parent.task_id,
    )
    .await?;
    let finished = wait_for_work_session(&mut work, &tokens, &id, &host, |current| {
        current.latest_task_id != child
            && current
                .report_task_id
                .as_deref()
                .is_some_and(|report| report != first_report)
            && current.report_task_state() == TaskState::Succeeded
    })
    .await?;
    let page = work
        .list(tokens.request(ListWorkSessionsRequest {
            parent_tag_id: first_parent.tag_id.clone(),
            parent_session_id: first_parent.session_id.clone(),
            starter_task_id: None,
            limit: 4,
            cursor: String::new(),
            unlanded: false,
        })?)
        .await?
        .into_inner();
    ensure!(
        page.work_sessions.len() == 1 && page.work_sessions[0].work_session_id == id,
        "the continuation started another Work Session: {page:?}"
    );
    ensure!(
        finished.starter_task_id == next_parent.task_id,
        "the continuation was not recorded for the answering Task: {finished:?}"
    );
    let history = work
        .get(tokens.request(GetWorkSessionRequest {
            work_session_id: id.clone(),
            report_task_id: Some(first_report),
        })?)
        .await?
        .into_inner();
    ensure!(
        history
            .question
            .as_ref()
            .and_then(|question| question.answer_task_id.as_deref())
            == Some(finished.latest_task_id.as_str()),
        "the question was not answered by the continued turn: {history:?}"
    );
    // Two parents, two child turns, two reports: one adapter launch each.
    let tasks = [
        first_parent.task_id.as_str(),
        child.as_str(),
        asked.report_task_id.as_deref().unwrap_or_default(),
        next_parent.task_id.as_str(),
        finished.latest_task_id.as_str(),
        finished.report_task_id.as_deref().unwrap_or_default(),
    ];
    for task in tasks {
        let current = task_state(&mut operator, &tokens, task).await?;
        ensure!(
            current.state() == TaskState::Succeeded,
            "Task {task} ended {:?}: {:?}",
            current.state(),
            current.result
        );
    }
    ensure!(
        host.launches()? == tasks.len(),
        "an adapter ran more than once: {} launches for {} Tasks",
        host.launches()?,
        tasks.len()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sqlite_work_session_continue_and_ask_ride_out_a_control_plane_partition() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_work_session_calls_through_partition(sqlite(directory.path()).await?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_work_session_continue_and_ask_ride_out_a_control_plane_partition() -> Result<()> {
    with_postgres(
        "partition_work",
        exercise_work_session_calls_through_partition,
    )
    .await
}

async fn serve_fake(
    router: tonic::transport::server::Router,
) -> Result<(SocketAddr, JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(async move {
        let _ = router
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await;
    });
    Ok((address, task))
}

// ---------------------------------------------------------------------------
// TLS and mTLS between the Control Plane and its clients

struct Pki {
    directory: PathBuf,
}

struct Leaf {
    cert: PathBuf,
    key: PathBuf,
}

impl Pki {
    async fn openssl(&self, args: &[&str]) -> Result<()> {
        let output = tokio::process::Command::new("openssl")
            .args(args)
            .current_dir(&self.directory)
            .stdin(Stdio::null())
            .output()
            .await
            .context("openssl is required for TLS process tests")?;
        ensure!(
            output.status.success(),
            "openssl {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    async fn authority(directory: &Path, name: &str) -> Result<Self> {
        let directory = directory.join(name);
        std::fs::create_dir_all(&directory)?;
        let pki = Self { directory };
        pki.openssl(&[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-days",
            "1",
            "-subj",
            &format!("/CN={name}"),
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign,cRLSign",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
        ])
        .await?;
        Ok(pki)
    }

    fn ca(&self) -> PathBuf {
        self.directory.join("ca.pem")
    }

    async fn leaf(&self, name: &str) -> Result<Leaf> {
        let extensions = format!("{name}.ext");
        std::fs::write(
            self.directory.join(&extensions),
            "subjectAltName=IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth,clientAuth\n",
        )?;
        let (key, request, cert) = (
            format!("{name}.key"),
            format!("{name}.csr"),
            format!("{name}.pem"),
        );
        self.openssl(&[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-subj",
            &format!("/CN={name}"),
            "-keyout",
            &key,
            "-out",
            &request,
        ])
        .await?;
        self.openssl(&[
            "x509",
            "-req",
            "-in",
            &request,
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            &extensions,
            "-out",
            &cert,
        ])
        .await?;
        Ok(Leaf {
            cert: self.directory.join(cert),
            key: self.directory.join(key),
        })
    }
}

fn server_tls(command: &mut Command, leaf: &Leaf, client_ca: &Path) {
    command
        .env("SUPERTAG_TLS_CERT_FILE", &leaf.cert)
        .env("SUPERTAG_TLS_KEY_FILE", &leaf.key)
        .env("SUPERTAG_TLS_CLIENT_CA_FILE", client_ca);
}

fn client_tls(command: &mut Command, server_ca: &Path, leaf: Option<&Leaf>) {
    command.env("SUPERTAG_SERVER_CA_FILE", server_ca);
    if let Some(leaf) = leaf {
        command
            .env("SUPERTAG_CLIENT_CERT_FILE", &leaf.cert)
            .env("SUPERTAG_CLIENT_KEY_FILE", &leaf.key);
    }
}

async fn exercise_mutual_tls(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();
    let pki = Pki::authority(root, "supertag-test-ca").await?;
    let rogue = Pki::authority(root, "rogue-ca").await?;
    let control_leaf = pki.leaf("control-plane").await?;
    let gateway_leaf = pki.leaf("gateway").await?;
    let host_leaf = pki.leaf("worker-host").await?;
    let operator_leaf = pki.leaf("operator").await?;
    let rogue_gateway = rogue.leaf("gateway").await?;
    let rogue_host = rogue.leaf("worker-host").await?;

    // Control Plane: the public endpoint, with client certificates required as a network filter.
    let mut command = binary(&["control-plane"]);
    command
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator)
        .env("SUPERTAG_DATABASE_URL", &database);
    server_tls(&mut command, &control_leaf, &pki.ca());
    let mut control_plane = Service::spawn(command, root, "tls-control-plane")?;
    let public = format!("https://{}", control_plane.address().await?);

    // A Gateway holds no operator credential.
    let gateway = |client: Option<&Leaf>, upstream: &str| {
        let mut command = binary(&["gateway", "--control-plane", upstream]);
        command
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &tokens.gateway);
        client_tls(&mut command, &pki.ca(), client);
        command
    };
    // A Gateway whose client certificate another authority issued cannot join.
    let refused = Service::spawn(
        gateway(Some(&rogue_gateway), &public),
        root,
        "rogue-gateway",
    )?
    .failure()
    .await?;
    ensure!(
        refused.contains("SuperTag protocol negotiation"),
        "rogue Gateway failed for an unexpected reason: {refused}"
    );
    // Cleartext to the TLS listener is refused as well.
    let cleartext = public.replacen("https://", "http://", 1);
    let refused = Service::spawn(
        gateway(Some(&gateway_leaf), &cleartext),
        root,
        "cleartext-gateway",
    )?
    .failure()
    .await?;
    ensure!(
        refused.contains("SuperTag protocol negotiation with the Control Plane failed")
            || refused.contains("SuperTag protocol negotiation could not reach its peer"),
        "cleartext Gateway failed for an unexpected reason: {refused}"
    );

    // Gateway: an ordinary mTLS client of the Control Plane.
    let mut gateway = Service::spawn(gateway(Some(&gateway_leaf), &public), root, "tls-gateway")?;
    gateway.address().await?;

    let operator = |args: &[&str], leaf: Option<&Leaf>| {
        let mut command = binary(args);
        command
            .args(["--gateway", &public])
            .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
        client_tls(&mut command, &pki.ca(), leaf);
        command
    };
    let unauthenticated = run(operator(&["get", "tags"], None)).await?;
    ensure!(
        !unauthenticated.status.success(),
        "an operator without a client certificate reached the Control Plane"
    );
    run_json(operator(
        &["tag", "put", "secure", "--instructions", "Answer over TLS"],
        Some(&operator_leaf),
    ))
    .await?;
    let issued = run_json(operator(
        &[
            "auth-key", "create", "tls", "--role", "host", "--tag", "secure",
        ],
        Some(&operator_leaf),
    ))
    .await?;
    let key = root.join("tls-host.key");
    std::fs::write(&key, issued["auth_key"].as_str().context("Auth Key")?)?;
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
    let state = root.join("tls-host");
    let enroll = |leaf: &Leaf, server_ca: &Path| {
        let mut command = binary(&["host", "enroll", "tls-host", "--control-plane", &public]);
        command
            .arg("--state-directory")
            .arg(&state)
            .arg("--auth-key")
            .arg(format!("file:{}", key.display()));
        client_tls(&mut command, server_ca, Some(leaf));
        command
    };
    // Both failures happen during the TLS handshake, before the Auth Key is used.
    for (leaf, server_ca, case) in [
        (&rogue_host, pki.ca(), "untrusted client certificate"),
        (
            &host_leaf,
            rogue.ca(),
            "untrusted Control Plane certificate",
        ),
    ] {
        let output = run(enroll(leaf, &server_ca)).await?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        ensure!(
            !output.status.success() && stderr.contains("SuperTag protocol negotiation"),
            "{case}: enrollment was not refused at the handshake: {stderr}"
        );
        let _ = std::fs::remove_dir_all(&state);
    }
    let enrolled = run_json(enroll(&host_leaf, &pki.ca())).await?;
    assert_eq!(enrolled["host_id"], "tls-host");

    let submitted = run_json(operator(
        &[
            "task",
            "submit",
            "--tag",
            "secure",
            "--session",
            "tls",
            "Check the chain",
        ],
        Some(&operator_leaf),
    ))
    .await?;
    let task_id = submitted["task_id"].as_str().context("task_id")?.to_owned();
    let mut host = binary(&[
        "worklet",
        "--control-plane",
        &public,
        "--adapter",
        ADAPTER,
        "--once",
    ]);
    host.arg("--state-directory").arg(&state);
    client_tls(&mut host, &pki.ca(), Some(&host_leaf));
    let output = run(host).await?;
    ensure!(
        output.status.success(),
        "TLS Worker Host failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let task = run_json(operator(&["get", "task", &task_id], Some(&operator_leaf))).await?;
    assert_eq!(task["state"], "TASK_STATE_SUCCEEDED");
    assert_eq!(task["result"], "Answer over TLS: Check the chain []");

    // A test client with only the CA cannot reach the Control Plane.
    let anonymous = Endpoint::from_shared(public.clone())?
        .tls_config(
            ClientTlsConfig::new().ca_certificate(Certificate::from_pem(std::fs::read(pki.ca())?)),
        )?
        .connect_timeout(Duration::from_secs(3));
    let refused = match anonymous.connect().await {
        Err(_) => true,
        Ok(channel) => matches!(
            negotiate(channel, ServiceRole::Gateway, ServiceRole::ControlPlane).await,
            Err(NegotiationError::Unavailable(_))
        ),
    };
    ensure!(
        refused,
        "the Control Plane accepted a client without a certificate"
    );
    let identified = Endpoint::from_shared(public)?
        .tls_config(
            ClientTlsConfig::new()
                .ca_certificate(Certificate::from_pem(std::fs::read(pki.ca())?))
                .identity(Identity::from_pem(
                    std::fs::read(&gateway_leaf.cert)?,
                    std::fs::read(&gateway_leaf.key)?,
                )),
        )?
        .connect()
        .await?;
    assert_eq!(
        negotiate(
            identified.clone(),
            ServiceRole::Gateway,
            ServiceRole::ControlPlane
        )
        .await
        .map_err(|error| anyhow!("{error}"))?
        .protocol(),
        Some(PROTOCOL)
    );
    // With its certificate, a Gateway still authenticates with its own enrolled credential, and
    // learns who presented a credential to it from the Control Plane, never by asserting it.
    let identified = supertag_protocol::negotiation::connect(
        identified,
        ServiceRole::Gateway,
        ServiceRole::ControlPlane,
    )
    .await?;
    let mut enrollments = EnrollmentsClient::new(identified);
    let gateway_principal = enrollments
        .who_am_i(tokens.gateway_request(WhoAmIRequest {})?)
        .await?
        .into_inner();
    assert_eq!(gateway_principal.principal, "gateway:local");
    let admin = enrollments
        .who_am_i(tokens.request(WhoAmIRequest {})?)
        .await?
        .into_inner();
    assert_eq!(
        (admin.principal.as_str(), admin.admin),
        ("operator:local", true)
    );
    let mut unknown = tokens.request(WhoAmIRequest {})?;
    unknown.metadata_mut().insert(
        "authorization",
        format!(
            "Bearer {}",
            supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX)
        )
        .parse()?,
    );
    let unknown = enrollments.who_am_i(unknown).await.unwrap_err();
    assert_eq!(unknown.code(), Code::Unauthenticated, "{unknown:?}");
    ensure!(gateway.running()? && control_plane.running()?);
    Ok(())
}

/// Identity is in the bearer, so mutual TLS is only an optional network filter: over TLS without
/// a client CA, an enrolled Gateway is admitted to the Gateway services and nowhere else, an
/// operator is refused them, and a credential nobody enrolled is refused everywhere.
async fn exercise_gateway_credential_needs_no_client_certificate(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();
    let pki = Pki::authority(root, "supertag-test-ca").await?;
    let control_leaf = pki.leaf("control-plane").await?;
    let mut command = binary(&["control-plane"]);
    command
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator)
        .env("SUPERTAG_DATABASE_URL", &database)
        .env("SUPERTAG_TLS_CERT_FILE", &control_leaf.cert)
        .env("SUPERTAG_TLS_KEY_FILE", &control_leaf.key);
    let mut control_plane = Service::spawn(command, root, "tls-without-client-ca")?;
    let public = format!("https://{}", control_plane.address().await?);
    let channel = Endpoint::from_shared(public)?
        .tls_config(
            ClientTlsConfig::new().ca_certificate(Certificate::from_pem(std::fs::read(pki.ca())?)),
        )?
        .connect()
        .await?;
    let channel = supertag_protocol::negotiation::connect(
        channel,
        ServiceRole::Gateway,
        ServiceRole::ControlPlane,
    )
    .await?;

    OperatorNotificationsClient::new(channel.clone())
        .claim(tokens.gateway_request(ClaimOperatorNotificationRequest::default())?)
        .await?;
    let operator = OperatorNotificationsClient::new(channel.clone())
        .claim(tokens.request(ClaimOperatorNotificationRequest::default())?)
        .await
        .unwrap_err();
    assert_eq!(operator.code(), Code::PermissionDenied, "{operator:?}");
    let gateway = OperatorClient::new(channel.clone())
        .list_hosts(tokens.gateway_request(ListHostsRequest::default())?)
        .await
        .unwrap_err();
    assert_eq!(gateway.code(), Code::PermissionDenied, "{gateway:?}");
    let mut forged = supertag_protocol::connector_request(
        AcceptEventRequest {
            account_id: "example/victim".into(),
            event_id: "event-1".into(),
            tag_id: "helper".into(),
            session_id: "session-1".into(),
            prompt: "Not yours".into(),
            ..Default::default()
        },
        &supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
        "example/victim",
    )?;
    forged
        .metadata_mut()
        .insert("x-supertag-internal-principal", "gateway:local".parse()?);
    let refused = ConnectorClient::new(channel.clone())
        .accept_event(forged)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::Unauthenticated, "{refused:?}");
    OperatorClient::new(channel)
        .list_hosts(tokens.request(ListHostsRequest::default())?)
        .await?;
    ensure!(control_plane.running()?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_gateway_credential_needs_no_client_certificate() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_gateway_credential_needs_no_client_certificate(sqlite(directory.path()).await?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_gateway_credential_needs_no_client_certificate() -> Result<()> {
    with_postgres(
        "gateway_credential_tls",
        exercise_gateway_credential_needs_no_client_certificate,
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_mutual_tls_connects_all_three_service_roles() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_mutual_tls(sqlite(directory.path()).await?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_mutual_tls_connects_all_three_service_roles() -> Result<()> {
    with_postgres("transport_tls", exercise_mutual_tls).await
}

// ---------------------------------------------------------------------------
// Protocol version negotiation

/// The protocol a SuperTag 0.3.0 service speaks.
const OLD_EPOCH: &[u32] = &[2];
/// The protocol a SuperTag 0.3.17 service speaks: major 8, without a minor.
const RELEASED_0_3_17: &[u32] = &[8];
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn services_refuse_incompatible_protocol_peers_with_a_clear_error() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();

    // A Gateway refuses to start against a Control Plane from another protocol epoch.
    let (old_control_plane, old_server) = serve_fake(
        Server::builder().add_service(
            Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::Gateway])
                .with_versions(OLD_EPOCH)
                .service(),
        ),
    )
    .await?;
    let mut command = binary(&[
        "gateway",
        "--control-plane",
        &format!("http://{old_control_plane}"),
    ]);
    command
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
    let mut refused = Service::spawn(command, root, "gateway-old-control-plane")?;
    let failure = refused.failure().await?;
    ensure!(
        failure.contains(&format!("Error: This Gateway speaks SuperTag protocol {PROTOCOL}, but the Control Plane at http://{old_control_plane} runs SuperTag {VERSION} (legacy protocol 2). Upgrade the Control Plane.")),
        "unclear Gateway failure: {failure}"
    );
    old_server.abort();

    // A Control Plane from 0.3.17 answers without a minor or version. This build connects to
    // it, both may use legacy 8.0, and a call that needs legacy 8.1 names the side to upgrade.
    let (released_plane, released_server) = serve_fake(
        Server::builder().add_service(
            Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::WorkerHost])
                .with_versions(RELEASED_0_3_17)
                .service(),
        ),
    )
    .await?;
    let agreed = negotiate(
        Endpoint::from_shared(format!("http://{released_plane}"))?
            .connect()
            .await?,
        ServiceRole::WorkerHost,
        ServiceRole::ControlPlane,
    )
    .await
    .map_err(|error| anyhow!("{error}"))?;
    assert_eq!(agreed.legacy().to_string(), "8.0");
    assert_eq!(agreed.peer_legacy().to_string(), "8.0");
    assert_eq!(agreed.protocol(), None);
    assert_eq!(agreed.peer_build(), VERSION);
    assert_eq!(
        agreed
            .at(format!("http://{released_plane}"))
            .require_minor(1, "this call")
            .unwrap_err()
            .to_string(),
        format!(
            "This Worker Host (SuperTag {VERSION}) speaks SuperTag protocol {PROTOCOL}, but the Control Plane at http://{released_plane} runs SuperTag {VERSION} (legacy protocol 8.0), and this call needs legacy protocol 8.1. Upgrade the Control Plane."
        )
    );
    released_server.abort();

    // A Worker Host refuses an old Control Plane, and a peer that cannot negotiate at all.
    let (old_plane, old_plane_server) = serve_fake(
        Server::builder().add_service(
            Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::WorkerHost])
                .with_versions(OLD_EPOCH)
                .service(),
        ),
    )
    .await?;
    let (_health, health_service) = tonic_health::server::health_reporter();
    let (foreign, foreign_server) =
        serve_fake(Server::builder().add_service(health_service)).await?;
    for (target, expected) in [
        (
            old_plane,
            format!("This Worker Host speaks SuperTag protocol {PROTOCOL}, but the Control Plane at http://{old_plane} runs SuperTag {VERSION} (legacy protocol 2). Upgrade the Control Plane."),
        ),
        (
            foreign,
            "incompatible SuperTag protocol: the peer does not offer SuperTag protocol negotiation, so it is not a SuperTag Control Plane this Worker Host can use".to_owned(),
        ),
    ] {
        let mut host = binary(&[
            "worklet",
            "--control-plane",
            &format!("http://{target}"),
            "--adapter",
            ADAPTER,
            "--once",
        ]);
        host.arg("--state-directory")
            .arg(root.join(format!("host-{}", target.port())))
            .env(
                "SUPERTAG_HOST_TOKEN",
                supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            );
        let output = run(host).await?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        ensure!(
            !output.status.success() && stderr.contains(&expected),
            "unclear Worker Host failure: {stderr}"
        );
        let mut enroll = binary(&[
            "host",
            "enroll",
            "old-host",
            "--control-plane",
            &format!("http://{target}"),
            "--auth-key",
            "stak_0000000000000000000000000000000000000000000000000000000000000000",
        ]);
        enroll
            .arg("--state-directory")
            .arg(root.join(format!("enroll-{}", target.port())));
        let output = run(enroll).await?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        ensure!(
            !output.status.success() && stderr.contains(&expected),
            "unclear enrollment failure: {stderr}"
        );
    }
    old_plane_server.abort();
    foreign_server.abort();

    // The real Control Plane accepts Worker Hosts, operators, and Gateways, and refuses old
    // peers and peers in the wrong role.
    let mut services = Services::start(&sqlite(root).await?, root, &tokens).await?;
    let plane = services.raw_channel().await?;
    for role in [
        ServiceRole::WorkerHost,
        ServiceRole::Client,
        ServiceRole::Gateway,
    ] {
        let agreed = negotiate(plane.clone(), role, ServiceRole::ControlPlane)
            .await
            .map_err(|error| anyhow!("{error}"))?;
        assert_eq!(agreed.protocol(), Some(PROTOCOL));
        assert_eq!(
            agreed.legacy(),
            LegacyVersion {
                major: LEGACY_PROTOCOL_MAJOR,
                minor: LEGACY_PROTOCOL_MINOR
            }
        );
    }
    // A 0.3.17 peer speaks legacy protocol 8 and sends no minor or version: it connects, and
    // both may use legacy 8.0.
    let released = negotiate_versions(
        plane.clone(),
        ServiceRole::WorkerHost,
        ServiceRole::ControlPlane,
        RELEASED_0_3_17,
    )
    .await
    .map_err(|error| anyhow!("{error}"))?;
    assert_eq!(released.legacy().to_string(), "8.0");
    assert_eq!(released.peer_legacy().minor, LEGACY_PROTOCOL_MINOR);
    assert_eq!(released.peer_protocol(), Some(PROTOCOL));
    let old_host = negotiate_versions(
        plane.clone(),
        ServiceRole::WorkerHost,
        ServiceRole::ControlPlane,
        OLD_EPOCH,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        old_host.starts_with(
            &format!("This Worker Host speaks SuperTag legacy protocol 2, but the Control Plane runs SuperTag {VERSION} (protocol {PROTOCOL}). Upgrade this Worker Host.")
        ),
        "{old_host}"
    );
    let old_gateway = negotiate_versions(
        plane.clone(),
        ServiceRole::Gateway,
        ServiceRole::ControlPlane,
        OLD_EPOCH,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        old_gateway
            == format!(
                "This Gateway speaks SuperTag legacy protocol 2, but the Control Plane runs SuperTag {VERSION} (protocol {PROTOCOL}). Upgrade this Gateway."
            ),
        "{old_gateway}"
    );
    let wrong_role = negotiate(plane, ServiceRole::ControlPlane, ServiceRole::ControlPlane)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        wrong_role,
        "the SuperTag Control Plane refused this Control Plane: a Control Plane cannot connect directly to the SuperTag Control Plane"
    );
    ensure!(
        services.control_plane.running()?,
        "Control Plane stopped after refusing peers"
    );
    Ok(())
}

/// The Control Plane refuses every call that does not name a negotiated protocol version, so a
/// peer that skipped `Negotiate` reaches only negotiation and health. Operator clients negotiate:
/// the CLI works against the real Control Plane and refuses one from another protocol epoch.
async fn exercise_protocol_fence(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();
    let services = Services::start(&database, root, &tokens).await?;
    let skipped = |status: Status, service: &str| {
        status.code() == tonic::Code::FailedPrecondition
            && status.message().starts_with(&format!(
                "this SuperTag {service} refuses a call that did not negotiate a protocol version"
            ))
    };

    // A caller that skipped negotiation is refused before any handler runs.
    let raw = services.raw_channel().await?;
    let refused = OperatorClient::new(raw.clone())
        .get_task(tokens.request(GetTaskRequest {
            task_id: "absent".into(),
        })?)
        .await
        .unwrap_err();
    ensure!(skipped(refused.clone(), "Control Plane"), "{refused:?}");
    let refused = supertag_protocol::v2::worker_host_client::WorkerHostClient::new(raw.clone())
        .register_host(authenticated_request(
            supertag_protocol::v2::RegisterHostRequest {
                incarnation_id: Uuid::new_v4().to_string(),
            },
            "unenrolled-host-token",
            None,
        )?)
        .await
        .unwrap_err();
    ensure!(skipped(refused.clone(), "Control Plane"), "{refused:?}");
    // A version from another epoch is refused as incompatible.
    let refused = OperatorClient::new(supertag_protocol::negotiation::bind(raw.clone(), 2))
        .get_task(tokens.request(GetTaskRequest {
            task_id: "absent".into(),
        })?)
        .await
        .unwrap_err();
    ensure!(
        refused.code() == tonic::Code::FailedPrecondition
            && refused.message().starts_with(
                &format!("incompatible SuperTag protocol: this Control Plane (SuperTag {VERSION}) speaks protocol versions [8], but the call names protocol 2")
            ),
        "{refused:?}"
    );
    // Health stays open to probes that cannot negotiate.
    let health = tonic_health::pb::health_client::HealthClient::new(raw)
        .check(tonic_health::pb::HealthCheckRequest {
            service: String::new(),
        })
        .await?
        .into_inner();
    ensure!(
        health.status == tonic_health::pb::health_check_response::ServingStatus::Serving as i32
    );
    // A negotiated caller reaches the handler.
    let missing = OperatorClient::new(services.channel().await?)
        .get_task(tokens.request(GetTaskRequest {
            task_id: "absent".into(),
        })?)
        .await
        .unwrap_err();
    ensure!(missing.code() == tonic::Code::NotFound, "{missing:?}");

    // Calls a Gateway relays to the state owner are fenced the same way.
    let refused = supertag_protocol::v2::connector_client::ConnectorClient::new(
        services.raw_channel().await?,
    )
    .claim_reply(supertag_protocol::connector_request(
        supertag_protocol::v2::ClaimReplyRequest::default(),
        &tokens.gateway,
        "absent",
    )?)
    .await
    .unwrap_err();
    ensure!(skipped(refused.clone(), "Control Plane"), "{refused:?}");

    // The CLI negotiates as an operator client.
    let gateway = format!("http://{}", services.address);
    let mut list = binary(&["get", "tags", "--gateway", &gateway]);
    list.env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
    let listed = run(list).await?;
    ensure!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    // ...and refuses a Control Plane from another protocol epoch before any call.
    let (old_plane, old_server) = serve_fake(
        Server::builder().add_service(
            Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::Client])
                .with_versions(OLD_EPOCH)
                .service(),
        ),
    )
    .await?;
    let mut list = binary(&["get", "tags", "--gateway", &format!("http://{old_plane}")]);
    list.env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
    let refused = run(list).await?;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    ensure!(
        !refused.status.success()
            && stderr.contains(&format!("This CLI speaks SuperTag protocol {PROTOCOL}, but the Gateway at http://{old_plane} runs SuperTag {VERSION} (legacy protocol 2). Upgrade the Gateway.")),
        "unclear operator failure: {stderr}"
    );
    old_server.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_services_refuse_calls_that_skipped_negotiation() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_protocol_fence(sqlite(directory.path()).await?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_services_refuse_calls_that_skipped_negotiation() -> Result<()> {
    with_postgres("protocol_fence", exercise_protocol_fence).await
}

// ---------------------------------------------------------------------------
// TLS through an idle-closing TCP proxy

/// A TCP relay like an operator's proxy: it closes a link that carried no bytes
/// in either direction for `idle`, and a partition severs every link and
/// refuses new ones until restored.
struct IdleProxy {
    address: SocketAddr,
    partitioned: Arc<AtomicBool>,
    refused: Arc<AtomicU64>,
    links: Arc<Mutex<Vec<AbortHandle>>>,
    task: JoinHandle<()>,
}

impl IdleProxy {
    async fn start(target: SocketAddr, idle: Duration) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let partitioned = Arc::new(AtomicBool::new(false));
        let refused = Arc::new(AtomicU64::new(0));
        let links: Arc<Mutex<Vec<AbortHandle>>> = Arc::default();
        let (state, refusals, open) = (partitioned.clone(), refused.clone(), links.clone());
        let task = tokio::spawn(async move {
            while let Ok((downstream, _)) = listener.accept().await {
                let mut open = open.lock().unwrap();
                if state.load(Ordering::SeqCst) {
                    refusals.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
                let link = tokio::spawn(async move {
                    if let Ok(upstream) = TcpStream::connect(target).await {
                        relay_until_idle(downstream, upstream, idle).await;
                    }
                });
                open.retain(|link| !link.is_finished());
                open.push(link.abort_handle());
            }
        });
        Ok(Self {
            address,
            partitioned,
            refused,
            links,
            task,
        })
    }

    fn partition(&self) {
        let mut links = self.links.lock().unwrap();
        self.partitioned.store(true, Ordering::SeqCst);
        for link in links.drain(..) {
            link.abort();
        }
    }

    fn restore(&self) {
        let _links = self.links.lock().unwrap();
        self.partitioned.store(false, Ordering::SeqCst);
    }
}

impl Drop for IdleProxy {
    fn drop(&mut self) {
        self.partition();
        self.task.abort();
    }
}

/// Copies bytes both ways until either side closes or the link is idle.
async fn relay_until_idle(downstream: TcpStream, upstream: TcpStream, idle: Duration) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut down_read, mut down_write) = downstream.into_split();
    let (mut up_read, mut up_write) = upstream.into_split();
    let (mut from_client, mut from_server) = (vec![0; 16 * 1024], vec![0; 16 * 1024]);
    loop {
        tokio::select! {
            read = down_read.read(&mut from_client) => match read {
                Ok(0) | Err(_) => return,
                Ok(count) => if up_write.write_all(&from_client[..count]).await.is_err() {
                    return;
                },
            },
            read = up_read.read(&mut from_server) => match read {
                Ok(0) | Err(_) => return,
                Ok(count) => if down_write.write_all(&from_server[..count]).await.is_err() {
                    return;
                },
            },
            () = sleep(idle) => return,
        }
    }
}

/// Ports `tests/worklet-grpc-proxy-operational.test.ts`: a Worker Host reaches a
/// TLS Control Plane through a TCP proxy that closes links idle for 400 ms. The host
/// stays ready through idle time, reconnects after a partition severs every
/// link, and then runs a Task exactly once.
async fn exercise_tls_proxy_traversal(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let tokens = Tokens::new();
    let pki = Pki::authority(root, "supertag-proxy-ca").await?;
    let control_leaf = pki.leaf("control-plane").await?;
    let host_leaf = pki.leaf("worker-host").await?;
    let operator_leaf = pki.leaf("operator").await?;

    let mut command = binary(&["control-plane"]);
    command
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_GATEWAY_CREDENTIAL", &tokens.gateway)
        .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator)
        .env("SUPERTAG_DATABASE_URL", &database);
    server_tls(&mut command, &control_leaf, &pki.ca());
    let mut control_plane = Service::spawn(command, root, "proxy-control-plane")?;
    let address = control_plane.address().await?;
    let public = format!("https://{address}");
    let proxy = IdleProxy::start(address, Duration::from_millis(400)).await?;
    let proxied = format!("https://{}", proxy.address);

    let operator = |args: &[&str]| {
        let mut command = binary(args);
        command
            .args(["--gateway", &public])
            .env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
        client_tls(&mut command, &pki.ca(), Some(&operator_leaf));
        command
    };
    run_json(operator(&[
        "tag",
        "put",
        "proxied",
        "--instructions",
        "Answer through the proxy",
    ]))
    .await?;
    let issued = run_json(operator(&[
        "auth-key",
        "create",
        "proxy-host",
        "--role",
        "host",
        "--tag",
        "proxied",
    ]))
    .await?;
    let key = root.join("proxy-host.key");
    std::fs::write(&key, issued["auth_key"].as_str().context("Auth Key")?)?;
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
    let state = root.join("proxy-host");
    let mut enroll = binary(&["host", "enroll", "proxy-host", "--control-plane", &proxied]);
    enroll
        .arg("--state-directory")
        .arg(&state)
        .arg("--auth-key")
        .arg(format!("file:{}", key.display()));
    client_tls(&mut enroll, &pki.ca(), Some(&host_leaf));
    assert_eq!(run_json(enroll).await?["host_id"], "proxy-host");

    let (adapter, launches) = recording_adapter(root, "proxy-host")?;
    let mut command = binary(&["worklet", "--control-plane", &proxied]);
    command
        .arg("--state-directory")
        .arg(&state)
        .arg("--adapter")
        .arg(&adapter);
    client_tls(&mut command, &pki.ca(), Some(&host_leaf));
    let mut host = Service::spawn(command, root, "proxy-worker-host")?;

    // Idle time. The host's claim connection carries traffic often enough to stay
    // open; its other Control Plane channels sit idle, and when the proxy closes them
    // they reconnect on their next call. Neither stops the host.
    let host_ready = || {
        let mut command = binary(&["get", "--gateway", &public, "host", "proxy-host"]);
        command.env("SUPERTAG_OPERATOR_TOKEN", &tokens.operator);
        client_tls(&mut command, &pki.ca(), Some(&operator_leaf));
        run_json(command)
    };
    let deadline = Instant::now() + STARTUP;
    while !host_ready()
        .await
        .is_ok_and(|host| host["phase"] == "ready")
    {
        ensure!(
            Instant::now() < deadline,
            "Worker Host never connected through the proxy: {}",
            host.logs()
        );
        sleep(Duration::from_millis(100)).await;
    }
    sleep(Duration::from_millis(1500)).await;
    ensure!(
        host.running()?,
        "Worker Host stopped while idle: {}",
        host.logs()
    );
    ensure!(
        host_ready().await?["phase"] == "ready",
        "Worker Host lost readiness while idle behind the proxy"
    );

    // A partition severs the link; the host reconnects once it heals.
    proxy.partition();
    let deadline = Instant::now() + Duration::from_secs(10);
    while proxy.refused.load(Ordering::SeqCst) == 0 {
        ensure!(
            Instant::now() < deadline,
            "Worker Host never tried to reconnect"
        );
        sleep(Duration::from_millis(20)).await;
    }
    proxy.restore();

    let submitted = run_json(operator(&[
        "task",
        "submit",
        "--tag",
        "proxied",
        "--session",
        "proxy",
        "Verify proxy recovery",
    ]))
    .await?;
    let task_id = submitted["task_id"].as_str().context("task_id")?.to_owned();
    let deadline = Instant::now() + Duration::from_secs(30);
    let task = loop {
        let task = run_json(operator(&["get", "task", &task_id])).await?;
        if matches!(
            task["state"].as_str(),
            Some("TASK_STATE_SUCCEEDED" | "TASK_STATE_FAILED" | "TASK_STATE_CANCELLED")
        ) {
            break task;
        }
        ensure!(
            Instant::now() < deadline,
            "Task never finished: {task}\n{}",
            host.logs()
        );
        sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(task["state"], "TASK_STATE_SUCCEEDED", "{task}");
    assert_eq!(
        task["result"],
        "Answer through the proxy: Verify proxy recovery []"
    );
    let launched = std::fs::read_to_string(&launches)?.lines().count();
    assert_eq!(launched, 1, "the adapter ran {launched} times");
    ensure!(host.running()? && control_plane.running()?);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_tls_worker_host_traverses_an_idle_closing_proxy() -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_tls_proxy_traversal(sqlite(directory.path()).await?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_tls_worker_host_traverses_an_idle_closing_proxy() -> Result<()> {
    with_postgres("proxy_traversal", exercise_tls_proxy_traversal).await
}
