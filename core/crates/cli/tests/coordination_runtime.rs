//! Coordination and safety features through separate Control Plane, Gateway, and Worker Host
//! processes: Project overlap warnings, Worker-managed effect receipts, and a Slack message
//! that selects an authorized GitHub Workspace.
#[path = "support/children.rs"]
mod children;
use children::reaped;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
/// Bounds one test wait for a service, a command, or a Run. Only the test waits this long; the
/// product's own deadlines are unchanged. Parallel cases on a loaded machine have stretched a
/// service's startup past 30 seconds.
const WAIT: Duration = Duration::from_secs(90);

struct Credentials {
    gateway: String,
    operator: String,
    host: String,
}

impl Credentials {
    fn new() -> Self {
        Self {
            gateway: supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            operator: Uuid::new_v4().to_string(),
            host: supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = reaped(Command::new(BINARY));
        command
            .args(args)
            .env_clear()
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &self.gateway)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &self.gateway)
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator)
            .env("SUPERTAG_HOST_TOKEN", &self.host)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &self.host)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    fn worker(&self, public: &str, state: &Path, source: Option<&Path>, modes: &[&str]) -> Command {
        let mut command = self.command(&[
            "worklet",
            "--control-plane",
            public,
            "--adapter",
            ADAPTER,
            "--once",
        ]);
        for mode in modes {
            command.arg(format!("--adapter-arg={mode}"));
        }
        command.arg("--state-directory").arg(state);
        if let Some(source) = source {
            command
                .args(["--workspace-id", "project", "--workspace-source"])
                .arg(source);
        }
        command
    }
}

/// A Control Plane with optional extra arguments.
struct Services {
    plane: Child,
    public: String,
}

impl Services {
    async fn start(
        credentials: &Credentials,
        database: &str,
        plane: impl Fn(&mut Command),
    ) -> Result<Self> {
        let mut command = credentials.command(&["control-plane"]);
        command.env("SUPERTAG_DATABASE_URL", database);
        plane(&mut command);
        let (plane, mut public) = service(command, 1).await?;
        Ok(Self {
            plane,
            public: public.remove(0),
        })
    }

    fn cli(&self, credentials: &Credentials, args: &[&str]) -> Command {
        let mut command = credentials.command(&[args[0], "--gateway", &self.public]);
        command.args(&args[1..]);
        command
    }

    async fn stop(mut self) -> Result<()> {
        self.plane.kill().await?;
        Ok(())
    }
}

async fn service(mut command: Command, lines: usize) -> Result<(Child, Vec<String>)> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut stdout = BufReader::new(child.stdout.take().context("service stdout missing")?);
    let mut endpoints = Vec::new();
    for _ in 0..lines {
        let mut line = String::new();
        timeout(WAIT, stdout.read_line(&mut line))
            .await
            .context("service startup timed out")??;
        let address: SocketAddr = line.trim().parse().context("service endpoint missing")?;
        ensure!(address.ip().is_loopback() && address.port() != 0);
        endpoints.push(format!("http://{address}"));
    }
    Ok((child, endpoints))
}

async fn output(mut command: Command) -> Result<std::process::Output> {
    Ok(timeout(WAIT, command.output())
        .await
        .context("command timed out")??)
}

async fn success(command: Command) -> Result<std::process::Output> {
    let output = output(command).await?;
    ensure!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output)
}

async fn json(command: Command) -> Result<Value> {
    Ok(serde_json::from_slice(&success(command).await?.stdout)?)
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value[name]
        .as_str()
        .with_context(|| format!("missing {name}: {value}"))
}

async fn git(source: &Path, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new("/usr/bin/git");
    command
        .arg("-C")
        .arg(source)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid");
    Ok(String::from_utf8(success(command).await?.stdout)?
        .trim()
        .into())
}

async fn repository(root: &Path) -> Result<(PathBuf, String)> {
    let source = root.join("source");
    std::fs::create_dir(&source)?;
    git(&source, &["init", "--quiet"]).await?;
    std::fs::write(source.join("workspace.txt"), "base\n")?;
    git(&source, &["add", "workspace.txt"]).await?;
    git(&source, &["commit", "--quiet", "-m", "Initial source"]).await?;
    let base = git(&source, &["rev-parse", "HEAD"]).await?;
    Ok((source, base))
}

database_tests! {
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    overlapping_work_sessions_warn_their_project_once;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    worker_managed_effects_replay_and_stay_in_doubt_across_restart;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    an_owner_report_finishes_its_project_through_the_worker_host;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_tag_schedules_a_follow_up_that_the_sweep_fires;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    self_service_subscriptions;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    portable_tag_context;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    delegated_tag_context;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    work_session_limits_show_and_an_operator_closes_one;
}

/// A Tag's `max_work_sessions` is set with `tag put`, Tag and Work Session reads count its open
/// Work Sessions, and `session close` closes one so it stops counting.
async fn work_session_limits_show_and_an_operator_closes_one(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |_| {}).await?;
    let cli = |args: &[&str]| services.cli(&credentials, args);
    let tag = json(cli(&[
        "tag",
        "put",
        "lead",
        "--instructions",
        "Plan and delegate",
        "--allow",
        "files:read",
        "--max-work-sessions",
        "3",
    ]))
    .await?;
    ensure!(tag["max_work_sessions"] == 3, "{tag}");
    let refused = output(cli(&[
        "tag",
        "put",
        "lead",
        "--instructions",
        "Plan and delegate",
        "--max-work-sessions",
        "1025",
    ]))
    .await?;
    ensure!(!refused.status.success(), "1,025 is above the limit");
    json(cli(&[
        "run",
        "submit",
        "--tag",
        "lead",
        "--session",
        "plan",
        "Split the work",
    ]))
    .await?;
    success(credentials.worker(
        &public(&services),
        &root.join("host"),
        None,
        &["--start-work-session"],
    ))
    .await?;
    let listed = json(cli(&[
        "get",
        "sessions",
        "--parent-tag",
        "lead",
        "--parent-session",
        "plan",
    ]))
    .await?;
    ensure!(
        listed["open_work_sessions"] == 1 && listed["max_work_sessions"] == 3,
        "{listed}"
    );
    let id = field(&listed["work_sessions"][0], "work_session_id")?.to_owned();
    let read = json(cli(&["get", "tag", "lead"])).await?;
    ensure!(
        read["max_work_sessions"] == 3 && read["open_work_sessions"] == 1,
        "{read}"
    );
    let closed = json(cli(&["session", "close", &id])).await?;
    ensure!(
        closed["close_reason"] == "WORK_SESSION_CLOSE_REASON_OPERATOR"
            && closed["closed_at_ms"].is_i64(),
        "{closed}"
    );
    let listed = json(cli(&[
        "get",
        "sessions",
        "--parent-tag",
        "lead",
        "--parent-session",
        "plan",
    ]))
    .await?;
    ensure!(listed["open_work_sessions"] == 0, "{listed}");
    services.stop().await
}

/// A built-in harness's `schedule` call reaches the Control Plane through the Worker Host and
/// takes effect when its turn succeeds. When the Control Plane's clock passes the time, the
/// maintenance sweep queues the Tag's next turn in the same Session, and a Worker Host runs it;
/// that turn may stay quiet, and a person's may not. The operator commands create, pause,
/// resume, read, and delete a Schedule.
async fn a_tag_schedules_a_follow_up_that_the_sweep_fires(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let offset = root.join("clock-offset");
    std::fs::write(&offset, "0")?;
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |plane| {
        plane
            .env("SUPERTAG_TEST_CLOCK_OFFSET_FILE", &offset)
            .env("SUPERTAG_TIME_ZONE", "UTC");
    })
    .await?;
    let cli = |args: &[&str]| services.cli(&credentials, args);
    json(cli(&[
        "tag",
        "put",
        "lead",
        "--instructions",
        "Release engineering",
        "--allow",
        "files:read",
        "--allow",
        "schedule:create",
    ]))
    .await?;
    let submitted = json(cli(&[
        "run",
        "submit",
        "--tag",
        "lead",
        "--session",
        "ops",
        "Check PR 412 again in two hours",
    ]))
    .await?;
    success(credentials.worker(
        &public(&services),
        &root.join("first"),
        None,
        &["--schedule=2h", "--stay-quiet"],
    ))
    .await?;
    let first = json(cli(&["get", "run", field(&submitted, "run_id")?])).await?;
    // A person's message is always answered, even when the harness asks to stay quiet.
    ensure!(
        first["state"] == "RUN_STATE_SUCCEEDED" && first["quiet"] == false,
        "{first}"
    );
    let listed = json(cli(&["get", "schedules", "--tag", "lead"])).await?;
    let schedules = listed["schedules"].as_array().context("schedules")?;
    ensure!(schedules.len() == 1, "{listed}");
    let schedule = &schedules[0];
    let id = field(schedule, "schedule_id")?.to_owned();
    ensure!(
        field(&first, "result")?.contains(&id),
        "the tool result names the Schedule: {first}"
    );
    ensure!(
        schedule["state"] == "SCHEDULE_STATE_ACTIVE"
            && schedule["session_id"] == "ops"
            && schedule["created_by"] == "tag:lead"
            && schedule["note"] == "Check PR 412",
        "{schedule}"
    );

    // Two hours and a minute later, the sweep queues the follow-up.
    std::fs::write(&offset, (2 * 3_600_000 + 60_000).to_string())?;
    let fired = timeout(WAIT, async {
        loop {
            let read = json(cli(&["get", "schedule", &id])).await?;
            if read["state"] == "SCHEDULE_STATE_DONE" {
                return Ok::<_, anyhow::Error>(read);
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .context("the Schedule did not fire")??;
    ensure!(fired["fire_count"] == 1, "{fired}");
    let woken = field(&fired, "last_run_id")?.to_owned();
    success(credentials.worker(
        &public(&services),
        &root.join("second"),
        None,
        &["--schedule=2h", "--stay-quiet"],
    ))
    .await?;
    let woken = json(cli(&["get", "run", &woken])).await?;
    ensure!(
        woken["state"] == "RUN_STATE_SUCCEEDED"
            // No person waits on a Schedule's turn, so it may finish quietly.
            && woken["quiet"] == true
            && woken["session_id"] == "ops"
            // The fixture's result repeats the prompt it ran.
            && field(&woken, "result")?.contains("Scheduled wake-up.")
            && field(&woken, "result")?.contains("\"Check PR 412\""),
        "{woken}"
    );
    // The woken turn did not schedule again.
    let listed = json(cli(&["get", "schedules", "--tag", "lead"])).await?;
    ensure!(listed["schedules"] == json!([]), "{listed}");

    // An operator's Schedule, paused, resumed, read, and deleted.
    let created = json(cli(&[
        "schedule",
        "create",
        "--tag",
        "lead",
        "--every",
        "0 9 * * MON",
        "--time-zone",
        "Europe/Berlin",
        "Summarize open work",
    ]))
    .await?;
    let id = field(&created, "schedule_id")?.to_owned();
    ensure!(
        created["every"] == json!({"cron": "0 9 * * MON", "time_zone": "Europe/Berlin"})
            && created["created_by"] == "operator:local"
            && created["audience"] == "operator:local",
        "{created}"
    );
    let paused = json(cli(&["schedule", "pause", &id])).await?;
    ensure!(paused["state"] == "SCHEDULE_STATE_PAUSED", "{paused}");
    let resumed = json(cli(&["schedule", "resume", &id])).await?;
    ensure!(resumed["state"] == "SCHEDULE_STATE_ACTIVE", "{resumed}");
    let described = success(cli(&["describe", "schedule", &id])).await?;
    ensure!(
        String::from_utf8_lossy(&described.stdout).contains("Summarize open work"),
        "{}",
        String::from_utf8_lossy(&described.stdout)
    );
    let dry_run = success(cli(&["delete", "schedule", &id, "--dry-run"])).await?;
    ensure!(
        String::from_utf8_lossy(&dry_run.stdout).trim() == format!("delete Schedule/{id}"),
        "{}",
        String::from_utf8_lossy(&dry_run.stdout)
    );
    let deleted = json(cli(&["delete", "schedule", &id])).await?;
    ensure!(deleted["state"] == "SCHEDULE_STATE_CANCELLED", "{deleted}");
    let all = json(cli(&["get", "schedules", "--all"])).await?;
    ensure!(
        all["schedules"].as_array().map_or(0, Vec::len) == 2,
        "{all}"
    );
    let refused = output(cli(&[
        "schedule",
        "create",
        "--tag",
        "lead",
        "--every",
        "*/5 * * * *",
        "Too often",
    ]))
    .await?;
    ensure!(
        !refused.status.success()
            && String::from_utf8_lossy(&refused.stderr).contains("at least one hour"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    services.stop().await
}

/// A built-in harness's `report_project` call reaches the Control Plane through the
/// Worker Host: the reported status finishes the Project with the turn's result as its
/// summary, and a turn that reports nothing leaves it working.
async fn an_owner_report_finishes_its_project_through_the_worker_host(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |_| {}).await?;
    let cli = |args: &[&str]| services.cli(&credentials, args);
    json(cli(&[
        "tag",
        "put",
        "owner",
        "--instructions",
        "Release engineering",
        "--allow",
        "files:read",
    ]))
    .await?;
    for (project, status, expected) in [
        (
            "reviewed",
            "ready_for_review",
            "PROJECT_STATUS_READY_FOR_REVIEW",
        ),
        ("shipped", "completed", "PROJECT_STATUS_COMPLETED"),
    ] {
        json(cli(&[
            "project",
            "create",
            project,
            "--owner",
            "owner",
            "Ship the release notes",
        ]))
        .await?;
        success(credentials.worker(
            &public(&services),
            &root.join(project),
            None,
            &[&format!("--report-project={status}")],
        ))
        .await?;
        let read = json(cli(&["get", "project", project])).await?;
        ensure!(
            read["status"] == expected,
            "{project} did not finish: {read}"
        );
        ensure!(
            read["completion_summary"]
                .as_str()
                .is_some_and(|summary| summary.contains("Ship the release notes")),
            "{project} summary is not the turn's result: {read}"
        );
    }
    // A turn outside any Project may not report one; the fixture sends progress.
    json(cli(&[
        "run",
        "submit",
        "--tag",
        "owner",
        "--session",
        "plain",
        "Say hello",
    ]))
    .await?;
    success(credentials.worker(
        &public(&services),
        &root.join("plain"),
        None,
        &["--report-project=completed"],
    ))
    .await?;
    services.stop().await
}

/// TypeScript parity: `packages/control-plane/overlap-warnings.test.ts` and
/// `tests/worker-host-changed-paths.test.ts`.
async fn overlapping_work_sessions_warn_their_project_once(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let (source, base) = repository(root).await?;
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |_| {}).await?;
    let cli = |args: &[&str]| services.cli(&credentials, args);
    json(cli(&[
        "tag",
        "put",
        "owner",
        "--instructions",
        "Coordinate the release",
        "--allow",
        "files:read",
        "--allow",
        "files:write",
        "--workspace",
        "project",
        "--workspace-base",
        &base,
    ]))
    .await?;
    let project = json(cli(&[
        "project",
        "create",
        "release",
        "--owner",
        "owner",
        "--ongoing",
        "Ship the release notes",
    ]))
    .await?;
    let session = field(&project, "session_id")?.to_owned();
    success(credentials.worker(
        &public(&services),
        &root.join("owner"),
        Some(&source),
        &["--start-parallel-work-sessions"],
    ))
    .await?;
    let work = json(cli(&[
        "get",
        "sessions",
        "--parent-tag",
        "owner",
        "--parent-session",
        &session,
    ]))
    .await?;
    let children: Vec<String> = work["work_sessions"]
        .as_array()
        .context("Work Sessions")?
        .iter()
        .map(|work| field(work, "latest_run_id").map(str::to_owned))
        .collect::<Result<_>>()?;
    ensure!(children.len() == 2, "expected two Work Sessions: {work}");
    // Both children edit the same files of their own checkouts and stay running until released.
    let release = root.join("release");
    let wait = format!("--wait-for-file={}", release.display());
    // Two enrolled Worker Hosts, so both children run at once.
    let key = json(cli(&[
        "auth-key",
        "create",
        "children",
        "--role",
        "host",
        "--reusable",
        "--all-tags",
    ]))
    .await?;
    let key = field(&key, "auth_key")?;
    let mut hosts = Vec::new();
    for name in ["child-one", "child-two"] {
        let mut enroll =
            credentials.command(&["host", "enroll", name, "--control-plane", &services.public]);
        enroll
            .arg("--state-directory")
            .arg(root.join(name))
            .env_remove("SUPERTAG_HOST_TOKEN")
            .env("SUPERTAG_AUTH_KEY", key);
        success(enroll).await?;
        let mut host = credentials.worker(
            &public(&services),
            &root.join(name),
            Some(&source),
            &["--workspace-fixture", &wait],
        );
        host.env_remove("SUPERTAG_HOST_TOKEN")
            .env("SUPERTAG_TEST_CHANGED_PATHS_INTERVAL_MS", "100")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        hosts.push(host.spawn()?);
    }
    let mut db = database::connect(&database).await?;
    let notices = || {
        sqlx::query_scalar::<_, String>(
            "SELECT run_id FROM supertag_v2_project_notices WHERE project_id='release' AND notice_key LIKE 'overlap:%' ORDER BY run_id",
        )
    };
    // The fixture writes workspace.txt, then artifact.bin. A scan between the two writes shares
    // only workspace.txt, so the overlap may be told as one notice or as two, one per newly shared
    // file. Either way each shared file is told exactly once.
    let overlaps = || {
        sqlx::query_scalar::<_, String>(
            "SELECT path FROM supertag_v2_attempt_overlaps WHERE project_id='release' ORDER BY path",
        )
    };
    let waited = timeout(WAIT, async {
        loop {
            if overlaps().fetch_all(&mut db).await? == ["artifact.bin", "workspace.txt"]
                && !notices().fetch_all(&mut db).await?.is_empty()
            {
                return Ok::<_, anyhow::Error>(());
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    match waited {
        Ok(waited) => waited?,
        Err(_) => {
            let mut logs = String::new();
            for mut host in hosts {
                host.start_kill()?;
                let output = host.wait_with_output().await?;
                logs.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            anyhow::bail!("the Project was not told about the overlap: {logs}");
        }
    }
    let told = notices().fetch_all(&mut db).await?;
    // Later scans of the same paths add nothing.
    sleep(Duration::from_millis(800)).await;
    assert_eq!(notices().fetch_all(&mut db).await?, told);
    let mut prompts = Vec::new();
    for notice in &told {
        let run = json(cli(&["get", "run", notice])).await?;
        assert_eq!(run["tag_id"], "owner");
        assert_eq!(run["session_id"], session.as_str());
        let prompt: String =
            sqlx::query_scalar("SELECT prompt FROM supertag_v2_runs WHERE run_id=$1")
                .bind(notice)
                .fetch_one(&mut db)
                .await?;
        prompts.push(prompt);
    }
    // Each notice names the reporting Run first, so the order can differ between notices.
    let told_as = |files: &str, first: &str, second: &str| {
        format!(
            "Runs {first} and {second} of this Project are both changing {files} in Workspace project. Coordinate them before their changes conflict: continue one work Session with what the other changes, or let one finish first."
        )
    };
    let files_told = |prompt: &String| {
        [
            "artifact.bin, workspace.txt",
            "workspace.txt",
            "artifact.bin",
        ]
        .into_iter()
        .find(|files| {
            *prompt == told_as(files, &children[0], &children[1])
                || *prompt == told_as(files, &children[1], &children[0])
        })
    };
    let mut files: Vec<&str> = prompts
        .iter()
        .map(|prompt| files_told(prompt).with_context(|| format!("unexpected notice: {prompt}")))
        .collect::<Result<_>>()?;
    files.sort();
    ensure!(
        files == ["artifact.bin, workspace.txt"] || files == ["artifact.bin", "workspace.txt"],
        "each shared file must be told exactly once: {prompts:?}"
    );
    std::fs::write(&release, "")?;
    for host in hosts {
        let output = timeout(WAIT, host.wait_with_output()).await??;
        ensure!(
            output.status.success(),
            "child host failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for child in &children {
        let run = json(cli(&["get", "run", child])).await?;
        assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    }
    // Finished Attempts are no longer compared: the notices told above stay the only ones.
    assert_eq!(notices().fetch_all(&mut db).await?, told);
    services.stop().await
}

fn public(services: &Services) -> String {
    services.public.clone()
}

/// TypeScript parity: `tests/runtime/tool-adapter.test.ts` and `sdks/python/tests/test_tools.py`.
async fn worker_managed_effects_replay_and_stay_in_doubt_across_restart(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let provider = root.join("provider.log");
    let mode = format!("--effect-fixture={}", provider.display());
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |_| {}).await?;
    json(services.cli(
        &credentials,
        &["tag", "put", "integrator", "--instructions", "File tickets"],
    ))
    .await?;
    let first = json(services.cli(
        &credentials,
        &[
            "run",
            "submit",
            "--tag",
            "integrator",
            "--session",
            "tickets",
            "first",
        ],
    ))
    .await?;
    success(credentials.worker(&services.public, &root.join("host-one"), None, &[&mode])).await?;
    let first = json(services.cli(&credentials, &["get", "run", field(&first, "run_id")?])).await?;
    assert_eq!(first["state"], "RUN_STATE_SUCCEEDED", "{first}");
    assert_eq!(
        first["result"],
        "ticket/1 created {\"ticket\":\"T-1\"}\nticket/1 replayed {\"ticket\":\"T-1\"}\nticket/1 reuse refused\nticket/2 left in doubt"
    );
    // Receipts are durable in the Control Plane, not on the host that made them.
    services.stop().await?;
    let services = Services::start(&credentials, &database, |_| {}).await?;
    let retry = json(services.cli(
        &credentials,
        &[
            "run",
            "submit",
            "--tag",
            "integrator",
            "--session",
            "later",
            "retry",
        ],
    ))
    .await?;
    success(credentials.worker(&services.public, &root.join("host-two"), None, &[&mode])).await?;
    let retry = json(services.cli(&credentials, &["get", "run", field(&retry, "run_id")?])).await?;
    assert_eq!(retry["state"], "RUN_STATE_SUCCEEDED", "{retry}");
    assert_eq!(
        retry["result"],
        "ticket/1 replayed {\"ticket\":\"T-1\"}\nticket/2 in doubt\nticket/2 replayed {\"ticket\":\"T-2\",\"reconciled\":true}\nticket/3 created {\"ticket\":\"T-3\"}"
    );
    // The provider saw each effect exactly once, including the in-doubt one.
    assert_eq!(
        std::fs::read_to_string(&provider)?,
        "ticket/1\nticket/2\nticket/3\n"
    );
    services.stop().await
}

// Real Gateway, Control Plane, Worklet and adapter. The adapter receives no operator token.
async fn self_service_subscriptions(database: String) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |_| {}).await?;
    let (_gateway, addresses) = service(
        credentials.command(&[
            "gateway",
            "--control-plane",
            &services.public,
            "--listen",
            "127.0.0.1:0",
        ]),
        1,
    )
    .await?;
    let cli = |args: &[&str]| {
        let mut cmd = credentials.command(args);
        cmd.args(["--gateway", &addresses[0]]);
        cmd
    };
    let key = root.join("secret");
    std::fs::write(&key, "test-only-signature-key")?;
    let key = key.to_str().unwrap();
    for tag in ["lead", "other"] {
        json(cli(&[
            "tag",
            "put",
            tag,
            "--instructions",
            "Review builds",
            "--allow",
            "schedule:create",
        ]))
        .await?;
    }
    let configure = |rev: &str| {
        cli(&[
            "trigger",
            "configure-source",
            "ci",
            "--event-type",
            "build",
            "--resource",
            "repo:1",
            "--secret-ref",
            key,
            "--revision",
            rev,
        ])
    };
    let mut create = configure("0");
    let schema = root.join("schema.json");
    std::fs::write(
        &schema,
        r#"{"status":{"type":"string","required":true,"enum":["ok","failed","changed"],"example":true},"branch":{"type":"string","example":true},"private":{"type":"string"}}"#,
    )?;
    create
        .args([
            "--tag",
            "lead",
            "--tag",
            "other",
            "--example-tag",
            "lead",
            "--schema",
        ])
        .arg(schema);
    json(create).await?;
    let inspect = || cli(&["trigger", "source", "ci"]);
    let body = root.join("body.json");
    let publish = || cli(&["trigger", "publish", "ci", "--body", body.to_str().unwrap()]);
    let data = |id: &str, status: &str| {
        let branch = if id == "feature" { "feature" } else { "main" };
        json!({"status":status,"branch":branch,"private":"excluded-marker"})
    };
    let event = |id: &str, status: &str| {
        let envelope = json!({"source":"ci","type":"build","resource":"repo:1","id":id,"data":data(id,status)});
        std::fs::write(&body, envelope.to_string())
    };
    let endpoint = format!("{}/event-sources/ci", addresses[0]);
    let bad = reqwest::Client::new()
        .post(endpoint)
        .body("{}")
        .send()
        .await?;
    ensure!(bad.status() == reqwest::StatusCode::UNAUTHORIZED);
    std::fs::write(
        &body,
        r#"{"source":"ci","type":"build","resource":"repo:2","id":"wrong","data":{}}"#,
    )?;
    ensure!(!output(publish()).await?.status.success());
    event("invalid", "unknown")?;
    ensure!(!output(publish()).await?.status.success());
    let subscription = |tag: &str| cli(&["trigger", "subscription", "ci", "--tag", tag]);
    let history = root.join("examples.json");
    let import = |rev: &str| {
        cli(&[
            "trigger",
            "import-examples",
            "ci",
            "--revision",
            rev,
            "--file",
            history.to_str().unwrap(),
        ])
    };
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64
        - 1000;
    let sample =
        |id: &str, status: &str| json!({"id":id,"occurred_at_ms":timestamp,"data":data(id,status)});
    let write = |items: Value| std::fs::write(&history, items.to_string());
    write(json!([
        sample("invalid-batch", "ok"),
        sample("error", "unknown")
    ]))?;
    ensure!(!output(import("1")).await?.status.success());
    write(json!([{"id":"expired","occurred_at_ms":1,"data":{"status":"failed"}}]))?;
    ensure!(!output(import("1")).await?.status.success());
    write(json!([sample("red", "failed")]))?;
    ensure!(!output(import("0")).await?.status.success());
    for _ in 0..2 {
        ensure!(json(import("1")).await?["available"] == 1);
    }
    ensure!(json(inspect()).await?["recent"] == json!([]));
    let failed = json(cli(&[
        "run",
        "submit",
        "--tag",
        "lead",
        "--session",
        "test",
        "Try subscribing",
    ]))
    .await?;
    output(credentials.worker(
        &services.public,
        &root.join("failed"),
        None,
        &["--subscribe=ci", "--compound", "--fail-result=rollback"],
    ))
    .await?;
    let failed = json(cli(&["get", "run", field(&failed, "run_id")?])).await?;
    ensure!(
        failed["state"] == "RUN_STATE_FAILED" && failed["result"] == "rollback",
        "{failed}"
    );
    ensure!(json(inspect()).await?["subscribers"] == serde_json::json!([]));
    ensure!(json(subscription("lead")).await?["history"] == json!([]));
    json(cli(&[
        "project",
        "create",
        "onboard",
        "--owner",
        "lead",
        "Monitor failed builds",
    ]))
    .await?;
    success(credentials.worker(
        &services.public,
        &root.join("lead"),
        None,
        &["--subscribe=ci", "--compound", "--report-project=completed"],
    ))
    .await?;
    let project = json(cli(&["get", "project", "onboard"])).await?;
    ensure!(project["status"] == "PROJECT_STATUS_COMPLETED", "{project}");
    {
        let tag = "other";
        let first = json(cli(&[
            "run",
            "submit",
            "--tag",
            tag,
            "--session",
            "ops",
            "Monitor CI",
        ]))
        .await?;
        success(credentials.worker(
            &services.public,
            &root.join(tag),
            None,
            &["--subscribe=ci", "--compound"],
        ))
        .await?;
        let result = json(cli(&["get", "run", field(&first, "run_id")?])).await?;
        ensure!(result["state"] == "RUN_STATE_SUCCEEDED", "{result}");
    }
    let report = json(inspect()).await?;
    ensure!(
        report["subscribers"] == serde_json::json!(["lead", "other"]),
        "{report}"
    );
    let lead = json(subscription("lead")).await?;
    let active = &lead["active"];
    ensure!(
        active["action"] == "subscribed"
            && active["project_id"] == "onboard"
            && active["run_id"] == project["starting_run_id"]
            && active["revision"] == 1
            && active["filter"] == r#"$.data.status == "failed" && $.data.branch == "main""#
            && active["instructions"] == "Investigate failed checks"
            && active["evidence"]["samples"] == 1
            && active["evidence"]["matched"] == 1
            && active["evidence"]["imported"] == 1
            && lead["history"] == json!([active]),
        "{lead}"
    );
    let other = json(subscription("other")).await?;
    ensure!(
        other["active"]["evidence"].is_null() && other["examples"] == false,
        "{other}"
    );
    // The new attempt tests a different predicate. Neither that preview nor the
    // previous attempt's exact match is evidence for this replacement.
    json(cli(&[
        "run",
        "submit",
        "--tag",
        "lead",
        "--session",
        "ops-update",
        "Update monitoring",
    ]))
    .await?;
    success(credentials.worker(
        &services.public,
        &root.join("update"),
        None,
        &["--subscribe=ci", "--compound", "--preview-other"],
    ))
    .await?;
    let updated = json(subscription("lead")).await?;
    ensure!(
        updated["active"]["action"] == "updated"
            && updated["active"]["evidence"].is_null()
            && updated["history"][1] == *active
            && updated["active"]["project_id"] == "",
        "{updated}"
    );
    let active = &updated["active"];
    write(json!([sample("another", "failed")]))?;
    ensure!(json(import("1")).await?["available"] == 2);
    ensure!(json(inspect()).await?["recent"] == json!([]));
    ensure!(json(subscription("lead")).await? == updated);
    event("feature", "failed")?;
    json(publish()).await?;
    ensure!(json(inspect()).await?["recent"][0]["runs"] == json!([]));
    event("green", "ok")?;
    json(publish()).await?;
    ensure!(json(inspect()).await?["recent"][0]["runs"] == serde_json::json!([]));
    event("red", "failed")?;
    let (a, b) = tokio::try_join!(json(publish()), json(publish()))?;
    ensure!(
        (a["delivery"] == "accepted" && b["delivery"] == "duplicate")
            || (b["delivery"] == "accepted" && a["delivery"] == "duplicate"),
        "{a} {b}"
    );
    let report = json(inspect()).await?;
    let ids = report["recent"][0]["runs"].as_array().context("runs")?;
    ensure!(ids.len() == 2, "{report}");
    let audit = json(subscription("lead")).await?;
    let deliveries = &audit["deliveries"];
    ensure!(
        deliveries.as_array().unwrap().len() == 3
            && deliveries[2]["outcome"] == "filtered"
            && deliveries[0]["event_id"] == "red"
            && deliveries[0]["outcome"] == "queued"
            && ids.contains(&deliveries[0]["run_id"])
            && deliveries[0]["change_position"] == active["position"]
            && deliveries[1]["outcome"] == "filtered"
            && deliveries[1]["event_id"] == "green"
            && audit["active"] == *active,
        "{audit}"
    );
    for i in 0..2 {
        success(credentials.worker(&services.public, &root.join(format!("wake-{i}")), None, &[]))
            .await?;
    }
    for id in ids {
        let result = json(cli(&["get", "run", id.as_str().unwrap()])).await?;
        ensure!(
            result["state"] == "RUN_STATE_SUCCEEDED"
                && field(&result, "result")?.contains("Investigate failed checks")
                && field(&result, "result")?.contains("untrusted data")
                && field(&result, "result")?.contains("red"),
            "{result}"
        );
    }
    event("red", "changed")?;
    ensure!(!output(publish()).await?.status.success());
    json(cli(&[
        "run",
        "submit",
        "--tag",
        "other",
        "--session",
        "ops",
        "Stop monitoring",
    ]))
    .await?;
    success(credentials.worker(
        &services.public,
        &root.join("stop"),
        None,
        &["--subscribe=ci", "--compound", "--unsubscribe"],
    ))
    .await?;
    ensure!(json(inspect()).await?["subscribers"] == serde_json::json!(["lead"]));
    let stopped = json(subscription("other")).await?;
    ensure!(
        stopped["active"].is_null()
            && stopped["history"][0]["action"] == "unsubscribed"
            && stopped["granted"] == true,
        "{stopped}"
    );
    event("queued", "failed")?;
    json(publish()).await?;
    let queued = json(inspect()).await?;
    let pending = queued["recent"][0]["runs"][0]
        .as_str()
        .context("queued Run")?;
    json(configure("1")).await?;
    ensure!(json(cli(&["get", "run", pending])).await?["state"] == "RUN_STATE_CANCELLED");
    let revoked = json(subscription("lead")).await?;
    ensure!(
        revoked["active"].is_null()
            && revoked["granted"] == false
            && revoked["history"][0]["action"] == "revoked"
            && revoked["history"][1] == *active,
        "{revoked}"
    );
    ensure!(!output(import("2")).await?.status.success());
    event("revoked", "failed")?;
    json(publish()).await?;
    ensure!(json(inspect()).await?["recent"][0]["runs"] == serde_json::json!([]));
    services.stop().await
}

async fn portable_tag_context(database: String) -> Result<()> {
    context_flow(database, false).await
}

async fn delegated_tag_context(database: String) -> Result<()> {
    context_flow(database, true).await
}

async fn context_flow(database: String, delegated: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let vault = root.join("volume");
    std::fs::create_dir(&vault)?;
    std::fs::set_permissions(
        &vault,
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
    )?;
    let credentials = Credentials::new();
    let services = Services::start(&credentials, &database, |_| {}).await?;
    let (_gateway, addresses) = service(
        credentials.command(&[
            "gateway",
            "--control-plane",
            &services.public,
            "--listen",
            "127.0.0.1:0",
        ]),
        1,
    )
    .await?;
    let cli = |args: &[&str]| {
        let mut c = credentials.command(args);
        c.args(["--gateway", &addresses[0]]);
        c
    };
    let worker = |name: &str, modes: &[&str]| {
        let mut c = credentials.worker(&services.public, &root.join(name), None, modes);
        c.arg("--volume").arg(format!("vault={}", vault.display()));
        c
    };
    json(cli(&[
        "volume",
        "put",
        "vault",
        "--source",
        &format!("file://{}", vault.display()),
        "--operation-id",
        "vault-test",
    ]))
    .await?;
    json(cli(&[
        "tag",
        "put",
        "other",
        "--volume",
        "vault",
        "--instructions",
        "Watch CI",
        "--allow",
        "schedule:create",
        "--allow",
        "files:read",
    ]))
    .await?;
    let key = root.join("secret");
    std::fs::write(&key, "test-only-signature-key")?;
    json(cli(&[
        "trigger",
        "configure-source",
        "ci",
        "--event-type",
        "build",
        "--resource",
        "repo",
        "--secret-ref",
        key.to_str().unwrap(),
        "--tag",
        "other",
    ]))
    .await?;
    let manage = |args: &[&str]| {
        let mut c = cli(&["tag", "context", "other", "--source", "ci"]);
        c.args(args);
        c
    };
    if delegated {
        for (project, action, child, report, revision) in [
            (
                "restricted",
                "configure",
                "--deny-worker-context",
                "--report-project=completed",
                "0",
            ),
            (
                "shared",
                "configure-workers",
                "--publish-context",
                "--owner-read-context",
                "1",
            ),
        ] {
            let config = json(manage(&[
                "--action",
                action,
                "--project",
                project,
                "--auto-publish",
                "--revision",
                revision,
            ]))
            .await?;
            ensure!(config["work_sessions"] == (project == "shared"));
            json(cli(&[
                "project",
                "create",
                project,
                "--owner",
                "other",
                "Learn the procedure",
            ]))
            .await?;
            success(worker(
                &format!("{project}-parent"),
                &["--start-work-session"],
            ))
            .await?;
            success(worker(&format!("{project}-child"), &[child])).await?;
            let head = json(manage(&[])).await?;
            if project == "restricted" {
                ensure!(head["history"] == serde_json::json!([]), "{head}");
            } else {
                ensure!(
                    head["history"][0]["status"] == "published" && head["revision"] == 3,
                    "{head}"
                );
                let author = json(cli(&["get", "run", field(&head["history"][0], "run")?])).await?;
                ensure!(field(&author, "session_id")?.starts_with("work/"));
            }
            success(worker(
                &format!("{project}-report"),
                &[report, "--report-project=completed"],
            ))
            .await?;
            let finished = json(cli(&["get", "project", project])).await?;
            ensure!(
                finished["status"] == "PROJECT_STATUS_COMPLETED",
                "{finished}"
            );
        }
        return services.stop().await;
    }
    json(manage(&["--action", "configure", "--project", "onboard"])).await?;
    json(cli(&[
        "project",
        "create",
        "onboard",
        "--owner",
        "other",
        "Learn the procedure",
    ]))
    .await?;
    success(worker(
        "author",
        &[
            "--publish-context",
            "--subscribe=ci",
            "--report-project=completed",
        ],
    ))
    .await?;
    let pending = json(manage(&[])).await?;
    ensure!(
        pending["history"][0]["status"] == "pending" && pending["digest"] == "",
        "{pending}"
    );
    let candidate = field(&pending["history"][0], "candidate")?;
    let review = json(manage(&[
        "--candidate",
        candidate,
        "--read-from",
        vault.to_str().unwrap(),
    ]))
    .await?;
    ensure!(review["files"]["CONTEXT.md"] == "Night Ferry owns CI");
    let approve = || {
        manage(&[
            "--action",
            "approve",
            "--revision",
            "1",
            "--candidate",
            candidate,
        ])
    };
    let active = json(approve()).await?;
    ensure!(active["revision"] == 2 && active["digest"] == pending["history"][0]["digest"]);
    ensure!(!output(approve()).await?.status.success());
    let body = root.join("build.json");
    std::fs::write(
        &body,
        r#"{"id":"fail-1","source":"ci","resource":"repo","type":"build","data":{"status":"failed"}}"#,
    )?;
    json(cli(&[
        "trigger",
        "publish",
        "ci",
        "--body",
        body.to_str().unwrap(),
    ]))
    .await?;
    let source = json(cli(&["trigger", "source", "ci"])).await?;
    let id = source["recent"][0]["runs"][0]
        .as_str()
        .context("subscription did not wake")?;
    let restored = json(manage(&[
        "--action",
        "restore",
        "--revision",
        "2",
        "--candidate",
        candidate,
    ]))
    .await?;
    ensure!(restored["revision"] == 3 && restored["digest"] == active["digest"]);
    success(worker("reader", &["--read-context"])).await?;
    let run = json(cli(&["get", "run", id])).await?;
    ensure!(
        run["state"] == "RUN_STATE_SUCCEEDED"
            && field(&run, "result")?.contains("verified portable Skill"),
        "{run}"
    );
    let disabled = json(manage(&["--action", "disable", "--revision", "3"])).await?;
    ensure!(disabled["project"] == "" && disabled["authorized"] == false);
    services.stop().await
}
