import { chmod, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  type GenericEvent,
  genericRecorder,
  MASCC_VARIABLES,
  masccFromEnvironment,
  masccSession,
} from "@supertag/worker-sdk/internal/rust-harness";
import { afterEach, expect, it, vi } from "vitest";
import { openCodeObserver, openCodeToolCall } from "./src/rust-adapter/mascc.js";

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  vi.unstubAllEnvs();
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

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
  // OpenCode 1.19.6 gives a model `edit` and `write`, or `apply_patch` in their place; older
  // versions had `multiedit` and `patch` too. Each is a write of the files it names.
  for (const [name, input] of [
    ["edit", { filePath: "/checkout/src/a.rs", oldString: "a", newString: "b", replaceAll: false }],
    ["write", { content: "x", filePath: "/checkout/src/a.rs" }],
    ["multiedit", { filePath: "/checkout/src/a.rs", edits: [{ oldString: "a", newString: "b" }] }],
    // OpenCode's newer tools name the file `path`.
    ["edit", { path: "/checkout/src/a.rs", oldString: "a", newString: "b" }],
    ["write", { path: "/checkout/src/a.rs", content: "x" }],
  ] as const)
    expect(openCodeToolCall(name, input)).toEqual({
      tool: "write",
      name,
      paths: ["/checkout/src/a.rs"],
    });
  // A patch names its files only in its text: each one it adds, updates or deletes, and where
  // it moves one to, once.
  const patchText = [
    "*** Begin Patch",
    "*** Update File: docs/words.txt",
    "@@",
    "-second line",
    "+second line, changed",
    "*** Add File: docs/new file.txt",
    "+*** Update File: not/a/header.txt",
    " *** Delete File: not/a/header/either.txt",
    "*** Delete File: docs/old.txt",
    "*** Update File: src/a.rs",
    "*** Move to: src/b.rs",
    "@@",
    "-a",
    "+b",
    "*** Update File: docs/words.txt",
    "@@",
    "-third",
    "+third, changed",
    "*** End Patch",
  ].join("\n");
  for (const name of ["apply_patch", "patch"])
    expect(openCodeToolCall(name, { patchText })).toEqual({
      tool: "write",
      name,
      paths: ["docs/words.txt", "docs/new file.txt", "docs/old.txt", "src/a.rs", "src/b.rs"],
    });
  expect(
    openCodeToolCall("apply_patch", { patchText: patchText.replaceAll("\n", "\r\n") }),
  ).toEqual(
    expect.objectContaining({ tool: "write", paths: expect.arrayContaining(["src/b.rs"]) }),
  );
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
    // A file-changing tool that names no file.
    ["edit", { oldString: "a", newString: "b" }],
    ["apply_patch", { patchText: "*** Begin Patch\n*** End Patch" }],
    ["apply_patch", {}],
    // A tool this version does not know.
    ["rewrite_everything", { filePath: "src/a.rs" }],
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
    // What a model that patches files calls instead of `edit`.
    tool(
      "call_5",
      "apply_patch",
      {
        patchText:
          "*** Begin Patch\n*** Update File: docs/words.txt\n@@\n-two\n+2\n*** Add File: docs/more.txt\n+more\n*** End Patch",
      },
      "completed",
      { output: "Success. Updated the following files:\nM docs/words.txt\nA docs/more.txt" },
    ),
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
      call: "call_5",
      tool: "write",
      name: "apply_patch",
      paths: ["docs/words.txt", "docs/more.txt"],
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
    { event: "batch", ...session, calls: ["call_3", "call_5", "call_4"] },
  ]);
});

it("runs mascc with the Worker Host's home, though the Worker starts OpenCode's adapter with none", async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), "supertag-opencode-mascc-")));
  cleanups.push(() => rm(directory, { recursive: true, force: true }));
  const [executable, log, home] = ["mascc", "log", "operator-home"].map((name) =>
    join(directory, name),
  ) as [string, string, string];
  // Like mascc, the stand-in keeps its state under the operator's home: run with any other
  // home, or none, it knows no repository and refuses.
  await writeFile(
    executable,
    `#!/bin/sh
[ "$HOME" = '${home}' ] || { echo "MASCC_REPO=$MASCC_REPO is not a repository where mascc is set up" >&2; exit 1; }
printf '%s\\n' "$(cat)" >> '${log}'
printf '%s' '{"warnings": [], "context": "[mascc] held for this Session"}'
`,
  );
  await chmod(executable, 0o755);
  // What the Worker starts OpenCode's adapter with: `PATH`, `TMPDIR` and `LANG` of its own, a
  // provider key, no home, and what names the attachment, with its host's own home and `PATH`
  // for mascc.
  vi.stubEnv("HOME", undefined);
  for (const [name, value] of Object.entries({
    [MASCC_VARIABLES.executable]: executable,
    [MASCC_VARIABLES.repository]: directory,
    [MASCC_VARIABLES.workspace]: "ws-0123456789abcdef",
    [MASCC_VARIABLES.agent]: "builder",
    [MASCC_VARIABLES.task]: "builder/work/abc",
    [MASCC_VARIABLES.home]: home,
    [MASCC_VARIABLES.path]: process.env["PATH"] ?? "/usr/bin:/bin",
  }))
    vi.stubEnv(name, value);
  expect(process.env["HOME"]).toBeUndefined();

  // As the adapter reports a turn: its start, then each tool call OpenCode reports as ended.
  const mascc = masccFromEnvironment(process.env);
  if (!mascc) throw new Error("the checkout is attached");
  const lines: string[] = [];
  const recorder = genericRecorder(mascc, "OpenCode", {}, (line) => void lines.push(line));
  const reported = { session: masccSession(mascc), cwd: directory };
  expect(await recorder.event({ event: "start", ...reported })).toBe(
    "[mascc] held for this Session",
  );
  const observer = openCodeObserver(recorder, reported);
  observer.line(tool("call_1", "read", { filePath: "src/a.rs" }));
  observer.line(step("tool-calls"));
  await observer.settled();
  recorder.finish();
  // Every call reached mascc and none failed.
  expect(lines).toHaveLength(1);
  expect(lines[0]).toMatch(/^mascc hooks: calls=3 failed=0 /);
  expect(
    (await readFile(log, "utf8"))
      .trim()
      .split("\n")
      .map((line) => (JSON.parse(line) as { event: string }).event),
  ).toEqual(["start", "post", "batch"]);
});
