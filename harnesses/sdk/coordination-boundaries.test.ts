import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { expect, it } from "vitest";
import type { harnessClient } from "./src/rust-harness/client.js";
import { registerCoordinationTools } from "./src/rust-harness/coordination.js";
import { startCoordinationHttp } from "./src/rust-harness/coordination-http.js";
import {
  type HarnessAttempt,
  HarnessAttemptSchema,
  RunState,
  TagMessageOrigin,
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
  coordination: Partial<NonNullable<HarnessAttempt["coordination"]>>,
  extra: Record<string, unknown> = {},
  callBudgetMs?: number,
  conflictWarnings = false,
  sessionId = "session",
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
          sourceRunId: "run",
          projectId: input.recipientProjectId,
          text: input.text,
          origin: TagMessageOrigin.DIRECT,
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
      run: { runId: "run", tagId: "lead", sessionId } as HarnessAttempt["run"],
      mayAskProjectQuestion: coordination.mayAskProjectQuestion ?? false,
      coordination: coordination as HarnessAttempt["coordination"],
    },
    {
      runId: "run",
      tagId: "lead",
      attemptId: "attempt",
      secrets: [],
      signal: new AbortController().signal,
      active: () => true,
    },
    { questionOperationPrefix: "test", callBudgetMs, conflictWarnings },
  );
  return { tools: result.tools, registered, requests, waiting: result.waitingApprovalIds };
}

const call = (handler: Handler | undefined, input: Record<string, unknown>) =>
  handler?.(input, { signal: new AbortController().signal });

it("lets a duty event ask an operator without offering Project reporting", () => {
  const duty = register({ mayAskProjectQuestion: true }, {}, undefined, false, "trigger/duty/lead");
  expect(duty.tools).toContain("ask");
  expect(duty.tools).not.toContain("report_project");
});

it("gives a Project's Session ask_tag and no tool that reaches another Tag", async () => {
  const project = register({
    mayAskProjectQuestion: true,
    mayStartWorkSession: true,
    mayContinueWorkSession: true,
    mayAskTag: true,
  });
  expect(project.tools).toEqual(
    expect.arrayContaining(["ask", "ask_tag", "start_session", "continue_session"]),
  );
  for (const tool of ["send_message", "read_mailbox", "post", "read_workstream"])
    expect(project.tools).not.toContain(tool);
  // A Work Session always runs on its parent's Tag: start_session takes no Tag.
  const start = project.registered.get("start_session")?.spec.inputSchema as {
    shape: Record<string, unknown>;
  };
  expect(Object.keys(start.shape)).not.toContain("tag");

  const asked = await call(project.registered.get("ask_tag")?.handler, {
    text: "Have a Tag review commit abc",
  });
  expect(asked?.isError).toBeUndefined();
  expect(JSON.parse(asked?.content[0]?.text ?? "{}")).toMatchObject({
    status: "asked",
    messageId: "ask-1",
  });
  expect(project.requests).toEqual([
    {
      method: "askTag",
      input: expect.objectContaining({ text: "Have a Tag review commit abc" }),
    },
  ]);
});

it("lets the inbox Session reach other Tags and answer its Projects", async () => {
  const inbox = register({ maySendTagMessage: true, mayReadMailbox: true, mayUseWorkstream: true });
  expect(inbox.tools).toEqual(
    expect.arrayContaining(["send_message", "read_mailbox", "post", "read_workstream"]),
  );
  expect(inbox.tools).not.toContain("ask_tag");
  const send = inbox.registered.get("send_message")?.handler;
  const answered = await call(send, { project: "goal", text: "Reviewed: approved." });
  expect(JSON.parse(answered?.content[0]?.text ?? "{}")).toMatchObject({
    status: "answered",
    messageId: "answer-1",
  });
  expect(inbox.requests).toEqual([
    {
      method: "sendMessage",
      input: expect.objectContaining({
        recipientProjectId: "goal",
        text: "Reviewed: approved.",
      }),
    },
  ]);
  for (const replyTo of ["q1", "q2", "q1"]) {
    await call(send, { project: "goal", text: "Same answer.", replyTo });
  }
  const replies = inbox.requests.slice(1).map(({ input }) => input);
  expect(replies.map((input) => input.replyTo)).toEqual(["q1", "q2", "q1"]);
  expect(replies[0]).toEqual(replies[2]);
  expect(replies[0]?.operationId).not.toEqual(replies[1]?.operationId);
  // An answer names one recipient and carries no review.
  for (const input of [
    { project: "goal", to: "other", text: "Both." },
    { project: "goal", text: "Answer.", review: { commit: "ab".repeat(20) } },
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

it("offers message_session only to a turn a conflict names a Session to, or that mascc warns", async () => {
  // No conflict and no mascc: no tool, for a Work Session's turn or any other.
  for (const capabilities of [
    {},
    { mayAskWorkSessionQuestion: true, mayReadOwnSession: true },
    { maySendTagMessage: true, mayReadMailbox: true },
    { mayAskTag: true, mayStartWorkSession: true },
  ])
    expect(register(capabilities).tools).not.toContain("message_session");
  const sent: Record<string, unknown>[] = [];
  const mailbox = {
    async messageSession(input: Record<string, unknown>) {
      sent.push(input);
      if (input.session === "helper/work/closed")
        throw new ConnectError(
          "Session helper/work/closed takes no message: its Work Session is closed",
          Code.FailedPrecondition,
        );
      if (input.session === "guarded/work/x")
        return {
          messageId: "",
          runId: "",
          duplicate: false,
          approval: {
            approvalId: "approval-1",
            action: "mailbox:send",
            resource: "guarded",
            state: 1,
            runId: "run",
            attemptId: "attempt",
            tagId: "lead",
          },
        };
      return { messageId: "message-1", runId: "turn-1", duplicate: false };
    },
  };
  // A Work Session's turn that a recorded conflict gives one address: it gets the tool, and
  // still none that reaches a Tag.
  const work = register({ mayMessageSession: true, mayAskWorkSessionQuestion: true }, { mailbox });
  expect(work.tools).toContain("message_session");
  for (const tool of ["send_message", "read_mailbox", "post", "ask_tag"])
    expect(work.tools).not.toContain(tool);
  // A turn whose adapter passes mascc's warnings has it before any conflict is recorded.
  expect(register({}, { mailbox }, undefined, true).tools).toContain("message_session");

  // The tool says what it is for: something the other Session needs, never an acknowledgement.
  const spec = work.registered.get("message_session")?.spec as { description?: string } | undefined;
  const described = spec?.description;
  expect(described).toContain("a question, a decision, or a fact that Session needs");
  expect(described).toContain("Do not use it to acknowledge or agree");
  const message = work.registered.get("message_session")?.handler;
  const delivered = await call(message, {
    session: "helper/work/0c0f2c61-55b5-4b53-9f0e-5a0d6d9c0a11",
    text: "  I am changing charge() in src/billing.rs; keep its signature.  ",
  });
  expect(delivered?.isError).toBeUndefined();
  expect(JSON.parse(delivered?.content[0]?.text ?? "{}")).toMatchObject({
    status: "sent",
    messageId: "message-1",
    runId: "turn-1",
  });
  expect(JSON.parse(delivered?.content[0]?.text ?? "{}").next).toContain(
    "It answers only if it has something this Session needs",
  );
  expect(sent).toEqual([
    {
      operationId: expect.stringMatching(/^claude-session:[0-9a-f]{64}$/),
      session: "helper/work/0c0f2c61-55b5-4b53-9f0e-5a0d6d9c0a11",
      text: "I am changing charge() in src/billing.rs; keep its signature.",
    },
  ]);
  // The Control Plane's refusal reaches the model with its reason.
  const refused = await call(message, { session: "helper/work/closed", text: "Hello" });
  expect(refused?.isError).toBe(true);
  expect(refused?.content[0]?.text).toBe(
    "message_session was refused: Session helper/work/closed takes no message: its Work Session is closed",
  );
  // A session that is no TAG/SESSION never leaves the adapter.
  for (const session of ["helper", "/work/x", "helper/", "helper/work\nx", ""])
    expect((await call(message, { session, text: "Hello" }))?.isError).toBe(true);
  expect((await call(message, { session: "helper/work/x", text: "  " }))?.isError).toBe(true);
  expect(sent).toHaveLength(2);
  // A sender whose Tag needs approval for Mailbox sends waits for the decision.
  const pending = await call(message, { session: "guarded/work/x", text: "Hello" });
  expect(JSON.parse(pending?.content[0]?.text ?? "{}")).toMatchObject({
    status: "pending",
    approvalId: "approval-1",
  });
  expect(await work.waiting()).toEqual(["approval-1"]);
});

it("gives Cursor and OpenCode message_session through the loopback server they share", async () => {
  const bridge = { options: () => ({ timeoutMs: 5000 }) } as unknown as ReturnType<
    typeof harnessClient
  >;
  const scope = {
    runId: "run",
    tagId: "lead",
    attemptId: "attempt",
    secrets: [],
    signal: new AbortController().signal,
    active: () => true,
  };
  const run = (coordination: Record<string, boolean>) =>
    create(HarnessAttemptSchema, {
      run: { runId: "run", tagId: "lead", sessionId: "work/1" },
      attemptId: "attempt",
      coordination,
    });
  // A Work Session's turn a conflict gives one address, on either harness's prefix.
  for (const prefix of ["cursor", "opencode"]) {
    const granted = await startCoordinationHttp(
      bridge,
      run({ mayMessageSession: true, mayAskWorkSessionQuestion: true }),
      scope,
      prefix,
    );
    try {
      expect(granted.server?.toolNames).toContain("message_session");
      expect(granted.server?.toolNames).not.toContain("send_message");
    } finally {
      await granted.close();
    }
    const plain = await startCoordinationHttp(
      bridge,
      run({ mayAskWorkSessionQuestion: true }),
      scope,
      prefix,
    );
    try {
      expect(plain.server?.toolNames).not.toContain("message_session");
    } finally {
      await plain.close();
    }
  }
});

const workSession = {
  workSessionId: "work/1ed2c531-904a-419e-b7af-332f10537ba2",
  title: "Build it",
  starterRunId: "run",
  parentTagId: "lead",
  parentSessionId: "session",
  tagId: "lead",
  latestRunId: "child-run",
  latestRunState: RunState.QUEUED,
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
    runId: "child-run",
  });
  // Every try, in both calls, sent one operation ID, so the server returns the first result.
  expect(new Set(operations).size).toBe(1);
  // A different request is a different operation.
  reachable = true;
  await call(start, { title: "Other", instruction: "Build the thing" });
  expect(new Set(operations).size).toBe(2);
});

it("scopes delegation to admitted turns and reuses the operation for a retry", async () => {
  expect(register({ maySendTagMessage: true }).tools).not.toContain("delegate_project");
  const requests: Record<string, unknown>[] = [];
  const turn = register(
    { mayDelegateProject: true },
    {
      mailbox: {
        async delegateProject(input: Record<string, unknown>) {
          requests.push(input);
          return {
            ...input,
            delegationId: "proposal-1",
            state: "proposed",
            reason: "",
            childProjectId: "",
          };
        },
      },
    },
  );
  const handler = turn.registered.get("delegate_project")?.handler;
  const args = { project: "sales", to: "finance", statement: "Compare costs", budgetMinor: 50 };
  expect((await call(handler, { ...args, approve: true }))?.isError).toBe(true);
  expect((await call(handler, { ...args, budgetMinor: 0 }))?.isError).toBe(true);
  for (let i = 0; i < 2; i++) {
    const result = await call(handler, args);
    expect(JSON.parse(result?.content[0]?.text ?? "{}")).toMatchObject({ state: "proposed" });
  }
  expect(requests).toHaveLength(2);
  expect(requests[0]).toEqual(requests[1]);
  expect(requests[0]).toMatchObject({ projectId: "sales", tagId: "finance", budgetMinor: 50n });
  await call(handler, { to: "finance", statement: "Compare costs", budgetMinor: 50 });
  expect(requests[2]).toMatchObject({ projectId: "" });
});
