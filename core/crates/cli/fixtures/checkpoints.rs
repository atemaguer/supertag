//! `--checkpoint-fixture`: a harness that keeps a Session checkpoint, so a test sees when a turn
//! resumes one and when it starts from the Session's recap instead. Its result is a JSON summary;
//! a prompt containing `oversized` proposes a checkpoint too big to resume.
//!
//! Every turn leaves its trace in the Attempt's trace directory, as a built-in harness adapter
//! does: its harness's records as lines of `raw/fixture.jsonl`, then `trace.atif.json`. A prompt
//! containing `slowly` pauses between two records, so the Worker ships the first while the turn
//! runs; one containing `crash` stops the adapter after its records, before it writes the
//! normalized trace or completes.
use anyhow::Result;
use serde_json::json;
use sha2::{Digest, Sha256};
use supertag_protocol::v2::{HarnessRun, SessionCheckpoint, Task};

pub fn enabled() -> bool {
    std::env::args().any(|arg| arg == "--checkpoint-fixture")
}

/// What this turn started from.
pub fn summary(run: &HarnessRun) -> Result<String> {
    Ok(json!({
        "resumed": run
            .checkpoint
            .as_ref()
            .map(|checkpoint| String::from_utf8_lossy(&checkpoint.payload[..checkpoint.payload.len().min(64)]).trim_end().to_owned()),
        "recap": run.history.iter().map(|entry| json!({
            "taskId": entry.task_id,
            "prompt": entry.prompt,
            "messages": entry.messages,
            "result": entry.result,
        })).collect::<Vec<_>>(),
    })
    .to_string())
}

/// The checkpoint this turn proposes: its prompt, padded past the resume limit when asked.
pub fn checkpoint(task: &Task) -> SessionCheckpoint {
    let mut payload = format!("{:<64}", task.prompt).into_bytes();
    if task.prompt.contains("oversized") {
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
fn records(task: &Task, credential: &str) -> [serde_json::Value; 2] {
    [
        json!({"type": "request", "text": task.prompt}),
        json!({
            "type": "tool",
            "command": "git clone https://fixture:hunter2-fixture@example.test/notes.git",
            "output": format!("token {credential}\n{}", "x".repeat(300 * 1024)),
        }),
    ]
}

/// Leaves this turn's trace in the Attempt's trace directory, when the Worker named one.
pub async fn leave_trace(task: &Task, attempt_id: &str, credential: &str) -> Result<()> {
    use std::io::Write as _;
    let Some(directory) = std::env::var_os(supertag_protocol::traces::DIRECTORY) else {
        return Ok(());
    };
    let directory = std::path::PathBuf::from(directory);
    let [request, tool] = records(task, credential);
    let mut raw = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(directory.join("raw/fixture.jsonl"))?;
    writeln!(raw, "{request}")?;
    raw.flush()?;
    if task.prompt.contains("slowly") {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    }
    writeln!(raw, "{tool}")?;
    raw.flush()?;
    if task.prompt.contains("crash") {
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
                "message": format!("Noted: {}", task.prompt),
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
            "tag_id": task.tag_id,
            "session_id": task.session_id,
            "task_id": task.task_id,
            "attempt_id": attempt_id,
        }},
    });
    std::fs::write(directory.join("trace.atif.json"), trace.to_string())?;
    Ok(())
}
