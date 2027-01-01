//! The host catalog's MCP servers, which the Worklet starts once, when it starts, and keeps
//! running for every Tag on the Worker Host.
//!
//! Each server has one supervisor. It starts the server (a stdio process in its own process
//! group, or an HTTP session), lists its tools once, and holds that list. It lists again when
//! the server says the list changed, after a restart, and after the server's credentials
//! change. A server that exits, leaves a request unanswered, or breaks its stream is closed and
//! started again: at once when it had run for [`STABLE_AFTER`], otherwise after a delay that
//! starts at one second and doubles with each failure in a row up to [`RESTART_DELAY_MAX`].
//! It is retried for as long as the Worklet runs; a server that never starts stops nothing
//! else.
//!
//! A Worker reaches a server only through its Worklet, over the local contract, and only for
//! its own Run: the Worklet checks each request against the grants of the Run it assigned
//! that Worker. Which tools a Run sees, and every decision about a call, stay with the
//! Worker's policy proxy; the Worklet repeats the grant check so that no Worker can reach a
//! tool its Run was not granted.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use supertag_protocol::{mcp, v2::Run};
use tokio::{
    sync::{Mutex, Notify, watch},
    time::{self, Instant},
};
use tokio_util::sync::CancellationToken;

use super::{
    DISCOVERY_TIMEOUT, Failure, McpCatalog, McpLoginStore, Session, catalog, has_secret, http,
    list_pages, sanitized,
};
use crate::worklet::journal::Processes;

/// The longest one start may take: the launch or the session, and the first tool list.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest wait before a failed server is started again.
const RESTART_DELAY_MAX: Duration = Duration::from_secs(60);
/// A server that ran this long is started again at once when it fails.
const STABLE_AFTER: Duration = Duration::from_secs(60);
/// How long a call waits for a server that is starting before it fails.
const CALL_WAIT: Duration = Duration::from_secs(5);
/// How long the Worklet waits for its servers to stop.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);

/// How long to wait before the next start after `failures` failures in a row.
fn restart_delay(failures: u32) -> Duration {
    match failures {
        0 => Duration::ZERO,
        failures => Duration::from_secs(1u64 << (failures - 1).min(6)).min(RESTART_DELAY_MAX),
    }
}

/// What a Worker asks its Worklet about the host catalog servers of its own Run.
#[derive(Deserialize, Serialize)]
pub(crate) enum McpRequest {
    /// The server's tool list and credentials, for an Attempt that starts.
    Open { server: String },
    /// One `tools/call` the Worker's policy proxy admitted.
    Call {
        server: String,
        tool: String,
        arguments: String,
    },
}

#[derive(Deserialize, Serialize)]
enum McpReply {
    Opened(Opened),
    Called(Value),
}

/// A running server as one Attempt takes it.
#[derive(Deserialize, Serialize)]
pub(crate) struct Opened {
    /// The catalog entry the Worklet runs the server from.
    pub(super) provider_binding: String,
    /// Every `tools/list` page the Worklet holds, as the server sent them.
    pub(super) pages: Vec<Value>,
    /// The connection's credentials, which the Worker withholds from Run output: they stay
    /// on the Worker Host.
    pub(super) credentials: Vec<String>,
}

/// The host catalog servers as a Worker reaches them.
#[tonic::async_trait]
pub(crate) trait HostServers: Send + Sync {
    /// Carries `request` to the Worklet and returns its encoded answer.
    async fn ask(&self, request: McpRequest) -> Result<Vec<u8>, Failure>;

    async fn open(&self, server: &str) -> Result<Opened, Failure> {
        let request = McpRequest::Open {
            server: server.to_owned(),
        };
        match decode(&self.ask(request).await?)? {
            McpReply::Opened(opened) => Ok(opened),
            McpReply::Called(_) => Err(Failure::InvalidResponse),
        }
    }

    /// The result of a call, already checked for the server's credentials.
    async fn call(&self, server: &str, tool: &str, arguments: Value) -> Result<Value, Failure> {
        let request = McpRequest::Call {
            server: server.to_owned(),
            tool: tool.to_owned(),
            arguments: arguments.to_string(),
        };
        match decode(&self.ask(request).await?)? {
            McpReply::Called(result) => Ok(result),
            McpReply::Opened(_) => Err(Failure::InvalidResponse),
        }
    }
}

fn decode(answer: &[u8]) -> Result<McpReply, Failure> {
    serde_json::from_slice::<Result<McpReply, Failure>>(answer)
        .map_err(|_| Failure::InvalidResponse)?
}

#[tonic::async_trait]
impl HostServers for crate::local::WorkletLink {
    async fn ask(&self, request: McpRequest) -> Result<Vec<u8>, Failure> {
        self.mcp(request).await.map_err(|_| Failure::Unavailable)
    }
}

/// Every host catalog server of one Worklet.
pub(crate) struct HostMcp {
    current: std::sync::RwLock<Servers>,
    /// One reload at a time.
    reloading: Mutex<()>,
    processes: Option<Processes>,
    stop: CancellationToken,
}

/// The servers of the catalog the Worklet runs now.
#[derive(Default)]
struct Servers {
    servers: BTreeMap<String, Supervised>,
    /// The catalog's fixed credentials, which no result may carry.
    secrets: Vec<String>,
}

/// A server and the supervisor that keeps it running until its `stop`.
struct Supervised {
    server: Arc<Server>,
    stop: CancellationToken,
    supervisor: tokio::task::JoinHandle<()>,
}

impl Supervised {
    /// Stops the server by `deadline`: SIGTERM to a stdio server's process group, then SIGKILL.
    async fn stop(self, deadline: Instant) {
        self.stop.cancel();
        let mut supervisor = self.supervisor;
        if time::timeout_at(deadline, &mut supervisor).await.is_err() {
            supervisor.abort();
            let _ = supervisor.await;
        }
        // Dropping the server's session kills whatever of its process group is left.
        self.server
            .state
            .send_replace(State::Down { attempt: u64::MAX });
    }
}

struct Server {
    name: String,
    config: catalog::Server,
    logins: Option<McpLoginStore>,
    client: reqwest::Client,
    processes: Option<Processes>,
    state: watch::Sender<State>,
    /// Wakes the supervisor from its wait before the next start: a Run needs the server.
    retry: Notify,
}

#[derive(Clone)]
enum State {
    /// A start is in progress.
    Starting,
    Running(Arc<Running>),
    /// Start number `attempt` failed, or the server stopped; the next start waits.
    Down {
        attempt: u64,
    },
}

struct Running {
    session: Session,
    pages: std::sync::Mutex<Arc<Vec<Value>>>,
    /// One listing at a time.
    listing: Mutex<()>,
    /// Cancelled to stop this run and start the server again.
    retired: CancellationToken,
    /// Whether the run was retired for new credentials, which is no failure.
    replaced: AtomicBool,
}

impl Running {
    fn usable(&self) -> bool {
        !self.retired.is_cancelled() && !self.session.is_failed()
    }

    fn pages(&self) -> Arc<Vec<Value>> {
        self.pages
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Lists the server's tools again. A server that cannot list them is started again.
    async fn list(&self) -> Result<(), Failure> {
        let _listing = self.listing.lock().await;
        match list_pages(&self.session).await {
            Ok(pages) => {
                *self.pages.lock().unwrap_or_else(|error| error.into_inner()) = Arc::new(pages);
                Ok(())
            }
            Err(failure) => {
                self.retired.cancel();
                Err(failure)
            }
        }
    }
}

impl HostMcp {
    /// Starts a supervisor for each server of `catalog`, and returns without waiting for any
    /// server. Stdio processes are recorded in `processes`.
    pub(crate) fn start(
        catalog: &McpCatalog,
        processes: Option<Processes>,
    ) -> Result<Arc<Self>, Failure> {
        let host = Self {
            current: std::sync::RwLock::default(),
            reloading: Mutex::default(),
            processes,
            stop: CancellationToken::new(),
        };
        let started = host.supervise(catalog, catalog.servers.keys())?;
        let mut current = host.write();
        current.servers = started;
        current.secrets = catalog.secrets.clone();
        drop(current);
        Ok(Arc::new(host))
    }

    /// Runs `catalog` from now on: starts the servers it adds, stops the ones it removes,
    /// starts again the ones whose definition changed, and leaves the others running. A
    /// Attempt that uses a server it stops or starts again loses that server.
    pub(crate) async fn reload(&self, catalog: &McpCatalog) -> Result<(), Failure> {
        let _reloading = self.reloading.lock().await;
        let stale: Vec<Supervised> = {
            let mut current = self.write();
            let names: Vec<String> = current
                .servers
                .iter()
                .filter(|(name, running)| {
                    catalog
                        .servers
                        .get(*name)
                        .is_none_or(|config| config.capability != running.server.config.capability)
                })
                .map(|(name, _)| name.clone())
                .collect();
            names
                .iter()
                .filter_map(|name| current.servers.remove(name))
                .collect()
        };
        // A changed server stops before it starts again, so the two never run at once.
        for supervised in stale {
            supervised.stop(Instant::now() + STOP_TIMEOUT).await;
        }
        let added: Vec<String> = {
            let current = self.read();
            catalog
                .servers
                .keys()
                .filter(|name| !current.servers.contains_key(*name))
                .cloned()
                .collect()
        };
        let started = self.supervise(catalog, added.iter())?;
        let mut current = self.write();
        current.servers.extend(started);
        current.secrets = catalog.secrets.clone();
        Ok(())
    }

    /// Starts a supervisor for each server of `catalog` named in `names`.
    fn supervise<'a>(
        &self,
        catalog: &McpCatalog,
        names: impl Iterator<Item = &'a String>,
    ) -> Result<BTreeMap<String, Supervised>, Failure> {
        let mut started = BTreeMap::new();
        let mut client = None;
        for name in names {
            let Some(config) = catalog.servers.get(name) else {
                continue;
            };
            let client = match &client {
                Some(client) => client,
                None => client.insert(http::client()?),
            };
            let server = Arc::new(Server {
                name: name.clone(),
                config: config.clone(),
                logins: catalog.logins.clone(),
                client: client.clone(),
                processes: self.processes.clone(),
                state: watch::Sender::new(State::Starting),
                retry: Notify::new(),
            });
            let stop = self.stop.child_token();
            let supervisor = tokio::spawn(server.clone().supervise(stop.clone()));
            started.insert(
                name.clone(),
                Supervised {
                    server,
                    stop,
                    supervisor,
                },
            );
        }
        Ok(started)
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Servers> {
        self.current
            .read()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Servers> {
        self.current
            .write()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Stops every server: SIGTERM to a stdio server's process group, then SIGKILL.
    pub(crate) async fn stop(&self) {
        let _reloading = self.reloading.lock().await;
        // Every server is told to stop at once, and all of them get the same time.
        self.stop.cancel();
        let deadline = Instant::now() + STOP_TIMEOUT;
        let servers = std::mem::take(&mut self.write().servers);
        for supervised in servers.into_values() {
            supervised.stop(deadline).await;
        }
    }

    /// Answers a Worker's `request` for the Run its Worklet assigned it.
    pub(crate) async fn answer(&self, run: &Run, request: McpRequest) -> Vec<u8> {
        let reply = match request {
            McpRequest::Open { server } => self.open(run, &server).await.map(McpReply::Opened),
            McpRequest::Call {
                server,
                tool,
                arguments,
            } => self
                .call(run, &server, &tool, &arguments)
                .await
                .map(McpReply::Called),
        };
        serde_json::to_vec(&reply).unwrap_or_default()
    }

    /// The catalog server `name`, if `run` was granted one of its tools and its execution
    /// was accepted for this catalog entry.
    fn admitted(&self, run: &Run, name: &str) -> Result<Arc<Server>, Failure> {
        let granted = mcp::grants(run)
            .filter_map(|(_, grant)| mcp::parse_action(&grant.action))
            .any(|(server, _)| server == name);
        let server = self
            .read()
            .servers
            .get(name)
            .map(|running| running.server.clone())
            .filter(|_| granted && !mcp::workspace_servers(run).contains(name))
            .filter(|server| {
                run.attempt_execution.as_ref().is_some_and(|execution| {
                    execution.mcp_servers.contains(&server.config.capability)
                })
            });
        server.ok_or(Failure::Denied)
    }

    /// What a starting Attempt takes of a server: the tool list held for it, and its
    /// credentials, fetched again as each Attempt did when it opened the server itself.
    async fn open(&self, run: &Run, name: &str) -> Result<Opened, Failure> {
        let server = self.admitted(run, name)?;
        let deadline = Instant::now() + DISCOVERY_TIMEOUT;
        let mut running = server.ready(deadline, true).await?;
        match (&running.session, &server.config.transport) {
            // A stdio server reads its credentials when it is launched: one launched with
            // other values than its credential files hold now is started again.
            (Session::Stdio(session), catalog::Transport::Stdio(stdio))
                if session.credential_files.is_some() =>
            {
                let current = stdio
                    .read_files()
                    .ok()
                    .and_then(|files| catalog::StdioServer::files_digest(&files));
                if current != session.credential_files {
                    running.replaced.store(true, Ordering::Release);
                    running.retired.cancel();
                    running = server.ready(deadline, true).await?;
                }
            }
            // An HTTP request carries its credentials itself. Other credentials may see
            // another tool list.
            (Session::Http(session), _) => {
                if session.renew().await? {
                    running.list().await?;
                }
            }
            _ => {}
        }
        Ok(Opened {
            provider_binding: server
                .config
                .capability
                .provider_binding
                .clone()
                .ok_or(Failure::Denied)?,
            pages: running.pages().as_ref().clone(),
            credentials: running.session.credentials(),
        })
    }

    /// Sends one call the Run's grants cover, and returns what its result may carry to a
    /// Run. A result that carries a credential of the catalog or the connection is withheld.
    async fn call(
        &self,
        run: &Run,
        name: &str,
        tool: &str,
        arguments: &str,
    ) -> Result<Value, Failure> {
        let server = self.admitted(run, name)?;
        if arguments.len() > mcp::MAX_ARGUMENT_BYTES {
            return Err(Failure::InvalidArguments);
        }
        let arguments: Value =
            serde_json::from_str(arguments).map_err(|_| Failure::InvalidArguments)?;
        if !arguments.is_object() {
            return Err(Failure::InvalidArguments);
        }
        let mapping = server
            .config
            .resources
            .get(tool)
            .map(Vec::as_slice)
            .unwrap_or_default();
        mcp::authorize(run, name, tool, mapping, &arguments).map_err(|_| Failure::Denied)?;
        let running = server.ready(Instant::now() + CALL_WAIT, false).await?;
        let mut params = json!({"name":tool, "arguments":arguments});
        if server.config.include_run_identity {
            let attempt = run
                .attempt_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or(Failure::Denied)?;
            params["_meta"] = json!({"supertag":{"tag":run.tag_id,"session":run.session_id,"run":run.run_id,"attempt":attempt}});
        }
        // Per-request only. A shared HTTP session can serve different Runs concurrently.
        let result = if server.config.include_run_id {
            let super::Session::Http(http) = &running.session else {
                return Err(Failure::Denied);
            };
            http.rpc_with_run("tools/call", params, Some(&run.run_id))
                .await?
        } else {
            running.session.rpc("tools/call", params).await?
        };
        let secrets = self.read().secrets.clone();
        let result = sanitized(&result, &[&secrets])?;
        // A credential the connection learned since, such as a refreshed access token.
        if has_secret(&result, &running.session.credentials()) {
            return Err(Failure::InvalidResponse);
        }
        Ok(result)
    }

    #[cfg(test)]
    fn server(&self, name: &str) -> Arc<Server> {
        self.read().servers[name].server.clone()
    }
}

impl Drop for HostMcp {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Server {
    /// Starts the server and lists its tools.
    async fn start(&self) -> Result<Running, Failure> {
        if let Some(processes) = &self.processes {
            // Earlier runs of this server stopped; their records are no longer needed.
            let _ = processes.forget_stopped();
        }
        let session = Session::open(
            &self.client,
            (&self.name, &self.config),
            self.logins.as_ref(),
            None,
            self.processes.as_ref(),
        )?;
        let listed = async {
            session.initialize().await?;
            list_pages(&session).await
        }
        .await;
        match listed {
            Ok(pages) => Ok(Running {
                session,
                pages: std::sync::Mutex::new(Arc::new(pages)),
                listing: Mutex::default(),
                retired: CancellationToken::new(),
                replaced: AtomicBool::new(false),
            }),
            Err(failure) => {
                session.close().await;
                Err(failure)
            }
        }
    }

    /// Keeps the server running until `stop`.
    async fn supervise(self: Arc<Self>, stop: CancellationToken) {
        let mut failures = 0u32;
        let mut attempt = 0u64;
        loop {
            attempt += 1;
            self.state.send_replace(State::Starting);
            let started = tokio::select! {
                biased;
                () = stop.cancelled() => return,
                // A start that runs out of time is dropped, which kills what it launched.
                started = time::timeout(START_TIMEOUT, self.start()) => started.unwrap_or(Err(Failure::Unavailable)),
            };
            match started {
                Ok(running) => {
                    if failures > 0 {
                        supertag_protocol::terminal_text::warn(&format!(
                            "MCP server {} is running again.",
                            self.name
                        ));
                    }
                    let running = Arc::new(running);
                    let since = Instant::now();
                    self.state.send_replace(State::Running(running.clone()));
                    loop {
                        tokio::select! {
                            biased;
                            () = stop.cancelled() => {
                                running.session.close().await;
                                self.state.send_replace(State::Down { attempt });
                                return;
                            }
                            () = running.session.failed() => break,
                            () = running.retired.cancelled() => break,
                            () = running.session.changed() => {
                                let _ = running.list().await;
                            }
                        }
                    }
                    running.session.close().await;
                    if running.replaced.load(Ordering::Acquire) {
                        // Started again for its new credentials: no failure, and no wait.
                        continue;
                    }
                    if since.elapsed() >= STABLE_AFTER {
                        failures = 0;
                    } else {
                        failures += 1;
                    }
                    supertag_protocol::terminal_text::warn(&format!(
                        "MCP server {} stopped or did not answer; this Worker Host starts it again.",
                        self.name
                    ));
                }
                Err(_) => {
                    failures += 1;
                    if failures == 1 {
                        supertag_protocol::terminal_text::warn(&format!(
                            "MCP server {} did not start. This Worker Host keeps trying; a Run that needs it fails until it starts.",
                            self.name
                        ));
                    }
                }
            }
            if failures > 0 {
                // Listen before the state says the server waits, so no request for it is
                // missed.
                let retry = self.retry.notified();
                tokio::pin!(retry);
                retry.as_mut().enable();
                self.state.send_replace(State::Down { attempt });
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    () = &mut retry => {}
                    () = time::sleep(restart_delay(failures)) => {}
                }
            }
        }
    }

    /// The running server, waiting until `deadline` for a start in progress. With `demand`, a
    /// server that waits for its next start is started now, and one failed start is waited
    /// for; without it, a server that is down fails at once.
    async fn ready(&self, deadline: Instant, demand: bool) -> Result<Arc<Running>, Failure> {
        let mut state = self.state.subscribe();
        let mut asked = None;
        let mut starting = false;
        loop {
            let current = state.borrow_and_update().clone();
            match current {
                State::Running(running) if running.usable() => return Ok(running),
                // It stopped; its supervisor says what comes next.
                State::Running(_) => {}
                State::Starting => starting = true,
                State::Down { attempt } => {
                    if !demand || starting || asked.is_some_and(|asked| attempt > asked) {
                        return Err(Failure::Unavailable);
                    }
                    if asked.is_none() {
                        asked = Some(attempt);
                        self.retry.notify_waiters();
                    }
                }
            }
            tokio::select! {
                () = time::sleep_until(deadline) => return Err(Failure::Unavailable),
                changed = state.changed() => {
                    if changed.is_err() {
                        return Err(Failure::Unavailable);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use tokio::task::JoinSet;

    use supertag_protocol::v2::{
        AttemptExecutionSelection, PermissionSet, PolicyPermission, PolicyPermissionTarget,
        RunPolicySnapshot,
    };
    use tonic::Code;

    use super::*;
    use crate::worker::mcp::{AttemptMcp, Sources, stdio};

    /// A Worker's way to the servers as its Worklet serves it: every request is answered for
    /// the one Run the Worklet assigned.
    struct Assigned {
        host: Arc<HostMcp>,
        run: Run,
    }

    #[tonic::async_trait]
    impl HostServers for Assigned {
        async fn ask(&self, request: McpRequest) -> Result<Vec<u8>, Failure> {
            Ok(self.host.answer(&self.run, request).await)
        }
    }

    struct Fixture {
        directory: tempfile::TempDir,
        catalog: McpCatalog,
        host: Arc<HostMcp>,
    }

    impl Fixture {
        fn start(directory: tempfile::TempDir, servers: Value) -> Self {
            let catalog = McpCatalog::checked(
                json!({"version":1, "servers":servers})
                    .to_string()
                    .as_bytes(),
                |_| None,
            )
            .unwrap();
            let processes = Processes::host_mcp_servers(directory.path());
            processes.reclaim().unwrap();
            let host = HostMcp::start(&catalog, Some(processes)).unwrap();
            Self {
                directory,
                catalog,
                host,
            }
        }

        /// A Run of Tag `tag` whose Permission Sets grant the `actions`.
        fn run(&self, tag: &str, actions: &[&str]) -> Run {
            Run {
                run_id: format!("run-{tag}"),
                tag_id: tag.into(),
                policy_snapshot: Some(RunPolicySnapshot {
                    permission_sets: vec![PermissionSet {
                        permissions: actions
                            .iter()
                            .map(|action| PolicyPermission {
                                target: PolicyPermissionTarget::Mcp as i32,
                                action: (*action).into(),
                                ..Default::default()
                            })
                            .collect(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                attempt_execution: Some(AttemptExecutionSelection {
                    mcp_servers: self.catalog.capabilities(),
                    ..Default::default()
                }),
                ..Default::default()
            }
        }

        /// What a Worker prepares for an Attempt of `run`.
        async fn attempt(&self, run: &Run) -> Result<Option<AttemptMcp>, tonic::Status> {
            let host: Arc<dyn HostServers> = Arc::new(Assigned {
                host: self.host.clone(),
                run: run.clone(),
            });
            let records = self.directory.path().join("attempt-records");
            AttemptMcp::prepare(
                &self.catalog,
                Sources {
                    workspace: None,
                    sandbox: None,
                    host: Some(&host),
                },
                run,
                &Processes::for_test(&records),
                &CancellationToken::new(),
            )
            .await
        }

        /// The process of the running server `name`, once it runs.
        async fn process(&self, name: &str) -> i64 {
            let deadline = Instant::now() + Duration::from_secs(20);
            let running = self
                .host
                .server(name)
                .ready(deadline, true)
                .await
                .expect("the server never ran");
            match &running.session {
                Session::Stdio(session) => i64::from(session.pid()),
                Session::Http(_) => 0,
            }
        }

        /// The process of server `name` after the one that was `before` stopped.
        async fn restarted(&self, name: &str, before: i64) -> i64 {
            for _ in 0..600 {
                let state = self.host.server(name).state.borrow().clone();
                if let State::Running(running) = state
                    && running.usable()
                    && let Session::Stdio(session) = &running.session
                    && i64::from(session.pid()) != before
                {
                    return i64::from(session.pid());
                }
                time::sleep(Duration::from_millis(25)).await;
            }
            panic!("server {name} was not started again");
        }
    }

    fn node_server(journal: &Path, options: &[&str]) -> Vec<String> {
        let node = std::env::var("SUPERTAG_RUST_TEST_NODE").expect("SUPERTAG_RUST_TEST_NODE");
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../harnesses/claude-code/fixtures/rust-mcp-shared-provider.mjs");
        [
            node,
            script.display().to_string(),
            journal.display().to_string(),
        ]
        .into_iter()
        .chain(options.iter().map(|option| (*option).to_owned()))
        .collect()
    }

    /// A server in `sh` that answers the start and the first tool list, then runs `then`.
    fn shell_server(then: &str, argument: &Path) -> Vec<String> {
        let script = format!(
            r#"read -r _; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-06-18","capabilities":{{"tools":{{}}}}}}}}'
read -r _; read -r _; printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"tools":[{{"name":"look","inputSchema":{{"type":"object"}}}}]}}}}'
{then}"#
        );
        vec![
            "/bin/sh".into(),
            "-c".into(),
            script,
            "server".into(),
            argument.display().to_string(),
        ]
    }

    /// A server that ignores SIGTERM and forks a child that ignores it too.
    const STUBBORN: &str = r#"trap '' TERM; sh -c 'trap "" TERM; echo $$ > "$0.tmp"; mv "$0.tmp" "$0"; exec sleep 60' "$1" & while :; do sleep 1; done"#;

    fn alive(pid: i64) -> bool {
        // SAFETY: signal 0 only checks for the process.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    async fn gone(pid: i64) -> bool {
        for _ in 0..200 {
            if !alive(pid) {
                return true;
            }
            time::sleep(Duration::from_millis(25)).await;
        }
        false
    }

    async fn pid_in(file: &Path) -> i64 {
        for _ in 0..400 {
            if let Ok(text) = std::fs::read_to_string(file)
                && let Ok(pid) = text.trim().parse()
            {
                return pid;
            }
            time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{} was never written", file.display());
    }

    fn launches(journal: &Path) -> Vec<Value> {
        let directory = journal.parent().unwrap();
        let prefix = format!("{}.", journal.file_name().unwrap().to_string_lossy());
        std::fs::read_dir(directory)
            .unwrap()
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().to_string_lossy().into_owned();
                (name.starts_with(&prefix) && name.ends_with(".launch")).then(|| {
                    serde_json::from_slice(&std::fs::read(directory.join(name)).unwrap()).unwrap()
                })
            })
            .collect()
    }

    fn tools(attempt: &AttemptMcp) -> Vec<String> {
        attempt.list().into_iter().map(|tool| tool.name).collect()
    }

    fn text(result: &str) -> String {
        serde_json::from_str::<Value>(result).unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn restarts_wait_one_second_doubling_to_a_minute() {
        assert_eq!(restart_delay(0), Duration::ZERO);
        assert_eq!(restart_delay(1), Duration::from_secs(1));
        assert_eq!(restart_delay(2), Duration::from_secs(2));
        assert_eq!(restart_delay(6), Duration::from_secs(32));
        assert_eq!(restart_delay(7), RESTART_DELAY_MAX);
        assert_eq!(restart_delay(u32::MAX), RESTART_DELAY_MAX);
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn only_opted_in_host_commands_receive_the_assigned_identity() {
        for enabled in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let journal = directory.path().join("calls.jsonl");
            let fixture = Fixture::start(
                directory,
                json!([{"name":"shared","includeRunIdentity":enabled,"command":node_server(&journal,&[])}]),
            );
            let mut run = fixture.run("reader", &["shared/echo"]);
            run.session_id = "session-1".into();
            run.attempt_id = Some("attempt-1".into());
            let attempt = fixture.attempt(&run).await.unwrap().unwrap();
            let forged = json!({"_meta":{"supertag":{"tag":"other"}}});
            attempt.call("shared", "echo", forged).await.unwrap();
            let call = std::fs::read_to_string(&journal)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|entry| entry["tool"] == "echo")
                .unwrap();
            if enabled {
                assert_eq!(
                    call["meta"]["supertag"],
                    json!({
                        "tag":"reader", "session":"session-1","run":"run-reader","attempt":"attempt-1"
                    })
                );
            } else {
                assert!(call.get("meta").is_none());
            }
            attempt.close().await;
            fixture.host.stop().await;
        }
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn attempts_of_two_tags_share_one_process_and_each_reaches_only_its_granted_tools() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let fixture = Fixture::start(
            directory,
            json!([{"name":"shared", "command":node_server(&journal, &["start=300"])}]),
        );
        let reader = fixture.run("reader", &["shared/echo"]);
        let publisher = fixture.run("publisher", &["shared/publish"]);
        // Both Attempts start while the server does, and wait for the one start.
        let (reading, publishing) =
            tokio::join!(fixture.attempt(&reader), fixture.attempt(&publisher));
        let (reading, publishing) = (reading.unwrap().unwrap(), publishing.unwrap().unwrap());
        assert_eq!(tools(&reading), ["echo"]);
        assert_eq!(tools(&publishing), ["publish"]);
        // Each proxy refuses the other Run's tool, and so does the Worklet when a Worker
        // asks for it past its proxy.
        for (attempt, run, other) in [
            (&reading, &reader, "publish"),
            (&publishing, &publisher, "echo"),
        ] {
            let refused = attempt.authorize(run, "shared", other, "{}").err().unwrap();
            assert_eq!(refused.code(), Code::PermissionDenied);
            let request = McpRequest::Call {
                server: "shared".into(),
                tool: other.into(),
                arguments: "{}".into(),
            };
            assert!(matches!(
                decode(&fixture.host.answer(run, request).await),
                Err(Failure::Denied)
            ));
        }
        assert!(
            reading
                .authorize(&reader, "shared", "echo", r#"{"value":"read"}"#)
                .is_ok()
        );
        let read = reading
            .call("shared", "echo", json!({"value":"read"}))
            .await
            .unwrap();
        assert_eq!(text(&read), "read");
        let published = publishing.call("shared", "publish", json!({})).await;
        assert_eq!(text(&published.unwrap()), "publish");
        // A Run with no MCP grant sees no tool and reaches no server.
        let ungranted = fixture.run("other", &[]);
        assert!(fixture.attempt(&ungranted).await.unwrap().is_none());
        let open = McpRequest::Open {
            server: "shared".into(),
        };
        assert!(matches!(
            decode(&fixture.host.answer(&ungranted, open).await),
            Err(Failure::Denied)
        ));
        // One process served both Attempts, listed its tools once, and outlives them.
        reading.close().await;
        publishing.close().await;
        let [launch] = launches(&journal).try_into().unwrap();
        let pid = launch["pid"].as_i64().unwrap();
        assert_eq!(fixture.process("shared").await, pid);
        let journal_text = std::fs::read_to_string(&journal).unwrap();
        assert_eq!(journal_text.matches("\"listed\"").count(), 1);
        assert!(alive(pid));
        fixture.host.stop().await;
        assert!(gone(pid).await);
        assert!(
            std::fs::read_to_string(&journal)
                .unwrap()
                .contains("\"closed\":true")
        );
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn concurrent_calls_get_only_their_own_answers_and_a_slow_one_delays_no_other() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let fixture = Fixture::start(
            directory,
            json!([{"name":"shared", "command":node_server(&journal, &[])}]),
        );
        let mut attempts = Vec::new();
        for index in 0..12 {
            let run = fixture.run(&format!("tag-{index}"), &["shared/echo"]);
            attempts.push(fixture.attempt(&run).await.unwrap().unwrap());
        }
        let slow = attempts.pop().unwrap();
        let started = std::time::Instant::now();
        let slow_call = tokio::spawn(async move {
            slow.call("shared", "echo", json!({"value":"slow","delay":3000}))
                .await
        });
        // The answers come back in the reverse of the order the calls were sent in.
        let mut calls = JoinSet::new();
        for (index, attempt) in attempts.into_iter().enumerate() {
            calls.spawn(async move {
                let value = format!("answer-{index}");
                let arguments = json!({"value":value, "delay":400 - 30 * index});
                let result = attempt.call("shared", "echo", arguments).await.unwrap();
                assert_eq!(text(&result), value);
            });
        }
        while let Some(call) = calls.join_next().await {
            call.unwrap();
        }
        assert!(started.elapsed() < Duration::from_millis(2500));
        assert_eq!(text(&slow_call.await.unwrap().unwrap()), "slow");
        assert_eq!(launches(&journal).len(), 1);
        fixture.host.stop().await;
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn a_server_that_exits_or_breaks_its_stream_is_started_again() {
        for tool in ["crash", "garbage"] {
            let directory = tempfile::tempdir().unwrap();
            let journal = directory.path().join("calls.jsonl");
            let fixture = Fixture::start(
                directory,
                json!([{"name":"shared", "command":node_server(&journal, &[])}]),
            );
            let run = fixture.run("tag", &["shared/*"]);
            let attempt = fixture.attempt(&run).await.unwrap().unwrap();
            let bystander = fixture.attempt(&run).await.unwrap().unwrap();
            let first = fixture.process("shared").await;
            let failed = attempt.call("shared", tool, json!({})).await.unwrap_err();
            assert_ne!(failed.code(), Code::Ok, "{tool}");
            // As before, the Attempt whose call went unconfirmed sends that server no other.
            let refused = attempt.call("shared", "echo", json!({})).await.unwrap_err();
            assert_eq!(refused.code(), Code::FailedPrecondition, "{tool}");
            let second = fixture.restarted("shared", first).await;
            assert!(gone(first).await, "{tool}");
            // An Attempt that had no call in flight goes on with the new process, and a new
            // Attempt starts on it.
            let result = bystander.call("shared", "echo", json!({"value":"after"}));
            assert_eq!(text(&result.await.unwrap()), "after", "{tool}");
            let next = fixture.attempt(&run).await.unwrap().unwrap();
            assert_eq!(tools(&next).len(), 6, "{tool}");
            assert_eq!(fixture.process("shared").await, second, "{tool}");
            fixture.host.stop().await;
            assert!(gone(second).await, "{tool}");
        }
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn a_hung_call_fails_alone_and_the_server_is_started_again() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let fixture = Fixture::start(
            directory,
            json!([{"name":"shared", "command":node_server(&journal, &[])}]),
        );
        let run = fixture.run("tag", &["shared/*"]);
        let hanging = fixture.attempt(&run).await.unwrap().unwrap();
        let other = fixture.attempt(&run).await.unwrap().unwrap();
        let first = fixture.process("shared").await;
        let hung = tokio::spawn(async move { hanging.call("shared", "hang", json!({})).await });
        // While that call hangs, another Attempt's calls are answered.
        for index in 0..3 {
            time::sleep(Duration::from_secs(1)).await;
            let value = format!("meanwhile-{index}");
            let result = other.call("shared", "echo", json!({"value":value})).await;
            assert_eq!(text(&result.unwrap()), value);
        }
        let failed = hung.await.unwrap().unwrap_err();
        assert_eq!(failed.code(), Code::Unavailable);
        let second = fixture.restarted("shared", first).await;
        assert!(gone(first).await);
        let result = other.call("shared", "echo", json!({"value":"after"})).await;
        assert_eq!(text(&result.unwrap()), "after");
        assert_eq!(fixture.process("shared").await, second);
        fixture.host.stop().await;
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn a_changed_tool_list_is_listed_again_for_later_attempts() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let fixture = Fixture::start(
            directory,
            json!([{"name":"shared", "command":node_server(&journal, &[])}]),
        );
        let run = fixture.run("tag", &["shared/*"]);
        let attempt = fixture.attempt(&run).await.unwrap().unwrap();
        assert!(!tools(&attempt).contains(&"extra".to_owned()));
        attempt.call("shared", "grow", json!({})).await.unwrap();
        let mut listed = Vec::new();
        for _ in 0..200 {
            listed = tools(&fixture.attempt(&run).await.unwrap().unwrap());
            if listed.contains(&"extra".to_owned()) {
                break;
            }
            time::sleep(Duration::from_millis(25)).await;
        }
        assert!(listed.contains(&"extra".to_owned()), "{listed:?}");
        // The running Attempt keeps the tools it started with, and the process was not
        // started again to list them.
        assert!(!tools(&attempt).contains(&"extra".to_owned()));
        assert_eq!(launches(&journal).len(), 1);
        fixture.host.stop().await;
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn a_changed_credential_file_starts_a_stdio_server_again_at_the_next_attempt() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let token = directory.path().join("token");
        let write = |value: &str| {
            std::fs::write(&token, value).unwrap();
            std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        write("stdio-file-value-one\n");
        let fixture = Fixture::start(
            directory,
            json!([{"name":"shared", "command":node_server(&journal, &[]),
                "env":{"DB_TOKEN":{"file":token}}}]),
        );
        let run = fixture.run("tag", &["shared/*"]);
        let first_attempt = fixture.attempt(&run).await.unwrap().unwrap();
        let first = fixture.process("shared").await;
        // An unchanged file starts nothing.
        fixture.attempt(&run).await.unwrap().unwrap();
        assert_eq!(fixture.process("shared").await, first);
        write("stdio-file-value-two\n");
        let second_attempt = fixture.attempt(&run).await.unwrap().unwrap();
        let second = fixture.process("shared").await;
        assert_ne!(second, first);
        assert!(gone(first).await);
        let seen = |pid: i64| {
            launches(&journal)
                .into_iter()
                .find(|launch| launch["pid"] == pid)
                .map(|launch| launch["env"]["DB_TOKEN"].clone())
        };
        assert_eq!(seen(first), Some(json!("stdio-file-value-one")));
        assert_eq!(seen(second), Some(json!("stdio-file-value-two")));
        // Each Attempt withholds the value its server was launched with.
        assert!(
            first_attempt
                .secrets()
                .contains(&"stdio-file-value-one".into())
        );
        assert!(
            second_attempt
                .secrets()
                .contains(&"stdio-file-value-two".into())
        );
        // A file this host would refuse stops the server; the Attempt fails as it did when
        // its own launch read the file.
        std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o644)).unwrap();
        let refused = fixture.attempt(&run).await.err().unwrap();
        assert_eq!(refused.code(), Code::Unavailable);
        assert!(gone(second).await);
        fixture.host.stop().await;
    }

    /// Stopping the Worklet stops every server with its whole process group, even one that
    /// ignores SIGTERM and whose child does too, on Linux and macOS.
    #[tokio::test]
    async fn stopping_ends_every_server_and_its_children() {
        let directory = tempfile::tempdir().unwrap();
        let children = [
            directory.path().join("one.pid"),
            directory.path().join("two.pid"),
        ];
        let fixture = Fixture::start(
            directory,
            json!([
                {"name":"one", "command":shell_server(STUBBORN, &children[0])},
                {"name":"two", "command":shell_server(STUBBORN, &children[1])},
            ]),
        );
        let mut processes = vec![fixture.process("one").await, fixture.process("two").await];
        for child in &children {
            processes.push(pid_in(child).await);
        }
        assert!(processes.iter().all(|pid| alive(*pid)));
        let started = std::time::Instant::now();
        fixture.host.stop().await;
        assert!(started.elapsed() < STOP_TIMEOUT);
        for pid in processes {
            assert!(gone(pid).await, "process {pid} outlived the Worklet");
        }
    }

    /// A Worklet that was killed leaves its servers running. The next Worklet of the host
    /// stops them, with their children, before it starts its own.
    #[tokio::test]
    async fn a_restarted_host_stops_the_servers_a_killed_worklet_left() {
        let directory = tempfile::tempdir().unwrap();
        let child = directory.path().join("child.pid");
        let catalog = McpCatalog::checked(
            json!({"version":1, "servers":[
                {"name":"left", "command":["/bin/sh", "-c", STUBBORN, "server", child]}
            ]})
            .to_string()
            .as_bytes(),
            |_| None,
        )
        .unwrap();
        let processes = Processes::host_mcp_servers(directory.path());
        assert!(processes.reclaim().unwrap().is_empty());
        let catalog::Transport::Stdio(server) = &catalog.servers["left"].transport else {
            panic!("stdio server expected");
        };
        let session = stdio::Session::start(server, Some(&processes)).unwrap();
        let leader = session.pid();
        let child = pid_in(&child).await;
        // The killed Worklet stopped nothing.
        std::mem::forget(session);
        assert!(alive(i64::from(leader)) && alive(child));
        let next = Processes::host_mcp_servers(directory.path());
        assert_eq!(next.reclaim().unwrap(), [leader]);
        // The test process is the leader's parent, as the killed Worklet was not any more.
        let mut status = 0;
        // SAFETY: waitpid writes the status of this process's own child.
        assert_eq!(unsafe { libc::waitpid(leader, &mut status, 0) }, leader);
        assert!(libc::WIFSIGNALED(status));
        assert!(gone(child).await, "the server's child was left running");
        // Nothing is left to stop.
        assert!(next.reclaim().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_server_that_cannot_start_holds_up_neither_the_host_nor_other_runs() {
        let directory = tempfile::tempdir().unwrap();
        let unused = directory.path().join("unused");
        let started = std::time::Instant::now();
        let fixture = Fixture::start(
            directory,
            json!([
                {"name":"broken", "command":["/nonexistent/supertag-missing-mcp-server"]},
                {"name":"good", "command":shell_server("cat >/dev/null", &unused)},
            ]),
        );
        // Starting the servers waits for none of them: a start may take START_TIMEOUT.
        assert!(started.elapsed() < START_TIMEOUT / 2);
        let good = fixture.run("tag", &["good/*"]);
        let attempt = fixture.attempt(&good).await.unwrap().unwrap();
        assert_eq!(tools(&attempt), ["look"]);
        // A Run that needs the server fails before its harness starts, without waiting out
        // the delay before the next start.
        let started = std::time::Instant::now();
        let broken = fixture.run("tag", &["broken/*", "good/*"]);
        let refused = fixture.attempt(&broken).await.err().unwrap();
        assert_eq!(refused.code(), Code::Unavailable);
        assert!(started.elapsed() < Duration::from_secs(5));
        // The server is still retried, and the other still runs.
        assert!(matches!(
            *fixture.host.server("broken").state.borrow(),
            State::Starting | State::Down { .. }
        ));
        assert_eq!(
            tools(&fixture.attempt(&good).await.unwrap().unwrap()),
            ["look"]
        );
        fixture.host.stop().await;
    }

    /// An HTTP server's session is established once. Each Attempt reads the server's header
    /// file again; a changed value is sent from then on and lists the tools again.
    #[tokio::test]
    async fn an_http_session_is_shared_and_each_attempt_reads_its_credentials_again() {
        use std::os::unix::fs::PermissionsExt;

        use crate::worker::mcp::test_http::serve;
        let tools = |id: u64, names: &[&str]| {
            let tools: Vec<Value> = names
                .iter()
                .map(|name| json!({"name":name, "inputSchema":{"type":"object"}}))
                .collect();
            json!({"jsonrpc":"2.0", "id":id, "result":{"tools":tools}}).to_string()
        };
        let initialize = json!({"jsonrpc":"2.0", "id":1, "result":{
            "protocolVersion":"2025-06-18", "capabilities":{"tools":{}}
        }})
        .to_string();
        let called = json!({"jsonrpc":"2.0", "id":4, "result":{
            "content":[{"type":"text", "text":"done"}]
        }})
        .to_string();
        let (address, served) = serve(vec![
            (200, "application/json", initialize),
            (202, "application/json", String::new()),
            (200, "application/json", tools(2, &["look"])),
            (200, "application/json", tools(3, &["look", "more"])),
            (200, "application/json", called),
        ])
        .await;
        let directory = tempfile::tempdir().unwrap();
        let key = directory.path().join("api-key");
        let write = |value: &str| {
            std::fs::write(&key, value).unwrap();
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        write("api-key-value-one\n");
        let fixture = Fixture::start(
            directory,
            json!([{"name":"docs", "url":format!("http://127.0.0.1:{}/mcp", address.port()),
                "includeRunId":true,"headerFile":{"X-Api-Key":key}}]),
        );
        let run = fixture.run("tag", &["docs/*"]);
        // Two Attempts take the one session and its one tool list.
        for _ in 0..2 {
            let attempt = fixture.attempt(&run).await.unwrap().unwrap();
            assert_eq!(super::tests::tools(&attempt), ["look"]);
        }
        write("api-key-value-two\n");
        let attempt = fixture.attempt(&run).await.unwrap().unwrap();
        assert_eq!(super::tests::tools(&attempt), ["look", "more"]);
        assert!(attempt.secrets().contains(&"api-key-value-two".into()));
        let result = attempt.call("docs", "more", json!({})).await.unwrap();
        assert_eq!(text(&result), "done");
        let requests = served.await.unwrap();
        assert_eq!(requests.len(), 5);
        for request in &requests[..3] {
            assert!(
                request
                    .headers
                    .contains(&"x-api-key: api-key-value-one".into())
            );
        }
        for request in &requests[3..] {
            assert!(
                request
                    .headers
                    .contains(&"x-api-key: api-key-value-two".into())
            );
        }
        for req in &requests[..4] {
            assert!(!req.headers.iter().any(|h| h.starts_with("x-supertag-")));
        }
        assert!(
            requests[4]
                .headers
                .contains(&"x-supertag-run-id: run-tag".into())
        );
        assert!(requests[4].body.contains("\"tools/call\""));
        fixture.host.stop().await;
    }

    /// A reloaded catalog starts the servers it adds, stops the ones it removes, starts again
    /// the ones whose definition changed, and leaves the others running.
    #[tokio::test]
    async fn a_reload_runs_only_what_the_catalog_changed() {
        let directory = tempfile::tempdir().unwrap();
        let argument = |name: &str| directory.path().join(name);
        let server = |name: &str, argument: &Path| json!({"name":name, "command":shell_server("cat >/dev/null", argument)});
        let (kept, changed, removed) = (argument("kept"), argument("changed"), argument("removed"));
        let before = json!([
            server("kept", &kept),
            server("changed", &changed),
            server("removed", &removed),
        ]);
        let after = McpCatalog::checked(
            json!({"version":1, "servers":[
                server("kept", &kept),
                server("changed", &argument("changed-again")),
                server("added", &argument("added")),
            ]})
            .to_string()
            .as_bytes(),
            |_| None,
        )
        .unwrap();
        let fixture = Fixture::start(directory, before);
        let kept_pid = fixture.process("kept").await;
        let changed_pid = fixture.process("changed").await;
        let removed_pid = fixture.process("removed").await;

        fixture.host.reload(&after).await.unwrap();

        assert_eq!(fixture.process("kept").await, kept_pid);
        assert!(alive(kept_pid));
        let restarted = fixture.process("changed").await;
        assert_ne!(restarted, changed_pid);
        assert!(
            gone(changed_pid).await,
            "the changed server's old process still runs"
        );
        assert!(gone(removed_pid).await, "the removed server still runs");
        assert!(!fixture.host.read().servers.contains_key("removed"));
        assert!(alive(fixture.process("added").await));
        // A Run accepted for the new catalog reaches the added server.
        let run = Run {
            attempt_execution: Some(AttemptExecutionSelection {
                mcp_servers: after.capabilities(),
                ..Default::default()
            }),
            ..fixture.run("tag", &["added/*"])
        };
        let open = McpRequest::Open {
            server: "added".into(),
        };
        assert!(matches!(
            decode(&fixture.host.answer(&run, open).await),
            Ok(McpReply::Opened(_))
        ));
        // Reloading the same catalog changes nothing.
        fixture.host.reload(&after).await.unwrap();
        assert_eq!(fixture.process("changed").await, restarted);
        fixture.host.stop().await;
        assert!(fixture.host.read().servers.is_empty());
    }
}
