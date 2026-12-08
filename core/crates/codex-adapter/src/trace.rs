//! The trace of one Codex turn, from Codex's own rollout files, left in the Task Attempt's trace
//! directory for the Worker to ship (see `supertag_protocol::traces`).
//!
//! - `raw/<rollout>.jsonl`: what the turn appended to each rollout under its private
//!   `CODEX_HOME/sessions`, copied every few seconds while Codex runs and once more when it
//!   stops. A resumed thread's earlier lines are already in earlier traces, and Codex's home is
//!   deleted with the turn, so the Worker cannot read the rollouts where Codex writes them.
//! - `trace.atif.json`: the same records as one ATIF v1.8 document, written when Codex stops.
//!
//! Unlike a checkpoint, a trace is written whatever the rollouts' size, so a thread too big to
//! resume still leaves its trace.
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use supertag_protocol::{atif, traces, v2::Task};
use tokio_util::sync::CancellationToken;

/// How long each rollout was before the turn, by its path under `sessions`.
pub(crate) type Lengths = BTreeMap<String, u64>;

/// The most a turn's rollouts may add and still leave a trace.
const MAX_TURN_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 64;
/// A rollout's first line, its Session metadata, is read apart from what the turn added.
const MAX_METADATA_BYTES: u64 = 4 * 1024 * 1024;
/// How often a running turn's new rollout lines are copied to the trace directory.
const COPY_INTERVAL: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5_000 });

/// Visits every rollout under `home/sessions`, opened so a native tool cannot swap in a link.
fn rollouts(home: &Path, visit: &mut dyn FnMut(&str, File) -> Result<()>) -> Result<()> {
    fn walk(
        directory: &File,
        path: &Path,
        relative: &Path,
        seen: &mut usize,
        visit: &mut dyn FnMut(&str, File) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            relative.components().count() <= 5,
            "Codex transcript nesting exceeds its limit"
        );
        let mut entries = std::fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            *seen += 1;
            ensure!(*seen <= 1024, "too many Codex transcript entries");
            let name = entry.file_name();
            let child =
                crate::checkpoint::open_child(directory, &name, entry.file_type()?.is_dir())?;
            let metadata = child.metadata()?;
            let relative = relative.join(&name);
            if metadata.is_dir() {
                walk(&child, &path.join(&name), &relative, seen, visit)?;
            } else if metadata.is_file()
                && metadata.nlink() == 1
                && let Some(relative) = relative.to_str().filter(|path| path.ends_with(".jsonl"))
            {
                visit(relative, child)?;
            }
        }
        Ok(())
    }
    let path = home.join("sessions");
    let Ok(directory) = File::open(&path) else {
        // A fresh thread's home has no rollouts yet.
        return Ok(());
    };
    walk(&directory, &path, Path::new(""), &mut 0, visit)
}

/// How long each rollout is now. Taken before Codex starts, it is what a restored checkpoint
/// already held; empty for a fresh thread.
pub(crate) fn lengths(home: &Path) -> Lengths {
    let mut lengths = Lengths::new();
    let _ = rollouts(home, &mut |path, file| {
        lengths.insert(path.to_owned(), file.metadata()?.len());
        Ok(())
    });
    lengths
}

/// One thread's rollout: its identity from its first line, and the records the turn added.
struct Thread {
    id: String,
    parent: Option<String>,
    version: Option<String>,
    added: Vec<Value>,
}

fn threads(home: &Path, before: &Lengths) -> Result<Vec<Thread>> {
    let mut threads = Vec::new();
    let mut budget = MAX_TURN_BYTES;
    rollouts(home, &mut |path, file| {
        ensure!(threads.len() < MAX_FILES, "too many Codex transcripts");
        let length = file.metadata()?.len();
        let mut reader = BufReader::new(file);
        let mut first = String::new();
        (&mut reader)
            .take(MAX_METADATA_BYTES)
            .read_line(&mut first)?;
        let Ok(metadata) = serde_json::from_str::<Value>(&first) else {
            return Ok(());
        };
        let Some(id) = metadata.pointer("/payload/id").and_then(Value::as_str) else {
            return Ok(());
        };
        // A rollout shorter than it was is not the file the turn resumed: all of it is new.
        let start = before.get(path).copied().filter(|start| *start <= length);
        reader.seek(SeekFrom::Start(start.unwrap_or(0)))?;
        let mut added = String::new();
        reader.take(budget + 1).read_to_string(&mut added)?;
        ensure!(
            added.len() as u64 <= budget,
            "the turn's Codex transcripts are over 64 MiB"
        );
        budget -= added.len() as u64;
        threads.push(Thread {
            id: id.to_owned(),
            parent: metadata
                .pointer("/payload/source/subagent/thread_spawn/parent_thread_id")
                .and_then(Value::as_str)
                .map(str::to_owned),
            version: metadata
                .pointer("/payload/cli_version")
                .and_then(Value::as_str)
                .map(str::to_owned),
            // A line Codex was still writing when it stopped does not parse, and is left out.
            added: added
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect(),
        });
        Ok(())
    })?;
    Ok(threads)
}

/// The text of a message's content or a tool's output. A part that is not text, such as an
/// image, is named; an output with a `content` of its own is that content.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .map(|part| match part.get("text").and_then(Value::as_str) {
                Some(text) => text.to_owned(),
                None => format!(
                    "[{}]",
                    part.get("type").and_then(Value::as_str).unwrap_or("part")
                ),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(fields) if fields.contains_key("content") => text(&fields["content"]),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// What an agent step is being given, which decides whether it belongs to the step in progress.
#[derive(PartialEq)]
enum Part {
    Reasoning,
    Message,
    Call,
    /// A call Codex's own tool made while it ran, such as a command inside `exec`.
    Nested,
}

/// The steps of one thread's records, in order.
///
/// - `response_item` `message`: a user step for `role: user`, the agent's message for
///   `assistant`, a system step for any other role.
/// - `reasoning`: the agent step's `reasoning_content` (its summary and any plain content; the
///   encrypted content is left out).
/// - `function_call`, `custom_tool_call`, `local_shell_call`, `web_search_call`: a tool call,
///   and `function_call_output` or `custom_tool_call_output` its observation.
/// - `event_msg` `item_completed` for a command, an MCP tool call, a file change, or a web
///   search that no `response_item` recorded: a tool call with its output. Codex's `exec` tool
///   runs a script that makes such calls, and a rollout holds them only as these events. They
///   join the step in progress; with none, they are a step that called no model.
/// - `turn_context`, or the `model` of a `world_state`: the model and effort of the steps after
///   it. `event_msg` `token_count`: the metrics of the agent step before it. `compacted`: a
///   system step.
///
/// A rollout does not mark where one model response ends, so an agent step ends when a tool
/// output arrives for it, or when reasoning or a message follows its message or its calls. Every
/// other record (the `event_msg` copies of messages and reasoning, session metadata) is left
/// out.
#[derive(Default)]
struct Steps {
    steps: Vec<Value>,
    /// The step that made each tool call.
    callers: HashMap<String, usize>,
    /// The agent step in progress.
    open: Option<usize>,
    model: Option<String>,
    effort: Option<String>,
    timestamp: Option<String>,
}

impl Steps {
    fn push(&mut self, source: &str, message: String) -> &mut Map<String, Value> {
        let mut step = json!({
            "step_id": self.steps.len() + 1,
            "source": source,
            "message": message,
        });
        if let Some(timestamp) = &self.timestamp {
            step["timestamp"] = json!(timestamp);
        }
        self.open = None;
        self.steps.push(step);
        self.steps
            .last_mut()
            .and_then(Value::as_object_mut)
            .expect("a step is an object")
    }

    fn agent(&mut self, part: Part) -> &mut Map<String, Value> {
        let continues = self.open.is_some_and(|open| {
            let step = &self.steps[open];
            let said = step["message"]
                .as_str()
                .is_some_and(|text| !text.is_empty());
            let called = step.get("tool_calls").is_some();
            match part {
                Part::Nested => true,
                _ if step.get("observation").is_some() => false,
                Part::Reasoning | Part::Message => !said && !called,
                Part::Call => true,
            }
        });
        if !continues {
            let (model, effort) = (self.model.clone(), self.effort.clone());
            let step = self.push("agent", String::new());
            if part == Part::Nested {
                // No model response came before it in this trace.
                step.insert("llm_call_count".into(), json!(0));
            } else {
                if let Some(model) = model {
                    step.insert("model_name".into(), json!(model));
                }
                if let Some(effort) = effort {
                    step.insert("reasoning_effort".into(), json!(effort));
                }
            }
            self.open = Some(self.steps.len() - 1);
        }
        self.steps[self.open.expect("an agent step is open")]
            .as_object_mut()
            .expect("a step is an object")
    }

    /// Adds a tool call to the step it belongs to, and returns the ID it has in the trajectory.
    fn call(&mut self, part: Part, id: Option<&str>, name: &str, arguments: Value) -> String {
        let id = match id.filter(|id| !id.is_empty() && !self.callers.contains_key(*id)) {
            Some(id) => id.to_owned(),
            // A call Codex gave no ID of its own still needs one in its trajectory.
            None => format!("{name}-{}", self.callers.len() + 1),
        };
        let arguments = match arguments {
            Value::Object(_) => arguments,
            other => json!({"input": other}),
        };
        let step = self.agent(part);
        let calls = step.entry("tool_calls").or_insert_with(|| json!([]));
        if let Some(calls) = calls.as_array_mut() {
            calls.push(json!({
                "tool_call_id": id,
                "function_name": name,
                "arguments": arguments,
            }));
        }
        self.callers
            .insert(id.clone(), self.open.expect("the call's step"));
        id
    }

    /// A completed item of Codex's event stream. A command, an MCP tool call, a file change, or
    /// a web search that no `response_item` recorded is a tool call with its output; every other
    /// item repeats a `response_item`.
    fn item(&mut self, item: &Value) {
        let field = |name: &str| item.get(name).and_then(Value::as_str);
        let Some(id) = field("id").filter(|id| !self.callers.contains_key(*id)) else {
            return;
        };
        let kind = field("type")
            .unwrap_or_default()
            .replace('_', "")
            .to_lowercase();
        let (name, arguments, output, failed) = match kind.as_str() {
            "commandexecution" => (
                "command_execution".to_owned(),
                json!({"command": item["command"], "cwd": item["cwd"]}),
                json!({
                    "content": item["aggregated_output"],
                    "exit_code": item["exit_code"],
                }),
                item["exit_code"].as_i64().is_some_and(|code| code != 0),
            ),
            "mcptoolcall" => (
                format!(
                    "mcp__{}__{}",
                    field("server").unwrap_or_default(),
                    field("tool").unwrap_or_default()
                ),
                item["arguments"].clone(),
                match &item["result"] {
                    Value::Null => item["error"].clone(),
                    result => result.clone(),
                },
                item.pointer("/result/isError").and_then(Value::as_bool) == Some(true)
                    || !item["error"].is_null(),
            ),
            "filechange" => (
                "file_change".to_owned(),
                json!({"changes": item["changes"]}),
                item["status"].clone(),
                false,
            ),
            "extension" if item.get("query").is_some() => (
                field("kind").unwrap_or("web_search").to_owned(),
                json!({"query": item["query"], "action": item["action"]}),
                match &item["results"] {
                    Value::Array(results) if results.is_empty() => Value::Null,
                    Value::Null => Value::Null,
                    results => json!(results.to_string()),
                },
                false,
            ),
            _ => return,
        };
        let id = self.call(Part::Nested, Some(id), &name, arguments);
        let mut extra = Map::new();
        if let Some(code) = output.get("exit_code").filter(|code| !code.is_null()) {
            extra.insert("exit_code".into(), code.clone());
        }
        if failed {
            extra.insert("success".into(), json!(false));
        }
        self.output(Some(&id), &output);
        if !extra.is_empty()
            && let Some(result) = self.steps[self.callers[&id]]
                .pointer_mut("/observation/results")
                .and_then(Value::as_array_mut)
                .and_then(|results| results.last_mut())
        {
            result["extra"] = Value::Object(extra);
        }
    }

    fn output(&mut self, id: Option<&str>, output: &Value) {
        let mut result = json!({"content": text(output)});
        if output.get("success").and_then(Value::as_bool) == Some(false) {
            result["extra"] = json!({"success": false});
        }
        match id.and_then(|id| self.callers.get(id).copied()) {
            Some(caller) => {
                result["source_call_id"] = json!(id);
                let step = self.steps[caller].as_object_mut().expect("a step");
                let observation = step
                    .entry("observation")
                    .or_insert_with(|| json!({"results": []}));
                if let Some(results) = observation["results"].as_array_mut() {
                    results.push(result);
                }
            }
            // The call was made in an earlier turn, so this trace has no step to hold it.
            None => {
                result["extra"]["call_id"] = json!(id);
                self.push("system", String::new())
                    .insert("observation".into(), json!({"results": [result]}));
            }
        }
    }

    fn record(&mut self, record: &Value) {
        self.timestamp = record
            .get("timestamp")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let payload = &record["payload"];
        let field = |name: &str| payload.get(name).and_then(Value::as_str);
        match record.get("type").and_then(Value::as_str) {
            Some("turn_context") => {
                self.model = field("model").map(str::to_owned).or(self.model.take());
                self.effort = field("effort").map(str::to_owned).or(self.effort.take());
            }
            // Newer Codex names the model here, and writes a `turn_context` only now and then.
            Some("world_state") => {
                if let Some(model) = payload
                    .pointer("/state/model/model")
                    .and_then(Value::as_str)
                {
                    self.model = Some(model.to_owned());
                }
            }
            Some("event_msg") if field("type") == Some("item_completed") => {
                self.item(&payload["item"]);
            }
            Some("compacted") => {
                let message = field("message").unwrap_or_default().to_owned();
                self.push("system", message)
                    .insert("extra".into(), json!({"type": "compacted"}));
            }
            Some("event_msg") if field("type") == Some("token_count") => {
                let Some(usage) = payload.pointer("/info/last_token_usage") else {
                    return;
                };
                // A step that called no model has no metrics.
                let Some(open) = self
                    .open
                    .filter(|open| self.steps[*open].get("llm_call_count").is_none())
                else {
                    return;
                };
                let count = |name: &str| usage.get(name).and_then(Value::as_u64).unwrap_or(0);
                let mut metrics = json!({
                    "prompt_tokens": count("input_tokens"),
                    "completion_tokens": count("output_tokens"),
                    "cached_tokens": count("cached_input_tokens"),
                });
                if count("reasoning_output_tokens") > 0 {
                    metrics["extra"] =
                        json!({"reasoning_output_tokens": count("reasoning_output_tokens")});
                }
                self.steps[open]["metrics"] = metrics;
            }
            Some("response_item") => match field("type").or(field("role").map(|_| "message")) {
                Some("message") => {
                    let said = text(&payload["content"]);
                    match field("role") {
                        Some("assistant") => {
                            self.agent(Part::Message)
                                .insert("message".into(), json!(said));
                        }
                        Some("user") => {
                            self.push("user", said);
                        }
                        _ => {
                            self.push("system", said);
                        }
                    }
                }
                Some("reasoning") => {
                    let thought = [&payload["summary"], &payload["content"]]
                        .into_iter()
                        .filter(|part| part.is_array())
                        .map(text)
                        .filter(|text| !text.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if thought.is_empty() {
                        return;
                    }
                    let step = self.agent(Part::Reasoning);
                    let thought = match step.get("reasoning_content").and_then(Value::as_str) {
                        Some(earlier) => format!("{earlier}\n{thought}"),
                        None => thought,
                    };
                    step.insert("reasoning_content".into(), json!(thought));
                }
                Some("function_call") => {
                    // Codex records a function's arguments as the JSON text the model wrote.
                    let arguments = field("arguments")
                        .and_then(|text| serde_json::from_str(text).ok())
                        .unwrap_or_else(|| payload["arguments"].clone());
                    let id = self.call(
                        Part::Call,
                        field("call_id"),
                        field("name").unwrap_or("function"),
                        arguments,
                    );
                    // A tool of an MCP server or a plugin is named within its namespace.
                    if let Some(namespace) = field("namespace")
                        && let Some(call) = self.steps[self.callers[&id]]
                            .pointer_mut("/tool_calls")
                            .and_then(Value::as_array_mut)
                            .and_then(|calls| calls.last_mut())
                    {
                        call["extra"] = json!({"namespace": namespace});
                    }
                }
                Some("custom_tool_call") => {
                    self.call(
                        Part::Call,
                        field("call_id"),
                        field("name").unwrap_or("custom_tool"),
                        json!({"input": payload["input"]}),
                    );
                }
                Some("local_shell_call") => {
                    self.call(
                        Part::Call,
                        field("call_id").or(field("id")),
                        "local_shell",
                        payload["action"].clone(),
                    );
                }
                Some("web_search_call") => {
                    self.call(
                        Part::Call,
                        field("id"),
                        "web_search",
                        payload["action"].clone(),
                    );
                }
                Some("function_call_output" | "custom_tool_call_output") => {
                    self.output(field("call_id"), &payload["output"])
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn trajectory(thread: &Thread) -> Option<Value> {
    let mut steps = Steps::default();
    for record in &thread.added {
        steps.record(record);
    }
    if steps.steps.is_empty() {
        return None;
    }
    let total = |name: &str| -> u64 {
        steps
            .steps
            .iter()
            .filter_map(|step| step.pointer(&format!("/metrics/{name}"))?.as_u64())
            .sum()
    };
    let final_metrics = json!({
        "total_prompt_tokens": total("prompt_tokens"),
        "total_completion_tokens": total("completion_tokens"),
        "total_cached_tokens": total("cached_tokens"),
        "total_steps": steps.steps.len(),
    });
    let mut agent = json!({
        "name": "codex",
        "version": thread.version.as_deref().unwrap_or("unknown"),
    });
    if let Some(model) = &steps.model {
        agent["model_name"] = json!(model);
    }
    Some(json!({
        "schema_version": atif::SCHEMA_VERSION,
        "session_id": thread.id,
        "agent": agent,
        "final_metrics": final_metrics,
        "steps": steps.steps,
    }))
}

/// The turn's trace: the root thread's new records as its steps, and each subagent thread's as
/// an embedded subagent trajectory named by its thread, with `secrets` hidden. `None` when the
/// turn added no step.
pub(crate) fn document(home: &Path, before: &Lengths, secrets: &[String]) -> Result<Option<Value>> {
    let threads = threads(home, before)?;
    let Some(mut document) = threads
        .iter()
        .filter(|thread| thread.parent.is_none())
        .find_map(trajectory)
    else {
        return Ok(None);
    };
    let subagents: Vec<Value> = threads
        .iter()
        .filter(|thread| thread.parent.is_some())
        .filter_map(|thread| {
            let mut child = trajectory(thread)?;
            child["trajectory_id"] = json!(thread.id);
            child["extra"] = json!({"parent_thread_id": thread.parent});
            Some(child)
        })
        .collect();
    if !subagents.is_empty() {
        document["subagent_trajectories"] = json!(subagents);
    }
    crate::checkpoint::redact_value(&mut document, secrets);
    Ok(Some(document))
}

/// The raw file a rollout's new lines go to: its path under `sessions` with `-` for `/`, or a
/// name made from the path's digest when that is not a raw file's name.
fn raw_file(rollout: &str) -> String {
    let flat = rollout.replace('/', "-");
    if traces::valid_raw_file(&flat) {
        flat
    } else {
        let digest = format!("{:x}", Sha256::digest(rollout.as_bytes()));
        format!("rollout-{}.jsonl", &digest[..32])
    }
}

/// Appends what each rollout gained since the last copy to its raw file. `copied` is how far
/// each rollout has been copied, starting from its length before the turn.
fn copy_new(home: &Path, raw: &Path, copied: &mut Lengths) -> Result<()> {
    rollouts(home, &mut |path, mut file| {
        let length = file.metadata()?.len();
        // A rollout shorter than it was is not the file the turn resumed: all of it is new.
        let start = copied.get(path).copied().filter(|start| *start <= length);
        let start = start.unwrap_or(0);
        if length == start {
            return Ok(());
        }
        file.seek(SeekFrom::Start(start))?;
        let mut output = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(raw.join(raw_file(path)))?;
        std::io::copy(&mut file.take(length - start), &mut output)?;
        output.flush()?;
        copied.insert(path.to_owned(), length);
        Ok(())
    })
}

/// A turn's trace being left in the Attempt's trace directory.
pub(crate) struct Capture {
    directory: PathBuf,
    home: PathBuf,
    before: Lengths,
    stop: CancellationToken,
    copying: tokio::task::JoinHandle<Lengths>,
}

impl Capture {
    /// Starts copying the turn's new rollout lines, when the Worker named a trace directory.
    /// `before` is how long each restored rollout was before Codex started.
    pub(crate) fn start(
        environment: &BTreeMap<OsString, OsString>,
        home: &Path,
        before: Lengths,
    ) -> Option<Self> {
        let directory = PathBuf::from(environment.get(&OsString::from(traces::DIRECTORY))?);
        let raw = directory.join(traces::RAW);
        std::fs::create_dir_all(&raw).ok()?;
        let stop = CancellationToken::new();
        let (stopped, source, mut copied) = (stop.clone(), home.to_owned(), before.clone());
        let copying = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stopped.cancelled() => return copied,
                    _ = tokio::time::sleep(COPY_INTERVAL) => {}
                }
                // A copy that fails now is made again by the next one, or the last.
                let _ = copy_new(&source, &raw, &mut copied);
            }
        });
        Some(Self {
            directory,
            home: home.to_owned(),
            before,
            stop,
            copying,
        })
    }

    /// Once Codex has stopped: copies what is left of the rollouts, and writes the normalized
    /// trace for `task`'s Attempt. A turn never fails because its trace could not be left: the
    /// reason goes to this host's log.
    pub(crate) async fn finish(self, task: &Task, attempt_id: &str, secrets: &[String]) {
        self.stop.cancel();
        let left = async {
            let mut copied = self
                .copying
                .await
                .context("the copy of Codex's records stopped")?;
            copy_new(&self.home, &self.directory.join(traces::RAW), &mut copied)?;
            let Some(mut document) = document(&self.home, &self.before, secrets)? else {
                return Ok(());
            };
            document["extra"] = json!({"supertag": {
                "tag_id": task.tag_id,
                "session_id": task.session_id,
                "task_id": task.task_id,
                "attempt_id": attempt_id,
            }});
            // Written whole under another name, so the Worker never reads half a document.
            let staged = self.directory.join(".trace.atif.json");
            std::fs::write(&staged, serde_json::to_vec(&document)?)?;
            std::fs::rename(staged, self.directory.join(traces::NORMALIZED))?;
            anyhow::Ok(())
        };
        if let Err(error) = left.await {
            // terminal-safe: read only by the redacting Worker Host log.
            eprintln!(
                "Codex adapter left no whole trace of this turn: {}",
                crate::auth::redact(format!("{error:#}"), secrets)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "provider-secret-private-fixture-123";

    fn lines(records: &[Value]) -> String {
        records.iter().map(|record| format!("{record}\n")).collect()
    }

    fn item(payload: Value) -> Value {
        json!({"timestamp": "2026-12-04T10:00:00.000Z", "type": "response_item", "payload": payload})
    }

    /// A rollout as Codex writes it: session metadata, an earlier turn, then this turn.
    fn rollout() -> (String, String) {
        let earlier = lines(&[
            json!({"type": "session_meta", "payload": {"id": "thread-1", "cwd": "/work", "cli_version": "0.163.0"}}),
            item(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "an earlier request"}]}),
            ),
            item(
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "an earlier answer"}]}),
            ),
        ]);
        let turn = lines(&[
            json!({"type": "turn_context", "payload": {"cwd": "/work", "model": "gpt-fixture", "effort": "high"}}),
            item(
                json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "Sandbox: read-only"}]}),
            ),
            item(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Why does the deploy fail?"}]}),
            ),
            json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Why does the deploy fail?"}}),
            item(
                json!({"type": "reasoning", "summary": [{"type": "summary_text", "text": "The log will say which step failed."}], "encrypted_content": "opaque"}),
            ),
            item(
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Reading the log."}]}),
            ),
            item(
                json!({"type": "function_call", "name": "shell", "call_id": "call_1", "arguments": json!({"command": ["curl", "-H", format!("x-api-key: {SECRET}"), "https://deploy.test/log"]}).to_string()}),
            ),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 130, "cached_input_tokens": 100, "output_tokens": 30, "reasoning_output_tokens": 12}}}}),
            item(
                json!({"type": "function_call_output", "call_id": "call_1", "output": {"content": format!("401 for key {SECRET}"), "success": false}}),
            ),
            item(
                json!({"type": "custom_tool_call", "call_id": "call_2", "name": "apply_patch", "input": "*** Begin Patch"}),
            ),
            item(json!({"type": "custom_tool_call_output", "call_id": "call_2", "output": "Done"})),
            item(
                json!({"type": "reasoning", "summary": [], "content": [{"type": "reasoning_text", "text": "The key expired."}]}),
            ),
            item(
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Its key expired."}]}),
            ),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 6, "cached_input_tokens": 0, "output_tokens": 4}}}}),
        ]);
        (earlier, turn)
    }

    fn home(files: &[(&str, &str)]) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = home.path().join("sessions").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        home
    }

    fn captured(home: &Path, before: &Lengths) -> Value {
        document(home, before, &[SECRET.to_owned()])
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_turn_becomes_steps_with_reasoning_tool_calls_and_outputs_without_its_secrets() {
        let (earlier, turn) = rollout();
        let home = home(&[("2026/12/04/rollout-thread-1.jsonl", &earlier)]);
        let before = lengths(home.path());
        assert_eq!(before.len(), 1);
        let path = home
            .path()
            .join("sessions/2026/12/04/rollout-thread-1.jsonl");
        std::fs::write(&path, format!("{earlier}{turn}")).unwrap();

        let trace = captured(home.path(), &before);
        assert_eq!(atif::validate(&trace), Ok(5));
        let encoded = trace.to_string();
        assert!(
            !encoded.contains(SECRET) && !encoded.contains("an earlier"),
            "{encoded}"
        );
        assert!(!encoded.contains("opaque"));
        assert_eq!(trace["schema_version"], "ATIF-v1.8");
        assert_eq!(trace["session_id"], "thread-1");
        assert_eq!(
            trace["agent"],
            json!({"name": "codex", "version": "0.163.0", "model_name": "gpt-fixture"})
        );
        let steps = trace["steps"].as_array().unwrap();
        assert_eq!(
            steps
                .iter()
                .map(|step| step["source"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["system", "user", "agent", "agent", "agent"]
        );
        assert_eq!(steps[1]["message"], "Why does the deploy fail?");
        // Reasoning, a message, and a call of one model response are one step, with its output.
        assert_eq!(
            steps[2],
            json!({
                "step_id": 3,
                "source": "agent",
                "timestamp": "2026-12-04T10:00:00.000Z",
                "model_name": "gpt-fixture",
                "reasoning_effort": "high",
                "message": "Reading the log.",
                "reasoning_content": "The log will say which step failed.",
                "tool_calls": [{
                    "tool_call_id": "call_1",
                    "function_name": "shell",
                    "arguments": {"command": ["curl", "-H", "x-api-key: [REDACTED]", "https://deploy.test/log"]},
                }],
                "observation": {"results": [{
                    "source_call_id": "call_1",
                    "content": "401 for key [REDACTED]",
                    "extra": {"success": false},
                }]},
                "metrics": {
                    "prompt_tokens": 130,
                    "completion_tokens": 30,
                    "cached_tokens": 100,
                    "extra": {"reasoning_output_tokens": 12},
                },
            })
        );
        // The call after an output starts the next step; so does reasoning after a call.
        assert_eq!(
            steps[3]["tool_calls"][0]["arguments"],
            json!({"input": "*** Begin Patch"})
        );
        assert_eq!(steps[3]["observation"]["results"][0]["content"], "Done");
        assert_eq!(steps[4]["reasoning_content"], "The key expired.");
        assert_eq!(steps[4]["message"], "Its key expired.");
        assert_eq!(
            trace["final_metrics"],
            json!({
                "total_prompt_tokens": 136,
                "total_completion_tokens": 34,
                "total_cached_tokens": 100,
                "total_steps": 5,
            })
        );
    }

    #[test]
    fn a_subagent_thread_is_embedded_and_an_unchanged_thread_leaves_no_trace() {
        let (earlier, turn) = rollout();
        let child = lines(&[
            json!({"type": "session_meta", "payload": {"id": "thread-2", "source": {"subagent": {"thread_spawn": {"parent_thread_id": "thread-1"}}}}}),
            item(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Check the key"}]}),
            ),
            item(
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "The key expired."}]}),
            ),
        ]);
        let home = home(&[
            ("rollout-thread-1.jsonl", &format!("{earlier}{turn}")),
            ("rollout-thread-2.jsonl", &child),
        ]);
        // A fresh thread: everything under `sessions` is this turn's.
        let trace = captured(home.path(), &Lengths::new());
        assert_eq!(atif::validate(&trace), Ok(7));
        let subagents = trace["subagent_trajectories"].as_array().unwrap();
        assert_eq!(subagents.len(), 1);
        assert_eq!(subagents[0]["trajectory_id"], "thread-2");
        assert_eq!(
            subagents[0]["extra"],
            json!({"parent_thread_id": "thread-1"})
        );
        assert_eq!(subagents[0]["steps"][1]["message"], "The key expired.");

        // Nothing added since the lengths were taken: no trace. No rollouts at all: none either.
        let unchanged = lengths(home.path());
        assert!(document(home.path(), &unchanged, &[]).unwrap().is_none());
        let empty = tempfile::tempdir().unwrap();
        assert!(lengths(empty.path()).is_empty());
        assert!(
            document(empty.path(), &Lengths::new(), &[])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn an_output_whose_call_came_earlier_is_kept_and_a_half_written_line_is_left_out() {
        let (earlier, _) = rollout();
        let turn = lines(&[
            item(json!({"type": "function_call_output", "call_id": "call_0", "output": "late"})),
            item(
                json!({"type": "local_shell_call", "call_id": "call_3", "action": {"command": ["cat", "big.txt"]}}),
            ),
            item(json!({"type": "function_call_output", "call_id": "call_3", "output": "big"})),
        ]);
        let turn = format!("{turn}{{\"type\":\"response_item\",\"payl");
        let home = home(&[("rollout-thread-1.jsonl", &earlier)]);
        let before = lengths(home.path());
        std::fs::write(
            home.path().join("sessions/rollout-thread-1.jsonl"),
            format!("{earlier}{turn}"),
        )
        .unwrap();
        let trace = captured(home.path(), &before);
        assert_eq!(atif::validate(&trace), Ok(2));
        assert_eq!(
            trace["steps"][0]["observation"]["results"][0],
            json!({"content": "late", "extra": {"call_id": "call_0"}})
        );
        assert_eq!(
            trace["steps"][1]["observation"]["results"][0],
            json!({"source_call_id": "call_3", "content": "big"})
        );
    }

    /// An event of Codex's own stream, which a rollout also records.
    fn completed(item: Value) -> Value {
        json!({"timestamp": "2026-12-04T10:00:01.000Z", "type": "event_msg", "payload": {
            "type": "item_completed", "thread_id": "thread-1", "turn_id": "turn-1", "item": item,
        }})
    }

    #[test]
    fn calls_a_script_made_inside_exec_are_tool_calls_of_its_step_with_their_outputs() {
        // Shapes real rollouts hold: Codex's `exec` tool runs a script whose commands, MCP
        // calls, searches, and file changes a rollout records only as completed items; the
        // model is named by a `world_state`; a function is named within a namespace.
        let turn = lines(&[
            json!({"type": "session_meta", "payload": {"id": "thread-1", "cli_version": "0.171.0"}}),
            json!({"type": "world_state", "payload": {"full": true, "state": {"model": {"model": "gpt-fixture", "instructions": "Be brief."}}}}),
            item(
                json!({"type": "custom_tool_call", "call_id": "call_exec", "name": "exec", "input": "await tools.shell('cargo test')", "status": "completed"}),
            ),
            completed(
                json!({"type": "CommandExecution", "id": "cmd_1", "command": ["cargo", "test"], "cwd": "/work", "aggregated_output": format!("1 failed with {SECRET}"), "exit_code": 101, "status": "failed"}),
            ),
            completed(
                json!({"type": "McpToolCall", "id": "mcp_1", "server": "docs", "tool": "search", "arguments": {"query": "deploy"}, "result": {"content": [{"type": "text", "text": "two pages"}], "isError": false}, "status": "completed"}),
            ),
            completed(
                json!({"type": "Extension", "id": "web_1", "kind": "web_search", "query": "deploy key", "action": {"type": "search", "query": "deploy key"}, "results": [{"title": "Keys"}]}),
            ),
            completed(
                json!({"type": "FileChange", "id": "patch_1", "changes": {"deploy.yaml": {"type": "update"}}, "status": "completed"}),
            ),
            // Items that repeat a `response_item` are left out.
            completed(json!({"type": "AgentMessage", "id": "msg_1", "content": []})),
            completed(json!({"type": "Reasoning", "id": "rs_1", "summary_text": []})),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 50, "output_tokens": 9}}}}),
            item(
                json!({"type": "custom_tool_call_output", "call_id": "call_exec", "output": [{"type": "input_text", "text": "script done"}, {"type": "input_image", "image_url": "data:"}]}),
            ),
            item(
                json!({"type": "function_call", "call_id": "call_js", "namespace": "mcp__repl", "name": "js", "arguments": "{\"code\":\"1+1\"}"}),
            ),
            // The same call again as an item: already recorded.
            completed(
                json!({"type": "McpToolCall", "id": "call_js", "server": "repl", "tool": "js", "arguments": {"code": "1+1"}, "result": {"content": [], "isError": false}}),
            ),
            item(
                json!({"type": "function_call_output", "call_id": "call_js", "output": [{"type": "input_text", "text": "2"}]}),
            ),
        ]);
        let home = home(&[("rollout-thread-1.jsonl", &turn)]);
        let trace = captured(home.path(), &Lengths::new());
        assert_eq!(atif::validate(&trace), Ok(2));
        assert!(!trace.to_string().contains(SECRET));
        assert_eq!(trace["agent"]["model_name"], "gpt-fixture");
        let step = &trace["steps"][0];
        assert_eq!(step["model_name"], "gpt-fixture");
        assert_eq!(
            step["tool_calls"],
            json!([
                {"tool_call_id": "call_exec", "function_name": "exec", "arguments": {"input": "await tools.shell('cargo test')"}},
                {"tool_call_id": "cmd_1", "function_name": "command_execution", "arguments": {"command": ["cargo", "test"], "cwd": "/work"}},
                {"tool_call_id": "mcp_1", "function_name": "mcp__docs__search", "arguments": {"query": "deploy"}},
                {"tool_call_id": "web_1", "function_name": "web_search", "arguments": {"query": "deploy key", "action": {"type": "search", "query": "deploy key"}}},
                {"tool_call_id": "patch_1", "function_name": "file_change", "arguments": {"changes": {"deploy.yaml": {"type": "update"}}}},
            ])
        );
        assert_eq!(
            step["observation"]["results"],
            json!([
                {"source_call_id": "cmd_1", "content": "1 failed with [REDACTED]", "extra": {"exit_code": 101, "success": false}},
                {"source_call_id": "mcp_1", "content": "two pages"},
                {"source_call_id": "web_1", "content": "[{\"title\":\"Keys\"}]"},
                {"source_call_id": "patch_1", "content": "completed"},
                {"source_call_id": "call_exec", "content": "script done\n[input_image]"},
            ])
        );
        assert_eq!(
            step["metrics"],
            json!({"prompt_tokens": 50, "completion_tokens": 9, "cached_tokens": 0})
        );
        // A function of a namespace keeps it, and is one call though an item repeats it.
        assert_eq!(
            trace["steps"][1]["tool_calls"],
            json!([{"tool_call_id": "call_js", "function_name": "js", "arguments": {"code": "1+1"}, "extra": {"namespace": "mcp__repl"}}])
        );
        assert_eq!(
            trace["steps"][1]["observation"]["results"],
            json!([{"source_call_id": "call_js", "content": "2"}])
        );
    }

    #[test]
    fn a_call_with_no_model_response_before_it_is_a_step_that_called_no_model() {
        // A command still running when the earlier turn ended completes in this one.
        let turn = lines(&[
            json!({"type": "session_meta", "payload": {"id": "thread-1"}}),
            json!({"type": "turn_context", "payload": {"model": "gpt-fixture", "effort": "low"}}),
            completed(
                json!({"type": "command_execution", "id": "cmd_9", "command": ["sleep", "5"], "cwd": "/work", "aggregated_output": "", "exit_code": 0}),
            ),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 5, "output_tokens": 1}}}}),
            // An item of a kind this converter does not know is left out.
            completed(json!({"type": "ImageView", "id": "img_1", "path": "a.png"})),
        ]);
        let home = home(&[("rollout-thread-1.jsonl", &turn)]);
        let trace = captured(home.path(), &Lengths::new());
        assert_eq!(atif::validate(&trace), Ok(1));
        assert_eq!(
            trace["steps"][0],
            json!({
                "step_id": 1,
                "source": "agent",
                "timestamp": "2026-12-04T10:00:01.000Z",
                "message": "",
                "llm_call_count": 0,
                "tool_calls": [{"tool_call_id": "cmd_9", "function_name": "command_execution", "arguments": {"command": ["sleep", "5"], "cwd": "/work"}}],
                "observation": {"results": [{"source_call_id": "cmd_9", "content": "", "extra": {"exit_code": 0}}]},
            })
        );
    }

    #[tokio::test]
    async fn the_turns_new_rollout_lines_reach_the_trace_directory_while_it_runs_and_at_its_end() {
        let (earlier, turn) = rollout();
        let home = home(&[("2026/12/04/rollout-thread-1.jsonl", &earlier)]);
        let rollout = home
            .path()
            .join("sessions/2026/12/04/rollout-thread-1.jsonl");
        let directory = tempfile::tempdir().unwrap();
        let environment = BTreeMap::from([(
            OsString::from(traces::DIRECTORY),
            directory.path().as_os_str().to_owned(),
        )]);
        // Without a trace directory the adapter leaves nothing.
        assert!(Capture::start(&BTreeMap::new(), home.path(), Lengths::new()).is_none());
        let capture = Capture::start(&environment, home.path(), lengths(home.path())).unwrap();
        let raw = directory
            .path()
            .join("raw/2026-12-04-rollout-thread-1.jsonl");
        let (first, rest) = turn.split_at(turn.find("\n").unwrap() + 1);
        std::fs::write(&rollout, format!("{earlier}{first}")).unwrap();
        // Codex is still running: the copy picks the new line up, and none of the earlier turn.
        tokio::time::sleep(COPY_INTERVAL * 6).await;
        assert_eq!(std::fs::read_to_string(&raw).unwrap(), first);
        assert!(!directory.path().join(traces::NORMALIZED).exists());
        // A subagent's rollout appears mid-turn, and Codex stops.
        std::fs::write(&rollout, format!("{earlier}{turn}")).unwrap();
        std::fs::write(
            home.path().join("sessions/child.jsonl"),
            lines(&[json!({"type": "session_meta", "payload": {"id": "thread-2"}})]),
        )
        .unwrap();
        let task = Task {
            task_id: "task-1".into(),
            tag_id: "tag".into(),
            session_id: "session".into(),
            ..Default::default()
        };
        capture
            .finish(&task, "attempt-1", &[SECRET.to_owned()])
            .await;
        assert_eq!(
            std::fs::read_to_string(&raw).unwrap(),
            format!("{first}{rest}")
        );
        assert!(directory.path().join("raw/child.jsonl").exists());
        let trace: Value = serde_json::from_slice(
            &std::fs::read(directory.path().join(traces::NORMALIZED)).unwrap(),
        )
        .unwrap();
        assert_eq!(atif::validate(&trace), Ok(5));
        assert_eq!(
            trace["extra"]["supertag"],
            json!({"tag_id": "tag", "session_id": "session", "task_id": "task-1", "attempt_id": "attempt-1"})
        );
        // A rollout path that is not a raw file's name gets one from its digest.
        assert!(traces::valid_raw_file(&raw_file("a b/rollout.jsonl")));
        assert_ne!(raw_file("a b/rollout.jsonl"), raw_file("a_b/rollout.jsonl"));
    }
}
