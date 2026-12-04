import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { redact } from "@supertag/worker-sdk/internal/rust-harness";
import { expect, it } from "vitest";
import { ClaudeSessionStore, type ClaudeTranscript, rawFile } from "./src/session-store.js";
import { claudeTrace, type Trajectory, writeTrace } from "./src/trace.js";

const here = dirname(fileURLToPath(import.meta.url));
const secret = "provider-secret-private-fixture-123";
const session = "11111111-1111-4111-8111-111111111111";

const entry = (type: string, fields: Record<string, unknown>) => ({
  type,
  sessionId: session,
  version: "2.1.0",
  ...fields,
});
const assistant = (uuid: string, timestamp: string, content: unknown[], usage?: unknown) =>
  entry("assistant", {
    uuid,
    timestamp,
    message: {
      id: uuid.startsWith("a2") ? "msg_2" : `msg_${uuid}`,
      role: "assistant",
      model: "claude-fixture",
      content,
      ...(usage ? { usage } : {}),
    },
  });

/** An earlier turn, which the checkpoint holds and this turn's trace must not repeat. */
const earlier = [
  entry("user", { uuid: "u0", message: { role: "user", content: "an earlier request" } }),
  assistant("a0", "2026-12-04T09:00:00.000Z", [{ type: "text", text: "an earlier answer" }]),
];

/** One turn as Claude Code writes it: one entry per content block of each model response. */
const turn = [
  entry("user", {
    uuid: "u1",
    timestamp: "2026-12-04T10:00:00.000Z",
    message: { role: "user", content: "Why does the deploy fail?" },
  }),
  entry("user", {
    uuid: "u1-meta",
    isMeta: true,
    message: { role: "user", content: [{ type: "text", text: "<system-reminder>be brief" }] },
  }),
  entry("file-history-snapshot", { messageId: "u1", snapshot: {} }),
  assistant("a2-thinking", "2026-12-04T10:00:01.000Z", [
    { type: "thinking", thinking: "The log will say which step failed.", signature: "sig" },
  ]),
  assistant("a2-text", "2026-12-04T10:00:02.000Z", [{ type: "text", text: "Reading the log." }]),
  assistant(
    "a2-tool",
    "2026-12-04T10:00:03.000Z",
    [
      {
        type: "tool_use",
        id: "toolu_1",
        name: "Bash",
        input: { command: `curl -H 'x-api-key: ${secret}' https://deploy.test/log` },
      },
    ],
    {
      input_tokens: 10,
      cache_read_input_tokens: 100,
      cache_creation_input_tokens: 20,
      output_tokens: 30,
    },
  ),
  entry("user", {
    uuid: "u2",
    timestamp: "2026-12-04T10:00:04.000Z",
    message: {
      role: "user",
      content: [
        {
          type: "tool_result",
          tool_use_id: "toolu_1",
          content: [{ type: "text", text: `401 for key ${secret}` }],
          is_error: true,
        },
      ],
    },
    toolUseResult: { stdout: "", stderr: "401" },
  }),
  entry("system", { subtype: "api_error", content: "Retrying after an API error" }),
  assistant(
    "a3",
    "2026-12-04T10:00:05.000Z",
    [
      { type: "text", text: "The deploy key is rejected." },
      { type: "tool_use", id: "toolu_2", name: "Task", input: { prompt: "Check the key" } },
    ],
    { input_tokens: 5, output_tokens: 7 },
  ),
  entry("user", {
    uuid: "u3",
    message: {
      role: "user",
      content: [{ type: "tool_result", tool_use_id: "toolu_2", content: "The key expired." }],
    },
  }),
  assistant("a4", "2026-12-04T10:00:09.000Z", [{ type: "text", text: "Its key expired." }], {
    input_tokens: 6,
    output_tokens: 4,
  }),
];

const subagent = [
  entry("user", {
    uuid: "s1",
    isSidechain: true,
    message: { role: "user", content: "Check the key" },
  }),
  assistant("s2", "2026-12-04T10:00:07.000Z", [{ type: "text", text: "The key expired." }]),
];

/** What the turn appended, as the session store hands it over: never the earlier turn. */
const transcripts: ClaudeTranscript[] = [
  { sessionId: session, entries: turn },
  { sessionId: session, subpath: "subagents/agent-7", entries: subagent },
];
const attempt = {
  tagId: "tag",
  sessionId: "conversation",
  taskId: "task-1",
  attemptId: "attempt-1",
};

/** The rules ATIF states, as the Worker checks them (`supertag_protocol::atif::validate`). */
function check(trace: Trajectory) {
  expect(trace.steps.map((step) => step.step_id)).toEqual(trace.steps.map((_, at) => at + 1));
  for (const step of trace.steps) {
    const calls = new Set(step.tool_calls?.map((call) => call.tool_call_id));
    for (const result of step.observation?.results ?? [])
      if (result.source_call_id !== undefined) expect(calls).toContain(result.source_call_id);
    if (step.source !== "agent")
      expect(step).not.toHaveProperty("reasoning_content", expect.anything());
  }
  for (const child of trace.subagent_trajectories ?? []) check(child);
}

it("turns one Claude Code turn into ATIF steps, a subagent included, without its secrets", () => {
  const trace = claudeTrace(transcripts, session);
  expect(trace).toBeDefined();
  if (!trace) return;
  check(trace);
  const directory = mkdtempSync(join(tmpdir(), "claude-trace-"));
  try {
    writeTrace(directory, trace, attempt, (value) => redact(value, [secret]));
    const stored = JSON.parse(readFileSync(join(directory, "trace.atif.json"), "utf8"));
    // The Rust validator checks this same file (`core/crates/protocol/src/atif.rs`).
    expect(stored).toEqual(
      JSON.parse(readFileSync(join(here, "fixtures/claude-trace.atif.json"), "utf8")),
    );
    expect(JSON.stringify(stored)).not.toContain(secret);
    expect(stored.extra.supertag).toEqual({
      tag_id: "tag",
      session_id: "conversation",
      task_id: "task-1",
      attempt_id: "attempt-1",
    });
    // One model response written as three entries is one step.
    expect(stored.steps[2]).toMatchObject({
      source: "agent",
      message: "Reading the log.",
      reasoning_content: "The log will say which step failed.",
      tool_calls: [{ tool_call_id: "toolu_1", function_name: "Bash" }],
      observation: {
        results: [
          {
            source_call_id: "toolu_1",
            content: "401 for key [REDACTED]",
            extra: { is_error: true },
          },
        ],
      },
      metrics: { prompt_tokens: 130, completion_tokens: 30, cached_tokens: 100 },
    });
    expect(stored.subagent_trajectories[0]).toMatchObject({
      trajectory_id: "subagents/agent-7",
      steps: [
        { step_id: 1, source: "user" },
        { step_id: 2, source: "agent" },
      ],
    });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

it("keeps no trace of a turn that added nothing, and a result whose call came earlier", () => {
  expect(claudeTrace([], session)).toBeUndefined();
  expect(claudeTrace(transcripts, "another-session")).toBeUndefined();
  // Resumed after the call was made: its result has no step to hang on, so it gets its own.
  const trace = claudeTrace([{ sessionId: session, entries: turn.slice(6) }], session);
  expect(trace?.steps[0]).toMatchObject({
    step_id: 1,
    source: "system",
    observation: { results: [{ extra: { tool_use_id: "toolu_1", is_error: true } }] },
  });
  expect(trace?.steps[0]?.observation?.results[0]).not.toHaveProperty("source_call_id");
  if (trace) check(trace);
});

it("writes each entry a turn appends through to a raw file, and never the resumed ones", async () => {
  const directory = mkdtempSync(join(tmpdir(), "claude-raw-"));
  try {
    const key = { projectKey: "project", sessionId: session };
    const store = new ClaudeSessionStore(
      async () => {
        // The transcript is too big to save: the SDK's append fails, and the trace is kept.
        throw new Error("too big");
      },
      [{ sessionId: session, entries: earlier }],
      [],
      join(directory, "raw"),
    );
    await expect(store.append(key, turn.slice(0, 2))).rejects.toThrow("too big");
    // The SDK sends the failed batch again with more: each entry is traced once.
    await expect(store.append(key, turn.slice(0, 4))).rejects.toThrow("too big");
    await expect(store.append({ ...key, subpath: "subagents/agent-7" }, subagent)).rejects.toThrow(
      "too big",
    );
    // An entry the resumed Session already held is not this turn's.
    await expect(store.append(key, earlier)).rejects.toThrow("too big");
    const lines = (file: string) =>
      readFileSync(join(directory, "raw", file), "utf8")
        .trimEnd()
        .split("\n")
        .map((line) => JSON.parse(line));
    // An entry without a uuid cannot be told from a repeat, so it is written each time.
    expect(lines(`${session}.jsonl`)).toEqual([turn[0], turn[1], turn[2], turn[3]]);
    expect(lines(`${session}-subagents-agent-7.jsonl`)).toEqual(subagent);
    expect(store.turn().map((transcript) => transcript.entries.length)).toEqual([4, 2]);
    expect(store.snapshot()[0]?.entries).toEqual(earlier);
    expect(rawFile({ sessionId: "../a b", subpath: "x/y" })).toBe("a-b-x-y.jsonl");
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
