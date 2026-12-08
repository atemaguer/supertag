import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { redact } from "@supertag/worker-sdk/internal/rust-harness";
import { expect, it } from "vitest";
import { cursorTrace, leaveTrace, recordEvent } from "./src/trace.js";

const here = dirname(fileURLToPath(import.meta.url));
const secret = "provider-secret-private-fixture-123";
const ids = { agent_id: "agent-fixture", run_id: "run-1" };
const attempt = { tagId: "tag", sessionId: "conversation", taskId: "task-1", attemptId: "a-1" };

const assistant = (text: string, extra: unknown[] = []) => ({
  type: "assistant",
  ...ids,
  message: { role: "assistant", content: [{ type: "text", text }, ...extra] },
});

/** One turn as the Cursor SDK streams it: text and thinking in pieces, each tool call twice. */
const turn = [
  { type: "system", subtype: "init", ...ids, model: { id: "fixture-model" }, tools: ["mcp"] },
  { type: "status", ...ids, status: "RUNNING" },
  {
    type: "user",
    ...ids,
    message: { role: "user", content: [{ type: "text", text: "Why does the deploy fail?" }] },
  },
  { type: "thinking", ...ids, text: "The log will say " },
  { type: "thinking", ...ids, text: "which step failed.", thinking_duration_ms: 900 },
  assistant("Reading "),
  assistant("the log.", [
    { type: "tool_use", id: "call_1", name: "shell", input: { command: "curl" } },
  ]),
  {
    type: "tool_call",
    ...ids,
    call_id: "call_1",
    name: "shell",
    status: "running",
    args: { command: `curl -H 'x-api-key: ${secret}' https://deploy.test/log` },
  },
  {
    type: "tool_call",
    ...ids,
    call_id: "call_1",
    name: "shell",
    status: "completed",
    args: { command: `curl -H 'x-api-key: ${secret}' https://deploy.test/log` },
    result: { exitCode: 22, stdout: `401 for key ${secret}` },
    truncated: { result: true },
  },
  // One of the Task's own tools, which Cursor calls through its `mcp` tool.
  {
    type: "tool_call",
    ...ids,
    call_id: "call_2",
    name: "mcp",
    status: "running",
    args: {
      providerIdentifier: "custom-user-tools",
      toolName: "read_session",
      args: { sessionId: "conversation/earlier" },
    },
  },
  {
    type: "tool_call",
    ...ids,
    call_id: "call_2",
    name: "mcp",
    status: "error",
    result: "Session not found or not visible",
  },
  { type: "task", ...ids, status: "running", text: "Checking the key" },
  { type: "thinking", ...ids, text: "The key expired." },
  assistant("Its key expired."),
  // A call the stream shows only once it has finished.
  { type: "tool_call", ...ids, call_id: "call_3", name: "read", status: "completed", args: "x" },
  {
    type: "usage",
    ...ids,
    usage: { inputTokens: 16, outputTokens: 34, cacheReadTokens: 100, cacheWriteTokens: 20 },
  },
  { type: "status", ...ids, status: "FINISHED" },
];

it("turns the Cursor SDK's events into ATIF steps, without their secrets", () => {
  const directory = mkdtempSync(join(tmpdir(), "cursor-trace-"));
  try {
    // Nothing recorded: no trace.
    expect(leaveTrace(directory, { attempt, redact: (value) => value })).toBe(false);
    // The runner writes each event whole, with its own exact secrets removed.
    for (const event of turn)
      recordEvent(directory, event, (line) => line.replaceAll(secret, "[REDACTED]"));
    recordEvent(directory, "not an event", (line) => line);
    const raw = readFileSync(join(directory, "raw/events.jsonl"), "utf8").trimEnd().split("\n");
    expect(raw).toHaveLength(turn.length);
    expect(JSON.parse(raw[8] ?? "")).toMatchObject({
      type: "tool_call",
      status: "completed",
      result: { exitCode: 22, stdout: "401 for key [REDACTED]" },
    });
    expect(leaveTrace(directory, { attempt, redact: (value) => redact(value, [secret]) })).toBe(
      true,
    );
    const stored = JSON.parse(readFileSync(join(directory, "trace.atif.json"), "utf8"));
    // The Rust validator checks this same file (`core/crates/protocol/src/atif.rs`).
    expect(stored).toEqual(
      JSON.parse(readFileSync(join(here, "fixtures/cursor-trace.atif.json"), "utf8")),
    );
    expect(JSON.stringify(stored)).not.toContain(secret);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

it("joins streamed pieces into steps that end when a tool has answered", () => {
  const trace = cursorTrace(
    `${turn.map((event) => JSON.stringify(event)).join("\n")}\n{"type":"assist`,
  );
  expect(trace?.session_id).toBe("agent-fixture");
  expect(trace?.agent).toEqual({ name: "cursor", version: "unknown", model_name: "fixture-model" });
  expect(trace?.steps).toEqual([
    { step_id: 1, source: "user", message: "Why does the deploy fail?" },
    {
      step_id: 2,
      source: "agent",
      model_name: "fixture-model",
      message: "Reading the log.",
      reasoning_content: "The log will say which step failed.",
      tool_calls: [
        {
          tool_call_id: "call_1",
          function_name: "shell",
          arguments: { command: `curl -H 'x-api-key: ${secret}' https://deploy.test/log` },
        },
        {
          tool_call_id: "call_2",
          function_name: "read_session",
          arguments: { sessionId: "conversation/earlier" },
          extra: { provider: "custom-user-tools" },
        },
      ],
      observation: {
        results: [
          {
            source_call_id: "call_1",
            content: JSON.stringify({ exitCode: 22, stdout: `401 for key ${secret}` }),
            extra: { truncated: true },
          },
          {
            source_call_id: "call_2",
            content: "Session not found or not visible",
            extra: { is_error: true },
          },
        ],
      },
    },
    {
      step_id: 3,
      source: "agent",
      model_name: "fixture-model",
      message: "Its key expired.",
      reasoning_content: "The key expired.",
      tool_calls: [{ tool_call_id: "call_3", function_name: "read", arguments: { input: "x" } }],
      observation: { results: [{ source_call_id: "call_3", content: "" }] },
    },
  ]);
  // Cursor reports tokens once for the turn: they are the trace's totals.
  expect(trace?.final_metrics).toEqual({
    total_prompt_tokens: 136,
    total_completion_tokens: 34,
    total_cached_tokens: 100,
    total_steps: 3,
  });
  expect(cursorTrace("")).toBeUndefined();
  expect(cursorTrace(JSON.stringify({ type: "status", status: "RUNNING" }))).toBeUndefined();
});
