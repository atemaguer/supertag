//! A Session moves to another provider account, a credential profile, and stays on it: the shipped
//! `supertag` Control Plane, Worklet, Workers, and CLI as separate processes, on SQLite and
//! PostgreSQL.
//!
//! Synthetic: the provider, a local HTTP server that keeps each conversation under the account that
//! began it and refuses it to any other (403), and the harness beneath the Worker (the fixture
//! adapter's `--account-fixture`), which runs in the Claude Code lane in place of the Node adapter.
//! Every call to the Control Plane goes through a relay that records the bytes, so the test can
//! check that no credential or credential path crosses it.
#[path = "support/children.rs"]
mod children;
use children::reaped;
#[path = "../../../test-support/executables.rs"]
mod executables;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;

use std::{
    collections::HashMap,
    net::SocketAddr,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use axum::{Json, extract::State, http::StatusCode, routing::post};
use serde_json::{Value, json};
use supertag_protocol::{CRASH_MARKER_ENV, CRASH_POINT_ENV};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    sync::{Barrier, Notify},
    time::{sleep, timeout},
};
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const WAIT: Duration = Duration::from_secs(60);

// Shapeless on purpose: only knowing the value can redact it.
const HOST_KEY: &str = "canary-host-account-0a1b2c";
const BACKUP_KEY: &str = "canary-backup-account-3d4e5f";
const PRIVATE_KEY: &str = "canary-private-account-6a7b8c";
/// A directory name only the profiles file holds, so any path to a credential shows it.
const SECRET_PLACE: &str = "canary-credential-place";

/// The provider: accounts by key, and the account each conversation belongs to.
struct Provider {
    conversations: Mutex<HashMap<String, &'static str>>,
    /// Accounts out of quota.
    exhausted: Mutex<Vec<&'static str>>,
    /// Every turn asked, as its Run and the account it signed in to.
    turns: Mutex<Vec<(String, String)>>,
    together: Barrier,
    held: Notify,
    release: Notify,
}

impl Provider {
    async fn start() -> Result<(Arc<Self>, String)> {
        let provider = Arc::new(Self {
            conversations: Mutex::default(),
            exhausted: Mutex::default(),
            turns: Mutex::default(),
            together: Barrier::new(2),
            held: Notify::new(),
            release: Notify::new(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let router = axum::Router::new()
            .route("/v1/turn", post(turn))
            .with_state(provider.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        Ok((provider, url))
    }

    fn accounts_of(&self, run: &str) -> Vec<String> {
        let turns = self.turns.lock().unwrap();
        turns
            .iter()
            .filter(|(asked, _)| asked == run)
            .map(|(_, account)| account.clone())
            .collect()
    }
}

async fn turn(
    State(provider): State<Arc<Provider>>,
    headers: axum::http::HeaderMap,
    Json(ask): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let refuse = |status| (status, Json(json!({})));
    let key = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    let account = match key {
        HOST_KEY => "host",
        BACKUP_KEY => "backup",
        PRIVATE_KEY => "private",
        _ => return refuse(StatusCode::UNAUTHORIZED),
    };
    let run = ask["run"].as_str().unwrap_or_default().to_owned();
    provider
        .turns
        .lock()
        .unwrap()
        .push((run, account.to_owned()));
    let prompt = ask["prompt"].as_str().unwrap_or_default();
    if prompt.contains("together") {
        provider.together.wait().await;
    }
    if prompt.contains("hold") {
        provider.held.notify_one();
        provider.release.notified().await;
    }
    if provider.exhausted.lock().unwrap().contains(&account) {
        return refuse(StatusCode::TOO_MANY_REQUESTS);
    }
    let mut conversations = provider.conversations.lock().unwrap();
    let conversation = match ask["conversation"].as_str() {
        Some(id) => match conversations.get(id) {
            Some(owner) if *owner == account => id.to_owned(),
            // Another organization's conversation.
            _ => return refuse(StatusCode::FORBIDDEN),
        },
        None => {
            let id = Uuid::new_v4().to_string();
            conversations.insert(id.clone(), account);
            id
        }
    };
    (
        StatusCode::OK,
        Json(json!({"account": account, "conversation": conversation})),
    )
}

/// Everything that crossed a connection to the Control Plane, in both directions.
type Wire = Arc<Mutex<Vec<u8>>>;

/// Relays loopback connections to `target`, recording them.
async fn relay(target: SocketAddr, wire: Wire) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((inbound, _)) = listener.accept().await {
            let wire = wire.clone();
            tokio::spawn(async move {
                let Ok(outbound) = TcpStream::connect(target).await else {
                    return;
                };
                let (from_client, to_client) = inbound.into_split();
                let (from_server, to_server) = outbound.into_split();
                let copy = |mut from: tokio::net::tcp::OwnedReadHalf,
                            mut to: tokio::net::tcp::OwnedWriteHalf| {
                    let wire = wire.clone();
                    async move {
                        let mut buffer = vec![0; 64 * 1024];
                        while let Ok(read @ 1..) = from.read(&mut buffer).await {
                            wire.lock().unwrap().extend_from_slice(&buffer[..read]);
                            if to.write_all(&buffer[..read]).await.is_err() {
                                break;
                            }
                        }
                    }
                };
                tokio::select! {
                    () = copy(from_client, to_server) => {}
                    () = copy(from_server, to_client) => {}
                }
            });
        }
    });
    Ok(url)
}

fn private(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

struct World {
    directory: tempfile::TempDir,
    database: String,
    operator: String,
    host: String,
    provider: Arc<Provider>,
    provider_url: String,
    wire: Wire,
    /// The Control Plane's own address, and the relay every client uses.
    listen: SocketAddr,
    url: String,
    plane: Option<Child>,
    worklet: Option<Child>,
    /// Every CLI output, for the canary check.
    printed: Mutex<Vec<u8>>,
    unsandboxed: bool,
}

impl World {
    async fn start(database: String, unsandboxed: bool) -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let (provider, provider_url) = Provider::start().await?;
        let mut world = Self {
            directory,
            database,
            operator: Uuid::new_v4().to_string(),
            host: supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            provider,
            provider_url,
            wire: Wire::default(),
            listen: "127.0.0.1:0".parse()?,
            url: String::new(),
            plane: None,
            worklet: None,
            printed: Mutex::default(),
            unsandboxed,
        };
        let source = world.path("source");
        std::fs::create_dir(&source)?;
        std::fs::write(source.join("log.txt"), "")?;
        for arguments in [
            &["init", "--quiet"][..],
            &["add", "log.txt"],
            &["commit", "--quiet", "-m", "Initial source"],
        ] {
            git(&source, arguments).await?;
        }
        let place = world.path(SECRET_PLACE);
        std::fs::create_dir(&place)?;
        for (name, key) in [("backup", BACKUP_KEY), ("private", PRIVATE_KEY)] {
            private(&place.join(name), &format!("{key}\n"))?;
        }
        world.offer(&["*"], &["someone-else"])?;
        // The Claude Code lane runs the fixture in place of Node and the packaged adapter.
        executables::write_executable(
            &world.path("runtime.sh"),
            format!(
                "#!/bin/sh\nexec \"$1\" --account-fixture={}\n",
                world.provider_url
            ),
            0o700,
        )?;
        world.start_plane(None).await?;
        world.url = relay(world.listen, world.wire.clone()).await?;
        let base = git(&source, &["rev-parse", "HEAD"]).await?;
        world
            .cli(&[
                "tag",
                "put",
                "lead",
                "--instructions",
                "Do the work",
                "--harness",
                "claude-code",
                "--allow",
                "files:read",
                "--allow",
                "files:write",
                "--workspace",
                "project",
                "--workspace-base",
                &base,
            ])
            .await?;
        Ok(world)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// Writes the operator's profiles file: which Tags `backup` and `private` may serve.
    fn offer(&self, backup: &[&str], private_tags: &[&str]) -> Result<()> {
        let place = self.path(SECRET_PLACE);
        let entry = |variable: &str, name: &str, tags: &[&str]| json!({"variable": variable, "credential-file": place.join(name), "tags": tags});
        private(
            &self.path("profiles.json"),
            &json!({"version": 1, "profiles": {
                "backup": entry("CLAUDE_CODE_OAUTH_TOKEN", "backup", backup),
                "private": entry("ANTHROPIC_API_KEY", "private", private_tags),
            }})
            .to_string(),
        )
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = reaped(Command::new(BINARY));
        command
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.directory.path())
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    fn log(&self, name: &str) -> Result<Stdio> {
        Ok(std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(name))?
            .into())
    }

    async fn start_plane(&mut self, crash: Option<(&str, &Path)>) -> Result<()> {
        let listen = self.listen.to_string();
        let mut command = self.command(&["control-plane", "--listen", &listen]);
        command
            .env("SUPERTAG_DATABASE_URL", &self.database)
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &self.host)
            .stdout(Stdio::piped())
            .stderr(self.log("plane.log")?);
        if let Some((point, marker)) = crash {
            command
                .env(CRASH_POINT_ENV, point)
                .env(CRASH_MARKER_ENV, marker);
        }
        let mut child = command.spawn()?;
        let mut line = String::new();
        let mut stdout = BufReader::new(child.stdout.take().context("no stdout")?);
        timeout(WAIT, stdout.read_line(&mut line)).await??;
        self.listen = line
            .trim()
            .parse()
            .with_context(|| format!("the Control Plane did not bind: {line}"))?;
        self.plane = Some(child);
        Ok(())
    }

    /// Starts the one Worklet, and waits until it offers its profiles.
    async fn start_worklet(&mut self) -> Result<()> {
        let mut command = self.command(&[
            "worklet",
            "--control-plane",
            &self.url,
            "--harness",
            "claude-code",
            "--harness-entrypoint",
            ADAPTER,
            "--concurrency",
            "3",
            "--workspace-id",
            "project",
        ]);
        command
            .arg("--workspace-source")
            .arg(self.path("source"))
            .arg("--harness-runtime")
            .arg(self.path("runtime.sh"))
            .arg("--credential-profiles")
            .arg(self.path("profiles.json"))
            .arg("--state-directory")
            .arg(self.path("host"))
            .env("SUPERTAG_HOST_TOKEN", &self.host)
            .env("ANTHROPIC_API_KEY", HOST_KEY)
            .env("SUPERTAG_TEST_ANTHROPIC_ORIGIN", &self.provider_url)
            .stdout(Stdio::null())
            .stderr(self.log("worklet.log")?);
        if self.unsandboxed {
            command.arg("--allow-unsandboxed-commands");
        }
        self.worklet = Some(command.spawn()?);
        let deadline = Instant::now() + WAIT;
        loop {
            let hosts = self.cli(&["get", "hosts"]).await?;
            let host = &hosts["hosts"][0];
            if host["harnesses"][0]["credential_profiles"] == json!(["backup", "private"])
                && matches!(host["phase"].as_str(), Some("ready" | "HOST_PHASE_READY"))
            {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "the Worklet is not ready: {hosts}"
            );
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn kill(child: &mut Option<Child>) -> Result<()> {
        if let Some(mut child) = child.take() {
            child.kill().await?;
        }
        Ok(())
    }

    async fn output(&self, args: &[&str], token: &str) -> Result<std::process::Output> {
        let mut command = self.command(&[args[0], "--gateway", &self.url]);
        command
            .args(&args[1..])
            .env("SUPERTAG_OPERATOR_TOKEN", token);
        let output = timeout(WAIT, command.output()).await??;
        let mut printed = self.printed.lock().unwrap();
        printed.extend_from_slice(&output.stdout);
        printed.extend_from_slice(&output.stderr);
        Ok(output)
    }

    async fn cli(&self, args: &[&str]) -> Result<Value> {
        let output = self.output(args, &self.operator).await?;
        ensure!(
            output.status.success(),
            "supertag {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    /// Why the CLI refused.
    async fn refused(&self, args: &[&str]) -> Result<String> {
        let output = self.output(args, &self.operator).await?;
        ensure!(
            !output.status.success(),
            "supertag {args:?} was not refused"
        );
        ensure!(output.stdout.is_empty(), "a refusal prints no receipt");
        Ok(String::from_utf8(output.stderr)?)
    }

    async fn submit(&self, session: &str, prompt: &str) -> Result<String> {
        let run = self
            .cli(&[
                "run",
                "submit",
                "--tag",
                "lead",
                "--session",
                session,
                prompt,
            ])
            .await?;
        Ok(run["run_id"].as_str().context("no Run")?.to_owned())
    }

    /// The ended Run, and its harness's report when it succeeded.
    async fn ended(&self, run: &str) -> Result<(Value, Value)> {
        let deadline = Instant::now() + WAIT;
        loop {
            let value = self.cli(&["get", "run", run]).await?;
            match value["state"].as_str() {
                Some("RUN_STATE_SUCCEEDED") => {
                    let report = serde_json::from_str(value["result"].as_str().unwrap_or(""))?;
                    return Ok((value, report));
                }
                Some("RUN_STATE_FAILED") => return Ok((value, Value::Null)),
                state => ensure!(
                    Instant::now() < deadline,
                    "Run {run} is still {state:?}: {value}"
                ),
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn turn(&self, session: &str, prompt: &str) -> Result<(String, Value, Value)> {
        let run = self.submit(session, prompt).await?;
        let (value, report) = self.ended(&run).await?;
        Ok((run, value, report))
    }

    async fn route(&self, operation: &str, expected: &str, profile: &str) -> Result<Value> {
        self.cli(&route(operation, expected, profile)).await
    }
}

fn route<'a>(operation: &'a str, expected: &'a str, profile: &'a str) -> [&'a str; 13] {
    [
        "session",
        "route",
        "start",
        "--operation-id",
        operation,
        "--session",
        "feature",
        "--expected-run",
        expected,
        "--profile",
        profile,
        "--new-conversation",
        "Continue the work",
    ]
}

async fn git(directory: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("/usr/bin/git")
        .args(args)
        .current_dir(directory)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", directory)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.test")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.test")
        .output()
        .await?;
    ensure!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

/// Every file beneath `directory`, but not the operator's own credential files.
fn files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                if path.file_name().is_some_and(|name| name != SECRET_PLACE) {
                    files(&path, found);
                }
            }
            Ok(kind) if kind.is_file() => found.push(path),
            _ => {}
        }
    }
}

fn holds(bytes: &[u8], canary: &str) -> bool {
    bytes
        .windows(canary.len())
        .any(|window| window == canary.as_bytes())
}

/// No credential, and no path to one, in what crossed to the Control Plane, what it stores, what
/// either service logged, what the CLI printed, or what the Worker Host kept.
fn no_canaries(world: &World) -> Result<()> {
    let mut places = vec![
        ("the wire".to_owned(), world.wire.lock().unwrap().clone()),
        (
            "CLI output".to_owned(),
            world.printed.lock().unwrap().clone(),
        ),
    ];
    let mut found = Vec::new();
    files(world.directory.path(), &mut found);
    if let Some(database) = world
        .database
        .strip_prefix("sqlite://")
        .and_then(|url| url.split('?').next())
    {
        let store = Path::new(database).parent().context("no store directory")?;
        files(store, &mut found);
        ensure!(found.iter().any(|path| path == Path::new(database)));
    }
    for path in found {
        // The operator's own file names the credential files; nothing else may.
        if path.file_name().is_some_and(|name| name == "profiles.json") {
            continue;
        }
        // A Worker killed in mid-turn leaves its harness's own records, which are redacted only
        // when they are stored: they stay in an owner-only directory of the Worker Host's state.
        if let Some(raw) = path.parent().filter(|raw| {
            raw.ends_with("raw")
                && raw
                    .ancestors()
                    .nth(2)
                    .is_some_and(|traces| traces.ends_with("traces"))
        }) {
            let attempt = raw.parent().context("no Attempt directory")?;
            let mode = std::fs::metadata(attempt)?.permissions().mode();
            ensure!(mode & 0o077 == 0, "{} is not private", attempt.display());
            continue;
        }
        places.push((path.display().to_string(), std::fs::read(&path)?));
    }
    ensure!(places[0].1.len() > 10_000, "the relay recorded the calls");
    ensure!(holds(&places[0].1, "backup"), "the profile's name crossed");
    for (place, bytes) in &places {
        for canary in [HOST_KEY, BACKUP_KEY, PRIVATE_KEY, SECRET_PLACE] {
            ensure!(!holds(bytes, canary), "{canary} is in {place}");
        }
    }
    Ok(())
}

database_tests! {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    a_session_moves_to_another_account_and_stays_there;
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    an_unsandboxed_lane_keeps_the_profiles_key_in_the_worker;
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    crashes_around_the_commit_start_at_most_once;
}

async fn a_session_moves_to_another_account_and_stays_there(database: String) -> Result<()> {
    let mut world = World::start(database, false).await?;
    world.start_worklet().await?;

    // Two turns on the host's own account: one conversation, resumed as ever.
    let (first, run, one) = world.turn("feature", "Begin").await?;
    assert_eq!(run["credential_profile"], Value::Null);
    assert_eq!(one["account"], "host", "{one}");
    assert_eq!(one["variable"], "ANTHROPIC_API_KEY");
    assert_eq!(one["profile"], Value::Null);
    assert_eq!(one["memory"], json!([]));
    let (second, _, two) = world.turn("feature", "Go on").await?;
    assert_eq!(two["resumed"], one["conversation"], "{two}");
    assert_eq!(two["workspace"], json!([first]));
    assert_eq!(two["memory"], json!([first]));

    // The account runs out. The turn fails, and nothing about it is uncertain.
    world.provider.exhausted.lock().unwrap().push("host");
    let (failed, run, _) = world.turn("feature", "Finish it").await?;
    assert_eq!(
        run["result"], "provider answered 429 to [REDACTED]",
        "{run}"
    );

    // A route needs its explicit authorization, an offered profile, and the latest Run.
    let mut unauthorized = route("move-1", &failed, "backup").to_vec();
    unauthorized.retain(|arg| *arg != "--new-conversation");
    assert!(
        world
            .refused(&unauthorized)
            .await?
            .contains("--new-conversation")
    );
    for (arguments, reason) in [
        (
            route("move-1", &second, "backup"),
            "no longer the Session's latest",
        ),
        (
            route("move-1", &failed, "nobody"),
            "offers credential profile nobody",
        ),
    ] {
        let refused = world.refused(&arguments).await?;
        assert!(refused.contains(reason), "{refused}");
    }
    for arguments in [
        &route("move-1", &failed, "backup")[..],
        &["session", "route", "get", "move-1", "--fence"],
    ] {
        // A Worker Host's credential is not an operator's.
        let output = world.output(arguments, &world.host).await?;
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("not allowed"),
            "{output:?}"
        );
    }
    let unknown = world.cli(&["session", "route", "get", "move-1"]).await?;
    assert_eq!(
        unknown,
        json!({"operation_id": "move-1", "known": "unknown", "receipt": null})
    );

    // The route: the same Session and Workspace, a new conversation on the other account.
    let receipt = world.route("move-1", &failed, "backup").await?;
    assert_eq!(receipt["operation_id"], "move-1");
    assert_eq!(receipt["session_id"], "feature");
    assert_eq!(receipt["profile"], "backup");
    assert_eq!(receipt["conversation"], "fresh");
    assert_eq!(receipt["expected_run_id"], failed);
    assert!(receipt["not_carried"][0].is_string() && receipt["carried"][0].is_string());
    let moved = receipt["run_id"].as_str().context("no Run")?.to_owned();
    let (run, report) = world.ended(&moved).await?;
    assert_eq!(run["session_id"], "feature");
    assert_eq!(run["credential_profile"], "backup");
    assert_eq!(report["account"], "backup", "{report}");
    assert_eq!(report["variable"], "CLAUDE_CODE_OAUTH_TOKEN");
    assert_eq!(report["profile"], "backup");
    assert_eq!(report["said"], "I signed in with [REDACTED]");
    assert_eq!(report["resumed"], Value::Null);
    assert_ne!(report["conversation"], one["conversation"]);
    assert_eq!(
        report["workspace"],
        json!([first, second]),
        "the Workspace is kept"
    );
    assert_eq!(report["memory"], Value::Null, "native memory is not shared");
    assert_eq!(report["recap"], json!([first, second, failed]));

    // The next turn stays on the account and resumes its conversation.
    let (_, _, next) = world.turn("feature", "And then").await?;
    assert_eq!(next["account"], "backup");
    assert_eq!(next["resumed"], report["conversation"], "{next}");
    // The other account's conversation is refused, as Claude refuses it across organizations.
    let old = one["conversation"].as_str().context("no conversation")?;
    let (refused, run, _) = world.turn("feature", &format!("resume {old}")).await?;
    assert_eq!(
        run["result"], "provider answered 403 to [REDACTED]",
        "{run}"
    );
    assert_eq!(world.provider.accounts_of(&refused), ["backup"]);

    // A repeat returns the same receipt; another request with the ID is refused.
    assert_eq!(world.route("move-1", &failed, "backup").await?, receipt);
    let mut changed = route("move-1", &failed, "backup");
    changed[12] = "Something else";
    let conflict = world.refused(&changed).await?;
    assert!(conflict.contains("different Session route"), "{conflict}");
    let started = world.cli(&["session", "route", "get", "move-1"]).await?;
    assert_eq!(started["known"], "started");
    assert_eq!(started["receipt"], receipt);
    // An absence is final: a Start that arrives after it is refused.
    let absent = world
        .cli(&["session", "route", "get", "never", "--fence"])
        .await?;
    assert_eq!(
        absent,
        json!({"operation_id": "never", "known": "absent", "receipt": null})
    );
    let late = world.refused(&route("never", &refused, "backup")).await?;
    assert!(late.contains("retired"), "{late}");

    // Two Sessions at once on the one Worklet, each on its own account: the provider answers
    // neither until it has both.
    world.provider.exhausted.lock().unwrap().clear();
    let (here, there) = tokio::try_join!(
        world.turn("feature", "together"),
        world.turn("another", "together")
    )?;
    assert_eq!(here.2["account"], "backup", "{}", here.2);
    assert_eq!(there.2["account"], "host", "{}", there.2);
    assert_eq!(there.2["variable"], "ANTHROPIC_API_KEY");

    // Both services restart. The binding, the conversation, and the receipt are still there.
    World::kill(&mut world.worklet).await?;
    World::kill(&mut world.plane).await?;
    world.start_plane(None).await?;
    world.start_worklet().await?;
    let (latest, _, after) = world.turn("feature", "After the restart").await?;
    assert_eq!(after["account"], "backup");
    assert_eq!(after["resumed"], here.2["conversation"], "{after}");
    assert_eq!(world.route("move-1", &failed, "backup").await?, receipt);

    // The Worklet dies while the Session's Attempt runs. Its next start recovers the Attempt, and
    // the Run runs again on the same account.
    let held = world.submit("feature", "hold").await?;
    timeout(WAIT, world.provider.held.notified()).await?;
    World::kill(&mut world.worklet).await?;
    world.start_worklet().await?;
    timeout(WAIT, world.provider.held.notified()).await?;
    world.provider.release.notify_one();
    world.provider.release.notify_waiters();
    let (_, recovered) = world.ended(&held).await?;
    assert_eq!(recovered["account"], "backup", "{recovered}");
    assert_eq!(recovered["resumed"], after["conversation"]);
    assert_eq!(world.provider.accounts_of(&held), ["backup", "backup"]);
    ensure!(latest != held);

    // A profile the host may not give this Tag, or cannot read, ends the Attempt before its
    // harness starts, on no account at all.
    let receipt = world.route("move-2", &held, "private").await?;
    let denied = receipt["run_id"].as_str().context("no Run")?.to_owned();
    let (run, _) = world.ended(&denied).await?;
    assert!(
        run["result"]
            .as_str()
            .is_some_and(|result| result.contains("not authorized for this Tag")),
        "{run}"
    );
    assert!(world.provider.accounts_of(&denied).is_empty());
    // The Session moves back to an account it may use: recovery from a failed route.
    let receipt = world.route("move-3", &denied, "backup").await?;
    let (_, back) = world
        .ended(receipt["run_id"].as_str().context("no Run")?)
        .await?;
    assert_eq!(back["account"], "backup");
    assert_eq!(back["resumed"], Value::Null);
    let credential = world.path(SECRET_PLACE).join("backup");
    std::fs::set_permissions(&credential, std::fs::Permissions::from_mode(0o644))?;
    let (broken, run, _) = world.turn("feature", "With an exposed credential").await?;
    assert!(
        run["result"]
            .as_str()
            .is_some_and(|result| result.contains("misconfigured")),
        "{run}"
    );
    assert!(world.provider.accounts_of(&broken).is_empty());
    std::fs::set_permissions(&credential, std::fs::Permissions::from_mode(0o600))?;
    let (_, _, repaired) = world.turn("feature", "Repaired").await?;
    assert_eq!(repaired["account"], "backup");
    // The Tag's other Session never left the host's account, or its native memory.
    let (_, _, other) = world.turn("another", "Still here").await?;
    assert_eq!(other["account"], "host");
    assert_eq!(other["resumed"], there.2["conversation"]);

    // Each route and fence is audited, by the operator who made it; a plain query is not.
    let audit = world.output(&["audit"], &world.operator).await?;
    let audit = String::from_utf8(audit.stdout)?;
    for entry in [
        "session.route",
        "Session/feature",
        "session-route.fence",
        "SessionRoute/never",
    ] {
        assert!(audit.contains(entry), "{entry}: {audit}");
    }
    // The harness repeated the profile's key wherever it could; the Worker hid it each time.
    let trace = world
        .output(&["run", "trace", &moved, "--raw"], &world.operator)
        .await?;
    let trace = String::from_utf8(trace.stdout)?;
    assert!(trace.contains("signed in with [REDACTED]"), "{trace}");
    World::kill(&mut world.worklet).await?;
    World::kill(&mut world.plane).await?;
    no_canaries(&world)
}

/// Behind the provider proxy, the harness holds a placeholder for the profile's key, and the proxy
/// puts that key, not the host's, on what it sends.
async fn an_unsandboxed_lane_keeps_the_profiles_key_in_the_worker(database: String) -> Result<()> {
    let mut world = World::start(database, true).await?;
    world.start_worklet().await?;
    let (first, _, one) = world.turn("feature", "Begin").await?;
    assert_eq!(
        (&one["account"], &one["placeholder"]),
        (&json!("host"), &json!(true))
    );
    let receipt = world.route("move", &first, "backup").await?;
    let (_, report) = world
        .ended(receipt["run_id"].as_str().context("no Run")?)
        .await?;
    assert_eq!(
        (&report["account"], &report["placeholder"]),
        (&json!("backup"), &json!(true)),
        "{report}"
    );
    World::kill(&mut world.worklet).await?;
    World::kill(&mut world.plane).await?;
    no_canaries(&world)
}

/// The Control Plane dies just before a route commits, and just after. Before: nothing started, and
/// a fence keeps it so. After: the query finds the receipt, and a repeat starts nothing more.
async fn crashes_around_the_commit_start_at_most_once(database: String) -> Result<()> {
    let mut world = World::start(database, false).await?;
    world.start_worklet().await?;
    let (mut latest, _, _) = world.turn("feature", "Begin").await?;
    for (point, known) in [("before-commit", "absent"), ("committed", "started")] {
        let marker = world.path(point);
        World::kill(&mut world.plane).await?;
        world
            .start_plane(Some((
                &format!("control-plane.session-route.{point}"),
                &marker,
            )))
            .await?;
        // The Worklet's presence is current again once it reports to the new process.
        let deadline = Instant::now() + WAIT;
        while !marker.exists() {
            ensure!(Instant::now() < deadline, "the crash point was not reached");
            let output = world
                .output(&route(point, &latest, "backup"), &world.operator)
                .await?;
            if output.status.success() {
                bail!("the crashed Control Plane answered");
            }
            sleep(Duration::from_millis(100)).await;
        }
        World::kill(&mut world.plane).await?;
        world.start_plane(None).await?;
        let observed = world
            .cli(&["session", "route", "get", point, "--fence"])
            .await?;
        assert_eq!(observed["known"], known, "{observed}");
        let runs = world
            .cli(&["get", "runs", "--tag", "lead", "--session", "feature"])
            .await?;
        let count = runs["runs"].as_array().map_or(0, Vec::len);
        if known == "absent" {
            assert_eq!(count, 1, "{runs}");
            let late = world.refused(&route(point, &latest, "backup")).await?;
            assert!(late.contains("retired"), "{late}");
        } else {
            assert_eq!(count, 2, "{runs}");
            let receipt = &observed["receipt"];
            assert_eq!(
                &world.route(point, &latest, "backup").await?,
                receipt,
                "a repeat after the lost answer"
            );
            latest = receipt["run_id"].as_str().context("no Run")?.to_owned();
            let (_, report) = world.ended(&latest).await?;
            assert_eq!(report["account"], "backup");
        }
    }
    World::kill(&mut world.worklet).await?;
    World::kill(&mut world.plane).await?;
    no_canaries(&world)
}
