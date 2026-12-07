//! A stdio MCP server the Worker Host launches: a host catalog server once, when the Worklet
//! starts, and a Workspace server for one Task Attempt.
//!
//! The process gets a minimal environment plus its catalog `env`, nothing else of the Worker
//! Host's; its stderr is discarded so server output cannot carry that environment into logs. It
//! runs in its own process group, which closing terminates: SIGTERM, then SIGKILL.
//!
//! Any number of callers share one connection. Each request has its own JSON-RPC ID and waits
//! only for the answer with that ID, so a slow call delays no other and no answer reaches
//! another caller. A request that goes unanswered, or a stream that ends or stops being valid,
//! fails every waiting request and the connection: nothing more is sent on it.
//!
//! A Workspace server of a remote Workspace runs inside the Task's sandbox instead, from the
//! provider's trusted copy of the base commit. Its stdin and stdout cross the Worker Host's
//! private provider stream; ending that stream stops the server, never the sandbox.

use std::{
    collections::{BTreeMap, HashMap},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use supertag_protocol::{
    MAX_MESSAGE_BYTES, authenticated_request,
    v2::{
        RemoteMcpServerStart, RemoteStdioServerInput, RemoteStdioServerStart,
        remote_stdio_server_input, remote_stdio_server_start,
        remote_workspace_provider_client::RemoteWorkspaceProviderClient,
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{Mutex, Notify, mpsc, oneshot},
    task::JoinHandle,
    time,
};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;

use super::{
    Failure, SandboxConnection,
    catalog::{StdioServer, TRACKED_ENV_VALUE_BYTES},
    http::{PROTOCOL_VERSION, TOOLS_CHANGED, accepted_version},
};

type Input = Box<dyn AsyncWrite + Send + Unpin>;
type Output = BufReader<Box<dyn AsyncRead + Send + Unpin>>;

/// The only Worker Host variables a stdio server inherits, as in the TypeScript Worker.
const INHERITED: [&str; 11] = [
    "HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER", "LANG", "LC_ALL", "LC_CTYPE", "TZ",
    "TMPDIR",
];
const MESSAGE_BYTES: usize = 256 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const TERMINATE_GRACE: Duration = Duration::from_secs(2);
const SANDBOX_CHUNK_BYTES: usize = 64 * 1024;

pub(super) struct Session {
    child: Mutex<Option<Child>>,
    /// The server's process ID, which is also its process group ID; zero once it is stopped
    /// or for a sandbox server.
    pid: AtomicI32,
    /// A sandbox server's stream pump. It ends when the provider call does.
    sandbox: std::sync::Mutex<Option<JoinHandle<()>>>,
    stdin: Arc<Mutex<Option<Input>>>,
    calls: Arc<std::sync::Mutex<Calls>>,
    /// Reads the server's output and gives each response to the request that waits for it.
    reader: JoinHandle<()>,
    /// Cancelled once the stream failed or a request went unanswered; nothing more is sent.
    failed: CancellationToken,
    /// Notified when the server says its tool list changed.
    changed: Arc<Notify>,
    /// Values this launch read from the server's credential files, withheld from Task output.
    pub(super) secrets: Vec<String>,
    /// A digest of every credential file value this launch read, when the server names any.
    pub(super) credential_files: Option<[u8; 32]>,
}

/// The requests waiting for an answer on one connection. Each has an ID no other request of
/// the connection ever has, so an answer reaches only the request it is for.
struct Calls {
    next_id: u64,
    waiting: HashMap<u64, oneshot::Sender<Result<Value, Failure>>>,
    /// Why the stream stopped carrying requests.
    failure: Option<Failure>,
}

/// Forgets a request whose caller stopped waiting; its late answer is dropped.
struct Waiting<'a> {
    calls: &'a std::sync::Mutex<Calls>,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        lock(self.calls).waiting.remove(&self.id);
    }
}

fn lock(calls: &std::sync::Mutex<Calls>) -> std::sync::MutexGuard<'_, Calls> {
    calls.lock().unwrap_or_else(|error| error.into_inner())
}

/// Stops the stream carrying requests and fails every request that waits on it.
fn fail(calls: &std::sync::Mutex<Calls>, failed: &CancellationToken, failure: Failure) {
    let mut calls = lock(calls);
    calls.failure.get_or_insert(failure);
    for (_, waiting) in calls.waiting.drain() {
        let _ = waiting.send(Err(failure));
    }
    failed.cancel();
}

/// The base environment every stdio server receives.
pub(super) fn base_environment() -> impl Iterator<Item = (&'static str, String)> {
    INHERITED.into_iter().filter_map(|key| {
        std::env::var(key)
            .ok()
            // Exported shell functions are never inherited.
            .filter(|value| !value.starts_with("()"))
            .map(|value| (key, value))
    })
}

impl StdioServer {
    /// The current value of each credential file, by the variable it supplies.
    pub(super) fn read_files(&self) -> Result<BTreeMap<&String, String>, Failure> {
        let mut files = BTreeMap::new();
        for (variable, file) in &self.env_files {
            files.insert(variable, file.read().map_err(|_| Failure::Unavailable)?);
        }
        Ok(files)
    }

    /// A digest of the credential file values, or `None` for a server that names no file.
    pub(super) fn files_digest(files: &BTreeMap<&String, String>) -> Option<[u8; 32]> {
        (!files.is_empty()).then(|| {
            let mut digest = Sha256::new();
            for (variable, value) in files {
                digest.update((variable.len() as u64).to_be_bytes());
                digest.update(variable.as_bytes());
                digest.update((value.len() as u64).to_be_bytes());
                digest.update(value.as_bytes());
            }
            digest.finalize().into()
        })
    }
}

impl Session {
    /// Starts a host stdio server in its own process group, recorded in `processes` first so a
    /// restarted host can prove it stopped.
    pub(super) fn start(
        server: &StdioServer,
        processes: Option<&crate::worklet::journal::Processes>,
    ) -> Result<Self, Failure> {
        // Credential files are read at each launch, so a rotated file takes effect.
        let files = server.read_files()?;
        let secrets = files
            .values()
            .filter(|value| value.len() >= TRACKED_ENV_VALUE_BYTES)
            .cloned()
            .collect();
        let mut command = Command::new(&server.command[0]);
        command
            .args(&server.command[1..])
            .env_clear()
            .envs(base_environment())
            .envs(&server.env)
            .envs(&files)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        if let Some(cwd) = &server.cwd {
            command.current_dir(cwd);
        }
        let pending = processes
            .map(crate::worklet::journal::Processes::prepare)
            .transpose()
            .map_err(|_| Failure::Unavailable)?;
        let spawned = command.spawn();
        if let Some(pending) = pending {
            pending
                .record(spawned.as_ref().ok().and_then(Child::id))
                .map_err(|_| Failure::Unavailable)?;
        }
        let mut child = spawned.map_err(|_| Failure::Unavailable)?;
        let pid = child.id().and_then(|pid| libc::pid_t::try_from(pid).ok());
        let stdin = child.stdin.take().ok_or(Failure::Unavailable)?;
        let stdout = child.stdout.take().ok_or(Failure::Unavailable)?;
        let mut session = Self::connect(Box::new(stdin), Box::new(stdout));
        session.child = Mutex::new(Some(child));
        session.pid = AtomicI32::new(pid.unwrap_or_default());
        session.secrets = secrets;
        session.credential_files = StdioServer::files_digest(&files);
        Ok(session)
    }

    /// A session over `stdin` and `stdout`, whose reader runs until the output ends.
    fn connect(stdin: Input, stdout: Box<dyn AsyncRead + Send + Unpin>) -> Self {
        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let calls = Arc::new(std::sync::Mutex::new(Calls {
            next_id: 1,
            waiting: HashMap::new(),
            failure: None,
        }));
        let failed = CancellationToken::new();
        let changed = Arc::new(Notify::new());
        let reader = tokio::spawn(read(
            BufReader::new(stdout),
            stdin.clone(),
            calls.clone(),
            failed.clone(),
            changed.clone(),
        ));
        Self {
            child: Mutex::new(None),
            pid: AtomicI32::new(0),
            sandbox: std::sync::Mutex::new(None),
            stdin,
            calls,
            reader,
            failed,
            changed,
            secrets: Vec::new(),
            credential_files: None,
        }
    }

    /// Starts `command` inside the Task's sandbox, in the provider's trusted copy, with no
    /// Worker Host variable. The provider refuses before staging or without a trusted copy.
    pub(super) fn start_sandbox(
        connection: &SandboxConnection,
        name: &str,
        command: &[String],
    ) -> Result<Self, Failure> {
        let (program, args) = command.split_first().ok_or(Failure::Unavailable)?;
        let (sender, receiver) = mpsc::channel(4);
        sender
            .try_send(RemoteStdioServerInput {
                part: Some(remote_stdio_server_input::Part::Start(
                    RemoteStdioServerStart {
                        server: Some(remote_stdio_server_start::Server::Mcp(
                            RemoteMcpServerStart {
                                name: name.to_owned(),
                                command: program.clone(),
                                args: args.to_vec(),
                            },
                        )),
                    },
                )),
            })
            .map_err(|_| Failure::Unavailable)?;
        let request = authenticated_request(ReceiverStream::new(receiver), &connection.token, None)
            .map_err(|_| Failure::Unavailable)?;
        let mut client = RemoteWorkspaceProviderClient::new(connection.channel.clone())
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
            .max_decoding_message_size(MAX_MESSAGE_BYTES);
        let (input, mut pump_input) = tokio::io::duplex(SANDBOX_CHUNK_BYTES);
        let (mut pump_output, output) = tokio::io::duplex(MESSAGE_BYTES);
        let pump = tokio::spawn(async move {
            // Input ends when the Session closes its stdin; the server then sees end of input.
            let forward_input = async move {
                let mut buffer = vec![0; SANDBOX_CHUNK_BYTES];
                loop {
                    match pump_input.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(size) => {
                            let chunk = RemoteStdioServerInput {
                                part: Some(remote_stdio_server_input::Part::Stdin(
                                    buffer[..size].to_vec(),
                                )),
                            };
                            if sender.send(chunk).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            };
            let forward_output = async move {
                let Ok(response) = client.run_stdio_server(request).await else {
                    return;
                };
                let mut stream = response.into_inner();
                while let Ok(Some(message)) = stream.message().await {
                    if message.stdout.len() > MESSAGE_BYTES
                        || pump_output.write_all(&message.stdout).await.is_err()
                    {
                        return;
                    }
                }
            };
            // Output ending first means the server or the provider stopped it.
            tokio::select! {
                () = forward_output => {}
                () = async { forward_input.await; std::future::pending::<()>().await } => {}
            }
        });
        let session = Self::connect(Box::new(input), Box::new(output));
        *session
            .sandbox
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(pump);
        Ok(session)
    }

    pub(super) async fn initialize(&self) -> Result<(), Failure> {
        let initialized = self
            .rpc(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name":"supertag-worker-host", "version":env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        accepted_version(&initialized)?;
        if !initialized
            .get("capabilities")
            .and_then(|value| value.get("tools"))
            .is_some_and(Value::is_object)
        {
            return Err(Failure::InvalidResponse);
        }
        self.send(&json!({"jsonrpc":"2.0", "method":"notifications/initialized"}))
            .await
    }

    async fn send(&self, message: &Value) -> Result<(), Failure> {
        let sent = write(&self.stdin, message).await;
        if sent.is_err() {
            fail(&self.calls, &self.failed, Failure::Unavailable);
        }
        sent
    }

    /// Sends one request and waits for its answer. Requests of any number of callers share
    /// the connection: each waits only for its own answer, for at most [`REQUEST_TIMEOUT`].
    pub(super) async fn rpc(&self, method: &str, params: Value) -> Result<Value, Failure> {
        let (id, answered) = {
            let mut calls = lock(&self.calls);
            if let Some(failure) = calls.failure {
                return Err(failure);
            }
            let id = calls.next_id;
            calls.next_id = id.checked_add(1).ok_or(Failure::InvalidResponse)?;
            let (answer, answered) = oneshot::channel();
            calls.waiting.insert(id, answer);
            (id, answered)
        };
        let _waiting = Waiting {
            calls: &self.calls,
            id,
        };
        self.send(&json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}))
            .await?;
        match time::timeout(REQUEST_TIMEOUT, answered).await {
            Ok(Ok(result)) => result,
            // A closed or silent stream cannot carry a later answer reliably, and an
            // unanswered request may still run: never send another on this stream.
            Ok(Err(_)) | Err(_) => {
                fail(&self.calls, &self.failed, Failure::Unavailable);
                Err(Failure::Unavailable)
            }
        }
    }

    /// The server's process ID, or zero once it is stopped.
    #[cfg(test)]
    pub(super) fn pid(&self) -> libc::pid_t {
        self.pid.load(Ordering::Acquire)
    }

    /// Completes once the stream failed or a request went unanswered.
    pub(super) async fn failed(&self) {
        self.failed.cancelled().await;
    }

    pub(super) fn is_failed(&self) -> bool {
        self.failed.is_cancelled()
    }

    /// Completes each time the server says its tool list changed.
    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }

    /// Ends the server: closes its input, then signals its process group.
    pub(super) async fn close(&self) {
        fail(&self.calls, &self.failed, Failure::Unavailable);
        // A write the server never reads holds the input; stopping the server releases it.
        if let Ok(mut stdin) = time::timeout(Duration::from_millis(500), self.stdin.lock()).await {
            drop(stdin.take());
        }
        let pump = self
            .sandbox
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(mut pump) = pump {
            // End of input lets the server exit; ending the call makes the provider stop it.
            if time::timeout(TERMINATE_GRACE, &mut pump).await.is_err() {
                pump.abort();
                let _ = pump.await;
            }
        }
        let child = self.child.lock().await.take();
        if let Some(mut child) = child {
            let exited = matches!(
                time::timeout(Duration::from_millis(500), child.wait()).await,
                Ok(Ok(_))
            );
            if !exited {
                self.signal(libc::SIGTERM);
                if !matches!(
                    time::timeout(TERMINATE_GRACE, child.wait()).await,
                    Ok(Ok(_))
                ) {
                    self.signal(libc::SIGKILL);
                    let _ = child.wait().await;
                }
            }
            // Descendants that outlived the leader belong to the same group.
            self.signal(libc::SIGKILL);
            self.pid.store(0, Ordering::Release);
        }
        self.reader.abort();
    }

    fn signal(&self, signal: libc::c_int) {
        let pid = self.pid.load(Ordering::Acquire);
        if pid > 0 {
            // SAFETY: the group was created for this server by process_group(0).
            unsafe {
                libc::killpg(pid, signal);
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.signal(libc::SIGKILL);
        self.reader.abort();
        let pump = self
            .sandbox
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(pump) = pump {
            pump.abort();
        }
    }
}

async fn write(stdin: &Mutex<Option<Input>>, message: &Value) -> Result<(), Failure> {
    let mut line = message.to_string();
    line.push('\n');
    let written = async {
        let mut stdin = stdin.lock().await;
        let stdin = stdin.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await
    };
    match time::timeout(REQUEST_TIMEOUT, written).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(Failure::Unavailable),
    }
}

/// One newline-delimited message, bounded so a server cannot exhaust Worker Host memory.
async fn read_message(stdout: &mut Output) -> Result<Value, Failure> {
    let mut line = Vec::new();
    loop {
        let available = stdout.fill_buf().await.map_err(|_| Failure::Unavailable)?;
        if available.is_empty() {
            return Err(Failure::Unavailable);
        }
        let end = available.iter().position(|byte| *byte == b'\n');
        let chunk = &available[..end.unwrap_or(available.len())];
        if line.len() + chunk.len() > MESSAGE_BYTES {
            return Err(Failure::ResponseTooLarge);
        }
        line.extend_from_slice(chunk);
        let consumed = end.map_or(chunk.len(), |end| end + 1);
        stdout.consume(consumed);
        if end.is_none() {
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            line.clear();
            continue;
        }
        return serde_json::from_slice(&line).map_err(|_| Failure::InvalidResponse);
    }
}

/// Reads the server's output until it ends or stops being a valid stream, which fails every
/// waiting request.
async fn read(
    mut stdout: Output,
    stdin: Arc<Mutex<Option<Input>>>,
    calls: Arc<std::sync::Mutex<Calls>>,
    failed: CancellationToken,
    changed: Arc<Notify>,
) {
    let failure = loop {
        let message = match read_message(&mut stdout).await {
            Ok(message) => message,
            Err(failure) => break failure,
        };
        match route(&message, &calls, &changed) {
            Ok(None) => {}
            Ok(Some(reply)) => {
                if write(&stdin, &reply).await.is_err() {
                    break Failure::Unavailable;
                }
            }
            Err(failure) => break failure,
        }
    };
    fail(&calls, &failed, failure);
}

/// Gives a response to the request that waits for it, and returns the reply a server request
/// needs. A message that is neither, or answers a request this connection never sent, fails
/// the stream.
fn route(
    message: &Value,
    calls: &std::sync::Mutex<Calls>,
    changed: &Notify,
) -> Result<Option<Value>, Failure> {
    let method = message.get("method");
    if let (Some(request), Some(method)) = (
        message.get("id").filter(|_| method.is_some()),
        method.and_then(Value::as_str),
    ) {
        // A server request. The Worker Host offers no client capabilities, so it answers
        // each except ping with method-not-found, and passes none to a Task.
        return Ok(Some(if method == "ping" {
            json!({"jsonrpc":"2.0", "id":request, "result":{}})
        } else {
            json!({"jsonrpc":"2.0", "id":request, "error":{"code":-32601, "message":"Method not found"}})
        }));
    }
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(Failure::InvalidResponse);
    }
    if message.get("id").is_none() && method.is_some_and(Value::is_string) {
        if method.and_then(Value::as_str) == Some(TOOLS_CHANGED) {
            changed.notify_one();
        }
        return Ok(None);
    }
    let id = message
        .get("id")
        .and_then(Value::as_u64)
        .filter(|_| method.is_none())
        .ok_or(Failure::InvalidResponse)?;
    let mut calls = lock(calls);
    let Some(waiting) = calls.waiting.remove(&id) else {
        // The caller of an earlier request stopped waiting; an ID never sent is no answer.
        return if id < calls.next_id {
            Ok(None)
        } else {
            Err(Failure::InvalidResponse)
        };
    };
    let result = if message.get("error").is_some() {
        Err(Failure::Unavailable)
    } else {
        message
            .get("result")
            .filter(|result| result.is_object())
            .cloned()
            .ok_or(Failure::InvalidResponse)
    };
    let _ = waiting.send(result);
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::PathBuf, time::Instant};

    use serde_json::{Value, json};

    use super::*;

    fn fixture() -> Option<(PathBuf, PathBuf)> {
        let node = std::env::var_os("SUPERTAG_RUST_TEST_NODE")?;
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../harnesses/claude-code/fixtures/rust-mcp-stdio-provider.mjs");
        Some((PathBuf::from(node), script))
    }

    fn server(journal: &std::path::Path, mode: &str) -> StdioServer {
        let (node, script) = fixture().expect("SUPERTAG_RUST_TEST_NODE");
        StdioServer {
            command: vec![
                node.display().to_string(),
                script.display().to_string(),
                journal.display().to_string(),
                mode.into(),
            ],
            env: BTreeMap::from([("CATALOG_TOKEN".into(), "stdio-secret-value-7f3a".into())]),
            env_files: BTreeMap::new(),
            cwd: None,
            sandboxed: false,
        }
    }

    fn launches(journal: &std::path::Path) -> Vec<Value> {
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

    fn alive(pid: i64) -> bool {
        // SAFETY: signal 0 only checks for the process.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    fn calls(journal: &std::path::Path) -> usize {
        std::fs::read_to_string(journal)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("\"tool\""))
            .count()
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn launches_with_only_its_env_answers_server_requests_and_stops_on_close() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let session = Session::start(&server(&journal, "normal"), None).unwrap();
        session.initialize().await.unwrap();
        let tools = session.rpc("tools/list", json!({})).await.unwrap();
        assert_eq!(tools["tools"].as_array().unwrap().len(), 4);
        let result = session
            .rpc(
                "tools/call",
                json!({"name":"list_docs","arguments":{"owner":"acme","repo":"docs"}}),
            )
            .await
            .unwrap();
        assert_eq!(result["content"][0]["text"], "fixture release record");
        // The server's ping was answered while the call waited.
        // The fixture creates the file before writing it, so wait for a complete value, not
        // for the file to exist.
        let ping_file = directory.path().join("calls.jsonl.ping");
        let mut ping = None;
        for _ in 0..250 {
            if let Some(value) = std::fs::read(&ping_file)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            {
                ping = Some(value);
                break;
            }
            time::sleep(Duration::from_millis(20)).await;
        }
        let ping = ping.expect("the server's ping answer was never recorded");
        assert_eq!(
            ping,
            json!({"jsonrpc":"2.0","id":"server-ping","result":{}})
        );
        let [launch] = launches(&journal).try_into().unwrap();
        let environment = launch["env"].as_object().unwrap();
        assert_eq!(environment["CATALOG_TOKEN"], "stdio-secret-value-7f3a");
        // Nothing of the Worker Host's environment beyond the minimal default, such as the
        // test's own SUPERTAG_RUST_TEST_NODE, reaches the server.
        for key in environment.keys() {
            assert!(
                key == "CATALOG_TOKEN"
                    || INHERITED.contains(&key.as_str())
                    || key == "__CF_USER_TEXT_ENCODING",
                "unexpected variable {key}"
            );
        }
        let pid = launch["pid"].as_i64().unwrap();
        session.close().await;
        assert!(!alive(pid));
        assert!(
            std::fs::read_to_string(&journal)
                .unwrap()
                .contains("{\"closed\":true}")
        );
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn times_out_a_hung_call_once_and_kills_a_server_that_ignores_sigterm() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("calls.jsonl");
        let session = Session::start(&server(&journal, "hung"), None).unwrap();
        session.initialize().await.unwrap();
        let call = json!({"name":"list_docs","arguments":{"owner":"acme","repo":"docs"}});
        assert_eq!(
            session.rpc("tools/call", call.clone()).await,
            Err(Failure::Unavailable)
        );
        // The hung request may still run: nothing more is sent to this server.
        assert_eq!(
            session.rpc("tools/call", call).await,
            Err(Failure::Unavailable)
        );
        assert_eq!(calls(&journal), 1);
        let [launch] = launches(&journal).try_into().unwrap();
        let pid = launch["pid"].as_i64().unwrap();
        let started = Instant::now();
        session.close().await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!alive(pid));
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE"]
    async fn fails_a_malformed_or_oversized_stream_without_waiting_for_the_timeout() {
        for (mode, failure) in [
            ("garbage", Failure::InvalidResponse),
            ("oversized", Failure::ResponseTooLarge),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let journal = directory.path().join("calls.jsonl");
            let started = Instant::now();
            let session = Session::start(&server(&journal, mode), None).unwrap();
            assert_eq!(session.initialize().await, Err(failure), "{mode}");
            assert!(started.elapsed() < Duration::from_secs(3), "{mode}");
            session.close().await;
        }
    }

    /// A server that ignores SIGTERM and forks a child that ignores it too and holds its output
    /// open is stopped with its whole process group within the grace period, on Linux and macOS.
    #[tokio::test]
    async fn close_stops_the_process_group_of_a_server_whose_children_ignore_sigterm() {
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("child.pid");
        let server = StdioServer {
            command: vec![
                "/bin/sh".into(),
                "-c".into(),
                r#"trap '' TERM; sh -c 'trap "" TERM; echo $$ > "$0.tmp"; mv "$0.tmp" "$0"; exec sleep 60' "$1" & while :; do sleep 1; done"#.into(),
                "server".into(),
                pid_file.display().to_string(),
            ],
            env: BTreeMap::new(),
            env_files: BTreeMap::new(),
            cwd: None,
            sandboxed: false,
        };
        let session = Session::start(&server, None).unwrap();
        let mut child = None;
        for _ in 0..200 {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse::<i64>()
            {
                child = Some(pid);
                break;
            }
            time::sleep(Duration::from_millis(25)).await;
        }
        let child = child.expect("the forked child never started");
        let started = Instant::now();
        session.close().await;
        assert!(started.elapsed() < TERMINATE_GRACE + Duration::from_millis(1500));
        let mut stopped = false;
        for _ in 0..100 {
            if !alive(child) {
                stopped = true;
                break;
            }
            time::sleep(Duration::from_millis(20)).await;
        }
        assert!(stopped, "the forked child outlived close");
    }

    #[tokio::test]
    async fn reads_its_credential_files_again_at_each_launch() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let token = directory.path().join("token");
        let write = |value: &str| {
            std::fs::write(&token, value).unwrap();
            std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        let output = directory.path().join("seen");
        let server = StdioServer {
            command: vec![
                "/bin/sh".into(),
                "-c".into(),
                r#"printf %s "$DB_TOKEN" > "$0.tmp"; mv "$0.tmp" "$0"; exec sleep 60"#.into(),
                output.display().to_string(),
            ],
            env: BTreeMap::new(),
            env_files: BTreeMap::from([(
                "DB_TOKEN".into(),
                super::super::catalog::CredentialFile::new(&token, 4096, false).unwrap(),
            )]),
            cwd: None,
            sandboxed: false,
        };
        for value in ["stdio-file-value-one", "stdio-file-value-two"] {
            write(&format!("{value}\n"));
            let _ = std::fs::remove_file(&output);
            let session = Session::start(&server, None).unwrap();
            // The value this launch read is withheld from Task-visible output.
            assert_eq!(session.secrets, [value]);
            let mut seen = None;
            for _ in 0..200 {
                if let Ok(text) = std::fs::read_to_string(&output) {
                    seen = Some(text);
                    break;
                }
                time::sleep(Duration::from_millis(25)).await;
            }
            assert_eq!(seen.as_deref(), Some(value));
            session.close().await;
        }
        // A file that became shared refuses the launch.
        std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            Session::start(&server, None),
            Err(Failure::Unavailable)
        ));
    }

    #[tokio::test]
    async fn reports_a_server_that_cannot_start() {
        let missing = StdioServer {
            command: vec!["/nonexistent/supertag-missing-mcp-server".into()],
            env: BTreeMap::new(),
            env_files: BTreeMap::new(),
            cwd: None,
            sandboxed: false,
        };
        assert!(matches!(
            Session::start(&missing, None),
            Err(Failure::Unavailable)
        ));
    }
}
