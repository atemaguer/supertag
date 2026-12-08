//! Derives the search index entries of a normalized trace: for each step, a bounded text of its
//! message, reasoning, and tool calls, and the start of its tool output.
//!
//! The entries are derived from the trace as it is stored, after the [`super::pipeline`], so the
//! index holds nothing redaction removed. They are derived the same way for every store, since
//! the Control Plane, which keeps the index, never reads a trace. Only the normalized form is
//! read: a trace without one has no entries.
use serde_json::Value;
use supertag_protocol::{
    traces::{
        MAX_INDEX_BYTES, MAX_INDEX_OUTPUT_BYTES, MAX_INDEX_TEXT_BYTES, MAX_INDEX_TRAJECTORY_BYTES,
        MAX_INDEXED_STEPS, cut, index_text,
    },
    v2::TraceIndexStep,
};

/// A trace's index entries, in the order a reader meets its steps: its own, then each embedded
/// subagent trajectory's.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Entries {
    pub(crate) steps: Vec<TraceIndexStep>,
    /// Whether the trace holds steps these entries leave out: those past the index's bounds.
    pub(crate) partial: bool,
    bytes: usize,
}

/// Adds `piece` to `text` on its own line, as far as `limit` bytes allow.
fn append(text: &mut String, piece: &str, limit: usize) {
    let piece = piece.trim();
    if piece.is_empty() || text.len() + 1 >= limit {
        return;
    }
    if !text.is_empty() {
        text.push('\n');
    }
    // PostgreSQL text holds no NUL.
    let room = limit - text.len();
    text.extend(
        cut(piece, room)
            .chars()
            .map(|character| if character == '\0' { ' ' } else { character }),
    );
}

/// The text of a message or a tool output: a string, or the text parts of an array.
fn content(value: &Value, text: &mut String, limit: usize) {
    match value {
        Value::String(whole) => append(text, whole, limit),
        Value::Array(parts) => {
            for part in parts {
                if let Some(part) = part.get("text").and_then(Value::as_str) {
                    append(text, part, limit);
                }
            }
        }
        _ => {}
    }
}

fn entry(trajectory_id: &str, step: &Value) -> Option<TraceIndexStep> {
    let mut text = String::new();
    if let Some(message) = step.get("message") {
        content(message, &mut text, MAX_INDEX_TEXT_BYTES);
    }
    if let Some(reasoning) = step.get("reasoning_content").and_then(Value::as_str) {
        append(&mut text, reasoning, MAX_INDEX_TEXT_BYTES);
    }
    for call in step
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = call["function_name"].as_str().unwrap_or_default();
        append(
            &mut text,
            &format!("{name} {}", call["arguments"]),
            MAX_INDEX_TEXT_BYTES,
        );
    }
    let mut output = String::new();
    for result in step
        .pointer("/observation/results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(value) = result.get("content") {
            content(value, &mut output, MAX_INDEX_OUTPUT_BYTES);
        }
    }
    let entry = TraceIndexStep {
        trajectory_id: trajectory_id.to_owned(),
        step: u32::try_from(step.get("step_id")?.as_u64()?).ok()?,
        source: step.get("source")?.as_str()?.to_owned(),
        text,
        output,
    };
    supertag_protocol::traces::valid_index_step(&entry).then_some(entry)
}

impl Entries {
    /// The entries of the validated normalized trace `document`.
    pub(crate) fn of(document: &Value) -> Self {
        let mut entries = Self::default();
        entries.trajectory(document, "");
        entries
    }

    fn trajectory(&mut self, trajectory: &Value, id: &str) {
        for step in trajectory
            .get("steps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // A step with nothing to search for, such as an image alone, takes no room.
            let Some(entry) = entry(id, step) else {
                continue;
            };
            let bytes = index_text(&entry).len();
            if self.steps.len() >= MAX_INDEXED_STEPS as usize
                || self.bytes + bytes > MAX_INDEX_BYTES
            {
                self.partial = true;
                return;
            }
            self.bytes += bytes;
            self.steps.push(entry);
        }
        for child in trajectory
            .get("subagent_trajectories")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if self.partial {
                return;
            }
            match child.get("trajectory_id").and_then(Value::as_str) {
                Some(id)
                    if !id.is_empty()
                        && id.len() <= MAX_INDEX_TRAJECTORY_BYTES
                        && !id.chars().any(char::is_control) =>
                {
                    self.trajectory(child, id);
                }
                // A subagent no hit could name.
                _ => self.partial = true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn document(steps: Vec<Value>) -> Value {
        json!({"schema_version": "ATIF-v1.8", "agent": {"name": "fixture", "version": "1"}, "steps": steps})
    }

    #[test]
    fn a_step_is_indexed_by_its_message_reasoning_tool_calls_and_the_start_of_its_output() {
        let mut trace = document(vec![
            json!({"step_id": 1, "source": "user", "message": [
                {"type": "text", "text": "Fix the lease test"},
                {"type": "image", "source": {"media_type": "image/png", "path": "a.png"}},
            ]}),
            json!({
                "step_id": 2, "source": "agent", "message": "Running it",
                "reasoning_content": "The renewal races the sweep",
                "tool_calls": [{"tool_call_id": "c1", "function_name": "shell", "arguments": {"command": "cargo test lease"}}],
                "observation": {"results": [{"source_call_id": "c1", "content": "o".repeat(2000)}, {"content": "second"}]},
            }),
            // Nothing to search for.
            json!({"step_id": 3, "source": "agent", "message": ""}),
        ]);
        trace["subagent_trajectories"] = json!([{
            "schema_version": "ATIF-v1.8", "trajectory_id": "child",
            "agent": {"name": "fixture", "version": "1"},
            "steps": [{"step_id": 1, "source": "user", "message": "look at the sweep"}],
        }]);
        assert_eq!(supertag_protocol::atif::validate(&trace), Ok(3));
        let entries = Entries::of(&trace);
        assert!(!entries.partial);
        let step =
            |trajectory: &str, step, source: &str, text: &str, output: &str| TraceIndexStep {
                trajectory_id: trajectory.into(),
                step,
                source: source.into(),
                text: text.into(),
                output: output.into(),
            };
        assert_eq!(
            entries.steps,
            [
                step("", 1, "user", "Fix the lease test", ""),
                step(
                    "",
                    2,
                    "agent",
                    "Running it\nThe renewal races the sweep\nshell {\"command\":\"cargo test lease\"}",
                    &"o".repeat(MAX_INDEX_OUTPUT_BYTES),
                ),
                step("child", 1, "user", "look at the sweep", ""),
            ]
        );
    }

    #[test]
    fn text_is_cut_on_a_character_within_its_bounds_and_holds_no_nul() {
        let trace = document(vec![json!({
            "step_id": 1, "source": "agent", "message": format!("a\0b {}", "é".repeat(4000)),
            "reasoning_content": "never reached",
            "observation": {"results": [{"content": "ü".repeat(600)}]},
        })]);
        let entries = Entries::of(&trace);
        let entry = &entries.steps[0];
        assert!(entry.text.starts_with("a b é"));
        assert!(
            entry.text.len() <= MAX_INDEX_TEXT_BYTES && entry.text.len() > MAX_INDEX_TEXT_BYTES - 2
        );
        assert!(!entry.text.contains("never"));
        assert_eq!(entry.output, "ü".repeat(MAX_INDEX_OUTPUT_BYTES / 2));
        assert!(supertag_protocol::traces::valid_index_step(entry));
    }

    /// An invented turn of 60 steps with the proportions of a coding turn: a short message,
    /// some reasoning, one tool call, and an output of a few hundred bytes to 20 KiB.
    fn sixty_steps() -> Value {
        let words = [
            "lease",
            "renewal",
            "sweep",
            "claims",
            "the",
            "attempt",
            "store",
            "migration",
            "cargo",
            "test",
            "passed",
            "error",
            "expected",
            "found",
            "src",
            "crates",
            "fn",
            "let",
            "worker",
            "host",
            "journal",
            "retry",
            "timeout",
            "index",
            "trace",
            "step",
        ];
        let prose = |seed: usize, bytes: usize| {
            let mut text = String::new();
            let mut at = seed;
            while text.len() < bytes {
                at = at
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text.push_str(words[(at >> 33) % words.len()]);
                text.push(if at.is_multiple_of(11) { '\n' } else { ' ' });
            }
            text
        };
        let mut steps = vec![json!({"step_id": 1, "source": "user", "message": prose(1, 300)})];
        for id in 2..=60usize {
            let output = [300, 3_000, 300, 3_000, 20_000][id % 5];
            steps.push(json!({
                "step_id": id, "source": "agent",
                "message": prose(id, 120),
                "reasoning_content": prose(id * 7, 400),
                "tool_calls": [{"tool_call_id": format!("call-{id}"), "function_name": "shell",
                                "arguments": {"command": prose(id * 13, 150)}}],
                "observation": {"results": [{"source_call_id": format!("call-{id}"), "content": prose(id * 17, output)}]},
                "metrics": {"prompt_tokens": 1200 + id, "completion_tokens": 300},
            }));
        }
        document(steps)
    }

    #[test]
    fn the_index_of_a_turn_of_sixty_steps_is_a_small_share_of_its_trace() {
        let trace = sixty_steps();
        assert_eq!(supertag_protocol::atif::validate(&trace), Ok(60));
        let normalized = trace.to_string().len();
        let entries = Entries::of(&trace);
        assert_eq!((entries.steps.len(), entries.partial), (60, false));
        // About 65 KiB of index text for about 370 KiB of trace: 18%. The share falls as tool
        // outputs grow, since the index keeps 512 bytes of each step's.
        assert!(
            entries.bytes * 4 < normalized && entries.bytes > normalized / 8,
            "{} of {normalized}",
            entries.bytes
        );
    }

    #[test]
    fn a_trace_past_the_index_bounds_is_indexed_in_part_from_its_first_steps() {
        // Too many steps: the first 2,000.
        let many = document(
            (1..=MAX_INDEXED_STEPS + 5)
                .map(
                    |id| json!({"step_id": id, "source": "agent", "message": format!("step {id}")}),
                )
                .collect(),
        );
        let entries = Entries::of(&many);
        assert!(entries.partial);
        assert_eq!(entries.steps.len(), MAX_INDEXED_STEPS as usize);
        assert_eq!(entries.steps.last().unwrap().step, MAX_INDEXED_STEPS);
        // Too much text: the steps that fit 1 MiB.
        let wide = document(
            (1..=400)
                .map(|id| json!({"step_id": id, "source": "agent", "message": "w".repeat(8000)}))
                .collect(),
        );
        let entries = Entries::of(&wide);
        assert!(entries.partial);
        assert_eq!(entries.steps.len(), MAX_INDEX_BYTES / MAX_INDEX_TEXT_BYTES);
        assert!(entries.bytes <= MAX_INDEX_BYTES);
        // A subagent past the bounds is left out, and one no hit could name too.
        let mut parent = document(vec![
            json!({"step_id": 1, "source": "user", "message": "go"}),
        ]);
        parent["subagent_trajectories"] = json!([{
            "schema_version": "ATIF-v1.8", "trajectory_id": "t".repeat(MAX_INDEX_TRAJECTORY_BYTES + 1),
            "agent": {"name": "fixture", "version": "1"},
            "steps": [{"step_id": 1, "source": "user", "message": "unnamed"}],
        }]);
        let entries = Entries::of(&parent);
        assert!(entries.partial);
        assert_eq!(entries.steps.len(), 1);
    }
}
