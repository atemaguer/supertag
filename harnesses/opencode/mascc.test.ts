import type { GenericEvent } from "@supertag/worker-sdk/internal/rust-harness";
import { expect, it } from "vitest";
import { openCodeObserver, openCodeToolCall } from "./src/rust-adapter/mascc.js";

const session = { session: "supertag-0123456789abcdef0123456789abcdef", cwd: "/checkout" };
const tool = (
  callID: string,
  name: string,
  input: unknown,
  status = "completed",
  result: Record<string, unknown> = {},
) =>
  JSON.stringify({
    type: "tool_use",
    sessionID: "ses_fixture",
    part: { id: `prt_${callID}`, callID, tool: name, state: { status, input, ...result } },
  });
const step = (reason: string) =>
  JSON.stringify({ type: "step_finish", sessionID: "ses_fixture", part: { reason } });

it("describes OpenCode's tools to mascc as what they do", () => {
  expect(openCodeToolCall("read", { filePath: "src/a.rs", offset: 10, limit: 5 })).toEqual({
    tool: "read",
    name: "read",
    paths: ["src/a.rs"],
  });
  for (const name of ["edit", "write", "patch"])
    expect(openCodeToolCall(name, { filePath: "src/a.rs", content: "x" })).toEqual({
      tool: "write",
      name,
      paths: ["src/a.rs"],
    });
  expect(openCodeToolCall("bash", { command: "cargo test" })).toEqual({
    tool: "exec",
    name: "bash",
    command: "cargo test",
  });
  expect(openCodeToolCall("grep", { pattern: "charge", path: "src" })).toEqual({
    tool: "search",
    name: "grep",
    pattern: "charge",
    paths: ["src"],
  });
  for (const [name, input] of [
    ["glob", { pattern: "**/*.rs" }],
    ["list", { path: "src" }],
    ["webfetch", { url: "https://example.invalid" }],
    ["todowrite", {}],
    ["read", {}],
    ["bash", null],
    ["supertag_send_message", { to: "reviewer" }],
  ] as const)
    expect(openCodeToolCall(name, input)).toEqual({ tool: "other", name });
});

it("tells mascc of each tool call OpenCode reports as ended, and of each step's calls, in order", async () => {
  const told: [GenericEvent, unknown][] = [];
  const recorder = {
    async event(event: GenericEvent, options?: unknown) {
      // mascc answers slowly: OpenCode's stream is not held, and the order stays.
      await new Promise((resolve) => setTimeout(resolve, told.length === 0 ? 30 : 0));
      told.push([event, options]);
      return "what mascc says";
    },
  };
  const observer = openCodeObserver(recorder, session);
  for (const line of [
    JSON.stringify({ type: "step_start", sessionID: "ses_fixture", part: {} }),
    // A call still running is not told: OpenCode shows no moment before a call runs.
    tool("call_1", "read", { filePath: "src/a.rs" }, "running"),
    tool("call_1", "read", { filePath: "src/a.rs" }),
    // OpenCode may repeat a call's update.
    tool("call_1", "read", { filePath: "src/a.rs" }),
    tool("call_2", "bash", { command: "cargo test" }, "error", { error: "exit 1" }),
    step("tool-calls"),
    JSON.stringify({ type: "text", part: { text: "Now the edit." } }),
    tool("call_3", "edit", { filePath: "src/a.rs" }, "completed", { output: "edited" }),
    tool("call_4", "bash", { command: "git diff" }, "completed", { output: "diff" }),
    step("tool-calls"),
    // The last step has no calls, and neither does a malformed line.
    step("stop"),
    "not json",
    JSON.stringify({ type: "tool_use", part: { tool: "read" } }),
    JSON.stringify([]),
  ])
    observer.line(line);
  expect(told).toEqual([]);
  await observer.settled();
  // Every event is one nothing can be told to the model after.
  expect(told.map(([, options]) => options)).toEqual(told.map(() => ({ unheard: true })));
  expect(told.map(([event]) => event)).toEqual([
    {
      event: "post",
      ...session,
      call: "call_1",
      tool: "read",
      name: "read",
      paths: ["src/a.rs"],
      ok: true,
    },
    {
      event: "post",
      ...session,
      call: "call_2",
      tool: "exec",
      name: "bash",
      command: "cargo test",
      ok: false,
      output: "exit 1",
    },
    { event: "batch", ...session, calls: ["call_1", "call_2"] },
    {
      event: "post",
      ...session,
      call: "call_3",
      tool: "write",
      name: "edit",
      paths: ["src/a.rs"],
      ok: true,
    },
    {
      event: "post",
      ...session,
      call: "call_4",
      tool: "exec",
      name: "bash",
      command: "git diff",
      ok: true,
      output: "diff",
    },
    { event: "batch", ...session, calls: ["call_3", "call_4"] },
  ]);
});
