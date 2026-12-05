import type { SessionStoreEntry } from "@anthropic-ai/claude-agent-sdk";
import {
  ATIF_SCHEMA_VERSION,
  type TraceStep as Step,
  type Trajectory,
} from "@supertag/worker-sdk/internal/rust-harness";
import type { ClaudeTranscript } from "./session-store.js";

/**
 * The normalized trace of one turn, from Claude Code's own transcript entries: what it
 * reasoned, each tool call with its input and output, and what it said, as one ATIF v1.8
 * document. The adapter writes it as `trace.atif.json` in the Task Attempt's trace directory,
 * beside the entries themselves under `raw/`, and the Worker ships both.
 */
export {
  ATIF_SCHEMA_VERSION as SCHEMA_VERSION,
  TRACE_DIRECTORY,
  type Trajectory,
  writeTrace,
} from "@supertag/worker-sdk/internal/rust-harness";

type Json = Record<string, unknown>;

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

/**
 * The text of a message or tool result. A part that is not text, such as an image, is named, and
 * so is the tool a `tool_reference` part loads.
 */
function text(content: unknown): string {
  return blocks(content)
    .map((block) => {
      if (typeof block["text"] === "string") return block["text"];
      const tool = block["type"] === "tool_reference" ? block["tool_name"] : undefined;
      return typeof tool === "string" ? `[tool_reference: ${tool}]` : `[${block["type"]}]`;
    })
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
 *   model response, all with the response's `message.id`, so those become one step, even when
 *   something a person sent lands between them: `text` is its message, `thinking` its reasoning,
 *   each `tool_use` a tool call, `usage` its metrics. Thinking Claude Code kept only a signature
 *   of has no text, and leaves no reasoning.
 * - An `assistant` entry Claude Code wrote itself (model `<synthetic>`, such as an API error
 *   shown as a reply) is an agent step that called no model: no model name, no metrics.
 * - A `tool_result` in a `user` entry is an observation of the step that made the call. The
 *   result of a call that started a subagent names it in `extra.agent_id`.
 * - Other `user` text is a user step, or a system step when Claude Code wrote it (`isMeta`, or
 *   the summary that replaces a compacted context, `isCompactSummary`).
 * - A `system` entry with text is a system step, and so is an `api_error` entry, which has an
 *   error in place of text.
 *
 * Every other entry (titles, summaries, attachments, file snapshots, cost state) is left out.
 */
function steps(entries: readonly SessionStoreEntry[]): Step[] {
  const all: Step[] = [];
  const callers = new Map<string, Step>();
  const responses = new Map<string, Step>();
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
      const synthetic = message["model"] === "<synthetic>";
      let step = id === undefined ? undefined : responses.get(id);
      if (!step) {
        step = add({ source: "agent", message: "" }, entry);
        if (id !== undefined) responses.set(id, step);
      }
      if (synthetic) {
        step.llm_call_count = 0;
        step.extra = {
          synthetic: true,
          ...(entry["isApiErrorMessage"] === true ? { is_api_error: true } : {}),
        };
      } else {
        if (typeof message["model"] === "string") step.model_name = message["model"];
        const usage = record(message["usage"]);
        if (usage) step.metrics = metrics(usage);
      }
      for (const block of blocks(message["content"])) {
        if (block["type"] === "text") step.message = append(step.message, block["text"]) ?? "";
        else if (block["type"] === "thinking" && !synthetic) {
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
        const agent = record(entry["toolUseResult"])?.["agentId"];
        const failed: Json = {
          ...(block["is_error"] === true ? { is_error: true } : {}),
          ...(typeof agent === "string" && agent ? { agent_id: agent } : {}),
        };
        const caller = id === undefined ? undefined : callers.get(id);
        if (caller && id !== undefined) {
          caller.observation ??= { results: [] };
          caller.observation.results.push({
            source_call_id: id,
            content: text(block["content"]),
            ...(Object.keys(failed).length ? { extra: failed } : {}),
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
      if (!said.length) continue;
      if (entry["isCompactSummary"] === true)
        add({ source: "system", message: text(said), extra: { compact_summary: true } }, entry);
      else
        add({ source: entry["isMeta"] === true ? "system" : "user", message: text(said) }, entry);
    } else if (entry.type === "system" && typeof entry["content"] === "string") {
      if (!entry["content"]) continue;
      const subtype = typeof entry["subtype"] === "string" ? { subtype: entry["subtype"] } : {};
      add({ source: "system", message: entry["content"], extra: subtype }, entry);
    } else if (entry.type === "system" && entry["subtype"] === "api_error") {
      const error = record(entry["error"])?.["message"];
      const attempt = (name: string, key: string) =>
        typeof entry[key] === "number" ? { [name]: entry[key] } : {};
      add(
        {
          source: "system",
          message: typeof error === "string" && error ? error : "API error",
          extra: {
            subtype: "api_error",
            ...attempt("retry_attempt", "retryAttempt"),
            ...attempt("max_retries", "maxRetries"),
          },
        },
        entry,
      );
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
    schema_version: ATIF_SCHEMA_VERSION,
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
 * subpath, which the result of the call that started it refers to. Undefined when the turn
 * added no step.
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
  // The result of a call that started a subagent refers to that subagent's trajectory. Only a
  // trajectory embedded here can be referred to, so a subagent's own subagents keep the bare ID.
  for (const step of root.steps)
    for (const result of step.observation?.results ?? []) {
      const agent = result.extra?.["agent_id"];
      const child =
        typeof agent === "string"
          ? subagents.find((subagent) => subagent.trajectory_id.endsWith(`agent-${agent}`))
          : undefined;
      if (child) result.subagent_trajectory_ref = [{ trajectory_id: child.trajectory_id }];
    }
  return {
    ...root,
    session_id: main.sessionId,
    ...(subagents.length ? { subagent_trajectories: subagents } : {}),
  };
}
