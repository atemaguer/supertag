import { createHash } from "node:crypto";
import { mkdtemp, realpath, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { create } from "@bufbuild/protobuf";
import {
  type CheckHarnessToolRequest,
  CheckHarnessToolResponseSchema,
  HarnessToolDecision,
} from "@supertag/worker-sdk/internal/rust-harness";
import { afterEach, expect, it } from "vitest";
import { nativeToolCheck, permissionHook, type ToolCheck } from "./src/rust-adapter/adapter.js";

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

async function workspace(): Promise<string> {
  const directory = await realpath(await mkdtemp(join(tmpdir(), "supertag-claude-check-")));
  cleanups.push(() => rm(directory, { recursive: true, force: true }));
  return directory;
}

function call(cwd: string, tool: string, input: unknown, agentId?: string) {
  return {
    hook_event_name: "PreToolUse" as const,
    session_id: "session",
    cwd,
    transcript_path: "",
    tool_name: tool,
    tool_input: input,
    tool_use_id: "tool",
    ...(agentId ? { agent_id: agentId, agent_type: "general-purpose" } : {}),
  };
}

function ordered() {
  let sequence = 0n;
  return <T>(work: (next: bigint) => Promise<T>) => work(++sequence);
}

it("returns the Worker's refusal as the policy error the model reads", async () => {
  const cwd = await workspace();
  const asked: Parameters<ToolCheck>[0][] = [];
  const check: ToolCheck = async (request) => {
    asked.push(request);
    return "denied by SuperTag policy: the Task's permissions do not allow commands:execute";
  };
  const hook = permissionHook(
    ["Bash"],
    cwd,
    new AbortController().signal,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    check,
  );
  const result = await hook(call(cwd, "Bash", { command: "rm -rf build" }), "tool", {
    signal: new AbortController().signal,
  });
  expect(result).toEqual({
    hookSpecificOutput: {
      hookEventName: "PreToolUse",
      permissionDecision: "deny",
      permissionDecisionReason:
        "denied by SuperTag policy: the Task's permissions do not allow commands:execute",
    },
  });
  expect(asked).toEqual([
    { tool: "Bash", action: "commands:execute", input: { command: "rm -rf build" } },
  ]);
});

it("records a subagent call the hook refused, and allows what the Worker allows", async () => {
  const cwd = await workspace();
  const asked: Parameters<ToolCheck>[0][] = [];
  const hook = permissionHook(
    ["Read"],
    cwd,
    new AbortController().signal,
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    async (request) => {
      asked.push(request);
      return undefined;
    },
  );
  const options = { signal: new AbortController().signal };
  const read = await hook(call(cwd, "Read", { file_path: join(cwd, "a.txt") }), "tool", options);
  expect(read).toMatchObject({ hookSpecificOutput: { permissionDecision: "allow" } });
  const subagent = await hook(
    call(cwd, "Read", { file_path: join(cwd, "a.txt") }, "agent-1"),
    "tool",
    options,
  );
  expect(subagent).toMatchObject({ hookSpecificOutput: { permissionDecision: "deny" } });
  expect(asked[1]).toMatchObject({
    tool: "Read",
    action: "files:read",
    refusal: "Outside the accepted Task permissions or allowed paths",
  });
});

it("sends each check with a redacted subject, an arguments digest, and the next sequence", async () => {
  const sent: Partial<CheckHarnessToolRequest>[] = [];
  const decisions = [
    create(CheckHarnessToolResponseSchema, { decision: HarnessToolDecision.ALLOW }),
    create(CheckHarnessToolResponseSchema, {
      decision: HarnessToolDecision.DENY,
      reason: "the Attempt's authority ended (halted)",
    }),
    create(CheckHarnessToolResponseSchema, {
      decision: HarnessToolDecision.PENDING,
      reason: "approval pending, request 3f1c",
      approvalId: "3f1c",
    }),
  ];
  const check = nativeToolCheck(
    {
      checkTool: async (request: Partial<CheckHarnessToolRequest>) => {
        sent.push(request);
        const next = decisions.shift();
        if (!next) throw new Error("unexpected check");
        return next;
      },
    } as never,
    ordered(),
    ["sk-live-secret"],
  );
  const input = { command: "curl -H 'Authorization: Bearer sk-live-secret' example.com" };
  expect(await check({ tool: "Bash", action: "commands:execute", input })).toBeUndefined();
  expect(await check({ tool: "Bash", action: "commands:execute", input })).toBe(
    "denied by SuperTag policy: the Attempt's authority ended (halted)",
  );
  expect(await check({ tool: "Bash", action: "commands:execute", input })).toMatch(
    /^denied by SuperTag policy: approval pending, request 3f1c\. The call was not made\./,
  );
  expect(sent.map((request) => request.eventSequence)).toEqual([1n, 2n, 3n]);
  expect(sent[0]?.subject).not.toContain("sk-live-secret");
  expect(sent[0]?.subject).toContain("curl");
  expect(sent[0]?.argumentsSha256).toBe(
    createHash("sha256").update(JSON.stringify(input)).digest("hex"),
  );
});

it("denies the call when the Worker can't be asked", async () => {
  const failures: unknown[] = [];
  const check = nativeToolCheck(
    {
      checkTool: async () => {
        throw new Error("permission denied");
      },
    } as never,
    ordered(),
    [],
    (error) => failures.push(error),
  );
  expect(await check({ tool: "Write", action: "files:write", input: { file_path: "a.txt" } })).toBe(
    "denied by SuperTag policy: the Worker could not check the call",
  );
  expect(failures).toHaveLength(1);
});
