import { readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import {
  ATIF_SCHEMA_VERSION,
  appendRawRecords,
  type TraceAttempt,
  type TraceStep,
  type Trajectory,
  writeTrace,
} from "@supertag/worker-sdk/internal/rust-harness";

/**
 * The trace of one Cursor turn, left in the Task Attempt's trace directory for the Worker to
 * ship.
 *
 * - `raw/events.jsonl`: each event of the Cursor SDK's run stream, whole, written by the runner
 *   as it arrives: thinking text, and tool calls with their arguments and results. What the
 *   runner forwards to the Worker for the conversation is a stripped copy; this is not.
 * - `trace.atif.json`: the same events as one ATIF v1.8 document, written by the adapter once
 *   the runner has stopped.
 */
const EVENTS = "events.jsonl";
/** The most of its own event stream a turn is converted from. */
const MAX_EVENT_BYTES = 64 * 1024 * 1024;

type Json = Record<string, unknown>;

function record(value: unknown): Json | undefined {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Json) : undefined;
}

/** Appends one SDK event, as one line `safe` has passed over, to the Attempt's raw records. */
export function recordEvent(directory: string, event: unknown, safe: (line: string) => string) {
  if (!record(event)) return;
  try {
    appendRawRecords(directory, EVENTS, `${safe(JSON.stringify(event))}\n`);
  } catch {
    // An event that cannot be written as JSON is not kept; the turn goes on.
  }
}

/** The text blocks of an assistant or user message, joined as they were streamed. */
function said(message: unknown): string {
  const content = record(message)?.["content"];
  if (!Array.isArray(content)) return "";
  return content
    .map((block: unknown) => {
      const part = record(block);
      return part?.["type"] === "text" && typeof part["text"] === "string" ? part["text"] : "";
    })
    .join("");
}

/** A tool's result as text. */
function shown(value: unknown): string {
  if (typeof value === "string") return value;
  return value === undefined || value === null ? "" : JSON.stringify(value);
}

function count(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 0;
}

/**
 * The trace of the SDK events in `lines`, one JSON event per line, or undefined when they hold
 * no step.
 *
 * - `user`: a user step.
 * - `thinking` and `assistant`: the reasoning and the message of an agent step. Cursor streams
 *   each in pieces, which are joined; a step ends when one of its tool calls has finished and
 *   Cursor reasons or writes again.
 * - `tool_call`: a tool call of the step, when it starts, and its result as the observation,
 *   when it completes or fails. A call of one of this Task's own tools arrives as Cursor's `mcp`
 *   tool, and is named by the tool it called.
 * - `system`: the model. `usage`: the turn's tokens, which Cursor reports once for the whole
 *   turn, so they are the trace's totals and no step has metrics.
 *
 * `status`, `task`, and `request` events are left out, and so is the `tool_use` block of an
 * assistant message, which repeats a `tool_call`. A subagent's own steps are not in the
 * stream: only the call that started it and its result are.
 */
export function cursorTrace(lines: string, version = "unknown"): Trajectory | undefined {
  const all: TraceStep[] = [];
  const callers = new Map<string, TraceStep>();
  let open: TraceStep | undefined;
  let observed = false;
  let model: string | undefined;
  let session: string | undefined;
  let usage: Json | undefined;
  const add = (step: Omit<TraceStep, "step_id">): TraceStep => {
    const added = { step_id: all.length + 1, ...step };
    all.push(added);
    return added;
  };
  /** The agent step in progress, or a new one once the last one's tools have answered. */
  const agent = (continues: boolean): TraceStep => {
    if (!open || (observed && !continues)) {
      open = add({ source: "agent", ...(model ? { model_name: model } : {}), message: "" });
      observed = false;
    }
    return open;
  };
  for (const line of lines.split("\n")) {
    if (!line.trim()) continue;
    let event: Json | undefined;
    try {
      event = record(JSON.parse(line));
    } catch {
      // A line the runner was still writing when it stopped.
      continue;
    }
    if (!event) continue;
    if (typeof event["agent_id"] === "string") session ??= event["agent_id"];
    switch (event["type"]) {
      case "system": {
        const id = record(event["model"])?.["id"];
        if (typeof id === "string" && id) model = id;
        break;
      }
      case "user": {
        const message = said(event["message"]);
        if (message) add({ source: "user", message });
        open = undefined;
        break;
      }
      case "thinking": {
        if (typeof event["text"] !== "string" || !event["text"]) break;
        const step = agent(false);
        step.reasoning_content = (step.reasoning_content ?? "") + event["text"];
        break;
      }
      case "assistant": {
        const message = said(event["message"]);
        if (message) agent(false).message += message;
        break;
      }
      case "tool_call": {
        const id = event["call_id"];
        if (typeof id !== "string" || !id) break;
        let caller = callers.get(id);
        if (!caller) {
          caller = agent(true);
          const args = record(event["args"]);
          // One of this Task's own tools: Cursor's `mcp` tool, given the tool's name.
          const custom =
            event["name"] === "mcp" && typeof args?.["toolName"] === "string" ? args : undefined;
          caller.tool_calls ??= [];
          caller.tool_calls.push({
            tool_call_id: id,
            function_name: custom
              ? String(custom["toolName"])
              : typeof event["name"] === "string"
                ? event["name"]
                : "tool",
            arguments: custom
              ? (record(custom["args"]) ?? { input: custom["args"] ?? null })
              : (args ?? { input: event["args"] ?? null }),
            ...(custom && typeof custom["providerIdentifier"] === "string"
              ? { extra: { provider: custom["providerIdentifier"] } }
              : {}),
          });
          callers.set(id, caller);
        }
        if (event["status"] !== "completed" && event["status"] !== "error") break;
        const truncated = record(event["truncated"]);
        const extra = {
          ...(event["status"] === "error" ? { is_error: true } : {}),
          ...(truncated?.["result"] === true || truncated?.["args"] === true
            ? { truncated: true }
            : {}),
        };
        caller.observation ??= { results: [] };
        caller.observation.results.push({
          source_call_id: id,
          content: shown(event["result"]),
          ...(Object.keys(extra).length ? { extra } : {}),
        });
        if (caller === open) observed = true;
        break;
      }
      case "usage":
        usage = record(event["usage"]) ?? usage;
        break;
    }
  }
  if (!all.length) return undefined;
  const cached = count(usage?.["cacheReadTokens"]);
  const written = count(usage?.["cacheWriteTokens"]);
  return {
    schema_version: ATIF_SCHEMA_VERSION,
    ...(session ? { session_id: session } : {}),
    agent: { name: "cursor", version, ...(model ? { model_name: model } : {}) },
    steps: all,
    final_metrics: {
      ...(usage
        ? {
            total_prompt_tokens: count(usage["inputTokens"]) + cached + written,
            total_completion_tokens: count(usage["outputTokens"]),
            total_cached_tokens: cached,
          }
        : {}),
      total_steps: all.length,
    },
  };
}

/**
 * Once the runner has stopped: writes the turn's normalized trace from the events it recorded.
 * Returns whether one was written.
 */
export function leaveTrace(
  directory: string,
  about: {
    readonly attempt: TraceAttempt;
    readonly version?: string;
    readonly redact: (value: string) => string;
  },
): boolean {
  const events = join(directory, "raw", EVENTS);
  let recorded = "";
  try {
    if (statSync(events).size <= MAX_EVENT_BYTES) recorded = readFileSync(events, "utf8");
  } catch {
    // Cursor emitted nothing.
  }
  const trace = cursorTrace(recorded, about.version);
  if (!trace) return false;
  writeTrace(directory, trace, about.attempt, about.redact);
  return true;
}
