//! `--checkpoint-fixture`: a harness that keeps a Session checkpoint, so a test sees when a turn
//! resumes one and when it starts from the Session's recap instead. Its result is a JSON summary;
//! a prompt containing `oversized` proposes a checkpoint too big to resume.
//!
//! Every turn leaves its trace in the Attempt's trace directory, as a built-in harness adapter
//! does: its harness's records as lines of `raw/fixture.jsonl`, then `trace.atif.json`. A prompt
//! containing `slowly` pauses between two records, so the Worker ships the first while the turn
//! runs; one containing `crash` stops the adapter after its records, before it writes the
//! normalized trace or completes.
//!
//! A prompt `read trace RUN [AFTER [LIMIT]]` reads an earlier turn's trace as a Tag's
//! `read_trace` tool does, and its result is what came back. A prompt `search traces QUERY`
//! searches the Tag's traces as its `search_traces` tool does, then reads the step its first
//! hit names; its result is the hits and that step.
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use supertag_protocol::{
    authenticated_request,
    v2::{
        AdapterBootstrap, HarnessAttempt, ReadTagTraceRequest, ReadTagTurnRequest, Run,
        SearchTracesRequest, SessionCheckpoint,
        harness_tag_sessions_client::HarnessTagSessionsClient,
    },
};

pub fn enabled() -> bool {
    std::env::args().any(|arg| arg == "--checkpoint-fixture")
}

/// What this turn started from.
pub fn summary(harness_attempt: &HarnessAttempt) -> Result<String> {
    Ok(json!({
        "resumed": harness_attempt
            .checkpoint
            .as_ref()
            .map(|checkpoint| String::from_utf8_lossy(&checkpoint.payload[..checkpoint.payload.len().min(64)]).trim_end().to_owned()),
        "recap": harness_attempt.history.iter().map(|entry| json!({
            "runId": entry.run_id,
            "prompt": entry.prompt,
            "messages": entry.messages,
            "result": entry.result,
        })).collect::<Vec<_>>(),
    })
    .to_string())
}

/// `value` with each text over 200 characters as its length and its two ends, so that a step
/// fits a Run's result.
fn brief(value: Value) -> Value {
    match value {
        Value::String(text) if text.chars().count() > 200 => {
            let chars: Vec<char> = text.chars().collect();
            json!({
                "chars": chars.len(),
                "start": chars[..40].iter().collect::<String>(),
                "end": chars[chars.len() - 60..].iter().collect::<String>(),
            })
        }
        Value::Array(values) => values.into_iter().map(brief).collect(),
        Value::Object(fields) => fields
            .into_iter()
            .map(|(key, value)| (key, brief(value)))
            .collect(),
        other => other,
    }
}

/// What `read_turn` says of the named turn's trace and what `read_trace` returns of it, for a
/// prompt that asks; a refusal is its reason.
pub async fn read_trace(bootstrap: &AdapterBootstrap, run: &Run) -> Result<Option<String>> {
    let Some(asked) = run.prompt.strip_prefix("read trace ") else {
        return Ok(None);
    };
    let mut words = asked.split_whitespace();
    let run_id = words.next().unwrap_or_default().to_owned();
    let mut number = || words.next().and_then(|word| word.parse().ok()).unwrap_or(0);
    let (after, limit) = (number(), number());
    let token = bootstrap.token.as_str();
    let mut client = HarnessTagSessionsClient::connect(bootstrap.endpoint.clone())
        .await?
        .max_decoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES);
    let turn = client
        .read_turn(authenticated_request(
            ReadTagTurnRequest {
                run_id: run_id.clone(),
                after: None,
                limit: 1,
            },
            token,
            None,
        )?)
        .await;
    let read = client
        .read_trace(authenticated_request(
            ReadTagTraceRequest {
                run_id,
                after,
                limit,
                ..Default::default()
            },
            token,
            None,
        )?)
        .await;
    Ok(Some(
        json!({
            "turn": turn.ok().and_then(|turn| turn.into_inner().trace).map(|trace| json!({
                "attemptId": trace.attempt_id,
                "normalized": trace.normalized,
                "stepCount": trace.step_count,
            })),
            "read": match read {
                Ok(page) => {
                    let page = page.into_inner();
                    json!({
                        "attemptId": page.attempt_id,
                        "harness": page.harness,
                        "format": page.schema_version,
                        "stepCount": page.step_count,
                        "steps": page.steps.iter().map(|step| serde_json::from_str::<Value>(step).map(brief)).collect::<Result<Vec<_>, _>>()?,
                        "nextAfter": page.next_after,
                        "cuts": page.cuts,
                        "unreadable": page.unreadable,
                    })
                }
                Err(status) => json!({"refused": status.message()}),
            },
        })
        .to_string(),
    ))
}

/// What `search_traces` finds for the prompt's query, and the step its first hit names as
/// `read_trace` returns it; a refusal is its reason.
pub async fn search_traces(bootstrap: &AdapterBootstrap, run: &Run) -> Result<Option<String>> {
    let Some(query) = run.prompt.strip_prefix("search traces ") else {
        return Ok(None);
    };
    let token = bootstrap.token.as_str();
    let mut client = HarnessTagSessionsClient::connect(bootstrap.endpoint.clone())
        .await?
        .max_decoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES);
    let found = match client
        .search_traces(authenticated_request(
            SearchTracesRequest {
                query: query.to_owned(),
                ..Default::default()
            },
            token,
            None,
        )?)
        .await
    {
        Ok(found) => found.into_inner(),
        Err(status) => return Ok(Some(json!({"refused": status.message()}).to_string())),
    };
    let read = match found.hits.first() {
        Some(hit) => {
            let read = client
                .read_trace(authenticated_request(
                    ReadTagTraceRequest {
                        run_id: hit.run_id.clone(),
                        attempt_id: hit.attempt_id.clone(),
                        after: hit.step - 1,
                        limit: 1,
                        trajectory_id: hit.trajectory_id.clone(),
                    },
                    token,
                    None,
                )?)
                .await;
            match read {
                Ok(page) => json!({
                    "steps": page.into_inner().steps.iter().map(|step| serde_json::from_str::<Value>(step).map(brief)).collect::<Result<Vec<_>, _>>()?,
                }),
                Err(status) => json!({"refused": status.message()}),
            }
        }
        None => Value::Null,
    };
    Ok(Some(
        json!({
            "hits": found.hits.iter().map(|hit| json!({
                "sessionId": hit.session_id,
                "runId": hit.run_id,
                "attemptId": hit.attempt_id,
                "trajectoryId": hit.trajectory_id,
                "step": hit.step,
                "source": hit.source,
                "harness": hit.harness,
                "snippet": hit.snippet,
            })).collect::<Vec<_>>(),
            "nextBefore": found.next_before,
            "read": read,
        })
        .to_string(),
    ))
}

/// The checkpoint this turn proposes: its prompt, padded past the resume limit when asked.
pub fn checkpoint(run: &Run) -> SessionCheckpoint {
    let mut payload = format!("{:<64}", run.prompt).into_bytes();
    if run.prompt.contains("oversized") {
        payload.resize(supertag_protocol::MAX_RESUMED_CHECKPOINT_BYTES + 1, b' ');
    }
    SessionCheckpoint {
        harness: "fixture".into(),
        format: "fixture-v1".into(),
        sha256: format!("{:x}", Sha256::digest(&payload)),
        payload,
    }
}

/// The harness's own records of this turn: the request, then one tool call and its output. The
/// output repeats the adapter's own credential and a URL's password, and is longer than a trace
/// keeps of one text.
fn records(run: &Run, credential: &str) -> [serde_json::Value; 2] {
    [
        json!({"type": "request", "text": run.prompt}),
        json!({
            "type": "tool",
            "command": "git clone https://fixture:hunter2-fixture@example.test/notes.git",
            "output": format!("token {credential}\n{}", "x".repeat(300 * 1024)),
        }),
    ]
}

/// Leaves this turn's trace in the Attempt's trace directory, when the Worker named one.
pub async fn leave_trace(run: &Run, attempt_id: &str, credential: &str) -> Result<()> {
    use std::io::Write as _;
    let Some(directory) = std::env::var_os(supertag_protocol::traces::DIRECTORY) else {
        return Ok(());
    };
    let directory = std::path::PathBuf::from(directory);
    let [request, tool] = records(run, credential);
    let mut raw = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(directory.join("raw/fixture.jsonl"))?;
    writeln!(raw, "{request}")?;
    raw.flush()?;
    if run.prompt.contains("slowly") {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    }
    writeln!(raw, "{tool}")?;
    raw.flush()?;
    if run.prompt.contains("crash") {
        // The harness died: no normalized trace, no outcome.
        std::process::exit(7);
    }
    let trace = json!({
        "schema_version": supertag_protocol::atif::SCHEMA_VERSION,
        "session_id": "fixture-native-session",
        "agent": {"name": "fixture", "version": "1"},
        "steps": [
            {"step_id": 1, "source": "user", "message": request["text"]},
            {
                "step_id": 2,
                "source": "agent",
                "message": format!("Noted: {}", run.prompt),
                "reasoning_content": "The notes are in the repository.",
                "tool_calls": [{
                    "tool_call_id": "call-1",
                    "function_name": "shell",
                    "arguments": {"command": tool["command"]},
                }],
                "observation": {"results": [{
                    "source_call_id": "call-1",
                    "content": tool["output"],
                }]},
            },
        ],
        "extra": {"supertag": {
            "tag_id": run.tag_id,
            "session_id": run.session_id,
            "run_id": run.run_id,
            "attempt_id": attempt_id,
        }},
    });
    std::fs::write(directory.join("trace.atif.json"), trace.to_string())?;
    Ok(())
}
