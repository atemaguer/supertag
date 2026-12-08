//! ATIF v1.8, Harbor's Agent Trajectory Interchange Format: the normalized form of a Task
//! Attempt's trace, which every reader of traces reads. A harness adapter converts its harness's
//! own transcript into one document (`trace.atif.json` in the Attempt's trace directory, see
//! [`crate::traces`]), and the Worker stores it only when [`validate`] accepts it.
//!
//! A document is handled as JSON, so fields this module does not name pass through unchanged.
use std::collections::HashSet;

use serde_json::{Map, Value};

/// The version of the format SuperTag's own adapters write.
pub const SCHEMA_VERSION: &str = "ATIF-v1.8";
/// How deep subagent trajectories may nest.
const MAX_DEPTH: usize = 8;

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{what} must be an object"))
}

fn string<'a>(owner: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, String> {
    owner
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what} needs a string `{key}`"))
}

/// An optional field: absent, null, or what `check` accepts.
fn optional(
    owner: &Map<String, Value>,
    key: &str,
    what: &str,
    expected: &str,
    check: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    match owner.get(key) {
        None | Some(Value::Null) => Ok(()),
        Some(value) if check(value) => Ok(()),
        Some(_) => Err(format!("{what}: `{key}` must be {expected}")),
    }
}

fn present(owner: &Map<String, Value>, key: &str) -> bool {
    owner.get(key).is_some_and(|value| !value.is_null())
}

/// A message or a tool output: text, or an array of text, image, and audio parts.
fn content(value: &Value, what: &str) -> Result<(), String> {
    let parts = match value {
        Value::String(_) => return Ok(()),
        Value::Array(parts) => parts,
        _ => return Err(format!("{what} must be text or an array of content parts")),
    };
    for part in parts {
        let part = object(part, &format!("{what}: a content part"))?;
        match string(part, "type", &format!("{what}: a content part"))? {
            "text" => {
                string(part, "text", &format!("{what}: a text part"))?;
            }
            "image" | "audio" => {
                let source = part
                    .get("source")
                    .map(|source| object(source, &format!("{what}: a part's source")))
                    .transpose()?
                    .ok_or_else(|| format!("{what}: an image or audio part needs a source"))?;
                string(source, "media_type", &format!("{what}: a part's source"))?;
                string(source, "path", &format!("{what}: a part's source"))?;
            }
            other => return Err(format!("{what}: unknown content part type `{other}`")),
        }
    }
    Ok(())
}

/// Checks the rules the format states and returns how many steps the document's own `steps`
/// holds: the required fields and their types, step IDs counting from 1, a known `source`,
/// agent-only fields on agent steps only, tool call IDs unique within a trajectory, every
/// `source_call_id` naming a tool call of its own step, and every subagent reference naming an
/// embedded trajectory or a path.
pub fn validate(document: &Value) -> Result<usize, String> {
    trajectory(document, false, 0)
}

fn trajectory(value: &Value, embedded: bool, depth: usize) -> Result<usize, String> {
    if depth > MAX_DEPTH {
        return Err("subagent trajectories nest too deeply".into());
    }
    let root = object(value, "a trajectory")?;
    if !string(root, "schema_version", "a trajectory")?.starts_with("ATIF-v1.") {
        return Err("`schema_version` must be an ATIF v1 version, such as ATIF-v1.8".into());
    }
    for key in [
        "session_id",
        "trajectory_id",
        "notes",
        "continued_trajectory_ref",
    ] {
        optional(root, key, "a trajectory", "a string", Value::is_string)?;
    }
    for key in ["extra", "final_metrics"] {
        optional(root, key, "a trajectory", "an object", Value::is_object)?;
    }
    if embedded && root.get("trajectory_id").and_then(Value::as_str).is_none() {
        return Err("an embedded subagent trajectory needs a `trajectory_id`".into());
    }
    let agent = object(
        root.get("agent")
            .ok_or("a trajectory needs an `agent` object")?,
        "`agent`",
    )?;
    string(agent, "name", "`agent`")?;
    string(agent, "version", "`agent`")?;
    optional(agent, "model_name", "`agent`", "a string", Value::is_string)?;
    optional(agent, "extra", "`agent`", "an object", Value::is_object)?;

    let mut embedded_ids = HashSet::new();
    if let Some(subagents) = root.get("subagent_trajectories").filter(|v| !v.is_null()) {
        let subagents = subagents
            .as_array()
            .ok_or("`subagent_trajectories` must be an array")?;
        for subagent in subagents {
            trajectory(subagent, true, depth + 1)?;
            let id = subagent["trajectory_id"].as_str().unwrap_or_default();
            if !embedded_ids.insert(id) {
                return Err(format!("subagent trajectory `{id}` is embedded twice"));
            }
        }
    }

    let steps = root
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("a trajectory needs a `steps` array")?;
    let mut calls = HashSet::new();
    for (index, step) in steps.iter().enumerate() {
        let what = format!("step {}", index + 1);
        let step = object(step, &what)?;
        if step.get("step_id").and_then(Value::as_u64) != Some(index as u64 + 1) {
            return Err(format!(
                "{what}: `step_id` must be {}, counting from 1",
                index + 1
            ));
        }
        let source = string(step, "source", &what)?;
        if !matches!(source, "system" | "user" | "agent") {
            return Err(format!(
                "{what}: `source` must be system, user, or agent, not `{source}`"
            ));
        }
        content(
            step.get("message")
                .ok_or_else(|| format!("{what} needs a `message`"))?,
            &format!("{what}: `message`"),
        )?;
        optional(step, "timestamp", &what, "a string", Value::is_string)?;
        optional(step, "extra", &what, "an object", Value::is_object)?;
        optional(
            step,
            "reasoning_content",
            &what,
            "a string",
            Value::is_string,
        )?;
        optional(step, "model_name", &what, "a string", Value::is_string)?;
        optional(step, "metrics", &what, "an object", Value::is_object)?;
        if source != "agent" {
            for key in [
                "model_name",
                "reasoning_effort",
                "reasoning_content",
                "tool_calls",
                "metrics",
            ] {
                if present(step, key) {
                    return Err(format!("{what}: only an agent step has `{key}`"));
                }
            }
        }
        if step.get("llm_call_count").and_then(Value::as_u64) == Some(0)
            && (source != "agent" || present(step, "metrics") || present(step, "reasoning_content"))
        {
            return Err(format!(
                "{what}: a step with no model call is an agent step without metrics or reasoning"
            ));
        }
        let mut own = HashSet::new();
        if let Some(tool_calls) = step.get("tool_calls").filter(|v| !v.is_null()) {
            let tool_calls = tool_calls
                .as_array()
                .ok_or_else(|| format!("{what}: `tool_calls` must be an array"))?;
            for call in tool_calls {
                let call = object(call, &format!("{what}: a tool call"))?;
                let id = string(call, "tool_call_id", &format!("{what}: a tool call"))?;
                string(call, "function_name", &format!("{what}: a tool call"))?;
                if !call.get("arguments").is_some_and(Value::is_object) {
                    return Err(format!(
                        "{what}: tool call `{id}` needs an `arguments` object"
                    ));
                }
                if id.is_empty() || !calls.insert(id) {
                    return Err(format!(
                        "{what}: tool call ID `{id}` is empty or used twice"
                    ));
                }
                own.insert(id);
            }
        }
        let Some(observation) = step.get("observation").filter(|v| !v.is_null()) else {
            continue;
        };
        let results = object(observation, &format!("{what}: `observation`"))?
            .get("results")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{what}: `observation` needs a `results` array"))?;
        for result in results {
            let result = object(result, &format!("{what}: an observation result"))?;
            match result.get("source_call_id") {
                None | Some(Value::Null) => {}
                Some(Value::String(id)) if own.contains(id.as_str()) => {}
                Some(id) => {
                    return Err(format!(
                        "{what}: `source_call_id` {id} names no tool call of this step"
                    ));
                }
            }
            if let Some(value) = result.get("content").filter(|v| !v.is_null()) {
                content(value, &format!("{what}: an observation result"))?;
            }
            optional(result, "extra", &what, "an object", Value::is_object)?;
            let Some(references) = result
                .get("subagent_trajectory_ref")
                .filter(|v| !v.is_null())
            else {
                continue;
            };
            for reference in references
                .as_array()
                .ok_or_else(|| format!("{what}: `subagent_trajectory_ref` must be an array"))?
            {
                let reference = object(reference, &format!("{what}: a subagent reference"))?;
                let id = reference.get("trajectory_id").and_then(Value::as_str);
                let path = reference.get("trajectory_path").and_then(Value::as_str);
                if id.is_none() && path.is_none() {
                    return Err(format!(
                        "{what}: a subagent reference needs a `trajectory_id` or a `trajectory_path`"
                    ));
                }
                if let Some(id) = id.filter(|id| path.is_none() && !embedded_ids.contains(id)) {
                    return Err(format!(
                        "{what}: subagent reference `{id}` names no embedded trajectory"
                    ));
                }
            }
        }
    }
    Ok(steps.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Value {
        json!({
            "schema_version": SCHEMA_VERSION,
            "session_id": "native-session",
            "agent": {"name": "fixture", "version": "1.0", "model_name": "model"},
            "steps": [
                {"step_id": 1, "source": "user", "message": "Fix the test"},
                {
                    "step_id": 2,
                    "source": "agent",
                    "message": "Running it",
                    "reasoning_content": "The test fails on purpose",
                    "tool_calls": [{
                        "tool_call_id": "call-1",
                        "function_name": "shell",
                        "arguments": {"command": "cargo test"},
                    }],
                    "observation": {"results": [{"source_call_id": "call-1", "content": "ok"}]},
                    "metrics": {"prompt_tokens": 10, "completion_tokens": 2},
                },
            ],
        })
    }

    fn refused(change: impl FnOnce(&mut Value)) -> String {
        let mut changed = document();
        change(&mut changed);
        validate(&changed).expect_err("the changed document must be refused")
    }

    #[test]
    fn a_trace_validates_and_reports_its_own_step_count() {
        assert_eq!(validate(&document()), Ok(2));
        // A message may be content parts, and an observation may come from no tool call.
        let mut parts = document();
        parts["steps"][0]["message"] = json!([
            {"type": "text", "text": "Look"},
            {"type": "image", "source": {"media_type": "image/png", "path": "images/a.png"}},
        ]);
        parts["steps"][1]["observation"]["results"]
            .as_array_mut()
            .unwrap()
            .push(json!({"content": "the harness compacted its context"}));
        assert_eq!(validate(&parts), Ok(2));
    }

    #[test]
    fn the_trace_the_claude_code_adapter_writes_validates() {
        // What `harnesses/claude-code/trace.test.ts` expects its converter to produce.
        let trace: Value = serde_json::from_str(include_str!(
            "../../../../harnesses/claude-code/fixtures/claude-trace.atif.json"
        ))
        .unwrap();
        assert_eq!(validate(&trace), Ok(6));
    }

    #[test]
    fn the_traces_the_other_adapters_write_validate() {
        // What each adapter's own trace test expects its converter to produce.
        for (fixture, steps) in [
            (
                include_str!(
                    "../../../../harnesses/claude-code/fixtures/claude-trace-shapes.atif.json"
                ),
                5,
            ),
            (
                include_str!("../../../../harnesses/opencode/fixtures/opencode-trace.atif.json"),
                3,
            ),
            (
                include_str!("../../../../harnesses/cursor/fixtures/cursor-trace.atif.json"),
                3,
            ),
        ] {
            let trace: Value = serde_json::from_str(fixture).unwrap();
            assert_eq!(validate(&trace), Ok(steps));
        }
    }

    #[test]
    fn step_ids_count_from_one_without_gaps() {
        assert!(refused(|d| d["steps"][0]["step_id"] = json!(0)).contains("counting from 1"));
        assert!(refused(|d| d["steps"][1]["step_id"] = json!(3)).contains("`step_id` must be 2"));
        assert!(refused(|d| d["steps"][1]["step_id"] = json!("2")).contains("step 2"));
    }

    #[test]
    fn every_source_call_id_names_a_tool_call_of_its_step() {
        let error = refused(|d| {
            d["steps"][1]["observation"]["results"][0]["source_call_id"] = json!("call-9")
        });
        assert!(error.contains("names no tool call of this step"), "{error}");
        // A call of another step does not count.
        let error = refused(|d| {
            let observation = d["steps"][1]["observation"].take();
            d["steps"].as_array_mut().unwrap().push(json!({
                "step_id": 3, "source": "agent", "message": "", "observation": observation,
            }));
            d["steps"][1].as_object_mut().unwrap().remove("observation");
        });
        assert!(error.contains("step 3"), "{error}");
        let error = refused(|d| {
            let call = d["steps"][1]["tool_calls"][0].clone();
            d["steps"][1]["tool_calls"]
                .as_array_mut()
                .unwrap()
                .push(call);
        });
        assert!(error.contains("used twice"), "{error}");
    }

    #[test]
    fn required_fields_sources_and_agent_only_fields_are_checked() {
        assert!(refused(|d| d["schema_version"] = json!("2")).contains("schema_version"));
        assert!(
            refused(|d| {
                d["agent"].as_object_mut().unwrap().remove("version");
            })
            .contains("`version`")
        );
        assert!(refused(|d| d["steps"][0]["source"] = json!("tool")).contains("`source`"));
        assert!(
            refused(|d| {
                d["steps"][0].as_object_mut().unwrap().remove("message");
            })
            .contains("`message`")
        );
        assert!(
            refused(|d| d["steps"][0]["reasoning_content"] = json!("thinking"))
                .contains("only an agent step")
        );
        assert!(
            refused(|d| d["steps"][1]["tool_calls"][0]["arguments"] = json!("cargo test"))
                .contains("`arguments` object")
        );
        assert!(refused(|d| d["steps"][1]["llm_call_count"] = json!(0)).contains("no model call"));
    }

    #[test]
    fn a_subagent_is_embedded_with_its_own_steps_and_named_by_its_reference() {
        let mut parent = document();
        let mut child = document();
        child["trajectory_id"] = json!("child");
        parent["subagent_trajectories"] = json!([child]);
        parent["steps"][1]["observation"]["results"][0]["subagent_trajectory_ref"] =
            json!([{"trajectory_id": "child"}]);
        assert_eq!(validate(&parent), Ok(2));

        let mut unnamed = parent.clone();
        unnamed["subagent_trajectories"][0]
            .as_object_mut()
            .unwrap()
            .remove("trajectory_id");
        assert!(validate(&unnamed).unwrap_err().contains("`trajectory_id`"));
        let mut missing = parent.clone();
        missing["steps"][1]["observation"]["results"][0]["subagent_trajectory_ref"] =
            json!([{"trajectory_id": "other"}]);
        assert!(
            validate(&missing)
                .unwrap_err()
                .contains("no embedded trajectory")
        );
        let mut bare = parent.clone();
        bare["steps"][1]["observation"]["results"][0]["subagent_trajectory_ref"] =
            json!([{"session_id": "native-session"}]);
        assert!(validate(&bare).unwrap_err().contains("trajectory_path"));
        // The child's own steps follow the same rules.
        let mut broken = parent;
        broken["subagent_trajectories"][0]["steps"][0]["step_id"] = json!(7);
        assert!(validate(&broken).unwrap_err().contains("counting from 1"));
    }
}
