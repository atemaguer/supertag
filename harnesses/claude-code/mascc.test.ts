import { chmod, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { HookInput, HookJSONOutput } from "@anthropic-ai/claude-agent-sdk";
import { afterEach, expect, it, vi } from "vitest";
import { nativeEnvironment } from "./src/rust-adapter/environment.js";
import {
  attemptHooks,
  MASCC_OBSERVED_EVENTS,
  MASCC_VARIABLES,
  type Mascc,
  masccCallLine,
  masccFromEnvironment,
  masccHook,
  masccObservers,
  masccRecorder,
  masccSummaryLine,
  observedPermissionHook,
} from "./src/rust-adapter/mascc.js";

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

/** A stand-in mascc: appends its arguments, selected environment and stdin to a log, then runs
 * `body`. */
async function stub(body = "printf '%s' '{\"hookSpecificOutput\":{}}'") {
  const directory = await realpath(await mkdtemp(join(tmpdir(), "supertag-mascc-")));
  cleanups.push(() => rm(directory, { recursive: true, force: true }));
  const log = join(directory, "log");
  const executable = join(directory, "mascc");
  await writeFile(
    executable,
    `#!/bin/sh
{
  printf 'argv=%s\\n' "$*"
  printf 'cwd=%s\\n' "$PWD"
  env | grep -E '^(MASCC_|SUPERTAG_|PATH=|HOME=|SECRET=)' | sort
  printf 'stdin='
  cat
  printf '\\n'
} >> '${log}'
${body}
`,
  );
  await chmod(executable, 0o755);
  const mascc: Mascc = {
    executable,
    repository: directory,
    workspace: "ws-0123456789abcdef",
    agent: "builder",
    task: "builder/work/abc",
  };
  const logged = async () => readFile(log, "utf8").catch(() => "");
  return { mascc, logged, directory };
}

const input = (event = "PreToolUse") =>
  ({
    hook_event_name: event,
    session_id: "native",
    cwd: "/checkout",
    transcript_path: "",
    tool_name: "Read",
    tool_input: { file_path: "/checkout/a.rs" },
    tool_use_id: "tool",
  }) as HookInput;
const rest = [undefined, { signal: new AbortController().signal }] as const;
const decision = (permissionDecision: "allow" | "deny"): HookJSONOutput => ({
  hookSpecificOutput: {
    hookEventName: "PreToolUse",
    permissionDecision,
    permissionDecisionReason: "because",
  },
});

it("runs mascc hook with the hook input and only the variables mascc needs", async () => {
  const { mascc, logged, directory } = await stub();
  // The Worker Host's own PATH and the operator's home, as the adapter has them.
  const result = await masccHook(mascc, input(), {
    environment: { PATH: "/usr/bin:/bin", HOME: "/home/operator", SECRET: "never" },
  });
  expect(result).toMatchObject({ answer: '{"hookSpecificOutput":{}}', exit: 0 });
  expect(await logged()).toBe(
    [
      "argv=hook --agent claude-code",
      `cwd=${directory}`,
      "HOME=/home/operator",
      "MASCC_AGENT=builder",
      "MASCC_HARNESS=claude-code",
      `MASCC_REPO=${directory}`,
      "MASCC_STRICT=1",
      "MASCC_TASK=builder/work/abc",
      "MASCC_WORKSPACE=ws-0123456789abcdef",
      "PATH=/usr/bin:/bin",
      `stdin=${JSON.stringify(input())}`,
      "",
    ].join("\n"),
  );
});

it("has no answer when mascc fails, prints nothing, is missing, or runs too long", async () => {
  const failing = await stub("printf 'half an answer'; exit 3");
  expect(await masccHook(failing.mascc, input())).toMatchObject({ exit: 3 });
  expect(await masccHook(failing.mascc, input())).not.toHaveProperty("answer");
  const silent = await stub("exit 0");
  expect(await masccHook(silent.mascc, input())).toEqual({ exit: 0, ms: expect.any(Number) });
  expect(await masccHook({ ...silent.mascc, executable: "/nonexistent/mascc" }, input())).toEqual({
    exit: "spawn error",
    ms: expect.any(Number),
  });
  // A payload that cannot be serialized is no reason to throw either.
  const cyclic: Record<string, unknown> = {};
  cyclic["self"] = cyclic;
  expect(await masccHook(silent.mascc, cyclic)).toMatchObject({ exit: "spawn error" });
  // A call that outlives its limit is killed with what it started, and waits for neither.
  const slow = await stub("sleep 30 & sleep 30; printf late");
  const timedOut = await masccHook(slow.mascc, input(), { timeoutMs: 200 });
  expect(timedOut.exit).toBe("timeout");
  expect(timedOut.ms).toBeGreaterThanOrEqual(190);
  expect(timedOut.ms).toBeLessThan(5_000);
  // So is one whose Attempt stops.
  const controller = new AbortController();
  const stopped = masccHook(slow.mascc, input(), { signal: controller.signal });
  controller.abort();
  expect(await stopped).toMatchObject({ exit: "stopped" });
  expect(await masccHook(slow.mascc, input(), { signal: controller.signal })).toMatchObject({
    exit: "stopped",
  });
});

it("reports the turn's calls in one summary line, and its first failing calls each in one", async () => {
  const lines: string[] = [];
  const report = (line: string) => void lines.push(line);
  const answering = await stub("sleep 0.2; printf answer");
  const recorder = masccRecorder(answering.mascc, {}, report);
  expect(await recorder.ask(input("PostToolUse"))).toBe("answer");
  // What a successful call wrote to standard error is not reported, and it gets no line.
  const chatty = await stub("echo noise >&2; printf answer");
  const ask = (mascc: Mascc, event: string, call = {}) =>
    masccRecorder(mascc, call, report).ask(input(event));
  expect(await ask(chatty.mascc, "PostToolUse")).toBe("answer");
  expect(lines).toEqual([]);
  // A failing call gets a line: its event, exit code, duration, and the first line mascc wrote
  // to standard error, without control characters.
  const failing = await stub("exit 3");
  expect(await ask(failing.mascc, "PreToolUse")).toBeUndefined();
  const refusing = await stub(
    "printf '\\n\\033[31mno such workspace: ws-0123456789abcdef\\033[0m\\nmore\\n' >&2; exit 1",
  );
  expect(await ask(refusing.mascc, "PostToolBatch")).toBeUndefined();
  const slow = await stub("sleep 30");
  expect(await ask(slow.mascc, "SessionStart", { timeoutMs: 100 })).toBeUndefined();
  expect(
    await ask({ ...slow.mascc, executable: "/nonexistent/mascc" }, "UserPromptSubmit"),
  ).toBeUndefined();
  expect(lines).toHaveLength(4);
  expect(lines[0]).toMatch(/^mascc hook PreToolUse exit=3 \d+ms\n$/);
  expect(lines[1]).toMatch(
    /^mascc hook PostToolBatch exit=1 \d+ms: \[31mno such workspace: ws-0123456789abcdef\[0m\n$/,
  );
  expect(lines[2]).toMatch(/^mascc hook SessionStart exit=timeout \d+ms\n$/);
  expect(lines[3]).toMatch(/^mascc hook UserPromptSubmit exit=spawn error \d+ms\n$/);
  // The line holds nothing of the payload or the answer.
  expect(masccCallLine("Pre\nTool Use<script>", { exit: 0, ms: 1 })).toBe(
    "mascc hook PreToolUsescript exit=0 1ms\n",
  );

  // The summary: the duration is the call's own (the stub slept 200 ms), reported once.
  lines.length = 0;
  recorder.finish();
  recorder.finish();
  expect(lines).toHaveLength(1);
  const summary =
    /^mascc hooks: calls=1 failed=0 ms p50=(\d+) p95=(\d+) max=(\d+) \| PostToolUse n=1 p50=\d+ p95=\d+ max=\d+\n$/.exec(
      lines[0] ?? "",
    );
  expect(Number(summary?.[1])).toBeGreaterThanOrEqual(190);
  expect(summary?.[1]).toBe(summary?.[3]);
  // A turn that never called mascc reports nothing.
  masccRecorder(answering.mascc, {}, report).finish();
  expect(lines).toHaveLength(1);

  // Only a turn's first five failing calls get a line; the summary counts them all.
  lines.length = 0;
  const flaky = masccRecorder(failing.mascc, {}, report);
  for (let call = 0; call < 7; call++) await flaky.ask(input("PreToolUse"));
  flaky.finish();
  expect(lines).toHaveLength(6);
  expect(lines[5]).toMatch(
    /^mascc hooks: calls=7 failed=7 \(exit 3 x7\) ms p50=\d+ p95=\d+ max=\d+ \| PreToolUse n=7 /,
  );
  expect(
    masccSummaryLine([
      { event: "PreToolUse", exit: 0, ms: 10 },
      { event: "PreToolUse", exit: 1, ms: 30 },
      { event: "PostToolUse", exit: "timeout", ms: 10000 },
      { event: "PreToolUse", exit: 0, ms: 20 },
    ]),
  ).toBe(
    "mascc hooks: calls=4 failed=2 (exit 1 x1, timeout x1) ms p50=20 p95=10000 max=10000 | PreToolUse n=3 p50=20 p95=30 max=30 | PostToolUse n=1 p50=10000 p95=10000 max=10000\n",
  );
  // A report that fails changes nothing.
  const broken = masccRecorder(failing.mascc, {}, () => {
    throw new Error("standard error is closed");
  });
  expect(await broken.ask(input())).toBeUndefined();
  broken.finish();
});

it("observes only the events the Agent SDK in use has", async () => {
  const ask = vi.fn(async () => undefined);
  // An SDK older than PostToolBatch: capture works on the rest.
  const older = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SessionStart",
    "UserPromptSubmit",
  ];
  expect(Object.keys(masccObservers(ask, older)).sort()).toEqual(
    ["PostToolUse", "PostToolUseFailure", "SessionStart", "UserPromptSubmit"].sort(),
  );
  // The pinned SDK has it.
  expect(Object.keys(masccObservers(ask))).toContain("PostToolBatch");
});

it("never tells mascc of a call the permission hook did not allow", async () => {
  const ask = vi.fn(async () => '{"hookSpecificOutput":{"permissionDecision":"allow"}}');
  const denied = decision("deny");
  expect(await observedPermissionHook(async () => denied, ask)(input(), ...rest)).toBe(denied);
  // The permission hook's answer to an event that is no tool call is no allow either.
  expect(await observedPermissionHook(async () => ({}), ask)(input(), ...rest)).toEqual({});
  expect(ask).not.toHaveBeenCalled();
});

it("tells mascc once of an allowed call and returns the permission hook's answer alone", async () => {
  const allowed = decision("allow");
  const ask = vi.fn(async () =>
    JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "deny",
        additionalContext: "another Tag changed this file",
      },
    }),
  );
  const hook = observedPermissionHook(async () => allowed, ask);
  expect(await hook(input(), ...rest)).toBe(allowed);
  expect(ask).toHaveBeenCalledTimes(1);
  expect(ask).toHaveBeenCalledWith(input());
  // mascc failing changes nothing.
  const broken = vi.fn(async () => {
    throw new Error("mascc broke");
  });
  expect(await observedPermissionHook(async () => allowed, broken)(input(), ...rest)).toBe(allowed);
});

it("observes the events around tool calls, never Stop or SessionEnd, and returns nothing", async () => {
  const ask = vi.fn(async (_: HookInput): Promise<string | undefined> => {
    throw new Error("mascc broke");
  });
  const observers = masccObservers(ask);
  expect(Object.keys(observers).sort()).toEqual([...MASCC_OBSERVED_EVENTS].sort());
  expect(Object.keys(observers)).not.toContain("PreToolUse");
  expect(Object.keys(observers)).not.toContain("Stop");
  expect(Object.keys(observers)).not.toContain("SessionEnd");
  for (const event of MASCC_OBSERVED_EVENTS) {
    const hooks = observers[event]?.flatMap((matcher) => matcher.hooks) ?? [];
    expect(hooks).toHaveLength(1);
    expect(await hooks[0]?.(input(event), ...rest)).toEqual({});
  }
  expect(ask.mock.calls.map(([seen]) => seen.hook_event_name)).toEqual([...MASCC_OBSERVED_EVENTS]);
});

it("registers the permission hook alone when the checkout is not attached", async () => {
  const permission = async () => decision("allow");
  expect(attemptHooks(permission, undefined)).toEqual({ PreToolUse: [{ hooks: [permission] }] });
  const ask = vi.fn(async () => undefined);
  const attached = attemptHooks(permission, ask);
  expect(Object.keys(attached).sort()).toEqual(["PreToolUse", ...MASCC_OBSERVED_EVENTS].sort());
  expect(attached.PreToolUse).toHaveLength(1);
  expect(attached.PreToolUse?.[0]?.hooks).toHaveLength(1);
  await attached.PreToolUse?.[0]?.hooks[0]?.(input(), ...rest);
  expect(ask).toHaveBeenCalledTimes(1);
});

it("is attached only when the Worker named the executable, repository, workspace and Session", async () => {
  const complete = {
    [MASCC_VARIABLES.executable]: "/opt/mascc",
    [MASCC_VARIABLES.repository]: "/repo",
    [MASCC_VARIABLES.workspace]: "ws-1",
    [MASCC_VARIABLES.agent]: "builder",
    [MASCC_VARIABLES.task]: "builder/work/abc",
  };
  // The names the Worker sets (`MasccAttachment::adapter_environment`).
  expect(Object.keys(complete)).toEqual([
    "SUPERTAG_MASCC",
    "SUPERTAG_MASCC_REPO",
    "SUPERTAG_MASCC_WORKSPACE",
    "SUPERTAG_MASCC_AGENT",
    "SUPERTAG_MASCC_TASK",
  ]);
  expect(masccFromEnvironment(complete)).toEqual({
    executable: "/opt/mascc",
    repository: "/repo",
    workspace: "ws-1",
    agent: "builder",
    task: "builder/work/abc",
  });
  expect(masccFromEnvironment({})).toBeUndefined();
  expect(
    masccFromEnvironment({ ...complete, [MASCC_VARIABLES.executable]: "mascc" }),
  ).toBeUndefined();
  expect(masccFromEnvironment({ ...complete, [MASCC_VARIABLES.workspace]: "" })).toBeUndefined();
});

it("keeps the attachment out of Claude Code's own environment", async () => {
  const state = await realpath(await mkdtemp(join(tmpdir(), "supertag-mascc-state-")));
  cleanups.push(() => rm(state, { recursive: true, force: true }));
  await chmod(state, 0o700);
  const { env } = await nativeEnvironment({
    SUPERTAG_ADAPTER_STATE_DIRECTORY: state,
    SUPERTAG_WORKSPACE_DIRECTORY: state,
    ANTHROPIC_API_KEY: "key",
    ...Object.fromEntries(Object.values(MASCC_VARIABLES).map((name) => [name, "/set"])),
  });
  expect(Object.keys(env).filter((name) => name.includes("MASCC"))).toEqual([]);
});
