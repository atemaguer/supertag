import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { redact } from "@supertag/worker-sdk/internal/rust-harness";
import { expect, it } from "vitest";
import {
  eventSession,
  exportedSession,
  leaveTrace,
  openCodeTrace,
  recordEvent,
  streamedSession,
} from "./src/trace.js";

const here = dirname(fileURLToPath(import.meta.url));
const secret = "provider-secret-private-fixture-123";
const session = "ses_fixtureTrace";
const attempt = { tagId: "tag", sessionId: "conversation", taskId: "task-1", attemptId: "a-1" };

const part = (id: string, messageID: string, fields: Record<string, unknown>) => ({
  id: `prt_${id}`,
  sessionID: session,
  messageID,
  ...fields,
});

/** The parts of one turn as OpenCode keeps them: two model calls, the first with a tool call. */
const first = [
  part("start1", "msg_a1", { type: "step-start" }),
  part("think1", "msg_a1", {
    type: "reasoning",
    text: "The log will say which step failed.",
    time: { start: 1796385601000, end: 1796385602000 },
  }),
  part("text1", "msg_a1", {
    type: "text",
    text: "Reading the log.",
    time: { start: 1796385602000, end: 1796385603000 },
  }),
  part("tool1", "msg_a1", {
    type: "tool",
    callID: "call_1",
    tool: "bash",
    state: {
      status: "completed",
      input: { command: `curl -H 'x-api-key: ${secret}' https://deploy.test/log` },
      output: `401 for key ${secret}`,
      title: "curl",
      time: { start: 1796385603000, end: 1796385604000 },
    },
  }),
  part("tool2", "msg_a1", {
    type: "tool",
    callID: "call_2",
    tool: "read",
    state: { status: "error", input: { filePath: "deploy.yaml" }, error: "File not found" },
  }),
  part("finish1", "msg_a1", {
    type: "step-finish",
    reason: "tool-calls",
    cost: 0.0021,
    tokens: { input: 10, output: 30, reasoning: 12, cache: { read: 100, write: 20 } },
  }),
];
const second = [
  part("start2", "msg_a2", { type: "step-start" }),
  part("patch", "msg_a2", { type: "patch", hash: "abc", files: ["deploy.yaml"] }),
  part("text2", "msg_a2", { type: "text", text: "Its key expired." }),
  part("finish2", "msg_a2", {
    type: "step-finish",
    reason: "stop",
    cost: 0.0004,
    tokens: { input: 6, output: 4, reasoning: 0, cache: { read: 0, write: 0 } },
  }),
];

/** `opencode export` of the turn's Session. */
const exported = JSON.stringify({
  info: { id: session, version: "1.14.51", title: "Deploy failure" },
  messages: [
    {
      info: { id: "msg_u1", sessionID: session, role: "user", time: { created: 1796385600000 } },
      parts: [
        part("prompt", "msg_u1", { type: "text", text: "Why does the deploy fail?" }),
        part("file", "msg_u1", { type: "file", mime: "text/plain", url: "file:///deploy.yaml" }),
      ],
    },
    {
      info: {
        id: "msg_a1",
        sessionID: session,
        role: "assistant",
        modelID: "fixture-model",
        providerID: "openai",
        time: { created: 1796385601000, completed: 1796385604000 },
      },
      parts: first,
    },
    {
      info: {
        id: "msg_a2",
        sessionID: session,
        role: "assistant",
        modelID: "fixture-model",
        providerID: "openai",
        finish: "stop",
        time: { created: 1796385605000, completed: 1796385606000 },
      },
      parts: second,
    },
  ],
});

/** What `opencode run --format json` printed for the same turn: no reasoning, no prompt. */
const events = [
  { type: "step_start", part: first[0] },
  { type: "text", part: first[2] },
  { type: "tool_use", part: first[3] },
  // OpenCode may send a part again.
  { type: "tool_use", part: first[3] },
  { type: "tool_use", part: first[4] },
  { type: "step_finish", part: first[5] },
  { type: "step_start", part: second[0] },
  { type: "text", part: second[2] },
  { type: "step_finish", part: second[3] },
]
  .map((event) => JSON.stringify({ timestamp: 1796385603000, sessionID: session, ...event }))
  .join("\n");

it("turns an exported OpenCode Session into ATIF steps, without its secrets", () => {
  const directory = mkdtempSync(join(tmpdir(), "opencode-trace-"));
  try {
    for (const line of events.split("\n")) recordEvent(directory, line);
    expect(
      leaveTrace(directory, exported, {
        attempt,
        model: "openai/fixture-model",
        redact: (value) => redact(value, [secret]),
      }),
    ).toBe(true);
    const stored = JSON.parse(readFileSync(join(directory, "trace.atif.json"), "utf8"));
    // The Rust validator checks this same file (`core/crates/protocol/src/atif.rs`).
    expect(stored).toEqual(
      JSON.parse(readFileSync(join(here, "fixtures/opencode-trace.atif.json"), "utf8")),
    );
    expect(JSON.stringify(stored)).not.toContain(secret);
    expect(stored.steps.map((step: { source: string }) => step.source)).toEqual([
      "user",
      "agent",
      "agent",
    ]);
    // One model call is one step: its reasoning, message, calls, their outputs, its tokens.
    expect(stored.steps[1]).toMatchObject({
      model_name: "fixture-model",
      message: "Reading the log.",
      reasoning_content: "The log will say which step failed.",
      tool_calls: [
        { tool_call_id: "call_1", function_name: "bash" },
        { tool_call_id: "call_2", function_name: "read" },
      ],
      observation: {
        results: [
          { source_call_id: "call_1", content: "401 for key [REDACTED]" },
          { source_call_id: "call_2", content: "File not found", extra: { is_error: true } },
        ],
      },
      metrics: { prompt_tokens: 130, completion_tokens: 30, cached_tokens: 100, cost_usd: 0.0021 },
    });
    expect(stored.extra.supertag).toEqual({
      tag_id: "tag",
      session_id: "conversation",
      task_id: "task-1",
      attempt_id: "a-1",
    });
    // Both raw files hold OpenCode's own records, one per line; the export's without secrets.
    const raw = (file: string) =>
      readFileSync(join(directory, "raw", file), "utf8")
        .trimEnd()
        .split("\n")
        .map((line) => JSON.parse(line));
    expect(raw("events.jsonl")).toHaveLength(9);
    const kept = raw("export.jsonl");
    expect(kept).toHaveLength(4);
    expect(kept[0]).toEqual({ info: { id: session, version: "1.14.51", title: "Deploy failure" } });
    expect(kept[1].info.role).toBe("user");
    expect(JSON.stringify(kept)).not.toContain(secret);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

it("makes the trace from the event stream when there is no export", () => {
  const directory = mkdtempSync(join(tmpdir(), "opencode-events-"));
  try {
    // Nothing recorded and no export: no trace.
    expect(leaveTrace(directory, undefined, { attempt, redact: (value) => value })).toBe(false);
    for (const line of events.split("\n")) recordEvent(directory, line);
    // An export that is not one, as from a failed command, is not kept.
    expect(
      leaveTrace(directory, "not an export", {
        attempt,
        model: "openai/fixture-model",
        redact: (value) => redact(value, [secret]),
      }),
    ).toBe(true);
    const stored = JSON.parse(readFileSync(join(directory, "trace.atif.json"), "utf8"));
    expect(stored.session_id).toBe(session);
    expect(stored.agent).toEqual({
      name: "opencode",
      version: "unknown",
      model_name: "openai/fixture-model",
    });
    // The stream has no prompt and no reasoning; a part sent twice is one call.
    expect(stored.steps).toHaveLength(2);
    expect(stored.steps[0]).not.toHaveProperty("reasoning_content");
    expect(
      stored.steps[0].tool_calls.map((call: { tool_call_id: string }) => call.tool_call_id),
    ).toEqual(["call_1", "call_2"]);
    expect(stored.steps[0].observation.results).toHaveLength(2);
    expect(stored.steps[1]).toMatchObject({
      message: "Its key expired.",
      metrics: { prompt_tokens: 6, completion_tokens: 4 },
    });
    expect(stored.final_metrics).toMatchObject({ total_prompt_tokens: 136, total_steps: 2 });
    expect(JSON.stringify(stored)).not.toContain(secret);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

it("reads events that name neither their part's kind nor its message", () => {
  // Parts without an ID or a message, and a line cut short: all one message, in order.
  const stream = [
    JSON.stringify({ type: "text", sessionID: session, part: { text: "Working on it." } }),
    JSON.stringify({
      type: "tool_use",
      part: { tool: "bash", state: { status: "running", input: "ls" } },
    }),
    JSON.stringify({ type: "text", part: { text: "Done." } }),
    JSON.stringify({
      type: "step_finish",
      part: { reason: "stop", tokens: { input: 11, output: 5, cache: { read: 2 } }, cost: 0.0016 },
    }),
    '{"type":"text","part":{"te',
  ].join("\n");
  expect(eventSession(stream.split("\n")[0] ?? "")).toBe(session);
  expect(eventSession('{"sessionID":"other"}')).toBeUndefined();
  const trace = openCodeTrace(streamedSession(stream));
  expect(trace?.steps).toEqual([
    {
      step_id: 1,
      source: "agent",
      message: "Working on it.\nDone.",
      // A call OpenCode had not finished has no output, and one without an ID is given one.
      tool_calls: [{ tool_call_id: "tool-1", function_name: "bash", arguments: { input: "ls" } }],
      metrics: { prompt_tokens: 13, completion_tokens: 5, cached_tokens: 2, cost_usd: 0.0016 },
    },
  ]);
  expect(openCodeTrace(streamedSession(""))).toBeUndefined();
  expect(exportedSession("{}")).toBeUndefined();
  // A message whose model call left no step-finish part has its tokens on the message.
  const measured = openCodeTrace({
    messages: [
      {
        info: { role: "assistant", tokens: { input: 3, output: 2 }, cost: 0.5 },
        parts: [{ type: "text", text: "Hello." }],
      },
    ],
  });
  expect(measured?.steps[0]?.metrics).toEqual({
    prompt_tokens: 3,
    completion_tokens: 2,
    cached_tokens: 0,
    cost_usd: 0.5,
  });
});
