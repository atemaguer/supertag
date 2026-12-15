// @vitest-environment happy-dom
import type { Gateway, WorkSession } from "@supertag/client/model";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { WorkRows } from "./work-sessions";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const work: WorkSession = {
  workSessionId: "research",
  title: "Lost opportunities",
  tagId: "sales",
  parentTagId: "sales",
  parentSessionId: "conversation/customer",
  starterRunId: "starter",
  runningRunId: "active",
  latestRunId: "queued",
  latestRunState: "queued",
};
let host: HTMLElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});
async function show(gateway: Partial<Gateway>, row: WorkSession = work) {
  await act(async () =>
    root.render(createElement(WorkRows, { gateway: gateway as Gateway, sessions: [row] })),
  );
  const toggle = host.querySelector<HTMLButtonElement>('.work-toggle[aria-expanded="false"]');
  if (toggle) await act(async () => toggle.click());
}
async function click(label: string) {
  const button = [...host.querySelectorAll("button")].find(
    (button) => button.textContent === label,
  );
  if (!button) throw new Error(`Missing ${label}`);
  await act(async () => button.click());
}
function type(message: string) {
  const input = host.querySelector("input");
  if (!input) throw new Error("Missing message input");
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, message);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

it("retries a live intervention against the same running Run across a queued follow-up update", async () => {
  const steerRun = vi
    .fn<NonNullable<Gateway["steerRun"]>>()
    .mockRejectedValueOnce("Disconnected")
    .mockResolvedValueOnce({ state: "rejected", followerRunId: "follow" })
    .mockResolvedValueOnce({ state: "accepted" });
  const gateway = {
    steerRun,
    workSession: async () => ({
      ...work,
      interventions: [{ actor: "Alex", action: "guided", runId: "active", atMs: 90 }],
    }),
  };
  await show(gateway);
  expect(host.textContent).toContain("Alex · guided");
  type("Only Q3");
  await click("Guide Run");
  expect(host.textContent).toContain("Disconnected");
  await show(gateway, { ...work, latestRunId: "another" });
  await click("Retry");
  expect(steerRun.mock.calls[0]).toEqual(["active", "Only Q3", expect.any(String)]);
  expect(steerRun.mock.calls[1]).toEqual(steerRun.mock.calls[0]);
  expect(host.textContent).toContain("queued for follow-up Run follow");
  type("Only Q3");
  await click("Guide Run");
  expect(steerRun.mock.calls[2]?.[2]).not.toEqual(steerRun.mock.calls[0]?.[2]);
  expect(host.textContent).toContain("accepted your guidance");
});

it("never retargets an unsent draft to a new Run and removes controls after closure", async () => {
  const gateway = { steerRun: vi.fn(), cancelRun: vi.fn(), closeWorkSession: vi.fn() };
  await show(gateway);
  type("Only Q3");
  await show(gateway, { ...work, runningRunId: "next" });
  expect(host.querySelector("input")?.value).toBe("");
  await show(gateway, { ...work, closedAtMs: 12 });
  expect(host.querySelector("input")).toBeNull();
  expect(host.textContent).not.toMatch(/Cancel Run|Close Session|Discard work/);
  expect(gateway.steerRun).not.toHaveBeenCalled();
});

it.each([
  ["Close Session", false],
  ["Discard work", true],
] as const)("keeps cancel separate from %s", async (action, discard) => {
  const gateway = { cancelRun: vi.fn(), closeWorkSession: vi.fn() };
  await show(gateway);
  await click("Cancel Run");
  expect(gateway.cancelRun).not.toHaveBeenCalled();
  await click("Confirm Cancel Run");
  expect(gateway.cancelRun).toHaveBeenCalledWith("active");
  await click(action);
  expect(host.textContent).toContain(discard ? "cannot undo" : "may start landing");
  expect(gateway.closeWorkSession).not.toHaveBeenCalled();
  await click(`Confirm ${action}`);
  expect(gateway.closeWorkSession).toHaveBeenCalledWith("research", discard);
  expect(gateway.cancelRun).toHaveBeenCalledTimes(1);
});

it("relays an answer through the parent without making an approval decision", async () => {
  const gateway = { continueWorkSession: vi.fn(), decideApproval: vi.fn() };
  const row = {
    ...work,
    runningRunId: undefined,
    latestRunState: "succeeded",
    question: "Which period?",
  };
  await show(gateway, row);
  type("Q3, approved");
  await click("Answer in parent");
  expect(gateway.continueWorkSession).toHaveBeenCalledWith(row, "Q3, approved", expect.any(String));
  expect(gateway.decideApproval).not.toHaveBeenCalled();
});

it("shows exact arguments and denies only the identified request", async () => {
  const approval = { approvalId: "discount", summary: "Apply discount" };
  const details = {
    ...approval,
    pending: true,
    state: "pending",
    arguments: '{"rate":20}',
    action: "edit",
    resource: "offer",
  };
  const gateway = {
    approval: async () => details,
    steerRun: vi.fn(),
    decideApproval: vi.fn(async () => ({ ...details, pending: false, state: "denied" })),
  };
  await show(gateway, { ...work, approvals: [approval] });
  expect(host.textContent).toContain(details.arguments);
  expect(host.textContent).not.toContain("Guide Run");
  await click("Deny");
  type("Over the limit");
  await click("Deny");
  expect(gateway.decideApproval).toHaveBeenCalledWith("discount", false, "Over the limit");
  expect(host.textContent).toContain("Denied by you");
});

it("keeps decisions disabled when a request is revoked or its details are for another action", async () => {
  const approval = { approvalId: "discount", summary: "Apply discount" };
  const details = {
    ...approval,
    pending: true,
    state: "pending",
    arguments: "{}",
    action: "edit",
    resource: "offer",
  };
  const gateway = {
    approval: vi
      .fn()
      .mockResolvedValueOnce({ ...details, pending: false, state: "revoked" })
      .mockResolvedValueOnce({ ...details, approvalId: "other" }),
    decideApproval: vi.fn(),
  };
  for (const id of ["first", "second"]) {
    await show(gateway, { ...work, workSessionId: id, approvals: [approval] });
    await click("Approve once");
    await click("Deny");
    expect(host.querySelector('[role="alert"]')).not.toBeNull();
    expect(gateway.decideApproval).not.toHaveBeenCalled();
  }
});

it("shows a late refusal when a Watch event closes work before delivery", async () => {
  let refuse!: (reason: string) => void;
  const result = new Promise<{ state: string }>((_, reject) => {
    refuse = reject;
  });
  const gateway = { steerRun: () => result };
  await show(gateway);
  type("Only Q3");
  await click("Guide Run");
  await show(gateway, { ...work, closedAtMs: 45 });
  await act(async () => refuse("Session already closed."));
  expect(host.querySelector('[role="alert"]')?.textContent).toBe("Session already closed.");
  expect(host.querySelector("input")).toBeNull();
});

it("does not reroute an inbox question into an unrelated conversation", async () => {
  const gateway = { continueWorkSession: vi.fn() };
  await show(gateway, {
    ...work,
    runningRunId: undefined,
    latestRunState: "succeeded",
    parentSessionId: "inbox:sales",
    question: "Which period?",
  });
  expect(host.textContent).toContain("Only the parent Session can relay this answer");
  expect(host.querySelector("input")).toBeNull();
  expect(gateway.continueWorkSession).not.toHaveBeenCalled();
});
