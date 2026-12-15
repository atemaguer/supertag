import { expect, it, vi } from "vitest";
import {
  ApprovalScope,
  ApprovalState,
  LiveInputState,
  RunState,
  WorkSessionCloseReason,
} from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import { canContinueWorkSession, guidanceReceipt } from "../model/coordination";
import {
  cancelRun,
  closeWorkSession,
  continueWorkSession,
  decideApproval,
  getWorkSession,
  steerRun,
  workSession,
} from "./coordination";
import type { GatewayClient } from "./sdk";

const work = {
  tagId: "sales",
  parentTagId: "sales",
  parentSessionId: "conversation/a",
  workSessionId: "work/q",
  latestRunState: RunState.SUCCEEDED,
  question: { text: "Which region?" },
};

it("retries the same operation on the running Run and checks the live receipt", async () => {
  const offered = { inputId: "i", state: LiveInputState.PENDING, followerRunId: "queued" };
  const queueInput = vi.fn().mockRejectedValueOnce(new Error()).mockResolvedValue(offered);
  const getInput = vi.fn().mockResolvedValue({ ...offered, state: LiveInputState.ACCEPTED });
  const client = { liveInputs: { queueInput, getInput } } as unknown as GatewayClient;
  const send = () => steerRun(client, "running", "Use Q3", "op");
  await expect(send()).rejects.toBeDefined();
  expect(guidanceReceipt(await send())).toContain("accepted");
  expect(queueInput.mock.calls.map(([request]) => request)).toEqual(
    Array(2).fill({ runId: "running", text: "Use Q3", operationId: "op" }),
  );
  expect(getInput).toHaveBeenCalledExactlyOnceWith({ inputId: "i" }, expect.anything());
});

it("distinguishes queued, unconfirmed and failed delivery", async () => {
  const queueInput = vi
    .fn()
    .mockResolvedValue({ state: LiveInputState.REJECTED, followerRunId: "next" });
  const getRun = vi
    .fn()
    .mockResolvedValueOnce({ runId: "next", state: RunState.QUEUED })
    .mockResolvedValueOnce({ runId: "next", state: RunState.CANCELLED })
    .mockRejectedValueOnce(new Error("revoked"));
  const client = { liveInputs: { queueInput }, operator: { getRun } } as unknown as GatewayClient;
  expect(guidanceReceipt(await steerRun(client, "running", "Use Q3", "op"))).toContain(
    "queued for follow-up Run next",
  );
  expect(guidanceReceipt(await steerRun(client, "running", "Use Q3", "op"))).toContain("cancelled");
  expect(guidanceReceipt(await steerRun(client, "running", "Use Q3", "op"))).toContain("unknown");
  expect(getRun).toHaveBeenCalledWith({ runId: "next" }, expect.anything());
  expect(guidanceReceipt({ state: "pending" })).toContain("pending");
  expect(guidanceReceipt({ state: "failed" })).toContain("failed");
  expect(guidanceReceipt({ state: "unknown" })).toContain("uncertain");
});

it("cancels only the specified Run and requires an explicit discard to skip landing", async () => {
  const cancel = vi.fn().mockResolvedValue({ runId: "running", state: RunState.CANCELLED });
  const close = vi.fn(async ({ discard }) => ({
    ...work,
    closedAtMs: 1n,
    closeReason: discard ? WorkSessionCloseReason.DISCARDED : WorkSessionCloseReason.OPERATOR,
  }));
  const client = {
    operator: { cancelRun: cancel },
    workSessions: { close },
  } as unknown as GatewayClient;
  await cancelRun(client, "running");
  expect(cancel).toHaveBeenCalledWith({ runId: "running" }, expect.anything());
  expect(close).not.toHaveBeenCalled();
  expect((await closeWorkSession(client, "work/q", false)).closeReason).toBe("by an operator");
  expect((await closeWorkSession(client, "work/q", true)).closeReason).toBe("discarded");
  expect(close.mock.calls.map(([request]) => request)).toEqual([
    { workSessionId: "work/q", discard: false, deliveryPulled: false },
    { workSessionId: "work/q", discard: true, deliveryPulled: false },
  ]);
});

it("only asks the originating conversation for a relay and never grants permission by text", async () => {
  const get = vi.fn().mockResolvedValue(work);
  const sendMessage = vi
    .fn()
    .mockResolvedValue({ run: { runId: "parent", sessionId: "conversation/a" } });
  const listConversations = vi
    .fn()
    .mockResolvedValue({ conversations: [{ tagId: "sales", sessionId: "conversation/a" }] });
  const decide = vi.fn();
  const client = {
    workSessions: { get },
    conversations: { sendMessage, listConversations },
    inbox: { decideApproval: decide },
  } as unknown as GatewayClient;
  const send = () => continueWorkSession(client, "work/q", "Approve West", "op");
  await expect(send()).resolves.toEqual({ runId: "parent" });
  expect(sendMessage).toHaveBeenCalledWith(
    {
      operationId: "op",
      tagId: "sales",
      text: expect.stringMatching(/continue_session.*work\/q.*\n\nApprove West/),
    },
    expect.anything(),
  );
  expect(decide).not.toHaveBeenCalled();
  listConversations.mockResolvedValue({
    conversations: [{ tagId: "sales", sessionId: "conversation/b" }],
  });
  await expect(send()).rejects.toMatch(/original conversation/);
  get.mockResolvedValue({ ...work, closedAtMs: 2n, closeReason: WorkSessionCloseReason.OPERATOR });
  await expect(send()).rejects.toMatch(/cannot continue/);
  expect(sendMessage).toHaveBeenCalledTimes(1);
  expect(
    canContinueWorkSession(workSession({ ...work, parentSessionId: "inbox:sales" } as never)),
  ).toBe(false);
});

it("addresses the Project owner only when its Session matches the parent", async () => {
  const get = vi.fn().mockResolvedValue({ ...work, projectId: "p", parentSessionId: "s" });
  const getProject = vi
    .fn()
    .mockResolvedValue({ projectId: "p", ownerTagId: "sales", sessionId: "s" });
  const submitRun = vi.fn().mockResolvedValue({ runId: "owner" });
  const client = {
    workSessions: { get },
    projects: { getProject },
    operator: { submitRun },
  } as unknown as GatewayClient;
  const send = () => continueWorkSession(client, "work/q", "West", "op");
  await expect(send()).resolves.toEqual({ runId: "owner" });
  expect(submitRun).toHaveBeenCalledWith(
    {
      tagId: "sales",
      sessionId: "s",
      operationId: "op",
      prompt: expect.stringContaining("West"),
    },
    expect.anything(),
  );
  getProject.mockResolvedValue({ projectId: "p", ownerTagId: "sales", sessionId: "other" });
  await expect(send()).rejects.toMatch(/no longer matches/);
  expect(submitRun).toHaveBeenCalledTimes(1);
});

it("sends a decision only for the requested approval and limits a grant to once", async () => {
  const decide = vi
    .fn()
    .mockResolvedValueOnce({ approvalId: "a", state: ApprovalState.DENIED })
    .mockResolvedValue({ approvalId: "b", state: ApprovalState.APPROVED });
  const client = { inbox: { decideApproval: decide } } as unknown as GatewayClient;
  expect((await decideApproval(client, "a", false, "Missing consent")).state).toBe("denied");
  await decideApproval(client, "b", true, "");
  expect(decide.mock.calls.map(([request]) => request)).toEqual([
    expect.objectContaining({
      approvalId: "a",
      approve: false,
      scope: ApprovalScope.UNSPECIFIED,
      reason: "Missing consent",
    }),
    expect.objectContaining({ approvalId: "b", approve: true, scope: ApprovalScope.ONCE }),
  ]);
});

it("reads intervention metadata without exposing input text", async () => {
  const entry = { actor: "operator:lee", action: "guided", runId: "r" };
  const get = vi
    .fn()
    .mockResolvedValue({ ...work, interventions: [{ ...entry, text: "private", atMs: 12n }] });
  const client = { workSessions: { get } } as unknown as GatewayClient;
  expect((await getWorkSession(client, "work/q")).interventions).toEqual([{ ...entry, atMs: 12 }]);
});
