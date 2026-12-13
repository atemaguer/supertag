//! Telling an operator's mascc what a Codex turn does, as it happens, on a local Workspace whose
//! checkout the Worklet attached to it (`supertag_workspaces::mascc::hook`).
//!
//! Codex's app server shows the adapter each command and each file change when it starts and
//! when it ends, so mascc hears `pre` and `post` for both, with the command's text or the
//! changed files. Codex reads files with commands, so there is no `read` of its own. The
//! adapter answers no request before a call runs (Codex is never asked for approval), so a `pre`
//! is a notice, not a gate: Codex may already be at work when mascc hears it. mascc also hears
//! the turn start (`start`, `prompt`) and end (`stop`), all in one session per SuperTag Session. Codex has no moment between a model
//! response's calls and the next, so no `batch` is sent.
//!
//! What mascc answers at the turn's start joins the prompt. What it answers during the turn is
//! given to Codex as input to the running turn, the way live input is. A conflict warning is
//! reported to the Worker, which records it with the Control Plane, once per warning; the turn
//! is then told which Session it may message. mascc decides nothing here.
use std::path::PathBuf;

use serde_json::{Value, json};
use supertag_protocol::v2::{
    ReportSessionConflictRequest, harness_mailbox_client::HarnessMailboxClient,
};
use supertag_workspaces::mascc::hook::{Attachment, Fields, Recorded, Recorder, event};
use tonic::transport::Channel;

/// How long one conflict report may hold the turn before it goes on without it.
const REPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

fn log(line: &str) {
    // terminal-safe: standard error reaches only the Worker Host log, which redacts it.
    eprintln!("{line}");
}

/// What one of Codex's items does, for mascc, and whether it succeeded once it has ended. None
/// for an item that is no tool call of Codex's own: a message, a plan, or one of SuperTag's
/// coordination tools.
pub(crate) fn item_fields(item: &Value) -> Option<Fields> {
    let mut fields = Fields::new();
    let name = item["type"].as_str()?;
    match name {
        "commandExecution" => {
            let command = item["command"].as_str().filter(|text| !text.is_empty())?;
            fields.insert("tool", json!("exec"));
            fields.insert("command", json!(command));
            if let Some(output) = item["aggregatedOutput"].as_str() {
                fields.insert("output", json!(output));
            }
        }
        "fileChange" => {
            let mut paths: Vec<&str> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|change| change["path"].as_str())
                .filter(|path| !path.is_empty())
                .collect();
            paths.dedup();
            if paths.is_empty() {
                fields.insert("tool", json!("other"));
            } else {
                fields.insert("tool", json!("write"));
                fields.insert("paths", json!(paths));
            }
        }
        "webSearch" => {
            fields.insert("tool", json!("other"));
        }
        _ => return None,
    }
    fields.insert("name", json!(name));
    if let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) {
        fields.insert("call", json!(id));
    }
    Some(fields)
}

/// One Codex turn's reports to the attached mascc.
pub(crate) struct Observer {
    recorder: Recorder,
    mailbox: HarnessMailboxClient<Channel>,
    token: String,
    cwd: PathBuf,
    /// What mascc answered during the turn, until the turn can be told.
    waiting: Vec<String>,
}

impl Observer {
    pub(crate) fn new(attachment: Attachment, channel: Channel, token: &str, cwd: PathBuf) -> Self {
        Self {
            recorder: Recorder::new(attachment),
            mailbox: HarnessMailboxClient::new(channel),
            token: token.to_owned(),
            cwd,
            waiting: Vec::new(),
        }
    }

    /// Tells mascc of one event, reports the conflicts its answer names, and returns what may
    /// reach the model: mascc's message, and for each Session a conflict newly names, the
    /// sentence saying the turn may message it.
    async fn send(&mut self, name: &str, fields: Fields) -> Option<String> {
        // The session is the SuperTag Session: what mascc holds for it at the end of one turn
        // reaches its next.
        let event = event(name, &self.recorder.session(), "Codex", &self.cwd, fields);
        let heard = self.recorder.event(&event, &log).await;
        let mut parts: Vec<String> = heard.context.into_iter().collect();
        for conflict in &heard.conflicts {
            let request = ReportSessionConflictRequest {
                other_tag_id: conflict.tag_id.clone(),
                other_session_id: conflict.session_id.clone(),
                warning_id: conflict.id.clone(),
                path: conflict.path.clone(),
                first_line: conflict.lines.map(|(first, _)| first),
                last_line: conflict.lines.map(|(_, last)| last),
                label: conflict.label.clone(),
            };
            // One try: a Worker that does not answer in time records nothing, and the turn
            // goes on.
            let Ok(request) = crate::request(request, &self.token) else {
                continue;
            };
            let reported = tokio::time::timeout(
                REPORT_TIMEOUT,
                self.mailbox.report_session_conflict(request),
            )
            .await;
            let Ok(Ok(response)) = reported else {
                continue;
            };
            let response = response.into_inner();
            let clean = |text: &str, limit: usize| -> String {
                text.chars()
                    .filter(|character| !character.is_control())
                    .take(limit)
                    .collect()
            };
            let session = clean(&response.session, 513);
            if !response.recorded || session.is_empty() {
                continue;
            }
            let description = clean(&response.description, 300);
            let recorded = Recorded {
                session,
                description: if description.is_empty() {
                    "another Session".to_owned()
                } else {
                    description
                },
            };
            parts.extend(self.recorder.recorded(conflict, &recorded));
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// The turn starts: what mascc holds for the Session, for the prompt.
    pub(crate) async fn opening(&mut self) -> Option<String> {
        let mut parts = Vec::new();
        for name in ["start", "prompt"] {
            if let Some(context) = self.send(name, Fields::new()).await {
                self.recorder.passed();
                parts.push(context);
            }
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// One of Codex's items started (`pre`) or ended (`post`). What mascc answers waits for
    /// [`Observer::waiting`].
    pub(crate) async fn item(&mut self, method: &str, item: &Value) {
        let Some(mut fields) = item_fields(item) else {
            return;
        };
        let name = if method == "item/completed" {
            // An item that ended any other way than completed failed, or was declined.
            fields.insert("ok", json!(item["status"] == "completed"));
            "post"
        } else {
            fields.remove("output");
            "pre"
        };
        if let Some(context) = self.send(name, fields).await {
            self.waiting.push(context);
        }
    }

    /// What mascc answered since the turn was last told, to give to the running turn now.
    pub(crate) fn waiting(&mut self) -> Option<String> {
        if self.waiting.is_empty() {
            return None;
        }
        self.recorder.passed();
        Some(std::mem::take(&mut self.waiting).join("\n\n"))
    }

    /// The turn ended: mascc's natural break. Nothing it answers now can reach the model.
    pub(crate) async fn stop(&mut self) {
        self.send("stop", Fields::new()).await;
        self.waiting.clear();
    }

    /// Writes how the turn's calls to mascc went, once.
    pub(crate) fn finish(&mut self) {
        self.recorder.finish(&log);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_items_are_told_to_mascc_as_what_they_do() {
        // A command, with its text and, once it ended, what it printed.
        let command = json!({"type": "commandExecution", "id": "item-1", "command": "sed -n 1,40p src/app.rs",
            "cwd": "/checkout", "status": "completed", "exitCode": 0, "aggregatedOutput": "fn main() {}"});
        assert_eq!(
            item_fields(&command),
            Some(Fields::from([
                ("tool", json!("exec")),
                ("name", json!("commandExecution")),
                ("call", json!("item-1")),
                ("command", json!("sed -n 1,40p src/app.rs")),
                ("output", json!("fn main() {}")),
            ]))
        );
        // A file change, with every file it touches, each once.
        let change = json!({"type": "fileChange", "id": "item-2", "status": "inProgress", "changes": [
            {"path": "src/billing.rs", "kind": {"type": "update"}},
            {"path": "src/billing.rs", "kind": {"type": "update"}},
            {"path": "src/tax.rs", "kind": {"type": "add"}},
            {"kind": {"type": "delete"}}]});
        assert_eq!(
            item_fields(&change),
            Some(Fields::from([
                ("tool", json!("write")),
                ("name", json!("fileChange")),
                ("call", json!("item-2")),
                ("paths", json!(["src/billing.rs", "src/tax.rs"])),
            ]))
        );
        // A change that names no file, and a web search, are calls with no files.
        for (item, name) in [
            (
                json!({"type": "fileChange", "id": "item-3", "changes": []}),
                "fileChange",
            ),
            (
                json!({"type": "webSearch", "id": "item-4", "query": "rust"}),
                "webSearch",
            ),
        ] {
            let fields = item_fields(&item).expect("a call");
            assert_eq!(fields["tool"], json!("other"));
            assert_eq!(fields["name"], json!(name));
        }
        // What is no tool call of Codex's own is not told: its messages and plans, SuperTag's
        // coordination tools, and a command with no text.
        for item in [
            json!({"type": "agentMessage", "id": "item-5", "text": "Done"}),
            json!({"type": "reasoning", "id": "item-6"}),
            json!({"type": "dynamicToolCall", "id": "item-7", "tool": "send_message"}),
            json!({"type": "commandExecution", "id": "item-8", "command": ""}),
            json!({"id": "item-9"}),
        ] {
            assert_eq!(item_fields(&item), None, "{item}");
        }
    }
}
