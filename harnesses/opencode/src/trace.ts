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
 * The trace of one OpenCode turn, left in the Task Attempt's trace directory for the Worker to
 * ship.
 *
 * - `raw/events.jsonl`: each event of `opencode run --format json`, written as it arrives, so a
 *   turn whose adapter dies keeps what OpenCode had done. The stream holds finished text, tool
 *   calls with their input and output, and each step's tokens; it holds no reasoning and none of
 *   what OpenCode was given.
 * - `raw/export.jsonl`: `opencode export` of the turn's Session, taken once OpenCode has stopped:
 *   a line holding the Session's `info`, then one line per message, each as OpenCode wrote it.
 *   It adds the reasoning, the prompt, and each message's model.
 * - `trace.atif.json`: one ATIF v1.8 document, from the export when there is one and from the
 *   events when there is not.
 */
const EVENTS = "events.jsonl";
const EXPORT = "export.jsonl";
/** The most of its own event stream a turn is converted from. */
const MAX_EVENT_BYTES = 64 * 1024 * 1024;

type Json = Record<string, unknown>;

function record(value: unknown): Json | undefined {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Json) : undefined;
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value ? value : undefined;
}

/** One OpenCode message: its `info`, which the event stream does not carry, and its parts. */
export interface OpenCodeMessage {
  readonly info?: Json;
  readonly parts: readonly Json[];
}

export interface OpenCodeSession {
  /** The Session's `info` from an export. */
  readonly info?: Json;
  readonly messages: readonly OpenCodeMessage[];
}

/** The Session `opencode export` printed, or undefined when it is not one. */
export function exportedSession(snapshot: string): OpenCodeSession | undefined {
  let exported: Json | undefined;
  try {
    exported = record(JSON.parse(snapshot));
  } catch {
    return undefined;
  }
  const messages = exported?.["messages"];
  if (!Array.isArray(messages)) return undefined;
  const info = record(exported?.["info"]);
  return {
    ...(info ? { info } : {}),
    messages: messages.flatMap((value: unknown): OpenCodeMessage[] => {
      const message = record(value);
      const parts = message?.["parts"];
      const info = record(message?.["info"]);
      return Array.isArray(parts)
        ? [
            {
              ...(info ? { info } : {}),
              parts: parts.flatMap((part: unknown): Json[] => {
                const kept = record(part);
                return kept ? [kept] : [];
              }),
            },
          ]
        : [];
    }),
  };
}

/**
 * The Session of an event stream: each event's `part`, grouped by the message it names, in the
 * order the messages first appear. OpenCode may send a part again; the last one stands, where
 * the first one was.
 */
export function streamedSession(lines: string): OpenCodeSession {
  const messages = new Map<string, Json[]>();
  const places = new Map<string, { parts: Json[]; at: number }>();
  let sessionId: string | undefined;
  for (const line of lines.split("\n")) {
    if (!line.trim()) continue;
    let event: Json | undefined;
    try {
      event = record(JSON.parse(line));
    } catch {
      // A line OpenCode was still writing when it stopped.
      continue;
    }
    const part = record(event?.["part"]);
    if (!event || !part) continue;
    sessionId ??= text(event["sessionID"]) ?? text(part["sessionID"]);
    // The stream names a part's kind on the event; an export names it on the part.
    const kind =
      text(part["type"]) ??
      { tool_use: "tool", step_start: "step-start", step_finish: "step-finish" }[
        String(event["type"])
      ] ??
      text(event["type"]);
    const timed =
      typeof event["timestamp"] === "number" && !record(part["time"])
        ? { time: { start: event["timestamp"] } }
        : {};
    const kept: Json = { ...part, ...(kind ? { type: kind } : {}), ...timed };
    const message = text(part["messageID"]) ?? "";
    const parts = messages.get(message) ?? [];
    messages.set(message, parts);
    const id = text(part["id"]);
    const place = id === undefined ? undefined : places.get(id);
    if (place) place.parts[place.at] = kept;
    else {
      if (id !== undefined) places.set(id, { parts, at: parts.length });
      parts.push(kept);
    }
  }
  return {
    ...(sessionId ? { info: { id: sessionId } } : {}),
    messages: [...messages.values()].map((parts) => ({ parts })),
  };
}

function iso(value: unknown): string | undefined {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return undefined;
  try {
    return new Date(value).toISOString();
  } catch {
    return undefined;
  }
}

function count(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 0;
}

function metrics(tokens: Json | undefined, cost: unknown): Json | undefined {
  if (!tokens) return undefined;
  const cache = record(tokens["cache"]);
  const cached = count(cache?.["read"]);
  const written = count(cache?.["write"]);
  const reasoning = count(tokens["reasoning"]);
  return {
    prompt_tokens: count(tokens["input"]) + cached + written,
    completion_tokens: count(tokens["output"]),
    cached_tokens: cached,
    ...(typeof cost === "number" && cost > 0 ? { cost_usd: cost } : {}),
    ...(written || reasoning
      ? {
          extra: {
            ...(written ? { cache_write_tokens: written } : {}),
            ...(reasoning ? { reasoning_tokens: reasoning } : {}),
          },
        }
      : {}),
  };
}

function append(previous: string | undefined, next: unknown): string | undefined {
  if (typeof next !== "string" || !next) return previous;
  return previous ? `${previous}\n${next}` : next;
}

/** A tool's output or error as text. */
function shown(value: unknown): string {
  if (typeof value === "string") return value;
  return value === undefined || value === null ? "" : JSON.stringify(value);
}

/**
 * The steps of a Session's messages.
 *
 * - A `user` message is a user step: its `text` parts, with any other part named.
 * - An assistant message is one agent step per model call, which OpenCode brackets with
 *   `step-start` and `step-finish` parts: `text` parts are its message, `reasoning` parts its
 *   reasoning, each `tool` part a tool call with its output or error as the observation, and the
 *   `step-finish` part's tokens and cost its metrics.
 *
 * Every other part (snapshots, patches, compaction and retry marks, subtask and agent marks) is
 * left out. A subagent OpenCode started with its `task` tool ran in a Session of its own, which
 * this trace does not hold: only the tool's input and output are here.
 */
function steps(messages: readonly OpenCodeMessage[], model: string | undefined): TraceStep[] {
  const all: TraceStep[] = [];
  const calls = new Set<string>();
  const add = (step: Omit<TraceStep, "step_id">, at: unknown): TraceStep => {
    const timestamp = iso(at);
    const added = { step_id: all.length + 1, ...(timestamp ? { timestamp } : {}), ...step };
    all.push(added);
    return added;
  };
  for (const message of messages) {
    const info = message.info;
    const created = record(info?.["time"])?.["created"];
    if (info?.["role"] === "user") {
      const said = message.parts
        .map((part) => (part["type"] === "text" ? part["text"] : `[${String(part["type"])}]`))
        .filter((part): part is string => typeof part === "string" && part !== "")
        .join("\n");
      if (said) add({ source: "user", message: said }, created);
      continue;
    }
    const named = text(info?.["modelID"]) ?? model;
    let step: TraceStep | undefined;
    let last: TraceStep | undefined;
    let measured = false;
    const open = (part: Json) => {
      step ??= add(
        { source: "agent", ...(named ? { model_name: named } : {}), message: "" },
        record(part["time"])?.["start"] ?? created,
      );
      last = step;
      return step;
    };
    for (const part of message.parts) {
      const state = record(part["state"]);
      if (part["type"] === "step-start") step = undefined;
      else if (part["type"] === "text") {
        const said = append(open(part).message, part["text"]);
        if (said !== undefined && step) step.message = said;
      } else if (part["type"] === "reasoning") {
        const thought = append(step?.reasoning_content, part["text"]);
        if (thought) open(part).reasoning_content = thought;
      } else if (part["type"] === "tool") {
        const at = open(part);
        const given = text(part["callID"]) ?? text(part["id"]);
        // A call needs an ID of its own in its trajectory.
        const id = given && !calls.has(given) ? given : `tool-${calls.size + 1}`;
        calls.add(id);
        at.tool_calls ??= [];
        at.tool_calls.push({
          tool_call_id: id,
          function_name: text(part["tool"]) ?? "tool",
          arguments: record(state?.["input"]) ?? { input: state?.["input"] ?? null },
        });
        const failed = state?.["status"] === "error";
        // A call OpenCode had not finished when it stopped has no output.
        if (state?.["status"] !== "completed" && !failed) continue;
        at.observation ??= { results: [] };
        at.observation.results.push({
          source_call_id: id,
          content: shown(failed ? state?.["error"] : state?.["output"]),
          ...(failed ? { extra: { is_error: true } } : {}),
        });
      } else if (part["type"] === "step-finish") {
        const used = metrics(record(part["tokens"]), part["cost"]);
        if (step && used) {
          step.metrics = used;
          measured = true;
        }
        step = undefined;
      }
    }
    // A message whose model call left no `step-finish` part has its tokens on the message.
    const used = measured ? undefined : metrics(record(info?.["tokens"]), info?.["cost"]);
    if (last && used) last.metrics = used;
  }
  return all;
}

/**
 * The trace of the turn `session` holds, or undefined when it holds no step. `model` names the
 * model for steps of an event stream, which does not say.
 */
export function openCodeTrace(session: OpenCodeSession, model?: string): Trajectory | undefined {
  const all = steps(session.messages, model);
  if (!all.length) return undefined;
  const total = (name: string) => all.reduce((sum, step) => sum + count(step.metrics?.[name]), 0);
  const named = all.find((step) => step.model_name)?.model_name;
  const id = text(session.info?.["id"]);
  const cost = total("cost_usd");
  return {
    schema_version: ATIF_SCHEMA_VERSION,
    ...(id ? { session_id: id } : {}),
    agent: {
      name: "opencode",
      version: text(session.info?.["version"]) ?? "unknown",
      ...(named ? { model_name: named } : {}),
    },
    steps: all,
    final_metrics: {
      total_prompt_tokens: total("prompt_tokens"),
      total_completion_tokens: total("completion_tokens"),
      total_cached_tokens: total("cached_tokens"),
      ...(cost ? { total_cost_usd: cost } : {}),
      total_steps: all.length,
    },
  };
}

/** The OpenCode Session an event names, if it names one. */
export function eventSession(line: string): string | undefined {
  return /"sessionID":"(ses_[A-Za-z0-9]{1,120})"/u.exec(line)?.[1];
}

/** Appends one event of OpenCode's stream, as it arrived, to the Attempt's raw records. */
export function recordEvent(directory: string, line: string) {
  if (line.trim()) appendRawRecords(directory, EVENTS, `${line}\n`);
}

/**
 * Once OpenCode has stopped: keeps `snapshot`, the export of the turn's Session when one could
 * be taken, as raw records, and writes the turn's normalized trace from it, or from the events
 * recorded while it ran. Returns whether a normalized trace was written.
 */
export function leaveTrace(
  directory: string,
  snapshot: string | undefined,
  about: {
    readonly attempt: TraceAttempt;
    readonly model?: string;
    readonly redact: (value: string) => string;
  },
): boolean {
  const exported = snapshot === undefined ? undefined : exportedSession(snapshot);
  if (exported)
    appendRawRecords(
      directory,
      EXPORT,
      [{ info: exported.info ?? null }, ...exported.messages]
        .map((line) => `${about.redact(JSON.stringify(line))}\n`)
        .join(""),
    );
  let trace = exported && openCodeTrace(exported, about.model);
  if (!trace) {
    const events = join(directory, "raw", EVENTS);
    let recorded = "";
    try {
      if (statSync(events).size <= MAX_EVENT_BYTES) recorded = readFileSync(events, "utf8");
    } catch {
      // OpenCode emitted nothing.
    }
    trace = openCodeTrace(streamedSession(recorded), about.model);
  }
  if (!trace) return false;
  writeTrace(directory, trace, about.attempt, about.redact);
  return true;
}
