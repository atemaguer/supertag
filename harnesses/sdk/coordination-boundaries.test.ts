import { Code, ConnectError } from "@connectrpc/connect";
import { expect, it } from "vitest";
import type { harnessClient } from "./src/rust-harness/client.js";
import { registerCoordinationTools } from "./src/rust-harness/coordination.js";
import {
  type HarnessRun,
  MessageKind,
  TagMessageOrigin,
  TaskState,
} from "./src/rust-harness/gen/supertag/runtime/v2/runtime_pb.js";

type Handler = (
  input: Record<string, unknown>,
  extra: { signal: AbortSignal },
) => Promise<{
  content: { text: string }[];
  isError?: boolean;
}>;

/** The tools a turn with these capabilities registers, and the requests its calls send. */
function register(
  coordination: Partial<NonNullable<HarnessRun["coordination"]>>,
  extra: Record<string, unknown> = {},
  callBudgetMs?: number,
) {
  const registered = new Map<string, { spec: { inputSchema: unknown }; handler: Handler }>();
  const requests: { method: string; input: Record<string, unknown> }[] = [];
  const server = {
    registerTool(name: string, spec: { inputSchema: unknown }, handler: Handler) {
      registered.set(name, { spec, handler });
    },
  };
  const mailbox = {
    async askTag(input: Record<string, unknown>) {
      requests.push({ method: "askTag", input });
      return { messageId: "ask-1", duplicate: false, wakeDeferred: "" };
    },
    async sendMessage(input: Record<string, unknown>) {
      requests.push({ method: "sendMessage", input });
      return {
        duplicate: false,
        wakeDeferred: "",
        message: {
          messageId: "answer-1",
          senderTagId: "lead",
          recipientTagId: "",
          sourceTaskId: "task",
          objectiveId: input.recipientObjectiveId,
          text: input.text,
          origin: TagMessageOrigin.DIRECT,
          kind: MessageKind.NOTE,
        },
      };
    },
  };
  const clients = {
    mailbox,
    options: () => ({ timeoutMs: 5000 }),
    ...extra,
  } as unknown as ReturnType<typeof harnessClient>;
  const result = registerCoordinationTools(
    server as never,
    clients,
    {
      task: { taskId: "task", tagId: "lead", sessionId: "session" } as HarnessRun["task"],
      mayAskObjectiveQuestion: coordination.mayAskObjectiveQuestion ?? false,
      coordination: coordination as HarnessRun["coordination"],
    },
    {
      taskId: "task",
      tagId: "lead",
      attemptId: "attempt",
      secrets: [],
      signal: new AbortController().signal,
      active: () => true,
    },
    { questionOperationPrefix: "test", callBudgetMs },
  );
  return { tools: result.tools, registered, requests };
}

const call = (handler: Handler | undefined, input: Record<string, unknown>) =>
  handler?.(input, { signal: new AbortController().signal });

it("gives an Objective's Session ask_tag and no tool that reaches another Tag", async () => {
  const objective = register({
    mayAskObjectiveQuestion: true,
    mayStartWorkSession: true,
    mayContinueWorkSession: true,
    mayAskTag: true,
  });
  expect(objective.tools).toEqual(
    expect.arrayContaining(["ask", "ask_tag", "start_session", "continue_session"]),
  );
  for (const tool of ["send_message", "read_mailbox", "post", "read_workstream"])
    expect(objective.tools).not.toContain(tool);
  // A Work Session always runs on its parent's Tag: start_session takes no Tag.
  const start = objective.registered.get("start_session")?.spec.inputSchema as {
    shape: Record<string, unknown>;
  };
  expect(Object.keys(start.shape)).not.toContain("tag");

  const asked = await call(objective.registered.get("ask_tag")?.handler, {
    text: "Have a Tag review commit abc",
  });
  expect(asked?.isError).toBeUndefined();
  expect(JSON.parse(asked?.content[0]?.text ?? "{}")).toMatchObject({
    status: "asked",
    messageId: "ask-1",
  });
  expect(objective.requests).toEqual([
    {
      method: "askTag",
      input: expect.objectContaining({ text: "Have a Tag review commit abc" }),
    },
  ]);
});

it("lets the inbox Session reach other Tags and answer its Objectives", async () => {
  const inbox = register({ maySendTagMessage: true, mayReadMailbox: true, mayUseWorkstream: true });
  expect(inbox.tools).toEqual(
    expect.arrayContaining(["send_message", "read_mailbox", "post", "read_workstream"]),
  );
  expect(inbox.tools).not.toContain("ask_tag");
  const send = inbox.registered.get("send_message")?.handler;
  const answered = await call(send, { objective: "goal", text: "Reviewed: approved." });
  expect(JSON.parse(answered?.content[0]?.text ?? "{}")).toMatchObject({
    status: "answered",
    messageId: "answer-1",
  });
  expect(inbox.requests).toEqual([
    {
      method: "sendMessage",
      input: expect.objectContaining({
        recipientObjectiveId: "goal",
        text: "Reviewed: approved.",
      }),
    },
  ]);
  // An answer names one recipient and carries no review.
  for (const input of [
    { objective: "goal", to: "other", text: "Both." },
    { objective: "goal", text: "Answer.", review: { commit: "ab".repeat(20) } },
  ])
    expect((await call(send, input))?.isError).toBe(true);
});

it("keeps a person conversation's reach to other Tags", () => {
  const conversation = register({
    maySendTagMessage: true,
    mayReadMailbox: true,
    mayStartWorkSession: true,
  });
  expect(conversation.tools).toEqual(expect.arrayContaining(["send_message", "read_mailbox"]));
  expect(conversation.tools).not.toContain("ask_tag");
});

const workSession = {
  workSessionId: "work/1ed2c531-904a-419e-b7af-332f10537ba2",
  title: "Build it",
  starterTaskId: "task",
  parentTagId: "lead",
  parentSessionId: "session",
  tagId: "lead",
  latestTaskId: "child-task",
  latestTaskState: TaskState.QUEUED,
  createdOrder: 1n,
};

it("passes the server's refusal through to the model", async () => {
  const refusals = [
    new ConnectError("the Tag has 3 of 3 Work Sessions open", Code.ResourceExhausted),
    new ConnectError("this turn may not start Work Sessions", Code.PermissionDenied),
  ];
  const { registered } = register(
    { mayStartWorkSession: true, mayContinueWorkSession: true },
    {
      workSessions: {
        async start() {
          throw refusals.shift();
        },
        async continue() {
          throw new ConnectError("no question waiting", Code.FailedPrecondition);
        },
      },
    },
  );
  const start = registered.get("start_session")?.handler;
  const text = async (handler: Handler | undefined, input: Record<string, unknown>) => {
    const result = await call(handler, input);
    expect(result?.isError).toBe(true);
    return result?.content[0]?.text;
  };
  const args = { title: "Build it", instruction: "Build the thing" };
  expect(await text(start, args)).toBe(
    "start_session was refused: the Tag has 3 of 3 Work Sessions open",
  );
  expect(await text(start, args)).toBe(
    "start_session was refused: this turn may not start Work Sessions",
  );
  expect(
    await text(registered.get("continue_session")?.handler, {
      sessionId: workSession.workSessionId,
      message: "Go on",
    }),
  ).toBe("continue_session was refused: no question waiting");
});

it("retries a call whose outcome is unknown with the same operation ID", async () => {
  const operations: string[] = [];
  let created = false;
  let reachable = false;
  const { registered } = register(
    { mayStartWorkSession: true },
    {
      workSessions: {
        async start({ operationId }: { operationId: string }) {
          operations.push(operationId);
          // The first try creates the Work Session, but its answer is lost; the Worker Host then
          // stays unreachable past the tool call's budget.
          if (!created) {
            created = true;
            throw new ConnectError("Timeout expired", Code.Canceled);
          }
          if (!reachable) throw new ConnectError("unreachable", Code.Unavailable);
          return workSession;
        },
      },
    },
    300,
  );
  const start = registered.get("start_session")?.handler;
  const args = { title: "Build it", instruction: "Build the thing" };
  const unknown = await call(start, args);
  expect(unknown?.isError).toBe(true);
  expect(unknown?.content[0]?.text).toContain(
    "Call start_session again with the same title, instruction and harness",
  );
  expect(operations.length).toBeGreaterThan(1);
  reachable = true;
  const accepted = await call(start, args);
  expect(accepted?.isError).toBeUndefined();
  expect(JSON.parse(accepted?.content[0]?.text ?? "{}")).toEqual({
    status: "accepted",
    workSessionId: workSession.workSessionId,
    taskId: "child-task",
  });
  // Every try, in both calls, sent one operation ID, so the server returns the first result.
  expect(new Set(operations).size).toBe(1);
  // A different request is a different operation.
  reachable = true;
  await call(start, { title: "Other", instruction: "Build the thing" });
  expect(new Set(operations).size).toBe(2);
});
