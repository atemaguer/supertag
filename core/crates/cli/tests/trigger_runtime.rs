//! Triggers end to end: a Control Plane, a Gateway in front of it, and `supertag trigger test`
//! posting signed events to the Gateway's Trigger endpoint. One Trigger's secret is a file, the
//! other's a credential in the Gateway's credential store; the Control Plane keeps only where
//! each secret is.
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
    path::Path,
    process::{Output, Stdio},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use supertag_protocol::{CREDENTIAL_SECRET_PREFIX, new_secret};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const WAIT: Duration = Duration::from_secs(30);
const OPERATOR: &str = "fixture-operator-token";
const SECRET: &str = "0123456789abcdef-trigger-secret";

fn binary(home: &Path, credentials: &Path, args: &[&str]) -> Command {
    let mut command = reaped(Command::new(BINARY));
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("SUPERTAG_OPERATOR_TOKEN", OPERATOR)
        .env("SUPERTAG_CREDENTIAL_FILE", credentials)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn service(mut command: Command, name: &str) -> Result<(Child, SocketAddr)> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdout = BufReader::new(child.stdout.take().context("service stdout missing")?);
    let mut line = String::new();
    let read = timeout(WAIT, stdout.read_line(&mut line))
        .await
        .with_context(|| format!("{name} did not start"))??;
    ensure!(read > 0, "{name} exited before it listened");
    let address: SocketAddr = line.trim().parse().context("missing service address")?;
    tokio::spawn(async move {
        let mut sink = String::new();
        while stdout.read_line(&mut sink).await.is_ok_and(|read| read > 0) {
            sink.clear();
        }
    });
    Ok((child, address))
}

async fn run(mut command: Command, input: Option<&str>) -> Result<Output> {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().context("stdin")?;
        stdin.write_all(input.as_bytes()).await?;
    }
    Ok(timeout(WAIT, child.wait_with_output())
        .await
        .context("SuperTag command did not exit")??)
}

async fn succeed(command: Command, input: Option<&str>) -> Result<String> {
    let output = run(command, input).await?;
    ensure!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

database_tests! {
    #[tokio::test]
    triggers_sign_with_a_secret_file_or_a_gateway_credential;
}

async fn triggers_sign_with_a_secret_file_or_a_gateway_credential(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let home = root.join("home");
    std::fs::create_dir(&home)?;
    let credentials = root.join("gateway-credentials.json");
    let gateway_credential = new_secret(CREDENTIAL_SECRET_PREFIX);

    let mut control_plane = binary(
        &home,
        &credentials,
        &["control-plane", "--listen", "127.0.0.1:0"],
    );
    control_plane
        .env("SUPERTAG_DATABASE_URL", &database)
        .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway_credential);
    let (_control_plane, control_address) = service(control_plane, "Control Plane").await?;
    let upstream = format!("http://{control_address}");
    let mut gateway = binary(
        &home,
        &credentials,
        &[
            "gateway",
            "--control-plane",
            &upstream,
            "--listen",
            "127.0.0.1:0",
        ],
    );
    gateway.env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway_credential);
    let (_gateway, gateway_address) = service(gateway, "Gateway").await?;
    let url = format!("http://{gateway_address}");
    let cli = |args: &[&str]| {
        let mut command = binary(&home, &credentials, args);
        command.args(["--gateway", &url]);
        command
    };

    // The credential is stored as every Gateway credential is; the file sits beside the manifest.
    succeed(
        binary(
            &home,
            &credentials,
            &["gateway", "credential", "store", "trigger/ci"],
        ),
        Some(&format!("{{\"secret\":\"{SECRET}\"}}")),
    )
    .await?;
    let input = root.join("organization");
    std::fs::create_dir(&input)?;
    std::fs::write(input.join("ci.secret"), format!("{SECRET}\n"))?;
    let manifest = input.join("triggers.yaml");
    std::fs::write(
        &manifest,
        r#"
apiVersion: supertag/v1
kind: Tag
metadata: {name: captain}
spec: {instructions: "Look after CI."}
---
apiVersion: supertag/v1
kind: Trigger
metadata: {name: from-file}
spec:
  tag: captain
  secret: {file: ./ci.secret}
  prompt: "CI said: {{event}}"
---
apiVersion: supertag/v1
kind: Trigger
metadata: {name: from-credential}
spec:
  tag: captain
  secret: {credential: trigger/ci}
  prompt: "CI said: {{event}}"
"#,
    )?;
    succeed(cli(&["apply", "-f", manifest.to_str().unwrap()]), None).await?;

    // Each shows where its secret is, as the manifest declared it, and never the secret.
    let shown: Value =
        serde_json::from_str(&succeed(cli(&["get", "trigger", "from-credential"]), None).await?)?;
    assert_eq!(
        shown["secret"],
        serde_json::json!({"credential": "trigger/ci"})
    );
    let shown = succeed(cli(&["get", "trigger", "from-file"]), None).await?;
    let file = input.join("ci.secret");
    let shown: Value = serde_json::from_str(&shown)?;
    assert_eq!(shown["secret"]["file"], file.to_str().unwrap());
    assert!(!shown.to_string().contains(SECRET));

    // Both sign, and the Gateway checks each against its own copy of the secret.
    let event = root.join("event.json");
    std::fs::write(&event, r#"{"id":"run-1","conclusion":"failure"}"#)?;
    for trigger in ["from-file", "from-credential"] {
        let posted: Value = serde_json::from_str(
            &succeed(
                cli(&[
                    "trigger",
                    "test",
                    trigger,
                    "--body",
                    event.to_str().unwrap(),
                ]),
                None,
            )
            .await?,
        )?;
        assert_eq!(posted["status"], 202, "{trigger}: {posted}");
        assert_eq!(posted["delivery"], "accepted", "{trigger}: {posted}");
    }

    // A machine whose store lacks the credential cannot sign, and says how to supply it.
    let elsewhere = root.join("elsewhere-credentials.json");
    let mut unsigned = binary(
        &home,
        &elsewhere,
        &["trigger", "test", "from-credential", "--body"],
    );
    unsigned.args([event.to_str().unwrap(), "--gateway", &url]);
    let output = run(unsigned, None).await?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("supertag gateway credential store trigger/ci"),
        "{stderr}"
    );

    // One signed with another secret is refused by the Gateway, which read the credential.
    let store = binary(
        &home,
        &elsewhere,
        &["gateway", "credential", "store", "trigger/ci"],
    );
    succeed(store, Some(r#"{"secret":"another-secret-of-16-bytes"}"#)).await?;
    let mut forged = binary(
        &home,
        &elsewhere,
        &["trigger", "test", "from-credential", "--body"],
    );
    forged.args([event.to_str().unwrap(), "--gateway", &url]);
    let output = run(forged, None).await?;
    assert!(!output.status.success());
    let answer: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(answer["status"], 401, "{answer}");
    assert_eq!(answer["error"], "bad_signature", "{answer}");

    let deliveries: Value = serde_json::from_str(
        &succeed(cli(&["trigger", "deliveries", "from-credential"]), None).await?,
    )?;
    let outcomes: Vec<&str> = deliveries["deliveries"]
        .as_array()
        .context("deliveries")?
        .iter()
        .filter_map(|delivery| delivery["outcome"].as_str())
        .collect();
    assert_eq!(outcomes.len(), 2, "{deliveries}");
    Ok(())
}
