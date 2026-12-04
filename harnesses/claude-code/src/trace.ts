import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { SessionStoreEntry } from "@anthropic-ai/claude-agent-sdk";
import type { ClaudeTranscript } from "./session-store.js";

/**
 * The normalized trace of one turn, from Claude Code's own transcript entries: what it
 * reasoned, each tool call with its input and output, and what it said, as one ATIF v1.8
 * document (Harbor's Agent Trajectory Interchange Format). The adapter writes it as
 * `trace.atif.json` in the Task Attempt's trace directory, beside the entries themselves under
 * `raw/`, and the Worker ships both.
 */
export const SCHEMA_VERSION = "ATIF-v1.8";
/** The variable naming the Attempt's trace directory, and the files in it. */
export const TRACE_DIRECTORY = "SUPERTAG_TRACE_DIRECTORY";
const NORMALIZED = "trace.atif.json";

type Json = Record<string, unknown>;

interface Result {
  source_call_id?: string;
  content: string;
  extra?: Json;
}

interface Step {
  step_id: number;
  timestamp?: string;
  source: "system" | "user" | "agent";
  model_name?: string;
  message: string;
  reasoning_content?: string;
  tool_calls?: { tool_call_id: string; function_name: string; arguments: Json }[];
  observation?: { results: Result[] };
  metrics?: Json;
  extra?: Json;
}

export interface Trajectory {
  schema_version: string;
  session_id?: string;
  trajectory_id?: string;
  agent: { name: string; version: string; model_name?: string };
  steps: Step[];
  final_metrics?: Json;
  subagent_trajectories?: Trajectory[];
  extra?: Json;
}

function record(value: unknown): Json | undefined {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Json) : undefined;
}

function blocks(content: unknown): Json[] {
  if (typeof content === "string") return [{ type: "text", text: content }];
  if (!Array.isArray(content)) return [];
  return content.flatMap((block: unknown) => {
    const part = record(block);
    return part ? [part] : [];
  });
}

/** The text of a message or tool result. A part that is not text, such as an image, is named. */
function text(content: unknown): string {
  return blocks(content)
    .map((block) => (typeof block["text"] === "string" ? block["text"] : `[${block["type"]}]`))
    .join("\n");
}

function count(value: unknown): number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? value : 0;
}

function metrics(usage: Json): Json {
  const cached = count(usage["cache_read_input_tokens"]);
  const written = count(usage["cache_creation_input_tokens"]);
  return {
    prompt_tokens: count(usage["input_tokens"]) + cached + written,
    completion_tokens: count(usage["output_tokens"]),
    cached_tokens: cached,
    ...(written ? { extra: { cache_creation_input_tokens: written } } : {}),
  };
}

function append(previous: string | undefined, next: unknown): string | undefined {
  if (typeof next !== "string" || !next) return previous;
  return previous ? `${previous}\n${next}` : next;
}

/**
 * The steps of one transcript's entries.
 *
 * - An `assistant` entry is an agent step. Claude Code writes one entry per content block of a
 *   model response, all with the response's `message.id`, so those become one step: `text` is
 *   its message, `thinking` its reasoning, each `tool_use` a tool call, `usage` its metrics.
 * - A `tool_result` in a `user` entry is an observation of the step that made the call.
 * - Other `user` text is a user step, or a system step when Claude Code wrote it (`isMeta`).
 * - A `system` entry with text is a system step.
 *
 * Every other entry (titles, summaries, attachments, file snapshots, cost state) is left out.
 */
function steps(entries: readonly SessionStoreEntry[]): Step[] {
  const all: Step[] = [];
  const callers = new Map<string, Step>();
  let response: { id: string; step: Step } | undefined;
  const add = (step: Omit<Step, "step_id">, entry: SessionStoreEntry): Step => {
    const timestamp = typeof entry["timestamp"] === "string" ? entry["timestamp"] : undefined;
    const added = { step_id: all.length + 1, ...(timestamp ? { timestamp } : {}), ...step };
    all.push(added);
    return added;
  };
  for (const entry of entries) {
    const message = record(entry["message"]);
    if (entry.type === "assistant" && message) {
      const id = typeof message["id"] === "string" ? message["id"] : undefined;
      let step = id !== undefined && response?.id === id ? response.step : undefined;
      if (!step) {
        step = add({ source: "agent", message: "" }, entry);
        response = id === undefined ? undefined : { id, step };
      }
      if (typeof message["model"] === "string") step.model_name = message["model"];
      const usage = record(message["usage"]);
      if (usage) step.metrics = metrics(usage);
      for (const block of blocks(message["content"])) {
        if (block["type"] === "text") step.message = append(step.message, block["text"]) ?? "";
        else if (block["type"] === "thinking") {
          const reasoning = append(step.reasoning_content, block["thinking"]);
          if (reasoning) step.reasoning_content = reasoning;
        } else if (block["type"] === "tool_use" && typeof block["id"] === "string") {
          step.tool_calls ??= [];
          step.tool_calls.push({
            tool_call_id: block["id"],
            function_name: typeof block["name"] === "string" ? block["name"] : "",
            arguments: record(block["input"]) ?? { input: block["input"] ?? null },
          });
          callers.set(block["id"], step);
        }
      }
    } else if (entry.type === "user" && message) {
      const said: Json[] = [];
      for (const block of blocks(message["content"])) {
        if (block["type"] !== "tool_result") {
          said.push(block);
          continue;
        }
        const id = typeof block["tool_use_id"] === "string" ? block["tool_use_id"] : undefined;
        const failed = block["is_error"] === true ? { is_error: true } : {};
        const caller = id === undefined ? undefined : callers.get(id);
        if (caller && id !== undefined) {
          caller.observation ??= { results: [] };
          caller.observation.results.push({
            source_call_id: id,
            content: text(block["content"]),
            ...(block["is_error"] === true ? { extra: failed } : {}),
          });
        } else {
          // The call was made in an earlier turn, so this turn's trace has no step to hold it.
          add(
            {
              source: "system",
              message: "",
              observation: {
                results: [
                  {
                    content: text(block["content"]),
                    extra: { tool_use_id: id ?? null, ...failed },
                  },
                ],
              },
            },
            entry,
          );
        }
      }
      if (said.length) {
        add({ source: entry["isMeta"] === true ? "system" : "user", message: text(said) }, entry);
        response = undefined;
      }
    } else if (entry.type === "system" && typeof entry["content"] === "string") {
      if (!entry["content"]) continue;
      const subtype = typeof entry["subtype"] === "string" ? { subtype: entry["subtype"] } : {};
      add({ source: "system", message: entry["content"], extra: subtype }, entry);
    }
  }
  return all;
}

function trajectory(entries: readonly SessionStoreEntry[]): Omit<Trajectory, "session_id"> {
  const all = steps(entries);
  const version = entries.find((entry) => typeof entry["version"] === "string")?.["version"];
  const model = all.find((step) => step.model_name)?.model_name;
  const total = (name: string) => all.reduce((sum, step) => sum + count(step.metrics?.[name]), 0);
  return {
    schema_version: SCHEMA_VERSION,
    agent: {
      name: "claude-code",
      version: typeof version === "string" ? version : "unknown",
      ...(model ? { model_name: model } : {}),
    },
    steps: all,
    final_metrics: {
      total_prompt_tokens: total("prompt_tokens"),
      total_completion_tokens: total("completion_tokens"),
      total_cached_tokens: total("cached_tokens"),
      total_steps: all.length,
    },
  };
}

/**
 * The trace of the turn that appended `transcripts`: the main transcript's entries as the steps,
 * and each subagent transcript's entries as an embedded subagent trajectory named by its
 * subpath. Undefined when the turn added no step.
 */
export function claudeTrace(
  transcripts: readonly ClaudeTranscript[],
  nativeSessionId: string | undefined,
): Trajectory | undefined {
  const main = transcripts.find(
    (transcript) =>
      transcript.subpath === undefined &&
      (nativeSessionId === undefined || transcript.sessionId === nativeSessionId),
  );
  if (!main) return undefined;
  const root = trajectory(main.entries);
  if (!root.steps.length) return undefined;
  const subagents = transcripts.flatMap((transcript) => {
    if (transcript.subpath === undefined || transcript.sessionId !== main.sessionId) return [];
    const child = trajectory(transcript.entries);
    return child.steps.length
      ? [{ ...child, trajectory_id: transcript.subpath, session_id: transcript.sessionId }]
      : [];
  });
  return {
    ...root,
    session_id: main.sessionId,
    ...(subagents.length ? { subagent_trajectories: subagents } : {}),
  };
}

/**
 * Writes the turn's normalized trace into the Attempt's trace directory, naming the Task Attempt
 * it belongs to in `extra.supertag`, with every string through `redact`. It is written whole
 * under another name first, so the Worker never reads half a document.
 */
export function writeTrace(
  directory: string,
  trace: Trajectory,
  attempt: { tagId: string; sessionId: string; taskId: string; attemptId: string },
  redact: (value: string) => string,
) {
  const document: Trajectory = {
    ...trace,
    extra: {
      supertag: {
        tag_id: attempt.tagId,
        session_id: attempt.sessionId,
        task_id: attempt.taskId,
        attempt_id: attempt.attemptId,
      },
    },
  };
  mkdirSync(directory, { recursive: true, mode: 0o700 });
  const staged = join(directory, `.${NORMALIZED}`);
  writeFileSync(
    staged,
    JSON.stringify(document, (_key, value: unknown) =>
      typeof value === "string" ? redact(value) : value,
    ),
    { mode: 0o600 },
  );
  renameSync(staged, join(directory, NORMALIZED));
}
