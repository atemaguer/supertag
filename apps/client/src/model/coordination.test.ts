import { describe, expect, it } from "vitest";
import {
  createdProjectId,
  formatMoney,
  newProjectId,
  type Project,
  parseBudget,
  projectDetail,
  projectHold,
  projectHomeLine,
  projectOutcome,
  shortMoney,
  type WorkSession,
  workOrigin,
  workState,
} from "./coordination";
import { newTagNotes, newTagRules, offeredHarnesses } from "./tag-admin";

const project = (change: Partial<Project> = {}): Project => ({
  projectId: "ship-sso",
  ownerTagId: "lead",
  sessionId: "project/ship-sso",
  outcome: "Ship single sign-on",
  status: "working",
  revision: 1,
  ongoing: false,
  startingRunId: "run-1",
  createdBy: "operator:local",
  ...change,
});

describe("money", () => {
  it("reads budgets as amounts and currencies, or dollars", () => {
    expect(parseBudget("")).toBeUndefined();
    expect(parseBudget("300 USD")).toEqual({ minor: 30_000, currency: "USD" });
    expect(parseBudget("$12.50")).toEqual({ minor: 1250, currency: "USD" });
    expect(parseBudget("1,200.5 eur")).toEqual({ minor: 120_050, currency: "EUR" });
    expect(parseBudget("1200.5 eur")).toEqual({ minor: 120_050, currency: "EUR" });
    expect(parseBudget("$1,000,000")).toEqual({ minor: 100_000_000, currency: "USD" });
    expect(parseBudget("1000 USD")).toEqual({ minor: 100_000, currency: "USD" });
    for (const input of ["12,50 EUR", "1,2,3 USD", "$1,,000", "1, USD", ",100 USD"]) {
      expect(() => parseBudget(input), input).toThrow(
        "A budget is an amount and its currency, such as 300 USD or $12.50.",
      );
    }
    expect(parseBudget("300 JPY")).toEqual({ minor: 300, currency: "JPY" });
    expect(() => parseBudget("3.5 JPY")).toThrow("A JPY budget has no decimal places.");
    expect(() => parseBudget("1.2345 KWD")).toThrow("at most 3 decimal places");
    expect(() => parseBudget("0 USD")).toThrow("more than zero");
    expect(() => parseBudget("lots")).toThrow("such as 300 USD or $12.50");
  });

  it("formats amounts in their currency", () => {
    expect(formatMoney(123_456, "USD")).toBe("$1,234.56");
    expect(formatMoney(300, "JPY")).toBe("¥300");
    expect(formatMoney(1500, "CHF")).toBe("CHF 15.00");
    expect(formatMoney(-50, "EUR")).toBe("-€0.50");
    expect(formatMoney(5, "credits")).toBe("5 credits minor units");
    expect(shortMoney(30_000, "USD")).toBe("$300");
    expect(shortMoney(1250, "USD")).toBe("$12.50");
  });
});

describe("Projects", () => {
  it("says why an open one is held, or its spend against its budget", () => {
    expect(projectHold(project({ status: "blocked" }))).toBe("blocked");
    expect(projectHold(project({ status: "ready_for_review" }))).toBe("review");
    expect(projectHold(project({ pausedAtMs: 1 }))).toBe("paused");
    expect(projectHold(project())).toBeUndefined();
    expect(
      projectDetail(project({ budget: { minor: 30_000, currency: "USD" }, spentMinor: 1250 })),
    ).toBe("$12.50 of $300");
    expect(projectDetail(project({ status: "limited" }))).toBe("limited");
    expect(projectDetail(project())).toBe("");
  });

  it("finds the Project a /project reply created, and what its home line says", () => {
    expect(
      createdProjectId("Created Project ship-sso: Ship SSO\nlead owns it, and its first turn"),
    ).toBe("ship-sso");
    expect(createdProjectId("Created Project : nothing")).toBeUndefined();
    expect(createdProjectId("I created Project x: no")).toBeUndefined();
    expect(projectHomeLine(project())).toBeUndefined();
    expect(
      projectHomeLine(project({ status: "ready_for_review", completionSummary: "Live.\nMore" })),
    ).toBe(
      "Project ship-sso is ready for your review: Live. · open it under Projects to check the evidence",
    );
    expect(projectHomeLine(project({ status: "completed" }))).toBe("Project ship-sso is complete");
    expect(projectHomeLine(project({ status: "cancelled" }))).toBe(
      "Project ship-sso was cancelled.",
    );
  });

  it("reads /project and names new Projects from their outcome", () => {
    expect(projectOutcome("/project")).toBe("");
    expect(projectOutcome("  /project   Ship it  ")).toBe("Ship it");
    expect(projectOutcome("/projects")).toBeUndefined();
    expect(projectOutcome("hello")).toBeUndefined();
    expect(newProjectId("Ship SSO to all customers!", () => 0.5)).toBe("ship-sso-to-88888888");
    expect(newProjectId("!!!", () => 0)).toBe("project-00000000");
  });
});

it("says how a Work Session stands", () => {
  const work: WorkSession = {
    workSessionId: "work/1",
    title: "t",
    tagId: "lead",
    parentTagId: "lead",
    parentSessionId: "conversation/lead",
    starterRunId: "s",
    latestRunId: "c",
    latestRunState: "running",
  };
  expect(workState(work)).toBe("working");
  expect(workState({ ...work, question: "Which region?" })).toBe("waiting for an answer");
  expect(workOrigin(work)).toBe("Session conversation/lead");
  expect(workOrigin({ ...work, projectId: "sales" })).toBe("Project sales");
  expect(workOrigin({ ...work, parentSessionId: "inbox:lead" })).toBe("Tag inbox");
  expect(workState({ ...work, latestRunState: "queued" })).toBe("queued");
  expect(workState({ ...work, latestRunState: "queued", runningRunId: "prior" })).toBe(
    "working · follow-up queued",
  );
  expect(workState({ ...work, latestRunState: "failed", reportRunState: "succeeded" })).toBe(
    "failed",
  );
  expect(workState({ ...work, latestRunState: "unspecified" })).toBe("unknown");
  expect(workState({ ...work, approvals: [{ approvalId: "a", summary: "Send" }] })).toBe(
    "waiting for approval",
  );
  expect(workState({ ...work, reportRunState: "succeeded" })).toBe("reported");
  expect(workState({ ...work, closedAtMs: 1, closeReason: "idle" })).toBe("closed: idle");
});

describe("New Tag rules", () => {
  it("offers the hosts' harnesses in the app's order, and every one without hosts", () => {
    expect(
      offeredHarnesses({ harnesses: ["opencode", "claude_code", "codex"], workspaces: [] }),
    ).toEqual(["codex", "claude_code", "opencode"]);
    expect(offeredHarnesses({ harnesses: [], workspaces: [] })).toContain("cursor");
  });

  it("turns Web access on unless the hosts have no network, and never for Cursor", () => {
    const options = {
      harnesses: ["codex", "claude_code", "cursor"],
      workspaces: [],
      noWeb: ["claude_code"],
      noCommands: ["cursor"],
    };
    expect(newTagRules(options, "codex", undefined).webAccess).toBe(true);
    expect(newTagRules(options, "codex", false).webAccess).toBe(false);
    expect(newTagRules(options, "claude_code", undefined).webAccess).toBe(false);
    expect(newTagRules(options, "claude_code", true).webAccess).toBe(true);
    expect(newTagRules(options, "cursor", true)).toMatchObject({ webless: true, webAccess: false });
    expect(newTagNotes(options, "cursor", newTagRules(options, "cursor", undefined))).toEqual([
      "Cursor has no sandbox of its own, and no host here lets it run commands, so this Tag reads and edits files only.",
      "Cursor has no tool for reading web pages.",
    ]);
    expect(newTagNotes(options, "codex", newTagRules(options, "codex", false))).toEqual([
      "Current Codex models may not run commands without web access.",
    ]);
  });
});
