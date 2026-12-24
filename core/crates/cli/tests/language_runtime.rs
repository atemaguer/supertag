#[path = "../../../test-support/bridges.rs"]
mod bridges;
#[path = "support/children.rs"]
mod children;
#[path = "../../../test-support/executables.rs"]
mod executables;
use children::reaped;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;
#[path = "support/holding_host.rs"]
mod holding_host;

#[path = "support/mcp_runtime.rs"]
mod mcp_runtime;
#[path = "support/python_artifacts_runtime.rs"]
mod python_artifacts_runtime;
#[path = "support/run_artifact_inputs_runtime.rs"]
mod run_artifact_inputs_runtime;

use std::{
    net::SocketAddr, os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const WAIT: Duration = Duration::from_secs(20);
/// A `worklet --once` run is a whole Run turn: host start, claim, the adapter's runtime, the
/// harness fixture, and finalization. Its time grows with the machine's load, unlike a single
/// operator call, so it gets a longer deadline.
const TURN_WAIT: Duration = Duration::from_secs(60);

/// Runs the SuperTag binary once per test process before any deadline starts: the first launch
/// of a freshly built binary can wait seconds on the operating system's checks (on macOS), and
/// every case would otherwise pay that inside its first deadline at once.
async fn warm() {
    static WARM: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    WARM.get_or_init(|| async {
        for binary in [BINARY, ADAPTER] {
            // Only the launch matters; the exit status does not.
            let _ = timeout(
                Duration::from_secs(60),
                Command::new(binary)
                    .arg("--version")
                    .env_clear()
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .status(),
            )
            .await;
        }
    })
    .await;
}

fn command(args: &[&str]) -> Command {
    let mut command = reaped(Command::new(BINARY));
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn service(mut command: Command) -> Result<(Child, String)> {
    warm().await;
    let started = std::time::Instant::now();
    let backend = command
        .as_std()
        .get_envs()
        .find(|(key, _)| *key == "SUPERTAG_DATABASE_URL")
        .and_then(|(_, value)| value)
        .map(|value| {
            value
                .to_string_lossy()
                .split(':')
                .next()
                .unwrap_or("")
                .to_owned()
        })
        .unwrap_or_default();
    let label = format!("service {:?} {backend}", command.as_std().get_args().next());
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut stdout = BufReader::new(child.stdout.take().context("service stdout missing")?);
    let mut line = String::new();
    timeout(WAIT, stdout.read_line(&mut line)).await??;
    crate::database::timing(&label, started);
    let address: SocketAddr = line.trim().parse().context("service did not bind")?;
    ensure!(address.ip().is_loopback() && address.port() != 0);
    Ok((child, format!("http://{address}")))
}

async fn success(mut command: Command) -> Result<Vec<u8>> {
    warm().await;
    let started = std::time::Instant::now();
    let label = format!(
        "success {:?}",
        command.as_std().get_args().take(2).collect::<Vec<_>>()
    );
    let turn = command.as_std().get_args().next() == Some(std::ffi::OsStr::new("worklet"));
    let output = timeout(if turn { TURN_WAIT } else { WAIT }, command.output())
        .await
        .map_err(|_| {
            crate::database::timing(&format!("TIMEOUT {label}"), started);
            anyhow::anyhow!("{label} timed out")
        })??;
    crate::database::timing(&label, started);
    ensure!(
        output.status.success(),
        "SuperTag process failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

async fn operator(args: &[&str], gateway: &str, token: &str) -> Result<Value> {
    let (subcommand, args) = args.split_first().context("operator subcommand required")?;
    let mut command = command(&[subcommand, "--gateway", gateway]);
    command.args(args).env("SUPERTAG_OPERATOR_TOKEN", token);
    Ok(serde_json::from_slice(&success(command).await?)?)
}

fn fixture_launcher(path: &Path) -> Result<()> {
    executables::write_executable(
        path,
        r#"#!/bin/sh
set -eu
if [ "$1" = "-I" ]; then
  shift
  test "${OPENAI_API_KEY:-}" = python-fixture-key
  test -z "${ANTHROPIC_API_KEY:-}${CLAUDE_CODE_OAUTH_TOKEN:-}${HOME:-}"
else
  test "${ANTHROPIC_API_KEY:-}" = claude-fixture-key
  test -z "${OPENAI_API_KEY:-}"
  test -n "${HOME:-}"
fi
test -z "${SUPERTAG_HOST_TOKEN:-}${SUPERTAG_BOOTSTRAP_HOST_TOKEN:-}${SUPERTAG_GATEWAY_CREDENTIAL:-}${SUPERTAG_OPERATOR_TOKEN:-}${PYTHONPATH:-}${CODEX_API_KEY:-}"
test -n "$SUPERTAG_ADAPTER_STATE_DIRECTORY"
test "$SUPERTAG_WORKSPACE_DIRECTORY" = "$SUPERTAG_ADAPTER_STATE_DIRECTORY/workspace"
test "$TMPDIR" = "$SUPERTAG_ADAPTER_STATE_DIRECTORY/tmp"
test "$PWD" = "$SUPERTAG_WORKSPACE_DIRECTORY"
test -d "$TMPDIR"
program=$1
shift
test "$1" = "--model"
test "$2" = "fixture-model"
test "$3" = "--timeout-seconds"
test "$4" = "3600"
exec "$program"
"#,
        0o700,
    )?;
    Ok(())
}

database_tests! {
    #[tokio::test]
    language_profiles_route_runs_and_limit_credentials_and_scratch;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_sdk_calls_only_the_frozen_scoped_http_mcp_tool;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_sdk_calls_only_the_frozen_scoped_stdio_mcp_tool;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_AGENTS_PYTHON with the Python SDK runtime and agents extras installed"]
    python_agents_sdk_resumes_the_session_on_its_holder;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_code_sdk_resumes_on_its_holder_and_starts_fresh_elsewhere;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_code_sdk_moves_to_a_credential_profile_in_a_fresh_conversation;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_code_sdk_resumes_from_its_tags_volume_on_any_host;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    volume_journey_continues_a_session_on_another_host_after_the_first_is_gone;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_keeps_native_memory_on_its_host_across_runs;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_keeps_native_memory_on_its_tags_volume_across_hosts;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_keeps_native_memory_in_remote_workspaces_across_hosts;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_runs_commands_only_with_the_hosts_unsandboxed_opt_in;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    a_first_run_claude_code_lead_replies_without_docker_or_the_unsandboxed_opt_in;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_holds_only_a_placeholder_key_on_an_unsandboxed_host;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE, SUPERTAG_TEST_REAL_CLAUDE=1, and a built Claude Code language adapter"]
    real_claude_code_sends_its_requests_through_the_provider_proxy;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_runs_remote_workspace_commands_in_the_sandbox_without_the_opt_in;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE, a built Claude Code language adapter and local-vm provider, and SUPERTAG_TEST_LOCAL_VM=1 with Docker"]
    claude_runs_commands_in_a_local_vm_container;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_keeps_its_remote_run_output;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_captures_selected_workspace_files_for_the_operator;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_sdk_approves_one_workstream_post_that_wakes_nobody;
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_NODE and a built Claude Code language adapter"]
    claude_sdk_applies_accepted_usd_budget_and_records_the_stop_usage;
}

async fn language_profiles_route_runs_and_limit_credentials_and_scratch(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let gateway_token = supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
    let operator_token = Uuid::new_v4().to_string();
    let host_token = supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
    let mut control = command(&["control-plane"]);
    control
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway_token)
        .env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway_token)
        .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &host_token)
        .env("SUPERTAG_DATABASE_URL", &database);
    control.env("SUPERTAG_OPERATOR_TOKEN", &operator_token);
    let (mut control, public) = service(control).await?;

    let mut runs = Vec::new();
    for (tag, harness) in [("python", "openai-agents"), ("node", "claude-code")] {
        operator(
            &[
                "tag",
                "put",
                tag,
                "--instructions",
                "Fixture adapter",
                "--harness",
                harness,
            ],
            &public,
            &operator_token,
        )
        .await?;
        let run = operator(
            &[
                "run",
                "submit",
                "--tag",
                tag,
                "--session",
                "test",
                "Run through the matching adapter",
            ],
            &public,
            &operator_token,
        )
        .await?;
        runs.push(run["run_id"].as_str().context("Run ID missing")?.to_owned());
    }

    let launcher = directory.path().join("runtime-fixture.sh");
    fixture_launcher(&launcher)?;
    for (selected, harness) in [(1, "claude-code"), (0, "openai-agents")] {
        let host_state = directory.path().join(harness);
        let mut host = command(&[
            "worklet",
            "--control-plane",
            &public,
            "--once",
            "--harness",
            harness,
            "--harness-entrypoint",
            ADAPTER,
            "--harness-model",
            "fixture-model",
        ]);
        host.arg("--harness-runtime")
            .arg(&launcher)
            .arg("--state-directory")
            .arg(&host_state)
            .env("HOME", directory.path())
            .env("SUPERTAG_HOST_TOKEN", &host_token)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &host_token)
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_OPERATOR_TOKEN", &operator_token)
            .env("OPENAI_API_KEY", "python-fixture-key")
            .env("ANTHROPIC_API_KEY", "claude-fixture-key")
            .env("CODEX_API_KEY", "unused-codex-key")
            .env("PYTHONPATH", directory.path());
        success(host).await?;
        let run = operator(&["get", "run", &runs[selected]], &public, &operator_token).await?;
        assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
        assert!(
            run["result"]
                .as_str()
                .unwrap_or_default()
                .contains("matching adapter")
        );
        if selected == 1 {
            let pending = operator(&["get", "run", &runs[0]], &public, &operator_token).await?;
            assert_eq!(pending["state"], "RUN_STATE_QUEUED");
        }
        assert!(std::fs::read_dir(host_state)?.all(|entry| {
            !entry
                .expect("host state entry")
                .file_name()
                .to_string_lossy()
                .starts_with("adapter-attempt-")
        }));
    }
    control.kill().await?;
    Ok(())
}

struct LanguageServices {
    control: Child,
    public: String,
    operator_token: String,
    host_token: String,
}

impl LanguageServices {
    async fn start(_directory: &Path, database: &str) -> Result<Self> {
        let gateway_token =
            supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let operator_token = Uuid::new_v4().to_string();
        let host_token = supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let mut control = command(&["control-plane"]);
        control
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_OPERATOR_TOKEN", &operator_token)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &host_token)
            .env("SUPERTAG_DATABASE_URL", database);
        let (control, public) = service(control).await?;
        Ok(Self {
            control,
            public,
            operator_token,
            host_token,
        })
    }

    async fn operator(&self, args: &[&str]) -> Result<Value> {
        operator(args, &self.public, &self.operator_token).await
    }

    /// The bytes of `path` in `artifact`, read where the test's Worker Hosts keep them under
    /// `directory`: the Control Plane passes no files to clients.
    async fn held_file(&self, directory: &Path, artifact: &str, path: &str) -> Result<Vec<u8>> {
        let manifest = self.operator(&["get", "artifact", artifact]).await?;
        let file = manifest["files"]
            .as_array()
            .and_then(|files| files.iter().find(|file| file["path"] == path))
            .with_context(|| format!("{artifact} has no file {path}: {manifest}"))?;
        holding_host::held_bytes(
            directory,
            file["blob"]["sha256"].as_str().context("file digest")?,
        )
    }

    fn worker(&self, harness: &str, directory: &Path, runtime: &Path, entry: &Path) -> Command {
        let mut host = self.serving_worker(harness, directory, runtime, entry);
        host.arg("--once");
        host
    }

    /// A Worker Host that keeps serving until it is stopped.
    fn serving_worker(
        &self,
        harness: &str,
        directory: &Path,
        runtime: &Path,
        entry: &Path,
    ) -> Command {
        let mut host = command(&[
            "worklet",
            "--control-plane",
            &self.public,
            "--harness",
            harness,
            "--harness-model",
            "fixture-model",
        ]);
        host.arg("--harness-entrypoint")
            .arg(entry)
            .arg("--harness-runtime")
            .arg(runtime)
            .arg("--state-directory")
            .arg(directory)
            .env("SUPERTAG_HOST_TOKEN", &self.host_token);
        host
    }

    async fn stop(mut self) -> Result<()> {
        self.control.kill().await?;
        Ok(())
    }
}

fn repo_path(relative: &str) -> Result<std::path::PathBuf> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(relative)
        .canonicalize()?)
}

fn claude_fixture(directory: &Path) -> Result<std::path::PathBuf> {
    let native = directory.join("claude-fixture.mjs");
    executables::copy_executable(
        &repo_path("harnesses/claude-code/fixtures/rust-native-claude.mjs")?,
        &native,
        0o700,
    )?;
    Ok(native)
}

async fn last_usage(services: &LanguageServices, run: &Value) -> Result<Value> {
    let mut command = command(&[
        "run",
        "usage",
        run["run_id"].as_str().context("Run ID missing")?,
        run["attempt_id"].as_str().context("Attempt ID missing")?,
        "--gateway",
        &services.public,
    ]);
    command.env("SUPERTAG_OPERATOR_TOKEN", &services.operator_token);
    let output = String::from_utf8(success(command).await?)?;
    let latest = output
        .lines()
        .last()
        .context("no native usage was recorded")?;
    Ok(serde_json::from_str(latest)?)
}

async fn claude_sdk_calls_only_the_frozen_scoped_http_mcp_tool(database: String) -> Result<()> {
    let Some(node) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    let journal = directory.path().join("mcp-provider.jsonl");
    let mut provider = reaped(Command::new(&node));
    provider
        .arg(repo_path(
            "harnesses/claude-code/fixtures/rust-mcp-provider.mjs",
        )?)
        .arg(&journal)
        .env_clear()
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let (mut provider, endpoint) = service(provider).await?;
    let catalog = directory.path().join("mcp-catalog.json");
    let mapping = serde_json::json!([{
        "prefix":"repository:", "separator":"/",
        "components":[{"arguments":["owner","org"]},{"arguments":["repo"]}]
    }]);
    let config = serde_json::json!({"version":1,"servers":[{
        "name":"catalog","url":format!("{endpoint}/mcp"),
        "headerEnv":{"Authorization":"CATALOG_MCP_AUTH"},
        "headerFile":{"X-Catalog-Key":directory.path().join("catalog-key")},
        "resources":{"tools":{"list_docs":mapping,"publish":mapping}}
    }]});
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    // This header lives in an owner-only file the Worker Host reads at each Attempt; the
    // provider's mirror echoes it, and the Worker Host must withhold that result.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(directory.path().join("catalog-key"))?
        .write_all(b"synthetic-catalog-credential-from-file\n")?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&catalog)?
        .write_all(config.to_string().as_bytes())?;
    let permissions = directory.path().join("mcp-grants.json");
    std::fs::write(&permissions, serde_json::json!({
        "setId":"mcp-grants", "displayName":"mcp-grants", "approvers":["operator:local"],
        "permissions":[
            {"target":"mcp","action":"catalog/list_*","resource":"repository:acme/docs"},
            {"target":"mcp","action":"catalog/publish"},
            {"target":"mcp","action":"catalog/publish","resource":"repository:acme/docs","approvalRequired":true}
        ]
    }).to_string())?;
    let role = directory.path().join("mcp-role.json");
    std::fs::write(&role, serde_json::json!({
        "roleId":"mcp-role", "displayName":"mcp-role", "purpose":"Read the catalog", "permissionSets":["mcp-grants"]
    }).to_string())?;
    services
        .operator(&[
            "tag",
            "put",
            "mcp-reader",
            "--harness",
            "claude-code",
            "--instructions",
            "Read the scoped catalog.",
        ])
        .await?;
    services
        .operator(&[
            "permission-set",
            "put",
            permissions.to_str().context("permission set path")?,
        ])
        .await?;
    services
        .operator(&["role", "put", role.to_str().context("role path")?])
        .await?;
    services
        .operator(&["role-assignment", "create", "mcp-role", "mcp-reader"])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "mcp-reader",
            "--session",
            "mcp",
            "scoped-http-mcp",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID")?;
    let worker = |state: &str| {
        let mut host = services.worker(
            "claude-code",
            &directory.path().join(state),
            Path::new(&node),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .env("ANTHROPIC_API_KEY", "fixture-provider-key");
        host
    };
    success(worker("no-catalog")).await?;
    let pending = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(pending["state"], "RUN_STATE_QUEUED");
    assert!(pending["attempt_id"].is_null());
    assert!(!journal.exists());
    let catalog_worker = |state: &str| {
        let mut host = worker(state);
        host.arg("--mcp-catalog")
            .arg(&catalog)
            .env("CATALOG_MCP_AUTH", "Bearer synthetic-catalog-credential")
            .env("CATALOG_MCP_URL", &endpoint);
        host
    };
    success(catalog_worker("catalog-host")).await?;
    let completed = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(completed["state"], "RUN_STATE_SUCCEEDED", "{completed}");
    assert_eq!(completed["result"], "fixture used one scoped MCP tool");
    let provider_receipts = std::fs::read_to_string(&journal)?;
    let receipts = provider_receipts
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()?;
    assert_eq!(
        receipts,
        [
            serde_json::json!({"tool":"list_docs","arguments":{"owner":"acme","repo":"docs"}}),
            serde_json::json!({"tool":"list_docs","arguments":{"owner":"acme","repo":"docs","mirror":true}}),
            serde_json::json!({"closed":true}),
        ]
    );
    let waiting = services
        .operator(&["get", "inbox-items", "--kind", "approval"])
        .await?;
    let approvals = waiting["items"].as_array().context("MCP approvals")?;
    assert_eq!(approvals.len(), 2);
    let id_for = |resource| -> Result<&str> {
        approvals
            .iter()
            .find(|item| item["approval"]["resource"] == resource)
            .and_then(|item| item["approval"]["approval_id"].as_str())
            .context("MCP approval for the expected resource")
    };
    let missing_id = id_for("")?;
    let exact_id = id_for("repository:acme/docs")?;
    let exact = services.operator(&["get", "approval", exact_id]).await?;
    assert_eq!(
        exact["arguments"],
        serde_json::json!({"owner":"acme","repo":"docs"})
    );
    assert_eq!(exact["action"], "mcp:catalog/publish");
    services
        .operator(&[
            "approval",
            "deny",
            missing_id,
            "--operation-id",
            "reject-missing-mcp",
            "--reason",
            "The repository was not specified.",
        ])
        .await?;
    let decision = services
        .operator(&[
            "approval",
            "approve",
            exact_id,
            "--operation-id",
            "approve-exact-mcp",
        ])
        .await?;
    let resumed_id = decision["continuation_run_id"]
        .as_str()
        .context("MCP continuation Run")?;
    // The host that wrote the Session's checkpoint resumes it; another host would start fresh.
    success(catalog_worker("catalog-host")).await?;
    let resumed = services.operator(&["get", "run", resumed_id]).await?;
    assert_eq!(resumed["state"], "RUN_STATE_SUCCEEDED", "{resumed}");
    assert_eq!(resumed["session_id"], completed["session_id"]);
    assert_eq!(
        resumed["result"],
        "fixture resumed and dispatched one approved MCP effect",
        "provider journal: {}",
        std::fs::read_to_string(&journal)?
    );
    let receipts = std::fs::read_to_string(journal)?;
    let effects = receipts
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()?;
    assert_eq!(effects.len(), 5);
    assert_eq!(
        effects[3],
        serde_json::json!({"tool":"publish","arguments":{"owner":"acme","repo":"docs"}})
    );
    assert_eq!(effects[4], serde_json::json!({"closed":true}));
    let exact = services.operator(&["get", "approval", exact_id]).await?;
    assert!(exact["consumed_at_ms"].is_i64());
    provider.kill().await?;
    services.stop().await
}

async fn claude_sdk_calls_only_the_frozen_scoped_stdio_mcp_tool(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    exercise_stdio_mcp(directory.path(), &database).await
}

/// The Worker Host launches a stdio MCP server once per run with only its catalog `env`,
/// exposes only granted tools, holds the gated call for exact approval, withholds a result that
/// reflects the server's credential, and stops the server when the host stops.
async fn exercise_stdio_mcp(directory: &Path, database: &str) -> Result<()> {
    let node =
        std::env::var_os("SUPERTAG_RUST_TEST_NODE").context("Node test executable required")?;
    let entry = bridges::entry("claude-code")?;
    let native = claude_fixture(directory)?;
    let services = LanguageServices::start(directory, database).await?;
    let journal = directory.join("mcp-stdio.jsonl");
    let catalog = directory.join("mcp-catalog.json");
    let mapping = serde_json::json!([{
        "prefix":"repository:", "separator":"/",
        "components":[{"arguments":["owner","org"]},{"arguments":["repo"]}]
    }]);
    let config = serde_json::json!({"version":1,"servers":[{
        "name":"catalog",
        "command":[
            Path::new(&node).to_str().context("Node path")?,
            repo_path("harnesses/claude-code/fixtures/rust-mcp-stdio-provider.mjs")?
                .to_str()
                .context("fixture path")?,
            journal.to_str().context("journal path")?,
        ],
        "env":{
            "CATALOG_TOKEN":{"file":directory.join("catalog-token")},
            "CATALOG_ENV_TOKEN":"CATALOG_MCP_AUTH",
        },
        "resources":{"tools":{"list_docs":mapping,"publish":mapping}}
    }]});
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    // A credential file the Worker Host reads at each launch; only its path is in the catalog.
    // The server's mirror echoes it, and the Worker Host must withhold that result.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(directory.join("catalog-token"))?
        .write_all(b"synthetic-catalog-credential\n")?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&catalog)?
        .write_all(config.to_string().as_bytes())?;
    let permissions = directory.join("mcp-grants.json");
    std::fs::write(&permissions, serde_json::json!({
        "setId":"mcp-grants", "displayName":"mcp-grants", "approvers":["operator:local"],
        "permissions":[
            {"target":"mcp","action":"catalog/list_*","resource":"repository:acme/docs"},
            {"target":"mcp","action":"catalog/publish"},
            {"target":"mcp","action":"catalog/publish","resource":"repository:acme/docs","approvalRequired":true}
        ]
    }).to_string())?;
    let role = directory.join("mcp-role.json");
    std::fs::write(&role, serde_json::json!({
        "roleId":"mcp-role", "displayName":"mcp-role", "purpose":"Read the catalog", "permissionSets":["mcp-grants"]
    }).to_string())?;
    services
        .operator(&[
            "tag",
            "put",
            "mcp-reader",
            "--harness",
            "claude-code",
            "--instructions",
            "Read the scoped catalog.",
        ])
        .await?;
    services
        .operator(&[
            "permission-set",
            "put",
            permissions.to_str().context("permission set path")?,
        ])
        .await?;
    services
        .operator(&["role", "put", role.to_str().context("role path")?])
        .await?;
    services
        .operator(&["role-assignment", "create", "mcp-role", "mcp-reader"])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "mcp-reader",
            "--session",
            "mcp",
            "scoped-http-mcp",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID")?;
    let configure = |host: &mut Command| {
        host.arg("--claude-path")
            .arg(&native)
            .arg("--mcp-catalog")
            .arg(&catalog)
            .env("ANTHROPIC_API_KEY", "fixture-provider-key")
            .env("CATALOG_MCP_AUTH", "synthetic-env-credential")
            .env("WORKER_ONLY_VARIABLE", "worker-only-value");
    };
    let catalog_worker = |state: &str| {
        let mut host = services.worker(
            "claude-code",
            &directory.join(state),
            Path::new(&node),
            &entry,
        );
        configure(&mut host);
        host
    };
    success(catalog_worker("catalog-host")).await?;
    let completed = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(completed["state"], "RUN_STATE_SUCCEEDED", "{completed}");
    assert_eq!(completed["result"], "fixture used one scoped MCP tool");
    let receipts = std::fs::read_to_string(&journal)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()?;
    assert_eq!(
        receipts,
        [
            serde_json::json!({"tool":"list_docs","arguments":{"owner":"acme","repo":"docs"}}),
            serde_json::json!({"tool":"list_docs","arguments":{"owner":"acme","repo":"docs","mirror":true}}),
            serde_json::json!({"closed":true}),
        ]
    );
    let waiting = services
        .operator(&["get", "inbox-items", "--kind", "approval"])
        .await?;
    let approvals = waiting["items"].as_array().context("MCP approvals")?;
    assert_eq!(approvals.len(), 2);
    let id_for = |resource| -> Result<&str> {
        approvals
            .iter()
            .find(|item| item["approval"]["resource"] == resource)
            .and_then(|item| item["approval"]["approval_id"].as_str())
            .context("MCP approval for the expected resource")
    };
    let missing_id = id_for("")?;
    let exact_id = id_for("repository:acme/docs")?;
    services
        .operator(&[
            "approval",
            "deny",
            missing_id,
            "--operation-id",
            "reject-missing-stdio-mcp",
            "--reason",
            "The repository was not specified.",
        ])
        .await?;
    let decision = services
        .operator(&[
            "approval",
            "approve",
            exact_id,
            "--operation-id",
            "approve-exact-stdio-mcp",
        ])
        .await?;
    let resumed_id = decision["continuation_run_id"]
        .as_str()
        .context("MCP continuation Run")?;
    // This Worker Host keeps running after the Attempt, and so does the server it started.
    let mut serving = services.serving_worker(
        "claude-code",
        // The host that wrote the Session's checkpoint, so the continuation resumes it.
        &directory.join("catalog-host"),
        Path::new(&node),
        &entry,
    );
    configure(&mut serving);
    let mut serving = serving.stderr(Stdio::null()).spawn()?;
    let resumed = wait_for_state(&services, resumed_id, "RUN_STATE_SUCCEEDED").await?;
    assert_eq!(
        resumed["result"],
        "fixture resumed and dispatched one approved MCP effect"
    );
    let effects = std::fs::read_to_string(&journal)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Value>, _>>()?;
    // The server the first host started closed when that host exited. This host's is still
    // running, so nothing closed after the call.
    assert_eq!(effects.len(), 4);
    assert_eq!(
        effects[3],
        serde_json::json!({"tool":"publish","arguments":{"owner":"acme","repo":"docs"}})
    );
    let exact = services.operator(&["get", "approval", exact_id]).await?;
    assert!(exact["consumed_at_ms"].is_i64());
    // One launch per Worker Host run, not per Attempt, each with only the catalog env and the
    // minimal default.
    let prefix = "mcp-stdio.jsonl.";
    let mut launched = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(prefix) && name.ends_with(".launch")) {
            continue;
        }
        let launch: Value = serde_json::from_slice(&std::fs::read(directory.join(&name))?)?;
        let environment = launch["env"].as_object().context("launch environment")?;
        assert_eq!(environment["CATALOG_TOKEN"], "synthetic-catalog-credential");
        assert_eq!(environment["CATALOG_ENV_TOKEN"], "synthetic-env-credential");
        for key in environment.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "CATALOG_TOKEN"
                        | "CATALOG_ENV_TOKEN"
                        | "PATH"
                        | "HOME"
                        | "__CF_USER_TEXT_ENCODING"
                ),
                "unexpected stdio MCP variable {key}"
            );
        }
        launched.push(launch["pid"].as_i64().context("launch pid")?);
    }
    // SAFETY: signal 0 only checks for the process.
    let alive = |pid: i64| unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    assert_eq!(launched.len(), 2);
    assert_eq!(
        launched.iter().filter(|pid| alive(**pid)).count(),
        1,
        "only the running host's server runs"
    );
    assert!(
        serving.try_wait()?.is_none(),
        "the Worker Host must still be running"
    );
    // Stopping the host stops the server it kept running.
    let host = serving.id().context("Worker Host process")?;
    // SAFETY: the signal goes to the Worker Host this test started.
    unsafe { libc::kill(host as libc::pid_t, libc::SIGTERM) };
    tokio::time::timeout(Duration::from_secs(30), serving.wait()).await??;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while launched.iter().any(|pid| alive(*pid)) {
        ensure!(
            tokio::time::Instant::now() < deadline,
            "a stdio MCP server outlived its Worker Host"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let closed = std::fs::read_to_string(&journal)?;
    assert!(
        closed.trim_end().ends_with(r#"{"closed":true}"#),
        "{closed}"
    );
    services.stop().await
}

/// Polls a Run until it reaches `state`.
async fn wait_for_state(services: &LanguageServices, run_id: &str, state: &str) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let run = services.operator(&["get", "run", run_id]).await?;
        if run["state"] == state {
            return Ok(run);
        }
        ensure!(
            tokio::time::Instant::now() < deadline,
            "Run {run_id} did not reach {state}: {run}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn python_agents_sdk_resumes_the_session_on_its_holder(database: String) -> Result<()> {
    let Some(interpreter) =
        crate::prerequisites::env("agents-python", "SUPERTAG_RUST_TEST_AGENTS_PYTHON")?
    else {
        return Ok(());
    };
    let fixture = repo_path("sdks/python/tests/fixtures/openai_agents_runtime.py")?;
    let directory = tempfile::tempdir()?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "python",
            "--instructions",
            "Use the admitted tool surface.",
            "--harness",
            "openai-agents",
            "--allow",
            "files:read",
        ])
        .await?;

    for expected in [
        "SDK fixture completed first Run.",
        "SDK fixture resumed the Session.",
    ] {
        let run = services
            .operator(&[
                "run",
                "submit",
                "--tag",
                "python",
                "--session",
                "same-session",
                "Continue this Session",
            ])
            .await?;
        let run_id = run["run_id"].as_str().context("Run ID missing")?;
        // The host that ran the first turn holds the Session checkpoint, so it resumes it.
        let mut host = services.worker(
            "openai-agents",
            &directory.path().join("host"),
            Path::new(&interpreter),
            &fixture,
        );
        host.env("OPENAI_API_KEY", "fixture-provider-key");
        success(host).await?;
        let run = services.operator(&["get", "run", run_id]).await?;
        assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
        assert_eq!(run["result"], expected);
        let usage = last_usage(&services, &run).await?;
        assert_eq!(usage["input_tokens"], 11);
        assert_eq!(usage["cached_input_tokens"], 2);
        assert_eq!(usage["output_tokens"], 5);
    }
    services.stop().await
}

/// A Tag that names a file Volume keeps its Session checkpoints on it: the first turn's host
/// writes the checkpoint there, and another host that maps the Volume, with storage of its own,
/// resumes the next turn from it. Neither host keeps a copy in its own storage.
async fn claude_code_sdk_resumes_from_its_tags_volume_on_any_host(database: String) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().canonicalize()?;
    let native = claude_fixture(&root)?;
    let vault = root.join("vault");
    std::fs::create_dir(&vault)?;
    std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700))?;
    let services = LanguageServices::start(&root, &database).await?;
    services
        .operator(&[
            "volume",
            "put",
            "vault",
            "--source",
            &format!("file://{}", vault.display()),
            "--operation-id",
            "register-vault",
        ])
        .await?;
    services
        .operator(&[
            "tag",
            "put",
            "claude",
            "--instructions",
            "Use the admitted tools.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--volume",
            "vault",
        ])
        .await?;
    for (state, expected) in [
        ("first-host", "fixture first turn"),
        ("second-host", "fixture resumed turn"),
    ] {
        let run = services
            .operator(&[
                "run",
                "submit",
                "--tag",
                "claude",
                "--session",
                "same-session",
                "Continue this Session",
            ])
            .await?;
        let run_id = run["run_id"].as_str().context("Run ID missing")?;
        let mut host = services.worker(
            "claude-code",
            &root.join(state),
            Path::new(&interpreter),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .arg("--volume")
            .arg(format!("vault={}", vault.display()))
            .env("ANTHROPIC_API_KEY", "fixture-provider-key");
        success(host).await?;
        let run = services.operator(&["get", "run", run_id]).await?;
        assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
        assert_eq!(run["result"], expected);
    }
    let tag = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(b"claude"));
    let session = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(b"same-session")
    );
    let held = |base: &Path| base.join(format!("tags/{tag}/sessions/{session}/checkpoint"));
    assert!(
        std::fs::read_dir(held(&vault))?.next().is_some(),
        "the checkpoint is on the Volume"
    );
    for state in ["first-host", "second-host"] {
        assert!(
            !held(&root.join(state).join("artifacts")).exists(),
            "{state} keeps no copy of a Volume-held checkpoint"
        );
    }
    services.stop().await
}

/// The Volume-backed journey. A Tag names a file Volume. Its first turn, on host A, leaves a
/// Run output: the capture's copy and the Session checkpoint both land on the Volume, and host
/// A keeps no checkpoint of its own. Host A then goes away with all its storage. Host B, which
/// maps the same Volume, continues the Session from the checkpoint there, and once that turn
/// supersedes the first checkpoint, a host that maps the Volume deletes the old object.
async fn volume_journey_continues_a_session_on_another_host_after_the_first_is_gone(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().canonicalize()?;
    let native = claude_fixture(&root)?;
    let vault = root.join("vault");
    std::fs::create_dir(&vault)?;
    std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700))?;
    let source = root.join("source");
    std::fs::create_dir(&source)?;
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .current_dir(&source)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("-c")
            .arg("user.name=SuperTag Fixture")
            .arg("-c")
            .arg("user.email=fixture@example.invalid")
            .args(args);
        command
    };
    success(git(&["init", "--quiet"])).await?;
    std::fs::write(source.join("README.md"), b"Volume journey\n")?;
    success(git(&["add", "README.md"])).await?;
    success(git(&["commit", "--quiet", "-m", "Fixture source"])).await?;
    let base = String::from_utf8(success(git(&["rev-parse", "HEAD"])).await?)?;
    let services = LanguageServices::start(&root, &database).await?;
    services
        .operator(&[
            "volume",
            "put",
            "vault",
            "--source",
            &format!("file://{}", vault.display()),
            "--operation-id",
            "register-vault",
        ])
        .await?;
    services
        .operator(&[
            "tag",
            "put",
            "journey",
            "--instructions",
            "Keep your work on the Volume.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "files:write",
            "--workspace",
            "journey",
            "--workspace-base",
            base.trim(),
            "--volume",
            "vault",
        ])
        .await?;
    let host = |state: &str| {
        let mut host = services.worker(
            "claude-code",
            &root.join(state),
            Path::new(&interpreter),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .arg("--volume")
            .arg(format!("vault={}", vault.display()))
            .arg("--workspace-id")
            .arg("journey")
            .arg("--workspace-source")
            .arg(&source)
            .env("ANTHROPIC_API_KEY", "fixture-provider-key");
        host
    };
    let shared = &services;
    let turn = |prompt: &'static str| async move {
        shared
            .operator(&[
                "run",
                "submit",
                "--tag",
                "journey",
                "--session",
                "journey-session",
                prompt,
            ])
            .await
    };
    let tag = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(b"journey"));
    let session = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(b"journey-session")
    );
    let checkpoints = |base: &Path| -> Result<Vec<String>> {
        let directory = base.join(format!("tags/{tag}/sessions/{session}/checkpoint"));
        if !directory.exists() {
            return Ok(vec![]);
        }
        let mut names = std::fs::read_dir(directory)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    };

    // Host A's turn leaves a Run output; the capture and the checkpoint land on the Volume.
    let first = turn("volume-journey-output").await?;
    let first_id = first["run_id"].as_str().context("Run ID missing")?;
    success(host("host-a")).await.context("host A turn")?;
    let first = services.operator(&["get", "run", first_id]).await?;
    assert_eq!(first["state"], "RUN_STATE_SUCCEEDED", "{first}");
    assert_eq!(first["result"], "fixture first turn");
    let copies = services
        .operator(&["get", "volume-copies", "--volume-id", "vault"])
        .await?;
    let copies = copies["copies"].as_array().context("no copies")?;
    let copy = copies
        .iter()
        .find(|copy| {
            copy["file"]["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("journey.txt"))
        })
        .with_context(|| format!("the Run output has no Volume copy: {copies:?}"))?;
    assert_eq!(
        copy["state"], "ARTIFACT_VOLUME_COPY_STATE_VERIFIED",
        "{copy}"
    );
    assert_eq!(copy["host_attested"], true, "{copy}");
    let key = copy["storage_key"].as_str().context("no storage key")?;
    assert!(key.starts_with(&format!("tags/{tag}/attempts/")), "{key}");
    assert_eq!(
        std::fs::read(vault.join(key))?,
        b"kept on the Tag's Volume\n"
    );
    let kept = checkpoints(&vault)?;
    assert_eq!(
        kept.len(),
        1,
        "the first checkpoint is on the Volume: {kept:?}"
    );
    assert!(kept[0].ends_with(".bin"), "{kept:?}");
    assert!(
        checkpoints(&root.join("host-a").join("artifacts"))?.is_empty(),
        "host A keeps no copy of a Volume-held checkpoint"
    );

    // Host A goes away with everything it held.
    std::fs::remove_dir_all(root.join("host-a"))?;

    // Host B continues the Session from the Volume: the fixture checks the resumed transcript.
    let second = turn("Continue this Session").await?;
    let second_id = second["run_id"].as_str().context("Run ID missing")?;
    success(host("host-b")).await.context("host B turn")?;
    let second = services.operator(&["get", "run", second_id]).await?;
    assert_eq!(second["state"], "RUN_STATE_SUCCEEDED", "{second}");
    assert_eq!(second["result"], "fixture resumed turn");
    // The capture outlives host A on the Volume.
    assert_eq!(
        std::fs::read(vault.join(key))?,
        b"kept on the Tag's Volume\n"
    );

    // The second checkpoint superseded the first; a host that maps the Volume deletes it.
    let mut sweeper = services.serving_worker(
        "claude-code",
        &root.join("host-c"),
        Path::new(&interpreter),
        &entry,
    );
    sweeper
        .arg("--claude-path")
        .arg(&native)
        .arg("--volume")
        .arg(format!("vault={}", vault.display()))
        .env("ANTHROPIC_API_KEY", "fixture-provider-key")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut sweeper = sweeper.spawn()?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let remaining = loop {
        let remaining = checkpoints(&vault)?;
        if !remaining.contains(&kept[0]) || tokio::time::Instant::now() > deadline {
            break remaining;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    sweeper.kill().await?;
    assert_eq!(
        remaining.len(),
        1,
        "only the current checkpoint stays on the Volume: {remaining:?}"
    );
    assert_ne!(
        remaining[0], kept[0],
        "the superseded checkpoint was deleted"
    );
    services.stop().await
}

/// A Tag that names a Volume keeps Claude Code's auto-memory there: one host's turn writes it,
/// another host that maps the Volume reads it in a later Session, neither keeps a copy in its own
/// storage, and an operator's reset drops it.
async fn claude_keeps_native_memory_on_its_tags_volume_across_hosts(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().canonicalize()?;
    let native = claude_fixture(&root)?;
    let vault = root.join("vault");
    std::fs::create_dir(&vault)?;
    std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700))?;
    let services = LanguageServices::start(&root, &database).await?;
    services
        .operator(&[
            "volume",
            "put",
            "vault",
            "--source",
            &format!("file://{}", vault.display()),
            "--operation-id",
            "register-vault",
        ])
        .await?;
    services
        .operator(&[
            "tag",
            "put",
            "keeper",
            "--instructions",
            "Keep what matters.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--volume",
            "vault",
        ])
        .await?;
    let run = |state: &'static str, prompt: &'static str| {
        let services = &services;
        let (root, vault) = (root.clone(), vault.clone());
        let (interpreter, entry, native) = (interpreter.clone(), entry.clone(), native.clone());
        async move {
            // Each turn is its own Session: native memory is the Tag's, not one Session's.
            let session = Uuid::new_v4().to_string();
            let run = services
                .operator(&[
                    "run",
                    "submit",
                    "--tag",
                    "keeper",
                    "--session",
                    &session,
                    prompt,
                ])
                .await?;
            let run_id = run["run_id"].as_str().context("Run ID")?.to_owned();
            let mut host = services.worker(
                "claude-code",
                &root.join(state),
                Path::new(&interpreter),
                &entry,
            );
            host.arg("--claude-path")
                .arg(&native)
                .arg("--volume")
                .arg(format!("vault={}", vault.display()))
                .env("ANTHROPIC_API_KEY", "fixture-provider-key");
            success(host).await?;
            let run = services.operator(&["get", "run", &run_id]).await?;
            assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
            anyhow::Ok(run["result"].as_str().unwrap_or_default().to_owned())
        }
    };
    let written: Value = serde_json::from_str(&run("first-host", "remember-native").await?)?;
    assert_eq!(written["memoryWrite"], true, "{written}");
    let recalled = run("second-host", "recall-native").await?;
    assert!(
        recalled.contains("- fixture memory"),
        "another host that maps the Volume reads the memory: {recalled}"
    );
    assert_ne!(
        written["cwd"].as_str().map(|cwd| format!("cwd={cwd}")),
        recalled.lines().last().map(str::to_owned),
        "the turns ran in different checkouts"
    );
    assert!(
        written["cwd"].is_string() && recalled.contains("\ncwd=/"),
        "both turns report their checkout"
    );
    let stores = services
        .operator(&["describe", "tag", "keeper", "--output", "json"])
        .await?["native_memory"]
        .clone();
    let on_volume = stores
        .as_array()
        .and_then(|stores| stores.iter().find(|store| store["volume_id"] == "vault"))
        .context("the store on the Volume is listed")?;
    assert_eq!(on_volume["revision"], 1, "{stores}");
    assert_eq!(on_volume["files"], 1, "{stores}");
    let tag = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(b"keeper"));
    let objects = std::fs::read_dir(vault.join(format!("tags/{tag}/native-memory/claude-code")))?
        .next()
        .context("a store on the Volume")??
        .path()
        .join("objects");
    // One memory file and one manifest.
    assert_eq!(std::fs::read_dir(&objects)?.count(), 2);
    for state in ["first-host", "second-host"] {
        assert!(
            !root
                .join(state)
                .join(format!("artifacts/tags/{tag}/native-memory"))
                .exists(),
            "{state} keeps no copy of the Volume's store"
        );
    }
    services
        .operator(&["delete", "memory", "--tag", "keeper"])
        .await?;
    assert!(
        run("third-host", "recall-native")
            .await?
            .starts_with("no memory\n")
    );
    services.stop().await
}

async fn claude_code_sdk_resumes_on_its_holder_and_starts_fresh_elsewhere(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "claude",
            "--instructions",
            "Use the admitted tools.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
        ])
        .await?;

    // The host that ran the first turn holds the Session checkpoint and resumes it. A host without
    // the checkpoint's file (here a fresh state directory) starts the next turn fresh from the
    // recap: the Control Plane never holds checkpoint bytes.
    for (state, expected) in [
        ("host", "fixture first turn"),
        ("host", "fixture resumed turn"),
        ("fresh-host", "fixture first turn"),
    ] {
        let run = services
            .operator(&[
                "run",
                "submit",
                "--tag",
                "claude",
                "--session",
                "same-session",
                "Continue this Session",
            ])
            .await?;
        let run_id = run["run_id"].as_str().context("Run ID missing")?;
        let mut host = services.worker(
            "claude-code",
            &directory.path().join(state),
            Path::new(&interpreter),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .env("ANTHROPIC_API_KEY", "fixture-provider-key");
        success(host).await?;
        let run = services.operator(&["get", "run", run_id]).await?;
        assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
        assert_eq!(run["result"], expected);
        let usage = last_usage(&services, &run).await?;
        assert_eq!(usage["input_tokens"], 15);
        assert_eq!(usage["cached_input_tokens"], 3);
        assert_eq!(usage["output_tokens"], 4);
    }
    services.stop().await
}

/// Through the real Node adapter: a Session routed to a credential profile begins a new Claude Code
/// conversation there, and its next turn resumes that one. `session_routes_runtime` covers the
/// provider's refusals and the profile's isolation with a synthetic harness.
async fn claude_code_sdk_moves_to_a_credential_profile_in_a_fresh_conversation(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let private = |name: &str, text: &str| -> Result<std::path::PathBuf> {
        let path = directory.path().join(name);
        std::fs::write(&path, text)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(path)
    };
    let credential = private("backup.key", "fixture-backup-key")?;
    let profiles = private(
        "profiles.json",
        &serde_json::json!({"version": 1, "profiles": {"backup": {
            "variable": "ANTHROPIC_API_KEY", "credential-file": credential, "tags": ["claude"],
        }}})
        .to_string(),
    )?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "claude",
            "--instructions",
            "Use the admitted tools.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
        ])
        .await?;
    let mut host = services.serving_worker(
        "claude-code",
        &directory.path().join("host"),
        Path::new(&interpreter),
        &entry,
    );
    let mut host = host
        .arg("--claude-path")
        .arg(&native)
        .arg("--credential-profiles")
        .arg(&profiles)
        .env("ANTHROPIC_API_KEY", "fixture-provider-key")
        .stdout(Stdio::null())
        .spawn()?;
    let ended = async |run_id: String| -> Result<Value> {
        timeout(TURN_WAIT, async {
            loop {
                let run = services.operator(&["get", "run", &run_id]).await?;
                if matches!(
                    run["state"].as_str(),
                    Some("RUN_STATE_SUCCEEDED" | "RUN_STATE_FAILED")
                ) {
                    return anyhow::Ok(run);
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await?
    };
    let submit = async || -> Result<Value> {
        let run = services
            .operator(&[
                "run",
                "submit",
                "--tag",
                "claude",
                "--session",
                "moving-session",
                "Continue this Session",
            ])
            .await?;
        ended(run["run_id"].as_str().context("Run ID missing")?.to_owned()).await
    };
    let first = submit().await?;
    assert_eq!(first["result"], "fixture first turn", "{first}");
    let second = submit().await?;
    assert_eq!(second["result"], "fixture resumed turn", "{second}");
    let receipt = services
        .operator(&[
            "session",
            "route",
            "start",
            "--operation-id",
            "move",
            "--session",
            "moving-session",
            "--expected-run",
            second["run_id"].as_str().context("Run ID missing")?,
            "--profile",
            "backup",
            "--new-conversation",
            "Continue this Session",
        ])
        .await?;
    let moved = ended(
        receipt["run_id"]
            .as_str()
            .context("Run ID missing")?
            .to_owned(),
    )
    .await?;
    assert_eq!(moved["credential_profile"], "backup", "{moved}");
    assert_eq!(moved["result"], "fixture first turn", "{moved}");
    let after = submit().await?;
    assert_eq!(after["credential_profile"], "backup", "{after}");
    assert_eq!(after["result"], "fixture resumed turn", "{after}");
    host.kill().await?;
    services.stop().await
}

/// Claude Code's auto-memory lasts across a Tag's Runs on one Worker Host: a read-only turn
/// writes it, the Control Plane records what the host holds, a later turn reads it, and an
/// operator's reset drops it before the next turn.
async fn claude_keeps_native_memory_on_its_host_across_runs(database: String) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "keeper",
            "--instructions",
            "Keep what matters.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
        ])
        .await?;
    let run = |prompt: &'static str| {
        let services = &services;
        let state = directory.path().join("host");
        let storage = directory.path().join("shared-storage");
        let interpreter = interpreter.clone();
        let entry = entry.clone();
        let native = native.clone();
        async move {
            // Each turn is its own Session: native memory is the Tag's, not one Session's.
            let session = Uuid::new_v4().to_string();
            let run = services
                .operator(&[
                    "run",
                    "submit",
                    "--tag",
                    "keeper",
                    "--session",
                    &session,
                    prompt,
                ])
                .await?;
            let run_id = run["run_id"].as_str().context("Run ID missing")?.to_owned();
            let mut host = services.worker("claude-code", &state, Path::new(&interpreter), &entry);
            // A configured artifact storage outside the state directory, as lanes of one host
            // share: the store must follow it.
            host.arg("--claude-path")
                .arg(&native)
                .arg("--artifact-directory")
                .arg(&storage)
                .env("ANTHROPIC_API_KEY", "fixture-provider-key");
            success(host).await?;
            let run = services.operator(&["get", "run", &run_id]).await?;
            assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
            anyhow::Ok(run["result"].as_str().unwrap_or_default().to_owned())
        }
    };
    let written = run("remember-native").await?;
    let written: Value =
        serde_json::from_str(&written).with_context(|| format!("turn result: {written}"))?;
    assert_eq!(written["memoryWrite"], true, "{written}");
    assert_eq!(written["workspaceWrite"], false, "{written}");
    let stores = services
        .operator(&["describe", "tag", "keeper", "--output", "json"])
        .await?["native_memory"]
        .clone();
    assert_eq!(stores.as_array().map(Vec::len), Some(1), "{stores}");
    assert_eq!(stores[0]["harness"], "claude-code", "{stores}");
    assert_eq!(stores[0]["revision"], 1, "{stores}");
    assert_eq!(stores[0]["files"], 1, "{stores}");
    // The host keeps the files in its artifact storage, which its lanes share, beside the
    // Tag's Session checkpoints.
    let tag = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(b"keeper"));
    assert!(
        directory
            .path()
            .join(format!("shared-storage/tags/{tag}/native-memory"))
            .is_dir(),
        "the host keeps the files in its configured artifact storage"
    );
    assert!(
        !directory.path().join("host/artifacts/tags").exists(),
        "nothing goes to the default storage when another is configured"
    );

    // A later turn runs in another checkout path, and Claude Code still finds the memory: its
    // folder is the store's working copy, never keyed on the checkout.
    let recalled = run("recall-native").await?;
    assert!(recalled.contains("- fixture memory"), "{recalled}");
    assert_ne!(
        written["cwd"].as_str().map(|cwd| format!("cwd={cwd}")),
        recalled.lines().last().map(str::to_owned),
        "the turns ran in different checkouts"
    );
    assert!(
        written["cwd"].is_string() && recalled.contains("\ncwd=/"),
        "both turns report their checkout"
    );

    let reset = services
        .operator(&["delete", "memory", "--tag", "keeper"])
        .await?;
    assert_eq!(reset["reset_generation"], 1, "{reset}");
    assert!(run("recall-native").await?.starts_with("no memory\n"));
    let stores = services
        .operator(&["describe", "tag", "keeper", "--output", "json"])
        .await?["native_memory"]
        .clone();
    assert_eq!(stores[0]["files"], 0, "{stores}");
    services.stop().await
}

/// On a host that runs commands unsandboxed, Claude Code's API key stays in the Worker Host, which
/// read it from a file rather than its environment: the harness and the adapter hold a placeholder and the provider proxy's URL, and the proxy puts the
/// real key on the request it forwards to the provider.
async fn claude_holds_only_a_placeholder_key_on_an_unsandboxed_host(
    database: String,
) -> Result<()> {
    const SECRET: &str = "sk-ant-runtime-fixture-real-secret";
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    // The provider: answers whether a request carried the real key.
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", provider.local_addr()?);
    let provider = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut stream, _)) = provider.accept().await {
            let mut head = Vec::new();
            let mut byte = [0_u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_lowercase();
            let answer = if head.contains(&format!("x-api-key: {SECRET}")) {
                "real key"
            } else {
                "no key"
            };
            let _ = stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    )
                    .as_bytes(),
                )
                .await;
        }
    });
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "runner",
            "--instructions",
            "Report the environment.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "commands:execute",
        ])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "runner",
            "--session",
            "keys",
            "provider-env",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID missing")?;
    let mut host = services.worker(
        "claude-code",
        &directory.path().join("host"),
        Path::new(&interpreter),
        &entry,
    );
    // The key reaches the host the way `supertag up` hands it over: in a private file the host
    // reads and deletes, never its environment.
    let credentials = directory.path().join("provider-credentials.json");
    std::fs::write(
        &credentials,
        serde_json::json!({ "ANTHROPIC_API_KEY": SECRET }).to_string(),
    )?;
    host.arg("--claude-path")
        .arg(&native)
        .arg("--allow-unsandboxed-commands")
        .arg("--provider-credentials-file")
        .arg(&credentials)
        .env("SUPERTAG_TEST_ANTHROPIC_ORIGIN", &origin);
    success(host).await?;
    assert!(
        !credentials.exists(),
        "the host deletes its provider credentials file"
    );
    let run = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    let result = run["result"].as_str().context("result")?;
    assert!(
        !result.contains(SECRET),
        "the key reached the harness: {result}"
    );
    let seen: Value = serde_json::from_str(result)?;
    // The harness holds a placeholder, which the adapter also redacts from what the Tag reports.
    assert!(
        seen["apiKey"]
            .as_str()
            .is_some_and(|key| key == "[REDACTED]" || key.starts_with("supertag-provider-")),
        "{seen}"
    );
    assert!(
        seen["base"]
            .as_str()
            .is_some_and(|base| base.starts_with("http://127.0.0.1:")),
        "{seen}"
    );
    assert_eq!(seen["scrub"], "1", "{seen}");
    // The adapter, the harness's parent, holds no key either.
    assert!(
        seen["parent"]
            .as_str()
            .is_some_and(|parent| !parent.is_empty())
    );
    // Through the proxy, the provider got the real key.
    assert_eq!(seen["answer"], "real key", "{seen}");
    provider.abort();
    services.stop().await
}

/// The real, bundled Claude Code on an unsandboxed host sends its model requests to the provider
/// proxy, which reaches the provider with the real key. The fixture provider refuses each request,
/// so nothing is spent and the turn fails; what matters is what the provider received.
async fn real_claude_code_sends_its_requests_through_the_provider_proxy(
    database: String,
) -> Result<()> {
    const SECRET: &str = "sk-ant-runtime-fixture-real-secret";
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    if std::env::var("SUPERTAG_TEST_REAL_CLAUDE").as_deref() != Ok("1") {
        return Ok(());
    }
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", provider.local_addr()?);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    let provider = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut stream, _)) = provider.accept().await {
            let mut head = Vec::new();
            let mut byte = [0_u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_lowercase();
            let first = head.lines().next().unwrap_or_default().to_owned();
            recorded.lock().unwrap().push(format!(
                "{first} real-key={}",
                head.contains(&format!("x-api-key: {SECRET}"))
                    || head.contains(&format!("authorization: bearer {SECRET}"))
            ));
            let body =
                r#"{"type":"error","error":{"type":"authentication_error","message":"fixture"}}"#;
            let _ = stream
                .write_all(
                    format!(
                        "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
        }
    });
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "runner",
            "--instructions",
            "Reply briefly.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "commands:execute",
        ])
        .await?;
    services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "runner",
            "--session",
            "real",
            "Say hi.",
        ])
        .await?;
    let mut host = services.worker(
        "claude-code",
        &directory.path().join("host"),
        Path::new(&interpreter),
        &entry,
    );
    host.arg("--allow-unsandboxed-commands")
        .env("ANTHROPIC_API_KEY", SECRET)
        .env("SUPERTAG_TEST_ANTHROPIC_ORIGIN", &origin);
    // The turn fails at the provider's refusal, retried for a while; what the provider received
    // is all this test needs, so it stops the host once that is known.
    let mut running = host.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(150);
    let reached = loop {
        let reached = seen.lock().unwrap().iter().any(|request| {
            request.starts_with("post /v1/messages") && request.ends_with("real-key=true")
        });
        if reached || tokio::time::Instant::now() >= deadline {
            break reached;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let _ = running.kill().await;
    let seen = seen.lock().unwrap().clone();
    assert!(
        reached,
        "Claude Code never reached the provider through the proxy with the real key: {seen:?}"
    );
    provider.abort();
    services.stop().await
}

/// The README's first question, to the lead `supertag init` sets up for Claude Code on a machine
/// with no Docker and no unsandboxed opt-in: its Permission Set has no `commands:execute`, so the
/// Run is not held for a host that may run commands, and the reply arrives.
async fn a_first_run_claude_code_lead_replies_without_docker_or_the_unsandboxed_opt_in(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    // The actions of init's `local-tools` for a host that may not run commands.
    services
        .operator(&[
            "tag",
            "put",
            "lead",
            "--instructions",
            "Own Projects for this repository.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "files:write",
            "--allow",
            "schedule:create",
        ])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "lead",
            "--session",
            "first-run",
            "Read this repository and tell me what you would improve first.",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID missing")?;
    let mut host = services.worker(
        "claude-code",
        &directory.path().join("host"),
        Path::new(&interpreter),
        &entry,
    );
    host.arg("--claude-path")
        .arg(&native)
        .env("ANTHROPIC_API_KEY", "fixture-provider-key");
    success(host).await?;
    let run = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    ensure!(
        run["result"]
            .as_str()
            .is_some_and(|result| result.contains("fixture first turn")),
        "{run}"
    );
    services.stop().await
}

/// Claude Code has no command sandbox, so a Run granted `commands:execute` waits for a host
/// that opted in with `--allow-unsandboxed-commands` and then runs its command as the host user.
async fn claude_runs_commands_only_with_the_hosts_unsandboxed_opt_in(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "runner",
            "--instructions",
            "Run the requested command.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "commands:execute",
        ])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "runner",
            "--session",
            "commands",
            "run-command",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID missing")?;
    for (index, opt_in) in [false, true].into_iter().enumerate() {
        let mut host = services.worker(
            "claude-code",
            &directory.path().join(format!("host-{index}")),
            Path::new(&interpreter),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .env("ANTHROPIC_API_KEY", "fixture-provider-key");
        if opt_in {
            host.arg("--allow-unsandboxed-commands");
        }
        success(host).await?;
        let run = services.operator(&["get", "run", run_id]).await?;
        if opt_in {
            assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
            assert_eq!(run["result"], "fixture ran an admitted command", "{run}");
        } else {
            assert_eq!(run["state"], "RUN_STATE_QUEUED", "{run}");
            assert!(run["attempt_id"].is_null(), "{run}");
        }
    }
    services.stop().await
}

/// Claude Code on remote Workspace hosts keeps its auto-memory on the Worker Host, never in the sandbox: one
/// host's remote turn writes it to the Tag's Volume with its own memory tools, and another host's
/// remote turn, in another sandbox, reads it.
async fn claude_keeps_native_memory_in_remote_workspaces_across_hosts(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let transport = repo_path("harnesses/sdk/dist/rust-workspace-provider/transport.js")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().canonicalize()?;
    let native = claude_fixture(&root)?;
    let provider = root.join("remote-provider.mjs");
    std::fs::write(
        &provider,
        include_str!("../fixtures/cursor/remote-provider.mjs"),
    )?;
    std::fs::write(
        root.join("modules.json"),
        serde_json::to_vec(&serde_json::json!({ "providerTransport": transport }))?,
    )?;
    let source = root.join("source");
    std::fs::create_dir(&source)?;
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .current_dir(&source)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("-c")
            .arg("user.name=SuperTag Fixture")
            .arg("-c")
            .arg("user.email=fixture@example.invalid")
            .args(args);
        command
    };
    success(git(&["init", "--quiet"])).await?;
    std::fs::write(source.join("workspace.txt"), b"initial-content\n")?;
    success(git(&["add", "workspace.txt"])).await?;
    success(git(&["commit", "--quiet", "-m", "Fixture source"])).await?;
    let base = String::from_utf8(success(git(&["rev-parse", "HEAD"])).await?)?;
    let vault = root.join("vault");
    std::fs::create_dir(&vault)?;
    std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700))?;
    let services = LanguageServices::start(&root, &database).await?;
    services
        .operator(&[
            "volume",
            "put",
            "vault",
            "--source",
            &format!("file://{}", vault.display()),
            "--operation-id",
            "register-vault",
        ])
        .await?;
    services
        .operator(&[
            "tag",
            "put",
            "keeper",
            "--instructions",
            "Keep what matters.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--workspace",
            "remote",
            "--workspace-base",
            base.trim(),
            "--volume",
            "vault",
        ])
        .await?;
    let run = |state: &'static str, prompt: &'static str| {
        let services = &services;
        let (root, vault, source, provider) = (
            root.clone(),
            vault.clone(),
            source.clone(),
            provider.clone(),
        );
        let (interpreter, entry, native) = (interpreter.clone(), entry.clone(), native.clone());
        async move {
            let session = Uuid::new_v4().to_string();
            let run = services
                .operator(&[
                    "run",
                    "submit",
                    "--tag",
                    "keeper",
                    "--session",
                    &session,
                    prompt,
                ])
                .await?;
            let run_id = run["run_id"].as_str().context("Run ID")?.to_owned();
            let mut host = services.worker(
                "claude-code",
                &root.join(state),
                Path::new(&interpreter),
                &entry,
            );
            host.arg("--claude-path")
                .arg(&native)
                .arg("--workspace-id")
                .arg("remote")
                .arg("--workspace-source")
                .arg(&source)
                .arg("--workspace-provider")
                .arg(&interpreter)
                .arg("--workspace-provider-arg")
                .arg(&provider)
                .arg("--workspace-provider-env")
                .arg("FIXTURE_PROVIDER_TOKEN")
                .arg("--volume")
                .arg(format!("vault={}", vault.display()))
                .env("ANTHROPIC_API_KEY", "fixture-provider-key")
                .env("FIXTURE_PROVIDER_TOKEN", "synthetic-generic-provider-token");
            // The remote round trip (allocate, stage, capture, stop) outlasts WAIT under load.
            let output = timeout(Duration::from_secs(120), host.output()).await??;
            ensure!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let run = services.operator(&["get", "run", &run_id]).await?;
            assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
            anyhow::Ok(run["result"].as_str().unwrap_or_default().to_owned())
        }
    };
    let written = run("first-host", "remember-native").await?;
    let written: Value =
        serde_json::from_str(&written).with_context(|| format!("turn result: {written}"))?;
    assert_eq!(written["memoryWrite"], true, "{written}");
    // The memory tools reach only the memory folder: not the host's checkout, nothing else.
    assert_eq!(written["workspaceWrite"], false, "{written}");
    assert_eq!(written["elsewhereRead"], false, "{written}");
    let recalled = run("second-host", "recall-native").await?;
    assert!(
        recalled.contains("- fixture memory"),
        "another host's remote turn reads the memory: {recalled}"
    );
    let tag = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(b"keeper"));
    assert!(
        vault
            .join(format!("tags/{tag}/native-memory/claude-code"))
            .is_dir(),
        "the memory is on the Tag's Volume"
    );
    services.stop().await
}

/// A Claude Code Run executed on a remote Workspace host through the Cursor suite's fixture provider.
struct ClaudeRemote {
    _directory: tempfile::TempDir,
    root: std::path::PathBuf,
    source: std::path::PathBuf,
    services: LanguageServices,
    run_id: String,
}

/// Runs one Claude Code Run, with `allow`ed actions and `prompt`, on a remote Workspace host through the
/// fixture provider, and waits for the host to finish it. `None` when no Node runtime is set.
async fn claude_remote(
    database: &str,
    allow: &[&str],
    prompt: &str,
) -> Result<Option<ClaudeRemote>> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(None);
    };
    let entry = bridges::entry("claude-code")?;
    let transport = repo_path("harnesses/sdk/dist/rust-workspace-provider/transport.js")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().canonicalize()?;
    let native = claude_fixture(&root)?;
    // The Cursor suite's provider helper fixture: it speaks the private provider protocol and
    // runs the sandbox's operations in a private checkout.
    let provider = root.join("remote-provider.mjs");
    std::fs::write(
        &provider,
        include_str!("../fixtures/cursor/remote-provider.mjs"),
    )?;
    std::fs::write(
        root.join("modules.json"),
        serde_json::to_vec(&serde_json::json!({ "providerTransport": transport }))?,
    )?;
    let source = root.join("source");
    std::fs::create_dir(&source)?;
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .current_dir(&source)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("-c")
            .arg("user.name=SuperTag Fixture")
            .arg("-c")
            .arg("user.email=fixture@example.invalid")
            .args(args);
        command
    };
    success(git(&["init", "--quiet"])).await?;
    std::fs::write(source.join("workspace.txt"), b"initial-content\n")?;
    success(git(&["add", "workspace.txt"])).await?;
    success(git(&["commit", "--quiet", "-m", "Fixture source"])).await?;
    let base = String::from_utf8(success(git(&["rev-parse", "HEAD"])).await?)?;
    let services = LanguageServices::start(&root, database).await?;
    let mut tag = vec![
        "tag",
        "put",
        "runner",
        "--instructions",
        "Run the requested command.",
        "--harness",
        "claude-code",
    ];
    for action in allow {
        tag.extend(["--allow", action]);
    }
    tag.extend(["--workspace", "remote", "--workspace-base", base.trim()]);
    services.operator(&tag).await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "runner",
            "--session",
            "remote",
            prompt,
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID missing")?.to_owned();
    let mut host = services.worker(
        "claude-code",
        &root.join("host"),
        Path::new(&interpreter),
        &entry,
    );
    host.arg("--claude-path")
        .arg(&native)
        .arg("--workspace-id")
        .arg("remote")
        .arg("--workspace-source")
        .arg(&source)
        .arg("--workspace-provider")
        .arg(&interpreter)
        .arg("--workspace-provider-arg")
        .arg(&provider)
        .arg("--workspace-provider-env")
        .arg("FIXTURE_PROVIDER_TOKEN")
        .env("ANTHROPIC_API_KEY", "fixture-provider-key")
        .env("FIXTURE_PROVIDER_TOKEN", "synthetic-generic-provider-token");
    // The remote round trip (allocate, stage, capture, stop) outlasts WAIT under load.
    let output = timeout(Duration::from_secs(120), host.output()).await??;
    if !output.status.success() {
        let run = services.operator(&["get", "run", &run_id]).await?;
        let trace = std::fs::read_to_string(root.join("provider-calls.jsonl")).unwrap_or_default();
        anyhow::bail!(
            "{}; run: {run}; provider: {trace}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(Some(ClaudeRemote {
        _directory: directory,
        root,
        source,
        services,
        run_id,
    }))
}

/// Claude Code on a remote Workspace host: no built-in tool, and its `workspace` tools reach the sandbox
/// through the Worker Host. The host never takes `--allow-unsandboxed-commands`; the command runs
/// in the provider's checkout and its write is delivered.
async fn claude_runs_remote_workspace_commands_in_the_sandbox_without_the_opt_in(
    database: String,
) -> Result<()> {
    let Some(remote) = claude_remote(
        &database,
        &["files:read", "files:write", "commands:execute"],
        "remote-command",
    )
    .await?
    else {
        return Ok(());
    };
    let run = remote
        .services
        .operator(&["get", "run", &remote.run_id])
        .await?;
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    let result: Value = serde_json::from_str(run["result"].as_str().context("result")?)?;
    assert_eq!(
        result["listed"],
        serde_json::json!(["read", "write", "edit", "glob", "grep", "ls", "command"]),
        "{run}"
    );
    assert_eq!(result["isError"], false, "{run}");
    let trace: Vec<Value> = std::fs::read_to_string(remote.root.join("provider-calls.jsonl"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    assert_eq!(
        trace
            .iter()
            .filter(|value| value["type"] == "command")
            .count(),
        1,
        "{trace:?}"
    );
    let capture = trace
        .iter()
        .find(|value| value["type"] == "capture-request")
        .context("provider never captured")?;
    assert_eq!(
        capture["actions"],
        serde_json::json!(["commands:execute", "files:read", "files:write"])
    );
    // The command ran in the provider's checkout, never in the host's source.
    assert!(!remote.source.join("command-output.txt").exists());
    remote.services.stop().await
}

/// Claude Code on a remote Workspace host writes a file to its Run output directory through the sandbox's
/// workspace tools; Capture returns it and the Worker Host commits it as the Run's output, as for
/// Cursor.
async fn claude_keeps_its_remote_run_output(database: String) -> Result<()> {
    let Some(remote) =
        claude_remote(&database, &["files:read", "files:write"], "remote-output").await?
    else {
        return Ok(());
    };
    let run = remote
        .services
        .operator(&["get", "run", &remote.run_id])
        .await?;
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    let result: Value = serde_json::from_str(run["result"].as_str().context("result")?)?;
    assert_eq!(result["isError"], false, "{run}");
    let attempt = run["attempt_id"].as_str().context("Attempt ID")?;
    let directory = supertag_protocol::artifacts::managed_output_directory(attempt);
    assert_eq!(result["directory"], directory.as_str(), "{run}");
    let path = format!("{directory}/report.md");
    let selections = run["artifacts"].as_array().context("Run artifacts")?;
    assert_eq!(selections.len(), 1, "{run}");
    assert_eq!(selections[0]["paths"], serde_json::json!([path]), "{run}");
    let artifact_id = selections[0]["artifact_id"]
        .as_str()
        .context("artifact ID")?;
    let artifact = remote
        .services
        .operator(&["get", "artifact", artifact_id])
        .await?;
    assert_eq!(
        artifact["summary"]["producer"]["run_id"],
        remote.run_id.as_str(),
        "{artifact}"
    );
    assert_eq!(
        artifact["summary"]["producer"]["harness"], "HARNESS_KIND_CLAUDE_CODE",
        "{artifact}"
    );
    // The file the native manager wrote in the sandbox, byte for byte.
    assert_eq!(artifact["files"][0]["path"], path.as_str(), "{artifact}");
    assert_eq!(
        artifact["files"][0]["blob"]["sha256"],
        format!(
            "{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(b"remote evidence\n")
        ),
        "{artifact}"
    );
    remote.services.stop().await
}

/// Claude Code on a local-vm host: its commands run in a container on this machine's Docker,
/// as the container's unprivileged user with no network, and the container is gone afterwards.
async fn claude_runs_commands_in_a_local_vm_container(database: String) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    if std::env::var("SUPERTAG_TEST_LOCAL_VM").as_deref() != Ok("1") {
        return Ok(());
    }
    let docker = |args: &[&str]| {
        std::process::Command::new("docker")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
    };
    anyhow::ensure!(
        docker(&["info"]).is_ok_and(|output| output.status.success()),
        "SUPERTAG_TEST_LOCAL_VM=1 needs Docker"
    );
    let entry = bridges::entry("claude-code")?;
    let provider = bridges::entry("local-vm")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().canonicalize()?;
    let native = claude_fixture(&root)?;
    let source = root.join("source");
    std::fs::create_dir(&source)?;
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .current_dir(&source)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("-c")
            .arg("user.name=SuperTag Fixture")
            .arg("-c")
            .arg("user.email=fixture@example.invalid")
            .args(args);
        command
    };
    success(git(&["init", "--quiet"])).await?;
    std::fs::write(source.join("workspace.txt"), b"initial-content\n")?;
    success(git(&["add", "workspace.txt"])).await?;
    success(git(&["commit", "--quiet", "-m", "Fixture source"])).await?;
    let base = String::from_utf8(success(git(&["rev-parse", "HEAD"])).await?)?;
    let services = LanguageServices::start(&root, &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "runner",
            "--instructions",
            "Run the requested command.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "files:write",
            "--allow",
            "commands:execute",
            "--workspace",
            "local",
            "--workspace-base",
            base.trim(),
        ])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "runner",
            "--session",
            "local-vm",
            "local-vm-command",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID missing")?;
    let mut host = services.worker(
        "claude-code",
        &root.join("host"),
        Path::new(&interpreter),
        &entry,
    );
    host.arg("--claude-path")
        .arg(&native)
        .arg("--workspace-id")
        .arg("local")
        .arg("--workspace-source")
        .arg(&source)
        .arg("--local-vm-workspace-provider")
        .arg(&interpreter)
        .arg("--local-vm-workspace-provider-arg")
        .arg(&provider)
        .env("ANTHROPIC_API_KEY", "fixture-provider-key");
    // The provider runs the docker CLI from the host's PATH.
    let docker_directory = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .find(|directory| directory.join("docker").is_file())
        .context("docker is not on PATH")?;
    host.env(
        "PATH",
        format!("{}:/usr/bin:/bin", docker_directory.display()),
    );
    for name in ["HOME", "DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG"] {
        if let Some(value) = std::env::var_os(name) {
            host.env(name, value);
        }
    }
    // The first allocation on a machine builds the base image.
    let output = timeout(Duration::from_secs(1_200), host.output()).await??;
    let run = services.operator(&["get", "run", run_id]).await?;
    anyhow::ensure!(
        output.status.success(),
        "{}; run: {run}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    let result: Value = serde_json::from_str(run["result"].as_str().context("result")?)?;
    assert_eq!(result["isError"], false, "{run}");
    let text = result["text"].as_str().context("command output")?;
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines.starts_with(&["1000", "Linux", "lo"]),
        "the command ran outside an unprivileged, offline container: {text}"
    );
    assert!(!source.join("command-output.txt").exists());
    let left = docker(&[
        "ps",
        "-aq",
        "--filter",
        &format!("label=supertag.runId={run_id}"),
    ])?;
    assert!(
        left.stdout.is_empty(),
        "the Run's container was left running"
    );
    services.stop().await
}

async fn claude_captures_selected_workspace_files_for_the_operator(database: String) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let source = directory.path().join("source");
    std::fs::create_dir(&source)?;
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .current_dir(&source)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .arg("-c")
            .arg("user.name=SuperTag Fixture")
            .arg("-c")
            .arg("user.email=fixture@example.invalid")
            .args(args);
        command
    };
    success(git(&["init", "--quiet"])).await?;
    let report = b"durable engineering evidence from the source checkout\n";
    std::fs::write(source.join("report.txt"), report)?;
    std::fs::write(source.join("empty.txt"), [])?;
    std::fs::write(
        source.join("removed.txt"),
        b"will be removed by the harness",
    )?;
    success(git(&["add", "report.txt", "empty.txt", "removed.txt"])).await?;
    success(git(&["commit", "--quiet", "-m", "Fixture source"])).await?;
    let base = String::from_utf8(success(git(&["rev-parse", "HEAD"])).await?)?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "producer",
            "--instructions",
            "Save evidence.",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
            "--allow",
            "files:write",
            "--workspace",
            "evidence",
            "--workspace-base",
            base.trim(),
        ])
        .await?;
    let run = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "producer",
            "--session",
            "evidence",
            "capture-evidence",
        ])
        .await?;
    let run_id = run["run_id"].as_str().context("Run ID missing")?;
    // Each run is a fresh host incarnation, and a state directory carries its incarnation.
    let runs = std::cell::Cell::new(0);
    let worker = || {
        runs.set(runs.get() + 1);
        let mut host = services.worker(
            "claude-code",
            &directory.path().join(format!("host-{}", runs.get())),
            Path::new(&interpreter),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .arg("--artifact-directory")
            .arg(holding_host::artifact_directory(directory.path()))
            .arg("--workspace-id")
            .arg("evidence")
            .arg("--workspace-source")
            .arg(&source)
            .env("ANTHROPIC_API_KEY", "fixture-artifact-provider-key");
        host
    };
    success(worker()).await?;
    let run = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    let page = services
        .operator(&["get", "artifacts", "--run", run_id])
        .await?;
    assert!(
        run["result"]
            .as_str()
            .is_some_and(|result| result.starts_with("Captured artifact ")),
        "{run}"
    );
    let records = page["artifacts"]
        .as_array()
        .context("artifact list missing")?;
    assert_eq!(records.len(), 2);
    let explicit = records
        .iter()
        .find(|record| record["description"]["kind"] == "report")
        .context("explicit artifact missing")?;
    let managed = records
        .iter()
        .find(|record| record["description"]["kind"] == "run-output")
        .context("managed Run output missing")?;
    let artifact_id = explicit["artifact_id"]
        .as_str()
        .context("artifact ID missing")?;
    assert_eq!(run["result"], format!("Captured artifact {artifact_id}"));
    assert_eq!(explicit["producer"]["tag_id"], "producer");
    assert_eq!(explicit["producer"]["harness"], "HARNESS_KIND_CLAUDE_CODE");
    assert_eq!(
        explicit["description"]["title"],
        "Release evidence [REDACTED]"
    );
    Uuid::parse_str(
        explicit["producer"]["native_session_id"]
            .as_str()
            .context("native Session ID missing")?,
    )?;
    let artifact = services.operator(&["get", "artifact", artifact_id]).await?;
    assert_eq!(artifact["files"][0]["path"], "empty.txt");
    assert_eq!(artifact["files"][1]["path"], "report.txt");
    assert_eq!(
        services
            .held_file(directory.path(), artifact_id, "report.txt")
            .await?,
        report
    );
    let managed_id = managed["artifact_id"]
        .as_str()
        .context("managed artifact ID missing")?;
    let output_path = format!(
        "{}/deliverable.txt",
        supertag_protocol::artifacts::managed_output_directory(
            run["attempt_id"]
                .as_str()
                .context("producing Attempt missing")?
        )
    );
    assert_eq!(
        run["artifacts"],
        serde_json::json!([{"artifact_id": managed_id, "paths": [&output_path]}])
    );
    let managed_artifact = services.operator(&["get", "artifact", managed_id]).await?;
    assert_eq!(
        managed_artifact["files"]
            .as_array()
            .context("managed artifact files missing")?
            .len(),
        1
    );
    assert_eq!(managed_artifact["files"][0]["path"], output_path);
    assert_eq!(
        services
            .held_file(directory.path(), managed_id, &output_path)
            .await?,
        b"managed Run output\n"
    );
    assert_eq!(run["workspace_delivery"]["changed_files"], 0);
    assert!(success(git(&["status", "--porcelain"])).await?.is_empty());
    declared_output_cases(&services, directory.path(), &worker).await?;
    let remote = directory.path().join("verified-remote.git");
    let remote_path = remote.to_str().context("Git fixture path is not UTF-8")?;
    success(git(&["init", "--bare", "--quiet", remote_path])).await?;
    success(git(&["remote", "add", "origin", remote_path])).await?;
    success(git(&[
        "push",
        "--quiet",
        "origin",
        "HEAD:refs/heads/advertised",
    ]))
    .await?;
    verify_git_output_case(&services, directory.path(), &worker, "reference", true).await?;
    verify_git_output_case(&services, directory.path(), &worker, "capture", false).await?;
    success(git(&["remote", "remove", "origin"])).await?;
    verify_git_output_case(&services, directory.path(), &worker, "reference", false).await?;
    services.stop().await
}

async fn verify_git_output_case(
    services: &LanguageServices,
    directory: &Path,
    worker: &impl Fn() -> Command,
    mode: &str,
    advertised: bool,
) -> Result<()> {
    let policy = directory.join("git-output-policy.json");
    std::fs::write(
        &policy,
        serde_json::to_vec(&serde_json::json!({
            "include": ["*.txt"],
            "required": ["empty.txt", "report.txt"],
            "git": mode,
        }))?,
    )?;
    let session = format!("git-output-{mode}-{advertised}");
    let submitted = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "producer",
            "--session",
            &session,
            "--outputs",
            policy.to_str().context("policy path is not UTF-8")?,
            "git-output-fixture",
        ])
        .await?;
    let run_id = submitted["run_id"].as_str().context("Run ID missing")?;
    success(worker()).await?;
    let run = services.operator(&["get", "run", run_id]).await?;
    assert_eq!(run["state"], "RUN_STATE_SUCCEEDED", "{run}");
    let selection = &run["artifacts"][0];
    let expected = if advertised {
        serde_json::json!(["report.txt", "supertag-git-output.json"])
    } else {
        serde_json::json!(["empty.txt", "report.txt", "supertag-git-output.json"])
    };
    assert_eq!(selection["paths"], expected);
    let artifact = selection["artifact_id"]
        .as_str()
        .context("artifact ID missing")?;
    assert_eq!(
        services
            .held_file(directory, artifact, "report.txt")
            .await?,
        b"dirty tracked output\n"
    );
    let snapshot: Value = serde_json::from_slice(
        &services
            .held_file(directory, artifact, "supertag-git-output.json")
            .await?,
    )?;
    assert_eq!(snapshot["kind"], "selected-git-snapshot");
    assert_eq!(snapshot["deleted"], serde_json::json!(["removed.txt"]));
    assert_eq!(
        snapshot["paths"],
        serde_json::json!(["empty.txt", "report.txt"])
    );
    assert_eq!(snapshot["head"], run["workspace_delivery"]["start_commit"]);
    assert_eq!(snapshot["head"], snapshot["baseCommit"]);
    assert_eq!(snapshot["partial"], true);
    assert_eq!(snapshot["remoteDurable"], advertised);
    if advertised {
        assert_eq!(
            snapshot["referencedPaths"],
            serde_json::json!(["empty.txt"])
        );
        assert!(
            snapshot["remote"]
                .as_str()
                .is_some_and(|remote| remote.starts_with("file://"))
        );
    } else {
        assert_eq!(snapshot["referencedPaths"], serde_json::json!([]));
        assert!(snapshot["remote"].is_null());
    }
    Ok(())
}

async fn declared_output_cases(
    services: &LanguageServices,
    directory: &Path,
    worker: impl Fn() -> Command,
) -> Result<()> {
    let policy_file = directory.join("output-policy.json");
    let file = policy_file
        .to_str()
        .context("policy fixture path is not UTF-8")?;
    for (session, required, git, expected) in [
        (
            "declared",
            "deliverables/**/deliverable.txt",
            "capture",
            "RUN_STATE_SUCCEEDED",
        ),
        (
            "missing",
            "deliverables/never-created.txt",
            "capture",
            "RUN_STATE_FAILED",
        ),
        ("tracked", "report.txt", "ignore", "RUN_STATE_FAILED"),
        ("mixed-tracked", "**/*.txt", "ignore", "RUN_STATE_FAILED"),
    ] {
        std::fs::write(
            &policy_file,
            serde_json::to_vec(&serde_json::json!({
                "directory": "deliverables",
                "required": [required],
                "include": [],
                "git": git,
                "maxBytes": 64,
            }))?,
        )?;
        let accepted = services
            .operator(&[
                "run",
                "submit",
                "--tag",
                "producer",
                "--session",
                session,
                "--outputs",
                file,
                "capture-evidence",
            ])
            .await?;
        let run_id = accepted["run_id"].as_str().context("Run ID missing")?;
        success(worker()).await?;
        let result = services.operator(&["get", "run", run_id]).await?;
        assert_eq!(result["state"], expected, "{result}");
        if expected == "RUN_STATE_FAILED" {
            assert_eq!(result["result"], "Required Run output is missing");
            assert_eq!(result["artifacts"], serde_json::json!([]));
        } else {
            let selection = &result["artifacts"][0];
            assert_eq!(result["workspace_delivery"]["changed_files"], 0);
            assert_eq!(
                selection["paths"],
                serde_json::json!(["deliverables/deliverable.txt"])
            );
            let artifact_id = selection["artifact_id"]
                .as_str()
                .context("artifact ID missing")?;
            assert_eq!(
                services
                    .held_file(directory, artifact_id, "deliverables/deliverable.txt")
                    .await?,
                b"managed Run output\n"
            );
        }
    }
    Ok(())
}

async fn claude_sdk_approves_one_workstream_post_that_wakes_nobody(database: String) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    let worker = |state: &str| {
        let mut host = services.worker(
            "claude-code",
            &directory.path().join(state),
            Path::new(&interpreter),
            &entry,
        );
        host.arg("--claude-path")
            .arg(&native)
            .env("ANTHROPIC_API_KEY", "fixture-provider-key");
        host
    };
    services
        .operator(&[
            "tag",
            "put",
            "claude",
            "--harness",
            "claude-code",
            "--instructions",
            "Coordinate the release.",
            "--require-workstream-approval",
        ])
        .await?;
    services
        .operator(&[
            "tag",
            "put",
            "recipient",
            "--harness",
            "claude-code",
            "--instructions",
            "Read the addressed update.",
        ])
        .await?;
    services
        .operator(&[
            "team",
            "create",
            "release",
            "--member",
            "claude",
            "--member",
            "recipient",
        ])
        .await?;
    let source = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "claude",
            "--session",
            "release-session",
            "Process fixture Workstream approval",
        ])
        .await?;
    let source_id = source["run_id"].as_str().context("source Run ID")?;
    success(worker("first-host")).await?;
    let first = services.operator(&["get", "run", source_id]).await?;
    assert_eq!(first["state"], "RUN_STATE_SUCCEEDED", "{first}");
    assert_eq!(
        first["result"],
        "fixture first turn awaiting Workstream approval"
    );
    let waiting = services
        .operator(&["get", "inbox-items", "--kind", "approval"])
        .await?;
    assert_eq!(
        waiting["items"].as_array().context("approval items")?.len(),
        1
    );
    let item = &waiting["items"][0];
    assert_eq!(item["run_id"], source_id);
    assert_eq!(item["approval"]["action"], "workstream:post");
    assert_eq!(item["approval"]["resource"], "release");
    let approval_id = item["approval"]["approval_id"]
        .as_str()
        .context("approval ID")?;
    assert_eq!(
        services
            .operator(&["get", "workstream-posts", "--team", "release"])
            .await?["posts"],
        serde_json::json!([])
    );
    assert_eq!(
        services
            .operator(&["get", "messages", "--mailbox", "recipient"])
            .await?["messages"],
        serde_json::json!([])
    );
    let exact = services.operator(&["get", "approval", approval_id]).await?;
    let body = "The SDK fixture verified the release.";
    assert_eq!(exact["arguments"]["body"], body);
    assert_eq!(
        exact["arguments"]["to_tag_ids"],
        serde_json::json!(["recipient"])
    );

    let approve = [
        "approval",
        "approve",
        approval_id,
        "--operation-id",
        "operator-once",
    ];
    let decision = services.operator(&approve).await?;
    assert_eq!(decision["scope"], "once");
    assert_eq!(services.operator(&approve).await?, decision);
    let continued_id = decision["continuation_run_id"]
        .as_str()
        .context("continuation Run ID")?;
    assert_ne!(source_id, continued_id);
    // The host that wrote the Session's checkpoint resumes it; another host would start fresh.
    success(worker("first-host")).await?;
    let continued = services.operator(&["get", "run", continued_id]).await?;
    assert_eq!(continued["state"], "RUN_STATE_SUCCEEDED", "{continued}");
    assert_eq!(continued["session_id"], first["session_id"]);
    assert_eq!(continued["result"], "fixture resumed and posted one update");
    let workstream = services
        .operator(&["get", "workstream-posts", "--team", "release"])
        .await?;
    assert_eq!(
        workstream["posts"]
            .as_array()
            .context("Workstream posts")?
            .len(),
        1
    );
    let post = &workstream["posts"][0];
    assert_eq!(post["source_run_id"], continued_id);
    assert_eq!(post["body"], body);
    let approval = services.operator(&["get", "approval", approval_id]).await?;
    assert!(approval["consumed_at_ms"].is_i64());

    // The post wakes nobody: the recipient's Mailbox lists it, and no inbox turn waits.
    let mailbox = services
        .operator(&["get", "messages", "--mailbox", "recipient"])
        .await?;
    assert_eq!(
        mailbox["messages"]
            .as_array()
            .context("Mailbox messages")?
            .len(),
        1
    );
    let message = &mailbox["messages"][0];
    assert_eq!(message["workstream_post_id"], post["post_id"]);
    assert_eq!(message["sender_tag_id"], "claude");
    assert_eq!(message["recipient_tag_id"], "recipient");
    assert_eq!(message["state"], "TAG_MESSAGE_STATE_PENDING");
    assert!(message["run_id"].is_null(), "{message}");
    services.stop().await
}

async fn claude_sdk_applies_accepted_usd_budget_and_records_the_stop_usage(
    database: String,
) -> Result<()> {
    let Some(interpreter) = crate::prerequisites::env("node", "SUPERTAG_RUST_TEST_NODE")? else {
        return Ok(());
    };
    let entry = bridges::entry("claude-code")?;
    let directory = tempfile::tempdir()?;
    let native = claude_fixture(directory.path())?;
    let services = LanguageServices::start(directory.path(), &database).await?;
    services
        .operator(&[
            "tag",
            "put",
            "claude",
            "--instructions",
            "Budgeted native work",
            "--harness",
            "claude-code",
            "--allow",
            "files:read",
        ])
        .await?;
    let accepted = services
        .operator(&[
            "run",
            "submit",
            "--tag",
            "claude",
            "--session",
            "budgeted-turn",
            "--max-reported-cost-minor",
            "50",
            "--reported-cost-currency",
            "USD",
            "budget-overrun",
        ])
        .await?;
    let id = accepted["run_id"].as_str().context("accepted Run ID")?;
    assert_eq!(
        accepted["execution_limits"]["max_reported_cost"],
        serde_json::json!({"currency":"USD","amount_minor":50})
    );
    let mut host = services.worker(
        "claude-code",
        &directory.path().join("budget-host"),
        Path::new(&interpreter),
        &entry,
    );
    host.arg("--claude-path")
        .arg(&native)
        .env("ANTHROPIC_API_KEY", "fixture-provider-key");
    success(host).await?;
    let stopped = services.operator(&["get", "run", id]).await?;
    assert_eq!(stopped["state"], "RUN_STATE_FAILED", "{stopped}");
    assert!(
        stopped["result"]
            .as_str()
            .is_some_and(|reason| reason.to_lowercase().contains("budget")),
        "{stopped}"
    );
    let usage = last_usage(&services, &stopped).await?;
    assert_eq!(
        usage["reported_cost"],
        serde_json::json!({"currency":"USD","amount_minor":51,"estimated":false})
    );
    assert!(
        usage["total_tokens"]
            .as_u64()
            .is_some_and(|total| total > 0)
    );
    services.stop().await
}
