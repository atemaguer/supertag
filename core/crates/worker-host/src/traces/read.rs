//! Reading a stored trace by step range, for `read_trace`.
//!
//! A reader reads only the normalized form (ATIF, see `supertag_protocol::atif`), fetched whole
//! through the [`super::TraceStore`] of whichever store holds it, so it knows no harness's
//! format and no store. What it returns is bounded: a page of steps stops at about
//! [`PAGE_BYTES`], and a long text inside a step is cut with a marker that gives its full
//! length.
use serde_json::Value;
use tonic::Status;

/// Steps one call returns: by default, and at most.
pub(crate) const DEFAULT_STEPS: u32 = 20;
pub(crate) const MAX_STEPS: u32 = 50;
/// The bytes of steps a response stops at; its first step is returned whatever its size.
pub(crate) const PAGE_BYTES: usize = 256 * 1024;
/// The most characters of any one text in a step, and of one tool output.
pub(crate) const TEXT_CHARS: usize = 8_000;
pub(crate) const OUTPUT_CHARS: usize = 2_000;
/// The most characters of any one text, a tool output included, of a step read alone.
pub(crate) const LONE_CHARS: usize = 64_000;
/// The most bytes one step read alone may take, so its response fits one message.
const LONE_BYTES: usize = 3 * PAGE_BYTES;

/// Which steps to read: those after step `after`, at most `limit`, of the trace's own
/// trajectory or of the embedded subagent trajectory named.
pub(crate) struct Range<'a> {
    pub(crate) trajectory_id: &'a str,
    pub(crate) after: u32,
    pub(crate) limit: u32,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Page {
    pub(crate) schema_version: String,
    /// How many steps the trajectory holds in all.
    pub(crate) step_count: u32,
    /// Each returned step as JSON.
    pub(crate) steps: Vec<String>,
    /// The last returned step's number, when later steps remain.
    pub(crate) next_after: Option<u32>,
    /// What was cut from the returned steps, and how to read it.
    pub(crate) cuts: Vec<String>,
    /// The trajectory's embedded subagent trajectories, with how many steps each holds.
    pub(crate) subagents: Vec<(String, u32)>,
}

/// The trajectory `id` names among those `trajectory` embeds, at any depth.
fn embedded<'a>(trajectory: &'a Value, id: &str) -> Option<&'a Value> {
    trajectory
        .get("subagent_trajectories")?
        .as_array()?
        .iter()
        .find_map(|child| {
            if child.get("trajectory_id").and_then(Value::as_str) == Some(id) {
                Some(child)
            } else {
                embedded(child, id)
            }
        })
}

/// How many texts of one step were cut.
#[derive(Default)]
struct Cut {
    texts: usize,
    outputs: usize,
}

fn shorten(text: &mut String, limit: usize) -> bool {
    let length = text.chars().count();
    if length <= limit {
        return false;
    }
    let end = text
        .char_indices()
        .nth(limit)
        .map_or(text.len(), |(at, _)| at);
    text.truncate(end);
    text.push_str(&format!("\n[truncated: {limit} of {length} characters]"));
    true
}

/// Cuts every text of `value` over its bound: `outputs` for what is under a step's
/// `observation`, `texts` for everything else.
fn cut(value: &mut Value, (texts, outputs): (usize, usize), output: bool, done: &mut Cut) {
    match value {
        Value::String(text) => {
            if shorten(text, if output { outputs } else { texts }) {
                if output {
                    done.outputs += 1;
                } else {
                    done.texts += 1;
                }
            }
        }
        Value::Array(values) => values
            .iter_mut()
            .for_each(|value| cut(value, (texts, outputs), output, done)),
        Value::Object(fields) => fields.iter_mut().for_each(|(key, value)| {
            cut(
                value,
                (texts, outputs),
                output || key == "observation",
                done,
            )
        }),
        _ => {}
    }
}

/// One step within `bytes`: its texts cut at `bounds`, and at half of them again for as long as
/// its many texts together still take more.
fn fitted(step: &Value, mut bounds: (usize, usize), bytes: usize) -> (String, Cut) {
    loop {
        let (mut fitted, mut done) = (step.clone(), Cut::default());
        cut(&mut fitted, bounds, false, &mut done);
        let encoded = fitted.to_string();
        if encoded.len() <= bytes {
            return (encoded, done);
        }
        if bounds.0 <= 64 {
            // A step of very many small values: only what says which step it is.
            let stub = serde_json::json!({
                "step_id": step["step_id"],
                "source": step["source"],
                "message": format!("[step too large to read: {} bytes]", step.to_string().len()),
            });
            return (
                stub.to_string(),
                Cut {
                    texts: 1,
                    outputs: 0,
                },
            );
        }
        bounds = (bounds.0 / 2, (bounds.1 / 2).max(32));
    }
}

/// The steps `range` names of the normalized trace `document`.
pub(crate) fn page(document: &Value, range: &Range) -> Result<Page, Status> {
    let trajectory = if range.trajectory_id.is_empty() {
        document
    } else {
        embedded(document, range.trajectory_id).ok_or_else(|| {
            Status::not_found(format!(
                "this trace embeds no subagent trajectory {:?}",
                range.trajectory_id
            ))
        })?
    };
    let steps = trajectory
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| Status::data_loss("the stored trace holds no steps"))?;
    let after = range.after as usize;
    if after > steps.len() {
        return Err(Status::invalid_argument(format!(
            "after must be at most {}, the number of steps",
            steps.len()
        )));
    }
    let lone = range.limit == 1;
    let mut page = Page {
        schema_version: document["schema_version"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        step_count: steps.len() as u32,
        subagents: trajectory
            .get("subagent_trajectories")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|child| {
                (
                    child["trajectory_id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    child["steps"].as_array().map_or(0, Vec::len) as u32,
                )
            })
            .collect(),
        ..Default::default()
    };
    let mut bytes = 0;
    for (index, step) in steps
        .iter()
        .enumerate()
        .skip(after)
        .take(range.limit as usize)
    {
        let number = index + 1;
        let (encoded, done) = if lone {
            fitted(step, (LONE_CHARS, LONE_CHARS), LONE_BYTES)
        } else {
            fitted(step, (TEXT_CHARS, OUTPUT_CHARS), PAGE_BYTES)
        };
        bytes += encoded.len();
        if bytes > PAGE_BYTES && !page.steps.is_empty() {
            break;
        }
        if done.texts + done.outputs > 0 {
            let what = match (done.texts, done.outputs) {
                (0, _) => "tool output",
                (_, 0) => "text",
                _ => "text and tool output",
            };
            page.cuts.push(if lone {
                format!("Step {number}: {what} cut; read_trace returns no more of it.")
            } else {
                format!(
                    "Step {number}: {what} cut; read more of it with after {} and limit 1.",
                    number - 1
                )
            });
        }
        page.steps.push(encoded);
    }
    let last = after + page.steps.len();
    page.next_after = (last < steps.len()).then_some(last as u32);
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(id: usize, output: &str) -> Value {
        json!({
            "step_id": id,
            "source": "agent",
            "message": format!("step {id}"),
            "tool_calls": [{"tool_call_id": format!("call-{id}"), "function_name": "shell", "arguments": {"command": "ls"}}],
            "observation": {"results": [{"source_call_id": format!("call-{id}"), "content": output}]},
        })
    }

    fn document(steps: Vec<Value>) -> Value {
        json!({
            "schema_version": "ATIF-v1.8",
            "agent": {"name": "fixture", "version": "1"},
            "steps": steps,
            "subagent_trajectories": [{
                "schema_version": "ATIF-v1.8",
                "trajectory_id": "child",
                "agent": {"name": "fixture", "version": "1"},
                "steps": [{"step_id": 1, "source": "user", "message": "check"}],
                "subagent_trajectories": [{
                    "schema_version": "ATIF-v1.8",
                    "trajectory_id": "grandchild",
                    "agent": {"name": "fixture", "version": "1"},
                    "steps": [],
                }],
            }],
        })
    }

    fn read(document: &Value, trajectory_id: &str, after: u32, limit: u32) -> Page {
        page(
            document,
            &Range {
                trajectory_id,
                after,
                limit,
            },
        )
        .unwrap()
    }

    #[test]
    fn a_range_is_the_steps_after_a_number_and_says_where_the_next_one_starts() {
        let document = document((1..=5).map(|id| step(id, "ok")).collect());
        assert_eq!(supertag_protocol::atif::validate(&document), Ok(5));
        let first = read(&document, "", 0, 2);
        assert_eq!(
            (first.step_count, first.next_after, first.steps.len()),
            (5, Some(2), 2)
        );
        assert_eq!(first.schema_version, "ATIF-v1.8");
        assert_eq!(first.subagents, [("child".to_owned(), 1)]);
        assert!(first.cuts.is_empty());
        let steps: Vec<Value> = first
            .steps
            .iter()
            .map(|step| serde_json::from_str(step).unwrap())
            .collect();
        assert_eq!(steps, [step(1, "ok"), step(2, "ok")]);
        let rest = read(&document, "", 2, 20);
        assert_eq!((rest.next_after, rest.steps.len()), (None, 3));
        // Past the last step there is nothing, and past the end is refused.
        assert!(read(&document, "", 5, 20).steps.is_empty());
        let refused = page(
            &document,
            &Range {
                trajectory_id: "",
                after: 6,
                limit: 1,
            },
        )
        .unwrap_err();
        assert_eq!(refused.code(), tonic::Code::InvalidArgument);
    }

    #[test]
    fn a_subagent_trajectory_is_read_by_its_id_at_any_depth() {
        let document = document(vec![step(1, "ok")]);
        let child = read(&document, "child", 0, 20);
        assert_eq!((child.step_count, child.steps.len()), (1, 1));
        assert_eq!(child.subagents, [("grandchild".to_owned(), 0)]);
        assert_eq!(read(&document, "grandchild", 0, 20).step_count, 0);
        let missing = page(
            &document,
            &Range {
                trajectory_id: "other",
                after: 0,
                limit: 1,
            },
        )
        .unwrap_err();
        assert_eq!(missing.code(), tonic::Code::NotFound);
    }

    #[test]
    fn tool_output_is_cut_shorter_than_other_text_unless_its_step_is_read_alone() {
        let mut long = step(2, &"o".repeat(OUTPUT_CHARS + 500));
        long["reasoning_content"] = json!("r".repeat(TEXT_CHARS + 1));
        long["tool_calls"][0]["arguments"]["command"] = json!("c".repeat(TEXT_CHARS));
        let document = document(vec![step(1, "ok"), long.clone()]);
        let both = read(&document, "", 0, 20);
        let cut: Value = serde_json::from_str(&both.steps[1]).unwrap();
        let output = cut["observation"]["results"][0]["content"]
            .as_str()
            .unwrap();
        assert!(output.starts_with(&"o".repeat(OUTPUT_CHARS)));
        assert!(output.ends_with("\n[truncated: 2000 of 2500 characters]"));
        assert!(
            cut["reasoning_content"]
                .as_str()
                .unwrap()
                .ends_with("\n[truncated: 8000 of 8001 characters]")
        );
        // A text at its bound is whole.
        assert_eq!(
            cut["tool_calls"][0]["arguments"]["command"],
            long["tool_calls"][0]["arguments"]["command"]
        );
        assert_eq!(
            both.cuts,
            ["Step 2: text and tool output cut; read more of it with after 1 and limit 1."]
        );
        // Alone, the step is whole.
        let alone = read(&document, "", 1, 1);
        assert_eq!(
            serde_json::from_str::<Value>(&alone.steps[0]).unwrap(),
            long
        );
        assert!(alone.cuts.is_empty() && alone.next_after.is_none());
        // Alone and still over its bound, it says no more can be read.
        let huge = document_of(step(1, &"é".repeat(LONE_CHARS + 1)));
        let alone = read(&huge, "", 0, 1);
        assert!(alone.steps[0].contains("[truncated: 64000 of 64001 characters]"));
        assert_eq!(
            alone.cuts,
            ["Step 1: tool output cut; read_trace returns no more of it."]
        );
    }

    fn document_of(step: Value) -> Value {
        json!({"schema_version": "ATIF-v1.8", "agent": {"name": "fixture", "version": "1"}, "steps": [step]})
    }

    #[test]
    fn a_page_stops_at_its_byte_bound_and_a_step_of_many_texts_is_cut_until_it_fits() {
        // Each step takes about 8 KiB, so about 31 fit one page of 256 KiB.
        let steps: Vec<Value> = (1..=50)
            .map(|id| {
                let mut step = step(id, "ok");
                step["message"] = json!("m".repeat(TEXT_CHARS));
                step
            })
            .collect();
        let document = document(steps);
        let first = read(&document, "", 0, MAX_STEPS);
        let returned = first.steps.len();
        assert!((20..50).contains(&returned), "{returned}");
        assert!(first.steps.iter().map(String::len).sum::<usize>() <= PAGE_BYTES);
        assert_eq!(first.next_after, Some(returned as u32));
        // One step whose many tool outputs together exceed a page: each is cut further.
        let mut wide = step(1, "ok");
        wide["observation"]["results"] = json!(
            (0..400)
                .map(|_| json!({"content": "o".repeat(OUTPUT_CHARS)}))
                .collect::<Vec<_>>()
        );
        let read = read(&document_of(wide), "", 0, 20);
        assert_eq!(read.steps.len(), 1);
        assert!(read.steps[0].len() <= PAGE_BYTES);
        assert!(read.steps[0].contains("[truncated: 500 of 2000 characters]"));
        assert_eq!(
            read.cuts,
            ["Step 1: tool output cut; read more of it with after 0 and limit 1."]
        );
    }
}
