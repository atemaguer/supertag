//! `--account-fixture=URL`: a harness whose provider keeps each conversation under the account that
//! began it, as Claude's does. It stands in for Claude Code beneath the real Worker: it signs in
//! with the credential its environment holds, resumes the conversation in its checkpoint, asks the
//! synthetic provider at URL (or through the Worker's provider proxy), and reports what it saw as a
//! JSON result. It fails the turn when the provider refuses it.
//!
//! It is careless with its key: it repeats the key in its result, its trace, and its standard error,
//! so a test sees whether the Worker hides it.
//!
//! A prompt `resume ID` resumes that conversation instead, whatever the checkpoint holds.
use std::io::Write as _;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use supertag_protocol::{
    authenticated_request,
    v2::{
        AdapterBootstrap, HarnessAttachRequest, HarnessCompleteRequest, ProjectSignal,
        SessionCheckpoint, harness_client::HarnessClient,
    },
};

const KEYS: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

pub fn provider() -> Option<String> {
    std::env::args().find_map(|arg| arg.strip_prefix("--account-fixture=").map(str::to_owned))
}

pub async fn run(bootstrap: AdapterBootstrap, provider: String) -> Result<()> {
    let mut harness = HarnessClient::connect(bootstrap.endpoint.clone()).await?;
    let attempt = harness
        .attach(authenticated_request(
            HarnessAttachRequest {},
            &bootstrap.token,
            None,
        )?)
        .await?
        .into_inner();
    let run = attempt.run.clone().context("no Run")?;
    let held: Vec<(&str, String)> = KEYS
        .iter()
        .filter_map(|&key| std::env::var(key).ok().map(|value| (key, value)))
        .collect();
    ensure!(held.len() == 1, "the harness holds {} keys", held.len());
    let (variable, key) = &held[0];
    eprintln!("signing in with {key}");
    if let Some(directory) = std::env::var_os(supertag_protocol::traces::DIRECTORY) {
        let raw = std::path::Path::new(&directory).join("raw/fixture.jsonl");
        append(
            &raw,
            &json!({"type": "sign-in", "text": format!("signed in with {key}")}).to_string(),
        )?;
    }
    let checkpoint: Option<Value> = attempt
        .checkpoint
        .as_ref()
        .map(|checkpoint| serde_json::from_slice(&checkpoint.payload))
        .transpose()?;
    let resumed = run
        .prompt
        .strip_prefix("resume ")
        .map(str::to_owned)
        .or_else(|| {
            checkpoint
                .as_ref()
                .and_then(|checkpoint| checkpoint["conversation"].as_str())
                .map(str::to_owned)
        });
    let base = std::env::var("SUPERTAG_PROVIDER_BASE_URL").unwrap_or(provider);
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/turn"))
        .bearer_auth(key)
        .json(&json!({
            "conversation": resumed,
            "prompt": run.prompt,
            "session": run.session_id,
            "run": run.run_id,
        }))
        .send()
        .await?;
    let status = response.status().as_u16();
    let (succeeded, result, conversation) = if status == 200 {
        let answer: Value = response.json().await?;
        let conversation = answer["conversation"]
            .as_str()
            .context("no conversation")?
            .to_owned();
        // A local unpushed commit would pin the Session to its original host.
        let workspace = std::env::var_os("SUPERTAG_WORKSPACE_DIRECTORY").map(|directory| {
            let path = std::path::Path::new(&directory).join("log.txt");
            if run.session_id == "local-only" {
                std::fs::write(&path, "local change")?;
            }
            std::fs::read_to_string(path)
        });
        let memory = std::env::var_os("SUPERTAG_NATIVE_MEMORY_DIRECTORY").map(|directory| {
            append(
                &std::path::Path::new(&directory).join("notes.md"),
                &run.run_id,
            )
        });
        let result = json!({
            "account": answer["account"],
            "conversation": conversation,
            "resumed": resumed,
            "variable": variable,
            "said": format!("I signed in with {key}"),
            "placeholder": key.starts_with("supertag-provider-"),
            "workspace": workspace.transpose()?,
            "memory": memory.transpose()?,
            "recap": attempt.history.iter().map(|entry| entry.run_id.clone()).collect::<Vec<_>>(),
        });
        (true, result.to_string(), Some(conversation))
    } else {
        (false, format!("provider answered {status} to {key}"), None)
    };
    let checkpoint = conversation.map(|conversation| {
        let payload = json!({"conversation": conversation})
            .to_string()
            .into_bytes();
        SessionCheckpoint {
            harness: "claude-code".into(),
            format: "claude-agent-sdk-v2".into(),
            sha256: format!("{:x}", Sha256::digest(&payload)),
            payload,
        }
    });
    harness
        .complete(authenticated_request(
            HarnessCompleteRequest {
                result,
                succeeded,
                checkpoint,
                project_signal: ProjectSignal::Progress.into(),
                ..Default::default()
            },
            &bootstrap.token,
            None,
        )?)
        .await?;
    Ok(())
}

/// Adds `line` to `path` and returns the lines it held before.
fn append(path: &std::path::Path, line: &str) -> Result<Vec<String>> {
    let before = std::fs::read_to_string(path).unwrap_or_default();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")?;
    Ok(before.lines().map(str::to_owned).collect())
}
