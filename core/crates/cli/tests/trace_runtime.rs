//! A Task Attempt's trace, through separate Control Plane and Worker Host processes. The adapter
//! leaves its harness's records and the normalized trace in the Attempt's trace directory; the
//! Worker ships them while the turn runs and when it ends, with credentials hidden and long
//! texts cut; and an operator prints them with `supertag task trace`. A turn keeps its trace
//! when its checkpoint is too big to keep, and its harness's records when its adapter dies. A
//! later turn of the same Tag reads an earlier turn's trace by step range, as `read_trace` does,
//! from the Worker Host it runs on. The Worker also sends the Control Plane the search index
//! entries of the stored trace, whichever store holds it: an operator finds a step with
//! `supertag task search`, and a later turn finds it as `search_traces` does and reads it.
#![cfg(feature = "test-fixtures")]

#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[path = "support/protocol.rs"]
mod protocol;
#[macro_use]
#[path = "support/database.rs"]
mod database;

use std::{net::SocketAddr, path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use supertag_protocol::{authenticated_request, negotiation::ProtocolChannel, v2::*};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use tonic::transport::Channel;
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const WAIT: Duration = Duration::from_secs(30);
const CUT: usize = 256 * 1024;

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn service(mut command: Command) -> Result<(Child, String)> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut output = BufReader::new(child.stdout.take().context("service stdout")?);
    let mut ready = String::new();
    timeout(WAIT, output.read_line(&mut ready)).await??;
    let address: SocketAddr = ready.trim().parse().context("service bind address")?;
    ensure!(address.ip().is_loopback() && address.port() != 0);
    Ok((child, format!("http://{address}")))
}

struct Deployment {
    plane: Child,
    public: String,
    operator_token: String,
    host_token: String,
    client: operator_client::OperatorClient<ProtocolChannel>,
}

impl Deployment {
    /// A Control Plane that keeps traces in `traces`, with one Tag.
    async fn start(database: &str, traces: &str) -> Result<Self> {
        let service_token =
            supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let operator_token = Uuid::new_v4().to_string();
        let host_token = supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let mut plane = command(&["control-plane", "--traces", traces]);
        plane
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &service_token)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &service_token)
            .env("SUPERTAG_OPERATOR_TOKEN", &operator_token)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &host_token)
            .env("SUPERTAG_DATABASE_URL", database);
        let (plane, public) = service(plane).await?;
        let connected = protocol::negotiated(
            Channel::from_shared(public.clone())?
                .timeout(WAIT)
                .connect()
                .await?,
        )
        .await?;
        let mut client = operator_client::OperatorClient::new(connected);
        client
            .put_tag(authenticated_request(
                PutTagRequest {
                    tag_id: "keeper".into(),
                    instructions: "Keep the thread".into(),
                    allowed_actions: vec!["files:read".into()],
                    ..Default::default()
                },
                &operator_token,
                None,
            )?)
            .await?;
        Ok(Self {
            plane,
            public,
            operator_token,
            host_token,
            client,
        })
    }

    /// Runs the Tag's next turn on the Worker Host in `state`, which ships trace records every
    /// 200 milliseconds, and returns the Task as it ended.
    async fn turn(&mut self, state: &Path, prompt: &str) -> Result<Task> {
        let task = self
            .client
            .submit_task(authenticated_request(
                SubmitTaskRequest {
                    tag_id: "keeper".into(),
                    session_id: "long-running".into(),
                    operation_id: Uuid::new_v4().to_string(),
                    prompt: prompt.into(),
                    ..Default::default()
                },
                &self.operator_token,
                None,
            )?)
            .await?
            .into_inner();
        let output = timeout(
            WAIT,
            command(&[
                "worklet",
                "--control-plane",
                &self.public,
                "--state-directory",
                state.to_str().context("Host state path")?,
                "--adapter",
                ADAPTER,
                "--adapter-arg=--checkpoint-fixture",
                "--once",
            ])
            .env("SUPERTAG_HOST_TOKEN", &self.host_token)
            .env("SUPERTAG_TEST_TRACE_INTERVAL_MS", "200")
            .output(),
        )
        .await??;
        let task = self
            .client
            .get_task(authenticated_request(
                GetTaskRequest {
                    task_id: task.task_id,
                },
                &self.operator_token,
                None,
            )?)
            .await?
            .into_inner();
        ensure!(
            matches!(task.state(), TaskState::Succeeded | TaskState::Failed),
            "{:?} did not end: {:?}\n{}",
            task.prompt,
            task.state(),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(task)
    }

    /// An operator's `supertag` command against this Control Plane.
    async fn cli(&self, args: &[&str]) -> Result<std::process::Output> {
        let (verb, rest) = args.split_first().context("a command")?;
        let mut cli = command(&[verb, "--gateway", &self.public]);
        cli.args(rest)
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator_token);
        Ok(timeout(WAIT, cli.output()).await??)
    }

    async fn printed(&self, args: &[&str]) -> Result<String> {
        let output = self.cli(args).await?;
        ensure!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    }
}

/// What the fixture adapter's turn leaves, as an operator reads it back: the same on every
/// store.
async fn assert_trace(deployment: &Deployment, task: &Task, extra: &[&str]) -> Result<()> {
    let mut args = vec!["task", "trace", task.task_id.as_str()];
    args.extend(extra);
    let trace: Value = serde_json::from_str(&deployment.printed(&args).await?)?;
    assert_eq!(supertag_protocol::atif::validate(&trace), Ok(2));
    assert_eq!(
        trace["extra"]["supertag"],
        json!({
            "tag_id": "keeper",
            "session_id": "long-running",
            "task_id": task.task_id,
            "attempt_id": task.attempt_id(),
        })
    );
    assert_eq!(trace["steps"][0]["message"], task.prompt);
    // Credentials are hidden before anything leaves the host: a URL's password by its shape,
    // and the adapter's own credential by its value.
    let step = &trace["steps"][1];
    assert_eq!(
        step["tool_calls"][0]["arguments"]["command"],
        "git clone https://[REDACTED]@example.test/notes.git"
    );
    let output = step["observation"]["results"][0]["content"]
        .as_str()
        .context("tool output")?;
    assert!(
        output.starts_with("token [REDACTED]\nxxx"),
        "{}",
        &output[..64]
    );
    // A long text is cut to its limit, and says how long it was.
    assert!(
        output.len() <= CUT && output.len() > CUT - 128,
        "{}",
        output.len()
    );
    assert!(
        output.ends_with(" bytes]")
            && output.contains("\n[SuperTag truncated this text: it was 30"),
        "{}",
        &output[output.len() - 80..]
    );

    // The harness's own records, as it wrote them, through the same redaction and cut.
    args.push("--raw");
    let raw = deployment.printed(&args).await?;
    let records: Vec<Value> = raw
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    assert_eq!(records.len(), 2, "{}", &raw[..raw.len().min(400)]);
    assert_eq!(records[0], json!({"type": "request", "text": task.prompt}));
    assert_eq!(
        records[1]["command"],
        "git clone https://[REDACTED]@example.test/notes.git"
    );
    let output = records[1]["output"].as_str().context("raw output")?;
    assert!(output.starts_with("token [REDACTED]\nxxx") && output.len() <= CUT);
    Ok(())
}

/// What a later turn of the Tag on the Worker Host in `state` gets from `read_trace` for
/// `asked` (`TASK [AFTER [LIMIT]]`), with what `read_turn` said of the turn's trace.
async fn read_trace(deployment: &mut Deployment, state: &Path, asked: &str) -> Result<Value> {
    let reading = deployment
        .turn(state, &format!("read trace {asked}"))
        .await?;
    ensure!(
        reading.state() == TaskState::Succeeded,
        "{:?}",
        reading.result
    );
    Ok(serde_json::from_str(reading.result())?)
}

/// A Tag reads the fixture adapter's turn back by step range: the same steps an operator
/// prints, bounded.
async fn assert_read_trace(deployment: &mut Deployment, state: &Path, task: &Task) -> Result<()> {
    let page = read_trace(deployment, state, &task.task_id).await?;
    // `read_turn` says the turn has a trace and how many steps.
    assert_eq!(
        page["turn"],
        json!({"attemptId": task.attempt_id(), "normalized": true, "stepCount": 2})
    );
    let read = &page["read"];
    assert_eq!(
        (
            &read["attemptId"],
            &read["harness"],
            &read["format"],
            &read["stepCount"]
        ),
        (
            &json!(task.attempt_id()),
            &json!(""),
            &json!("ATIF-v1.8"),
            &json!(2)
        ),
        "{read}"
    );
    assert_eq!(
        (&read["nextAfter"], &read["unreadable"]),
        (&Value::Null, &json!(""))
    );
    let steps = read["steps"].as_array().context("steps")?;
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["message"], task.prompt);
    assert_eq!(
        steps[1]["tool_calls"][0]["arguments"]["command"],
        "git clone https://[REDACTED]@example.test/notes.git"
    );
    // Among other steps a tool's output is cut to 2,000 characters, and the response says how
    // to read more of it.
    // The fixture adapter reports a long text as its length and its two ends.
    let output = &steps[1]["observation"]["results"][0]["content"];
    assert_eq!(output["start"], "token [REDACTED]\nxxxxxxxxxxxxxxxxxxxxxxx");
    assert!(
        output["end"].as_str().is_some_and(
            |end| end.contains("x\n[truncated: 2000 of 26") && end.ends_with(" characters]")
        ) && output["chars"].as_u64().is_some_and(|chars| chars < 2_100),
        "{output}"
    );
    assert_eq!(
        read["cuts"],
        json!(["Step 2: tool output cut; read more of it with after 1 and limit 1."])
    );
    // Read alone, the step keeps 64,000 characters of it. A range is the steps after a number.
    let alone = read_trace(deployment, state, &format!("{} 1 1", task.task_id)).await?;
    let steps = alone["read"]["steps"].as_array().context("one step")?;
    assert_eq!((steps.len(), &steps[0]["step_id"]), (1, &json!(2)));
    let output = &steps[0]["observation"]["results"][0]["content"];
    assert!(
        output["end"]
            .as_str()
            .is_some_and(|end| end.contains("x\n[truncated: 64000 of 26"))
            && output["chars"].as_u64().is_some_and(|chars| chars > 64_000),
        "{output}"
    );
    assert_eq!(
        alone["read"]["cuts"],
        json!(["Step 2: tool output cut; read_trace returns no more of it."])
    );
    let first = read_trace(deployment, state, &format!("{} 0 1", task.task_id)).await?;
    assert_eq!(first["read"]["nextAfter"], 1);
    assert_eq!(first["read"]["steps"][0]["step_id"], 1);
    Ok(())
}

/// The trace of the fixture adapter's turn `task` is found by what it holds after redaction,
/// by an operator and then by a later turn of the Tag on the Worker Host in `state`, which
/// reads the step it found. `words` are in the turn's prompt and in no other turn's.
async fn assert_search(
    deployment: &mut Deployment,
    state: &Path,
    task: &Task,
    words: &str,
) -> Result<()> {
    let search = |query: &str| {
        let (deployment, query) = (&*deployment, query.to_owned());
        async move {
            let printed = deployment
                .printed(&["task", "search", &query, "--tag", "keeper"])
                .await?;
            anyhow::Ok(serde_json::from_str::<Value>(&printed)?)
        }
    };
    // Both of the turn's steps hold the prompt's words: its later step comes first.
    let found = search(words).await?;
    let hits = found["hits"].as_array().context("hits")?;
    assert_eq!(hits.len(), 2, "{found}");
    assert_eq!(found["next_before"], Value::Null);
    assert_eq!(
        hits[0],
        json!({
            "tag_id": "keeper",
            "session_id": "long-running",
            "task_id": task.task_id,
            "attempt_id": task.attempt_id(),
            "trajectory_id": null,
            "step": 2,
            "source": "agent",
            "harness": null,
            "at_ms": hits[0]["at_ms"],
            "snippet": hits[0]["snippet"],
        })
    );
    assert_eq!(
        (&hits[1]["step"], &hits[1]["source"]),
        (&json!(1), &json!("user"))
    );
    // A snippet is what the index holds: the step's message, its reasoning, its tool call,
    // and the start of its output, with the credentials already hidden.
    let snippet = hits[0]["snippet"].as_str().context("snippet")?;
    assert!(
        snippet.starts_with(&format!(
            "Noted: {} The notes are in the repository. shell {{\"command\":\"git clone https://[REDACTED]@example.test/notes.git\"}} token [REDACTED]",
            task.prompt
        )) && snippet.len() <= 240,
        "{snippet}"
    );
    // The tool call's arguments and the start of the tool's output are searchable, and what
    // redaction removed is not: the index was made from the trace as it is stored.
    for (query, finds) in [
        ("\"clone https REDACTED example.test\"", true),
        ("\"token REDACTED\"", true),
        ("hunter2-fixture", false),
        ("hunter2", false),
        ("\"https fixture\"", false),
    ] {
        let found = search(query).await?;
        let found = found["hits"].as_array().context("hits")?;
        assert_eq!(
            found.iter().any(|hit| hit["task_id"] == task.task_id),
            finds,
            "{query}: {found:?}"
        );
    }
    let narrowed = deployment
        .printed(&[
            "task",
            "search",
            words,
            "--session",
            "another",
            "--since",
            "2026-01-01",
            "--limit",
            "1",
        ])
        .await?;
    assert_eq!(
        serde_json::from_str::<Value>(&narrowed)?,
        json!({"hits": [], "next_before": null})
    );
    let refused = deployment.cli(&["task", "search", "* ( ) :"]).await?;
    assert!(
        !refused.status.success()
            && String::from_utf8_lossy(&refused.stderr).contains("at least one word")
    );
    let described: Value = serde_json::from_str(
        &deployment
            .printed(&["describe", "task", &task.task_id, "--output", "json"])
            .await?,
    )?;
    assert_eq!(
        (
            &described["traces"][0]["indexed_steps"],
            &described["traces"][0]["index_partial"]
        ),
        (&json!(2), &json!(false))
    );

    // A later turn of the Tag searches for the same words and reads the step its first hit
    // names. Its own trace is not found: its turn is not finished.
    let searching = deployment
        .turn(state, &format!("search traces {words}"))
        .await?;
    ensure!(
        searching.state() == TaskState::Succeeded,
        "{:?}",
        searching.result
    );
    let found: Value = serde_json::from_str(searching.result())?;
    assert_eq!(found["nextBefore"], Value::Null, "{found}");
    assert_eq!(
        found["hits"]
            .as_array()
            .context("hits")?
            .iter()
            .map(|hit| (hit["taskId"].as_str(), hit["step"].as_u64()))
            .collect::<Vec<_>>(),
        [
            (Some(task.task_id.as_str()), Some(2)),
            (Some(task.task_id.as_str()), Some(1)),
        ],
        "{found}"
    );
    assert_eq!(found["hits"][0]["attemptId"], task.attempt_id());
    let steps = found["read"]["steps"].as_array().context("the step read")?;
    assert_eq!(steps.len(), 1, "{found}");
    assert_eq!(steps[0]["step_id"], 2);
    assert_eq!(steps[0]["message"], format!("Noted: {}", task.prompt));
    assert_eq!(
        steps[0]["tool_calls"][0]["arguments"]["command"],
        "git clone https://[REDACTED]@example.test/notes.git"
    );
    Ok(())
}

database_tests! {
    #[tokio::test]
    a_turn_keeps_its_trace_whatever_became_of_its_checkpoint_or_its_adapter;
}

async fn a_turn_keeps_its_trace_whatever_became_of_its_checkpoint_or_its_adapter(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let host = directory.path().join("host");
    let mut deployment = Deployment::start(&database, "database").await?;

    // The adapter pauses between two records: the Worker ships the first while the turn runs,
    // so the raw file has more than one segment, each numbered in order.
    let slow = deployment.turn(&host, "plan the release slowly").await?;
    assert_eq!(slow.state(), TaskState::Succeeded, "{:?}", slow.result);
    let [trace] = slow.traces.as_slice() else {
        panic!("one trace: {:?}", slow.traces)
    };
    assert_eq!(trace.attempt_id, slow.attempt_id());
    assert_eq!(trace.backend(), TraceBackend::Database);
    assert!(trace.normalized && trace.closed_at_ms.is_some());
    assert_eq!(
        (trace.schema_version.as_str(), trace.step_count),
        ("ATIF-v1.8", 2)
    );
    let raw: Vec<u32> = trace
        .objects
        .iter()
        .filter(|object| object.name == "raw/fixture.jsonl")
        .map(|object| object.segment)
        .collect();
    assert!(raw.len() >= 2, "{:?}", trace.objects);
    assert_eq!(raw, (0..raw.len() as u32).collect::<Vec<_>>());
    assert_trace(&deployment, &slow, &[]).await?;
    // `describe task` shows where the trace is and how much, never its content.
    let described: Value = serde_json::from_str(
        &deployment
            .printed(&["describe", "task", &slow.task_id, "--output", "json"])
            .await?,
    )?;
    let shown = &described["traces"][0];
    assert_eq!(
        (&shown["store"], &shown["normalized"], &shown["step_count"]),
        (&json!("database"), &json!(true), &json!(2))
    );
    assert_eq!(shown["objects"], trace.objects.len());
    assert!(shown["raw_bytes"].as_u64() > Some(0) && shown["normalized_bytes"].as_u64() > Some(0));
    assert!(!described.to_string().contains("example.test"));
    // The trace directory is the Worker's scratch: nothing of it is left on the host.
    assert!(!host.join("traces").join(slow.attempt_id()).exists());
    // An operator and a later turn of the Tag find it by what it holds.
    assert_search(&mut deployment, &host, &slow, "release slowly").await?;
    // A later turn of the Tag reads it by step range, from the database store.
    assert_read_trace(&mut deployment, &host, &slow).await?;
    // A turn that is not the Tag's to see, as one that does not exist, has no trace to read.
    let unknown = read_trace(&mut deployment, &host, "no-such-task").await?;
    assert_eq!(
        (&unknown["turn"], &unknown["read"]["refused"]),
        (&Value::Null, &json!("Turn not found or not visible"))
    );

    // A turn whose checkpoint is too big to keep still stores its trace.
    let oversized = deployment.turn(&host, "draft the oversized notes").await?;
    assert_eq!(oversized.state(), TaskState::Succeeded);
    let next = deployment.turn(&host, "what were we doing?").await?;
    let summary: Value = serde_json::from_str(next.result())?;
    assert_eq!(summary["resumed"], Value::Null, "{summary}");
    assert_trace(&deployment, &oversized, &[]).await?;

    // An adapter that dies mid-turn fails the turn, and its harness's records are stored all
    // the same: the Worker ships the directory whatever the outcome.
    let crashed = deployment.turn(&host, "crash before the end").await?;
    assert_eq!(crashed.state(), TaskState::Failed, "{:?}", crashed.result);
    let [trace] = crashed.traces.as_slice() else {
        panic!("one trace: {:?}", crashed.traces)
    };
    assert!(!trace.normalized && trace.closed_at_ms.is_some());
    assert!(
        trace
            .objects
            .iter()
            .all(|object| object.name == "raw/fixture.jsonl")
    );
    let refused = deployment.cli(&["task", "trace", &crashed.task_id]).await?;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success()
            && stderr.contains("left no normalized trace")
            && stderr.contains("--raw"),
        "{stderr}"
    );
    let raw = deployment
        .printed(&["task", "trace", &crashed.task_id, "--raw"])
        .await?;
    assert_eq!(raw.lines().count(), 2);
    assert!(
        raw.starts_with(r#"{"text":"crash before the end","type":"request"}"#),
        "{}",
        &raw[..80]
    );
    // A Tag is told the trace has no normalized form: the harness's own records are not parsed
    // for it.
    let unparsed = read_trace(&mut deployment, &host, &crashed.task_id).await?;
    assert_eq!(
        unparsed["turn"],
        json!({"attemptId": crashed.attempt_id(), "normalized": false, "stepCount": 0})
    );
    assert_eq!(unparsed["read"]["steps"], json!([]));
    assert!(
        unparsed["read"]["unreadable"]
            .as_str()
            .is_some_and(|why| why.contains("has no normalized form")),
        "{unparsed}"
    );
    // Each Attempt has its own trace: none is replaced by a later turn's.
    for task in [&slow, &oversized, &next] {
        let listed = deployment
            .printed(&["describe", "task", &task.task_id, "--output", "json"])
            .await?;
        assert_eq!(
            serde_json::from_str::<Value>(&listed)?["traces"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
    }
    deployment.plane.kill().await?;
    Ok(())
}

#[tokio::test]
async fn traces_kept_on_the_worker_host_are_read_where_the_host_is() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let host = directory.path().join("host");
    let database = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("store.db").display()
    );
    let mut deployment = Deployment::start(&database, "host").await?;
    let task = deployment.turn(&host, "plan the release").await?;
    assert_eq!(task.state(), TaskState::Succeeded, "{:?}", task.result);
    let [trace] = task.traces.as_slice() else {
        panic!("one trace: {:?}", task.traces)
    };
    assert_eq!(trace.backend(), TraceBackend::Host);
    assert!(!trace.holder_host_id.is_empty());
    // The segments are files in the host's artifact storage, owner-only, beside its checkpoints.
    let stored = host.join("artifacts").join(&trace.key_prefix);
    let normalized = stored.join("trace.atif.json");
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&normalized)?.permissions())
            & 0o777,
        0o600
    );
    assert!(stored.join("raw/fixture.0.jsonl").is_file());
    assert!(
        stored
            .parent()
            .and_then(Path::parent)
            .is_some_and(|session| session.join("checkpoint").is_dir())
    );
    // An operator on the host's machine reads it through the same command.
    let storage = host.join("artifacts");
    assert_trace(
        &deployment,
        &task,
        &["--host-storage", storage.to_str().context("storage path")?],
    )
    .await?;
    // The Control Plane never saw the trace, and its index finds it all the same: the Worker
    // sent the entries.
    assert_search(&mut deployment, &host, &task, "plan the release").await?;
    // A later turn of the Tag on the holder host reads it; on another Worker Host it is told
    // which host holds the trace, and that it cannot be read from there.
    assert_read_trace(&mut deployment, &host, &task).await?;
    let other = directory.path().join("other-host");
    let away = read_trace(&mut deployment, &other, &task.task_id).await?;
    assert_eq!(away["turn"]["stepCount"], 2);
    assert_eq!(away["read"]["steps"], json!([]));
    assert_eq!(
        away["read"]["unreadable"],
        format!(
            "Worker Host {} holds this trace in its artifact storage, and this turn runs on another Worker Host, so it cannot be read from here.",
            trace.holder_host_id
        )
    );
    // Elsewhere, the command says which host holds it.
    let elsewhere = deployment.cli(&["task", "trace", &task.task_id]).await?;
    let stderr = String::from_utf8_lossy(&elsewhere.stderr);
    assert!(
        !elsewhere.status.success()
            && stderr.contains(&format!(
                "Worker Host {} holds this trace",
                trace.holder_host_id
            )),
        "{stderr}"
    );
    deployment.plane.kill().await?;
    Ok(())
}
