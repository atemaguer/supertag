/**
 * Screen tests for the screens around conversations: the rail's Projects, inbox and Teams,
 * the Project view and form, inbox answers and approvals, a Team, Work Sessions and their
 * diff, New Tag, the Tag panels (Memory, Schedules, Network, Activity), a long rail, and
 * forgetting a saved Gateway. Run with `bun test` in apps/tui.
 */
import { afterEach, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import type { HarnessMemory } from "@supertag/client/model";
import { ProjectAttentionKind } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/project_overview_pb";
import {
  AttemptCleanup,
  AttemptDecision,
  HarnessKind,
  InboxItemKind,
  ProjectStatus,
  RunState,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import { ScheduleState } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/schedules_pb";
import type { TuiGateway } from "../src/connection";
import { FakeGateway, type FakeTag } from "./fake-gateway";
import { render, reset, type Setup, setup, TAGS } from "./harness";

let current: Setup | undefined;
afterEach(() => {
  reset(current);
  current = undefined;
});

const gatewayOf = (given: Setup) => given.controller.gateway as TuiGateway;

function coordinated() {
  const fake = new FakeGateway(TAGS);
  fake.projects = [
    {
      projectId: "ship-sso",
      ownerTagId: "lead",
      outcome: "Ship single sign-on",
      budgetLimitMinor: 30_000n,
      budgetCurrency: "USD",
      reportedSpendMinor: 1_250n,
      startingRunId: "run-start",
    },
    {
      projectId: "fix-ci",
      ownerTagId: "engineer",
      outcome: "Fix the flaky CI job",
      status: ProjectStatus.BLOCKED,
      startingRunId: "run-ci",
    },
    {
      projectId: "old",
      ownerTagId: "lead",
      outcome: "An old finished one",
      status: ProjectStatus.COMPLETED,
    },
  ];
  fake.inbox = [
    {
      key: "question/run-q",
      kind: InboxItemKind.QUESTION,
      runId: "run-q",
      projectId: "ship-sso",
      question: "Which branch should I release?",
    },
    {
      key: "approval/ap-1",
      kind: InboxItemKind.APPROVAL,
      runId: "run-a",
      projectId: "ship-sso",
      approval: {
        approvalId: "ap-1",
        tagId: "lead",
        action: "workstream:post",
        resource: "release",
        summary: "Post to the release Workstream",
      },
    },
  ];
  fake.teams = [{ teamId: "release", name: "Release", memberTagIds: ["lead", "engineer"] }];
  fake.posts = [
    {
      postId: "p1",
      teamId: "release",
      authorTagId: "lead",
      body: "The rollout is ready.",
      sequence: 1,
    },
  ];
  return fake;
}

/** Moves the rail's cursor down `times` rows from the selected Tag. */
async function railDown(screen: Awaited<ReturnType<typeof render>>, times: number) {
  await screen.press("TAB");
  for (let i = 0; i < times; i++) await screen.press("j");
}

test("the rail lists open Projects with spend or hold, the inbox, and Teams", async () => {
  current = setup(coordinated());
  const screen = await render(current, { width: 120, height: 40 });
  const frame = await screen.waitFor("Waiting on you (2)");
  expect(frame).toContain("Projects");
  expect(frame).toContain("$12.50 of $300");
  expect(frame).toContain("blocked");
  expect(frame).not.toContain("An old finished one");
  expect(frame).toContain(" ? Which branch should");
  expect(frame).toContain(" ! workstream:post on");
  expect(frame).toMatch(/Release\s+2/u);
  await screen.close();
});

test("a Project shows what describe project shows, and m messages its owner", async () => {
  const fake = coordinated();
  fake.projectDetails = {
    attention: [{ message: "Confirm the launch date", runId: "launch" }],
    sessions: [{ title: "Sales", summary: "Sent the proposal", latestRunId: "proposal" }],
    tasks: [{ number: 2, title: "Schedule kickoff" }],
  };
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Waiting on you (2)");
  // lead, engineer, reviewer, then the first Project.
  await railDown(screen, 3);
  const frame = await screen.waitFor("ship-sso · working");
  const detail = await screen.waitFor("Schedule kickoff");
  expect(detail).toContain("Confirm the launch date · Run launch");
  expect(detail).toContain("Sent the proposal · Run proposal");
  expect(frame).toContain("Owner: lead");
  expect(frame).not.toContain("Team: release");
  expect(frame).toContain("Budget: $12.50 of $300.00 spent · $287.50 left");
  await screen.press("TAB");
  await screen.press("v");
  await screen.waitFor("The report of launch");
  await screen.press("ARROW_DOWN");
  await screen.waitFor("The report of proposal");
  await screen.press("ESCAPE");
  await screen.press("m");
  await screen.waitFor("Message lead");
  await screen.type("Use the main branch");
  await screen.press("RETURN");
  await screen.waitFor("lead: Noted: Use the main branch");
  expect(fake.submitted).toEqual([
    expect.objectContaining({
      tagId: "lead",
      sessionId: "project/ship-sso",
      prompt: "Use the main branch",
    }),
  ]);
  await screen.close();
});

test("a Project ready for review is approved with a, and its home line says so", async () => {
  const fake = coordinated();
  const ready = fake.projects[0];
  if (ready) {
    ready.status = ProjectStatus.READY_FOR_REVIEW;
    ready.completionSummary = "SSO is live behind a flag.";
  }
  fake.addTurn(
    "lead",
    "/project Ship single sign-on",
    "Created Project ship-sso: Ship single sign-on\nlead owns it, and its first turn has started.",
  );
  current = setup(fake);
  const screen = await render(current, { width: 140, height: 40 });
  await screen.waitFor("Project ship-sso is ready for your review: SSO is live behind a flag.");
  await railDown(screen, 3);
  await screen.waitFor("a approve · c request changes");
  await screen.press("TAB");
  await screen.press("a");
  await screen.waitFor("ship-sso · completed");
  expect(fake.reviews).toEqual([{ projectId: "ship-sso", approved: true, feedback: "" }]);
  await screen.close();
});

test("a blocked review shows the outstanding decision and keeps changes available", async () => {
  const fake = coordinated();
  if (fake.projects[0]) fake.projects[0].status = ProjectStatus.READY_FOR_REVIEW;
  fake.projectDetails = {
    attention: [
      { kind: ProjectAttentionKind.BLOCKED, message: "Cannot complete until procurement approves" },
    ],
  };
  current = setup(fake);
  const screen = await render(current, { width: 140, height: 40 });
  await screen.waitFor("Waiting on you (2)");
  await railDown(screen, 3);
  const frame = await screen.waitFor("Cannot complete until procurement approves");
  expect(frame).not.toContain("a approve");
  expect(frame).toContain("c request changes");
  await screen.press("TAB");
  await screen.press("a");
  await screen.press("c");
  await screen.waitFor("What should change?");
  expect(fake.reviews).toEqual([]);
  await screen.close();
});

test("/project alone asks the conversation for an editable outcome", async () => {
  current = setup(coordinated());
  const screen = await render(current);
  await screen.waitFor("Message lead");
  await screen.type("/project");
  await screen.waitFor("/project <outcome>");
  await screen.press("RETURN");
  await screen.waitFor("/project <outcome> · A Project the Tag owns");
  await screen.press("RETURN");
  await screen.waitFor("Process requests: /project");
  expect(current.fake.sent.map((message) => message.text)).toEqual(["/project"]);
  expect(current.fake.createdProjects).toEqual([]);
  await screen.close();
});

test("/new-project opens the form; it creates with a budget, and r starts one that did not", async () => {
  const fake = coordinated();
  fake.unstartedProjects = 1;
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.type("/new-project");
  await screen.waitFor("/new-project");
  await screen.press("RETURN");
  await screen.waitFor("New Project for lead");
  expect(fake.sent).toEqual([]);
  await screen.type("Cut the release");
  await screen.press("RETURN");
  await screen.type("12.5 eur");
  await screen.press("RETURN");
  await screen.waitFor("It did not start");
  const first = fake.createdProjects[0] as Record<string, unknown>;
  expect(first).toMatchObject({
    ownerTagId: "lead",
    outcome: "Cut the release",
    budgetLimitMinor: 1250n,
    budgetCurrency: "EUR",
  });
  expect(String(first["projectId"])).toMatch(/^cut-the-release-[0-9a-f]{8}$/u);
  await screen.press("r");
  await screen.waitFor("took its first turn");
  expect(fake.createdProjects.map((request) => request["projectId"])).toEqual([
    first["projectId"],
    first["projectId"],
  ]);
  await screen.press("RETURN");
  await screen.waitFor("· working");
  await screen.close();
});

test("the Project form refuses a budget it cannot read", async () => {
  current = setup(coordinated());
  const screen = await render(current);
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("new project with budget");
  await screen.press("RETURN");
  await screen.waitFor("New Project for lead");
  await screen.type("Anything");
  await screen.press("RETURN");
  await screen.type("lots");
  await screen.press("RETURN");
  await screen.waitFor("A budget is an amount and its currency, such as 300 USD or $12.50.");
  expect(current.fake.createdProjects).toEqual([]);
  await screen.close();
});

test("/project with an outcome goes to the conversation like any message", async () => {
  current = setup(coordinated());
  const screen = await render(current);
  await screen.waitFor("Message lead");
  await screen.type("/project Ship it");
  await screen.press("RETURN");
  await screen.waitFor("Process requests: /project Ship it");
  // From the palette too: `/project OUTCOME` there leaves only Create Project, and sends it.
  await screen.press("k", { ctrl: true });
  await screen.waitFor("Search Tags");
  await screen.type("/project Ship that");
  const palette = await screen.waitFor("Create Project");
  expect(palette).not.toContain("Keyboard shortcuts");
  await screen.press("RETURN");
  await screen.waitFor("Process requests: /project Ship that");
  expect(current.fake.sent.map((sent) => sent.text)).toEqual([
    "/project Ship it",
    "/project Ship that",
  ]);
  await screen.close();
});

test("an inbox question is answered in place", async () => {
  const fake = coordinated();
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Waiting on you (2)");
  // Three Tags, two Projects, then the question.
  await railDown(screen, 5);
  await screen.waitFor("A question · Project ship-sso");
  await screen.press("TAB");
  await screen.type("Release from main");
  await screen.press("RETURN");
  await screen.waitFor("Answered.");
  expect(fake.answers).toEqual([{ runId: "run-q", text: "Release from main" }]);
  await screen.waitFor("Waiting on you (1)");
  await screen.close();
});

test("← from a Project or an inbox item moves to the list, unless its field has text before the cursor", async () => {
  current = setup(coordinated());
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Waiting on you (2)");
  await railDown(screen, 3);
  await screen.waitFor("ship-sso · working");
  await screen.press("TAB");
  await screen.press("ARROW_LEFT");
  await screen.press("j");
  await screen.waitFor(/fix-ci · /u);
  // → opens the pane; ← in the follow-up field moves its cursor until the start.
  await screen.press("ARROW_RIGHT");
  await screen.press("m");
  await screen.waitFor("Message engineer");
  await screen.type("ab");
  await screen.press("ARROW_LEFT");
  await screen.type("X");
  await screen.waitFor("aXb");
  for (let i = 0; i < 3; i++) await screen.press("ARROW_LEFT");
  await screen.press("j");
  await screen.waitFor("A question · Project ship-sso");
  // The answer field: one ← back to the start, the next to the list.
  await screen.press("ARROW_RIGHT");
  await screen.type("z");
  await screen.press("ARROW_LEFT");
  await screen.press("ARROW_LEFT");
  await screen.press("j");
  await screen.waitFor("An approval request");
  // An approval request has no field: ← moves to the list at once.
  await screen.press("ARROW_RIGHT");
  await screen.press("ARROW_LEFT");
  await screen.press("j");
  await screen.waitFor("The rollout is ready.");
  await screen.close();
});

test("← closes Work Sessions and the Tag panels, back to the list", async () => {
  current = setup();
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("schedules");
  await screen.press("RETURN");
  await screen.waitFor("has no Schedules that will fire");
  await screen.press("ARROW_LEFT");
  await screen.press("j");
  const frame = await screen.waitFor("Message engineer");
  expect(frame).not.toContain("has no Schedules that will fire");
  await screen.press("ARROW_RIGHT");
  await screen.press("ARROW_UP");
  await screen.waitFor("Work Sessions");
  await screen.press("ARROW_LEFT");
  await screen.press("j");
  await screen.waitFor("Message reviewer");
  await screen.close();
});

test("an approval request is approved once with a then Enter, or denied with a reason", async () => {
  const fake = coordinated();
  fake.inbox.push({
    key: "approval/ap-2",
    kind: InboxItemKind.APPROVAL,
    runId: "run-b",
    approval: {
      approvalId: "ap-2",
      tagId: "engineer",
      action: "github:merge",
      resource: "app",
      summary: "",
    },
  });
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Waiting on you (3)");
  await railDown(screen, 6);
  const shown = await screen.waitFor("lead asks to workstream:post on release");
  expect(shown).toContain('"body": "The rollout is ready."');
  await screen.press("TAB");
  await screen.press("a");
  await screen.waitFor("Enter approves it once");
  await screen.press("RETURN");
  await screen.waitFor("Approved once.");
  await screen.press("TAB");
  await screen.press("j");
  await screen.waitFor("engineer asks to github:merge on app");
  await screen.press("TAB");
  await screen.press("d");
  await screen.waitFor("Why is it denied?");
  await screen.type("Not before the freeze ends");
  await screen.press("RETURN");
  await screen.waitFor("Denied.");
  expect(fake.decisions).toEqual([
    { approvalId: "ap-1", approve: true, reason: "" },
    { approvalId: "ap-2", approve: false, reason: "Not before the freeze ends" },
  ]);
  await screen.close();
});

test("an interrupted turn in the inbox runs again with r", async () => {
  const fake = new FakeGateway(TAGS);
  fake.inbox = [
    {
      key: "run_attention:run-u",
      kind: InboxItemKind.RUN_ATTENTION,
      runId: "run-u",
      attemptId: "attempt-u",
      reason: "Execution of Run run-u of Tag lead is uncertain.",
      uncertainAttempt: {
        tagId: "lead",
        sessionId: "conversation/lead",
        blockedRuns: 2,
        executionReport: { cleanup: AttemptCleanup.CONFIRMED, complete: true },
        heldReason: "SuperTag cannot settle it on its own because it already said something.",
      },
    },
  ];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Waiting on you (1)");
  await railDown(screen, 3);
  const frame = await screen.waitFor("An interrupted turn");
  expect(frame).toContain("lead · cleanup confirmed · report complete · 2 later turns wait");
  expect(frame).toContain("r retry · f mark failed");
  await screen.press("TAB");
  await screen.press("r");
  await screen.waitFor("It runs again; the later turns follow.");
  expect(fake.resolutions).toEqual([
    {
      runId: "run-u",
      attemptId: "attempt-u",
      decision: AttemptDecision.RETRY,
      evidence:
        "Resolved from the terminal UI by operator:local: cleanup confirmed, complete true per execution report.",
      confirmedStopped: false,
    },
  ]);
  await screen.close();
});

test("an interrupted conversation turn is marked failed with Ctrl-X", async () => {
  const fake = new FakeGateway(TAGS);
  const turn = fake.addTurn("lead", "Check CI", "");
  turn.state = RunState.UNCERTAIN;
  delete turn.result;
  turn.attemptId = "attempt-1";
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  const frame = await screen.waitFor("Ctrl-R retry · Ctrl-X mark failed");
  expect(frame).toContain("Interrupted: needs attention");
  await screen.press("x", { ctrl: true });
  await screen.waitFor("Failed");
  expect(fake.resolutions).toMatchObject([
    { runId: turn.runId, attemptId: "attempt-1", decision: AttemptDecision.FAILED },
  ]);
  expect(await screen.frame()).not.toContain("Ctrl-X mark failed");
  await screen.close();
});

test("an interrupted turn its host did not confirm stopped says who can decide", async () => {
  const fake = new FakeGateway(TAGS);
  fake.uncertainCleanup = AttemptCleanup.UNKNOWN;
  const turn = fake.addTurn("lead", "Check CI", "");
  turn.state = RunState.UNCERTAIN;
  delete turn.result;
  turn.attemptId = "attempt-1";
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Ctrl-R retry · Ctrl-X mark failed");
  await screen.press("r", { ctrl: true });
  await screen.waitFor("has not confirmed this turn stopped");
  expect(fake.resolutions).toEqual([]);
  await screen.close();
});

test("a Team shows its members and its Workstream", async () => {
  current = setup(coordinated());
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Waiting on you (2)");
  await railDown(screen, 7);
  const frame = await screen.waitFor("The rollout is ready.");
  expect(frame).toContain("Members: lead, engineer");
  expect(frame).not.toContain("at once");
  await screen.close();
});

function repository() {
  const directory = mkdtempSync(path.join(tmpdir(), "supertag-tui-repo-"));
  const git = (...args: string[]) =>
    execFileSync("git", args, {
      cwd: directory,
      encoding: "utf8",
      env: {
        ...process.env,
        GIT_AUTHOR_NAME: "t",
        GIT_AUTHOR_EMAIL: "t@example.com",
        GIT_COMMITTER_NAME: "t",
        GIT_COMMITTER_EMAIL: "t@example.com",
      },
    }).trim();
  git("init", "-q", "-b", "main");
  writeFileSync(path.join(directory, "app.txt"), "one\n");
  git("add", ".");
  git("commit", "-qm", "base");
  const base = git("rev-parse", "HEAD");
  writeFileSync(path.join(directory, "app.txt"), "one\nadded by the Work Session\n");
  git("commit", "-qam", "work");
  const head = git("rev-parse", "HEAD");
  return { directory, base, head };
}

test("↑ on an empty message opens Work Sessions; Enter expands, d diffs, o opens the pull request", async () => {
  const repo = repository();
  const fake = new FakeGateway(TAGS);
  fake.addTurn("lead", "Investigate", "On it.");
  fake.workSessions = [
    {
      workSessionId: "work/1",
      title: "Bounded investigation",
      tagId: "lead",
      parentSessionId: "conversation/lead",
      latestRunId: "run-child",
      latestRunState: RunState.SUCCEEDED,
      reportRunId: "run-report",
      baseCommit: repo.base,
      headCommit: repo.head,
      pullRequest: "https://github.com/acme/app/pull/7",
    },
  ];
  fake.activity.set("run-child", ["ran cargo test"]);
  current = setup(fake);
  const opened: string[] = [];
  const gateway = gatewayOf(current);
  gateway.workDirectory = repo.directory;
  gateway.opener = (url) => opened.push(url);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("On it.");
  await screen.press("ARROW_UP");
  await screen.waitFor("Bounded investigation");
  await screen.press("RETURN");
  const expanded = await screen.waitFor("› ran cargo test");
  expect(expanded).toContain("Report: The report of run-report");
  await screen.waitFor("o open");
  await screen.press("d");
  const diff = await screen.waitFor("+added by the Work Session");
  expect(diff).toContain("Diff · Bounded investigation");
  await screen.press("o");
  expect(opened).toEqual(["https://github.com/acme/app/pull/7"]);
  await screen.press("ESCAPE");
  await screen.waitFor("Enter expand");
  await screen.press("ESCAPE");
  await screen.waitFor("Message lead");
  await screen.close();
});

test("a diff outside a checkout says why", async () => {
  const fake = new FakeGateway(TAGS);
  fake.addTurn("lead", "Investigate", "On it.");
  fake.workSessions = [
    {
      workSessionId: "work/1",
      title: "Bounded investigation",
      tagId: "lead",
      parentSessionId: "conversation/lead",
      latestRunId: "run-child",
      latestRunState: RunState.SUCCEEDED,
      baseCommit: "a".repeat(40),
      headCommit: "b".repeat(40),
    },
  ];
  current = setup(fake);
  gatewayOf(current).workDirectory = mkdtempSync(path.join(tmpdir(), "supertag-tui-empty-"));
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("On it.");
  await screen.press("ARROW_UP");
  await screen.waitFor("Bounded investigation");
  await screen.press("d");
  await screen.waitFor("not in a git repository");
  await screen.close();
});

test("New Tag offers the hosts' harnesses and Workspaces, Web access on by default", async () => {
  const fake = new FakeGateway(TAGS);
  fake.hosts = [
    {
      hostId: "laptop",
      harnesses: [HarnessKind.CODEX, HarnessKind.CLAUDE_CODE],
      workspaces: ["app"],
    },
  ];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("n", { ctrl: true });
  await screen.waitFor("‹ Codex ›");
  await screen.type("Release Bot");
  await screen.waitFor("ID: release-bot.");
  await screen.press("ARROW_DOWN");
  await screen.press("ARROW_RIGHT");
  await screen.waitFor("‹ Claude Code ›");
  await screen.press("ARROW_DOWN");
  await screen.waitFor("‹ app ›");
  await screen.press("ARROW_DOWN");
  await screen.press("ARROW_DOWN");
  const web = await screen.waitFor("[x] on");
  expect(web).toContain("Web pages can");
  await screen.press(" ");
  await screen.waitFor("[ ] off");
  await screen.press("RETURN");
  await screen.waitFor("Message Release Bot");
  expect(fake.putTags).toHaveLength(1);
  const put = fake.putTags[0] as Record<string, unknown>;
  expect(put).toMatchObject({
    tagId: "release-bot",
    name: "Release Bot",
    harnessKind: HarnessKind.CLAUDE_CODE,
    maxWorkSessions: 8,
    expectedRevision: 0n,
  });
  expect(put["allowedActions"]).not.toContain("web:fetch");
  expect((put["workspace"] as { workspaceId: string }).workspaceId).toBe("app");
  await screen.close();
});

test("New Tag on Local adds a folder with supertag workspace add", async () => {
  current = setup(new FakeGateway(TAGS));
  const gateway = gatewayOf(current);
  const folders: string[] = [];
  gateway.addFolder = async (folder: string) => {
    folders.push(folder);
    return { workspace: "my-repo", workspaceRef: "main" };
  };
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("n", { ctrl: true });
  await screen.waitFor("‹ Codex ›");
  await screen.type("Helper");
  await screen.press("ARROW_DOWN");
  await screen.press("ARROW_DOWN");
  await screen.press("ARROW_LEFT");
  await screen.waitFor("Choose a folder");
  await screen.press("RETURN");
  await screen.waitFor("Folder of this machine");
  await screen.type("/tmp/my-repo");
  await screen.press("RETURN");
  await screen.waitFor("‹ my-repo ›");
  expect(folders).toEqual(["/tmp/my-repo"]);
  await screen.press("s", { ctrl: true });
  await screen.waitFor("Message Helper");
  const put = current.fake.putTags[0] as { workspace: { workspaceId: string; baseRef: string } };
  expect(put.workspace).toMatchObject({ workspaceId: "my-repo", baseRef: "main" });
  expect((current.fake.putTags[0] as { allowedActions: string[] }).allowedActions).toContain(
    "web:fetch",
  );
  await screen.close();
});

test("a client device is told only an operator creates Tags", async () => {
  current = setup(new FakeGateway(TAGS, "client:alice-laptop"));
  const screen = await render(current);
  await screen.waitFor("Message lead");
  await screen.press("n", { ctrl: true });
  await screen.waitFor(
    "Only an operator can create Tags. This app is connected as client:alice-laptop.",
  );
  await screen.close();
});

test("Memory lists the Tag's memory on this machine, marks proposals, and x deletes one", async () => {
  const fake = new FakeGateway(TAGS);
  current = setup(fake);
  const memory = (memoryId: string, title: string, extra: Partial<HarnessMemory> = {}) => ({
    memoryId,
    tagId: "lead",
    harness: "codex",
    private: false,
    kind: "fact",
    title,
    text: title,
    truncated: false,
    status: "owned" as const,
    path: "extensions/ad_hoc/notes/n.md",
    updatedAtMs: Date.now(),
    ...extra,
  });
  let held: HarnessMemory[] = [
    memory("hmem_1", "Staging runs in eu-north-1."),
    memory("hmem_2", "Prefers small pull requests.", {
      harness: "claude-code",
      kind: "preference",
      private: true,
      trust: "proposed-only",
    }),
    memory("hmem_3", "The staging host is flaky.", { status: "proposed" }),
  ];
  const gateway = current.controller.gateway as TuiGateway;
  gateway.harnessMemory = async () => ({ memories: held, keptOn: ["laptop-2"] });
  gateway.deleteHarnessMemory = async (memoryId) => {
    const deleted = held.find((entry) => entry.memoryId === memoryId) as HarnessMemory;
    held = held.filter((entry) => entry !== deleted);
    return deleted;
  };
  const screen = await render(current, { width: 140, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("memory");
  await screen.press("RETURN");
  const frame = await screen.waitFor(/Memory · lead[\s\S]*Staging runs in eu-north-1/u);
  expect(frame).toContain("Codex · fact · everyone");
  expect(frame).toContain("Claude Code · preference · only you · changed by a Work Session");
  expect(frame).toContain("proposed The staging host is flaky.");
  expect(frame).toContain("waits for review");
  expect(frame).toContain("More memory is kept on Worker Host laptop-2.");
  await screen.press("x");
  for (let i = 0; i < 50 && screen.frame().includes("eu-north-1"); i++) await screen.settle(1);
  expect(screen.frame()).not.toContain("eu-north-1");
  expect(screen.frame()).toContain("Prefers small pull requests.");
  expect(held.map((entry) => entry.memoryId)).toEqual(["hmem_2", "hmem_3"]);
  await screen.close();
});

test("Memory says when the Tag keeps none on this machine", async () => {
  current = setup(new FakeGateway(TAGS));
  const gateway = current.controller.gateway as TuiGateway;
  gateway.harnessMemory = async () => ({ memories: [], keptOn: [] });
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("memory");
  await screen.press("RETURN");
  await screen.waitFor("lead keeps no memory on this machine yet.");
  await screen.close();
});

test("Schedules pauses and resumes with p and deletes with x", async () => {
  const fake = new FakeGateway(TAGS);
  fake.schedules = [
    { scheduleId: "sch-1", tagId: "lead", note: "Check PR 412", state: ScheduleState.ACTIVE },
  ];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("schedules");
  await screen.press("RETURN");
  await screen.waitFor("Check PR 412");
  await screen.press("p");
  await screen.waitFor("paused ·");
  expect(fake.schedules[0]?.state).toBe(ScheduleState.PAUSED);
  await screen.press("p");
  for (let i = 0; i < 50 && fake.schedules[0]?.state !== ScheduleState.ACTIVE; i++)
    await screen.settle(1);
  expect(fake.schedules[0]?.state).toBe(ScheduleState.ACTIVE);
  await screen.press("x");
  await screen.waitFor("has no Schedules that will fire");
  await screen.close();
});

test("Network shows an Attempt's allowed and refused requests; Activity how messages landed", async () => {
  const fake = new FakeGateway(TAGS);
  fake.networkLogs = [
    {
      tagId: "lead",
      runId: "run-9",
      allowed: 1,
      denied: 1,
      requests: [
        { method: "GET", origin: "https://api.github.com", path: "/repos", allowed: true },
        {
          method: "POST",
          origin: "https://evil.example",
          path: "/",
          allowed: false,
          reason: "not allowed",
        },
      ],
    },
  ];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("network");
  await screen.press("RETURN");
  const frame = await screen.waitFor("✗ POST https://evil.example/ · not allowed");
  expect(frame).toContain("1 allowed · 1 refused");
  expect(frame).toContain("✓ GET https://api.github.com/repos 200");
  await screen.press("ESCAPE");
  await screen.press("k", { ctrl: true });
  await screen.type("activity");
  await screen.press("RETURN");
  const activity = await screen.waitFor("posted 4 messages nobody asked for");
  expect(activity).toContain("3 read · 1 answered · 2 quiet checks");
  await screen.close();
});

test("a long Tag list scrolls to keep the selected Tag in view", async () => {
  const many: FakeTag[] = Array.from({ length: 30 }, (_, index) => ({
    tagId: `tag-${String(index).padStart(2, "0")}`,
    ...(index === 0 ? { lead: true } : {}),
  }));
  current = setup(new FakeGateway(many));
  const screen = await render(current, { width: 100, height: 24 });
  await screen.waitFor("Message tag-00");
  expect(screen.frame()).not.toContain("tag-29");
  await screen.press("TAB");
  for (let i = 0; i < 29; i++) await screen.press("j");
  const frame = await screen.waitFor("Message tag-29");
  const rail = frame
    .split("\n")
    .map((line) => line.slice(0, 32))
    .join("\n");
  expect(rail).toContain("tag-29");
  expect(rail).not.toContain("tag-00");
  expect(rail).toContain("↑ more");
  await screen.close();
});

test("d in Gateways forgets a Gateway saved in the desktop app, and its cache", async () => {
  const root = mkdtempSync(path.join(tmpdir(), "supertag-tui-test-"));
  const desktop = path.join(root, "config/desktop");
  mkdirSync(desktop, { recursive: true, mode: 0o700 });
  chmodSync(desktop, 0o700);
  const store = path.join(desktop, "gateways.json");
  writeFileSync(
    store,
    JSON.stringify({
      active: null,
      gateways: [{ profile: { name: "work", origin: "https://gw.example.com" }, token: "stcr_x" }],
    }),
    { mode: 0o600 },
  );
  current = setup(new FakeGateway(TAGS), { root });
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("p", { ctrl: true });
  await screen.waitFor("https://gw.example.com · desktop app");
  await screen.press("j");
  await screen.press("d");
  await screen.waitFor("Forget work and its cache on this device?");
  await screen.press("RETURN");
  for (let i = 0; i < 100 && screen.frame().includes("gw.example.com"); i++) await screen.settle(1);
  expect(screen.frame()).not.toContain("gw.example.com");
  const saved = JSON.parse(readFileSync(store, "utf8")) as { gateways: unknown[] };
  expect(saved.gateways).toEqual([]);
  await screen.close();
});

test("Gateways offers its keys only once the list is read, and keys before it do nothing", async () => {
  const root = mkdtempSync(path.join(tmpdir(), "supertag-tui-test-"));
  const desktop = path.join(root, "config/desktop");
  mkdirSync(desktop, { recursive: true, mode: 0o700 });
  chmodSync(desktop, 0o700);
  writeFileSync(
    path.join(desktop, "gateways.json"),
    JSON.stringify({
      active: null,
      gateways: [{ profile: { name: "work", origin: "https://gw.example.com" }, token: "stcr_x" }],
    }),
    { mode: 0o600 },
  );
  current = setup(new FakeGateway(TAGS), { root });
  const connections = current.controller.connections;
  // Connected to the saved Gateway, so the list starts on it once it is read.
  current.controller.entry = {
    id: "saved:https://gw.example.com",
    name: "work",
    detail: "",
    kind: "saved",
    available: true,
  };
  const read = connections.savedEntries.bind(connections);
  let release = () => {};
  const listed = new Promise<void>((resolve) => {
    release = resolve;
  });
  connections.savedEntries = async () => {
    await listed;
    return read();
  };
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("p", { ctrl: true });
  const loading = await screen.waitFor("Looking for Gateways…");
  expect(loading).not.toContain("d forget");
  await screen.press("j");
  await screen.press("d");
  expect(screen.frame()).not.toContain("Forget work");
  release();
  const shown = await screen.waitFor("d forget");
  expect(shown).not.toContain("Forget work");
  expect(shown).toContain("● work");
  await screen.press("d");
  await screen.waitFor("Forget work and its cache on this device?");
  await screen.close();
});

test("Ctrl-S in the same read as the token's last keys saves the whole token", async () => {
  current = setup();
  const connections = current.controller.connections;
  const saved: { name: string; url: string; token: string }[] = [];
  connections.save = async (gateway) => {
    saved.push(gateway);
    return "saved:https://gw.example.com";
  };
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("p", { ctrl: true });
  await screen.waitFor("d forget");
  await screen.press("a");
  await screen.waitFor("Tab next field");
  await screen.type("work");
  await screen.press("TAB");
  await screen.type("https://gw.example.com");
  await screen.press("TAB");
  // The token and Ctrl-S land before the next render, as from a busy terminal.
  await screen.inAct(async () => {
    await screen.view.mockInput.typeText("stcr_secret");
    screen.view.mockInput.pressKey("s", { ctrl: true });
  });
  for (let i = 0; i < 100 && saved.length === 0; i++) await screen.settle(1);
  expect(screen.frame()).not.toContain("Enter a name, the URL, and a token");
  expect(saved).toEqual([{ name: "work", url: "https://gw.example.com", token: "stcr_secret" }]);
  await screen.close();
});

test("text typed right after Tab lands in the next field, never the URL field", async () => {
  current = setup();
  const connections = current.controller.connections;
  const saved: { name: string; url: string; token: string }[] = [];
  connections.save = async (gateway) => {
    saved.push(gateway);
    return "saved:https://gw.example.com";
  };
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("p", { ctrl: true });
  await screen.waitFor("d forget");
  await screen.press("a");
  await screen.waitFor("Tab next field");
  // Every key of the form in one read, as a busy terminal delivers them.
  await screen.inAct(async () => {
    const input = screen.view.mockInput;
    await input.typeText("work");
    input.pressTab();
    await input.typeText("https://gw.example.com");
    input.pressTab();
    await input.typeText("stcr_secret");
    input.pressKey("s", { ctrl: true });
  });
  for (let i = 0; i < 100 && saved.length === 0; i++) await screen.settle(1);
  expect(screen.frame()).not.toContain("stcr_secret");
  expect(saved).toEqual([{ name: "work", url: "https://gw.example.com", token: "stcr_secret" }]);
  await screen.close();
});

test("a name and Enter in one read open that Tag from the palette", async () => {
  current = setup();
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.waitFor("Search Tags");
  await screen.inAct(async () => {
    await screen.view.mockInput.typeText("reviewer");
    screen.view.mockInput.pressEnter();
  });
  await screen.waitFor("Message reviewer");
  await screen.close();
});

test("a name and Ctrl-S in one read create the Tag with that name", async () => {
  const fake = new FakeGateway(TAGS);
  fake.hosts = [{ hostId: "laptop", harnesses: [HarnessKind.CODEX], workspaces: [] }];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("n", { ctrl: true });
  await screen.waitFor("‹ Codex ›");
  await screen.inAct(async () => {
    await screen.view.mockInput.typeText("Release Bot");
    screen.view.mockInput.pressKey("s", { ctrl: true });
  });
  await screen.waitFor("Message Release Bot");
  expect(fake.putTags[0]).toMatchObject({ tagId: "release-bot", name: "Release Bot" });
  await screen.close();
});

test("Keyboard shortcuts lists the new keys", async () => {
  current = setup();
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("k", { ctrl: true });
  await screen.type("keyboard");
  await screen.press("RETURN");
  const frame = await screen.waitFor("Create a Tag");
  expect(frame).toContain("Work Sessions: Enter expands");
  expect(frame).toContain("Approve once or deny an approval");
  expect(frame).toContain("→ in the list");
  expect(frame).toContain("← at the start of a message");
  await screen.close();
});

test("an overlay sits in the middle of the screen, not at the top", async () => {
  current = setup(new FakeGateway(TAGS));
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Message lead");
  await screen.press("n", { ctrl: true });
  const rows = (await screen.waitFor("Esc close")).split("\n");
  const top = rows.findIndex((row) => row.includes("─New Tag─"));
  // The dialog's bottom border is the row after its last line of help.
  const bottom = rows.findIndex((row) => row.includes("Esc close")) + 1;
  const above = top;
  const below = 40 - 1 - bottom;
  expect(above).toBeGreaterThan(5);
  expect(Math.abs(above - below)).toBeLessThanOrEqual(1);
  await screen.close();
});

test("operators switch from a conversation to open work across a Tag and inspect the running turn", async () => {
  const fake = new FakeGateway(TAGS);
  fake.addTurn("lead", "Hello", "Good morning");
  fake.workSessions = [
    {
      workSessionId: "work/2",
      title: "Analyze pipeline",
      tagId: "lead",
      parentSessionId: "inbox:lead",
      runningRunId: "active",
      latestRunId: "follow",
      latestRunState: RunState.QUEUED,
    },
    {
      workSessionId: "work/3",
      title: "Draft proposal",
      tagId: "lead",
      parentSessionId: "project/session",
      projectId: "renewal",
      latestRunId: "proposal",
      latestRunState: RunState.SUCCEEDED,
      reportRunId: "reported",
    },
  ];
  fake.inbox = [
    {
      key: "approval/send",
      kind: InboxItemKind.APPROVAL,
      runId: "proposal",
      approval: {
        approvalId: "send",
        tagId: "lead",
        action: "send",
        resource: "proposal",
        summary: "Send draft",
      },
    },
  ];
  fake.activity.set("active", ["Read sales data"]);
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Good morning");
  await screen.press("ARROW_UP");
  await screen.waitFor("No turn of this conversation");
  await screen.press("a");
  const list = await screen.waitFor("Analyze pipeline");
  expect(list).toContain("working · follow-up queued");
  expect(list).toContain("waiting for approval");
  await screen.press("RETURN");
  const detail = await screen.waitFor("Read sales data");
  expect(detail).toContain("Tag inbox");
  expect(detail).not.toContain("Approval send");
  await screen.press("ARROW_DOWN");
  await screen.press("RETURN");
  expect(await screen.waitFor("Approval send")).toContain("Project renewal");
  await screen.press("a");
  expect(await screen.waitFor("No turn of this conversation")).not.toContain("Analyze pipeline");
  await screen.close();
});

test("conversation readers cannot switch to the operator work list", async () => {
  const fake = new FakeGateway(TAGS, "client:visitor");
  fake.addTurn("lead", "Hello", "Good morning");
  current = setup(fake);
  const screen = await render(current);
  await screen.waitFor("Good morning");
  await screen.press("ARROW_UP");
  expect(await screen.waitFor("No turn of this conversation")).not.toContain("a all open");
  await screen.press("a");
  await screen.waitFor("Work Sessions · conversation");
  await screen.close();
});

test("work guidance retries the running Run and separates cancellation, close and discard", async () => {
  const fake = new FakeGateway(TAGS);
  fake.addTurn("lead", "Hello", "Good morning");
  fake.workSessions = [
    {
      workSessionId: "work/1",
      title: "Pipeline review",
      tagId: "lead",
      parentSessionId: "conversation/lead",
      runningRunId: "active",
      latestRunId: "later",
      latestRunState: RunState.QUEUED,
    },
  ];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Good morning");
  await screen.press("ARROW_UP");
  await screen.waitFor("Pipeline review");
  fake.refuseGuidance = true;
  await screen.press("s");
  await screen.waitFor("Steer Run active");
  await screen.type("Review renewals");
  await screen.press("ARROW_LEFT");
  await screen.press("RETURN");
  await screen.waitFor("Enter retry");
  fake.refuseGuidance = false;
  await screen.press("RETURN");
  await screen.waitFor("Guidance queued for follow-up Run fallback");
  expect(fake.guidance).toHaveLength(2);
  expect(fake.guidance[0]).toMatchObject({ runId: "active", text: "Review renewals" });
  expect(fake.guidance[0]?.operationId).toBeTruthy();
  expect(fake.guidance[1]).toEqual(fake.guidance[0]);
  await screen.press("c");
  await screen.waitFor("Cancel Run active?");
  expect(fake.cancelled).toHaveLength(0);
  await screen.press("RETURN");
  await screen.waitFor("Cancelled Run active");
  expect(fake.cancelled).toEqual(["active"]);
  expect(fake.closures).toHaveLength(0);
  await screen.press("x");
  await screen.waitFor("Discard Session?");
  await screen.press("ESCAPE");
  await screen.waitFor("Enter expand");
  expect(fake.closures).toHaveLength(0);
  await screen.press("e");
  await screen.waitFor("may start landing");
  await screen.press("RETURN");
  await screen.waitFor("work/1 · closed");
  await screen.press("x");
  await screen.waitFor("withdraws pending changes");
  await screen.press("RETURN");
  await screen.waitFor("work/1 · closed: discarded");
  expect(fake.closures).toEqual([
    { workSessionId: "work/1", discard: false },
    { workSessionId: "work/1", discard: true },
  ]);
  await screen.close();
});

test("facts go to the work parent while decisions go through the matching Inbox approval", async () => {
  const fake = coordinated();
  fake.addTurn("lead", "Hello", "Good morning");
  fake.workSessions = [
    {
      workSessionId: "work/2",
      title: "Publish findings",
      tagId: "lead",
      parentSessionId: "conversation/lead",
      latestRunId: "run-a",
      latestRunState: RunState.SUCCEEDED,
    },
    {
      workSessionId: "work/1",
      title: "Pipeline review",
      tagId: "lead",
      parentSessionId: "conversation/lead",
      latestRunId: "run-fact",
      latestRunState: RunState.SUCCEEDED,
      question: "Which segment?",
      interventions: [{ actor: "operator:jules", action: "guided", runId: "run-fact", atMs: 1n }],
    },
  ];
  current = setup(fake);
  const screen = await render(current, { width: 120, height: 40 });
  await screen.waitFor("Good morning");
  await screen.press("ARROW_UP");
  await screen.waitFor("Pipeline review");
  await screen.press("f");
  expect(await screen.waitFor("Which segment?")).toContain("Messages cannot grant approval");
  await screen.type("Renewals");
  await screen.press("RETURN");
  await screen.waitFor("Sent to the parent");
  expect(fake.sent[0]?.text).toContain("continue_session for Work Session work/1");
  expect(fake.sent[0]?.text).toContain("Renewals");
  expect(fake.decisions).toHaveLength(0);
  await screen.press("RETURN");
  expect(await screen.waitFor("operator:jules guided run-fact")).not.toContain(
    "i approval in Inbox",
  );
  await screen.press("ARROW_UP");
  expect(await screen.waitFor("i approval in Inbox")).not.toContain("f ask parent");
  await screen.press("i");
  await screen.waitFor("lead asks to workstream:post on release");
  await screen.press("d");
  await screen.waitFor("Why is it denied?");
  await screen.type("Hold");
  await screen.press("RETURN");
  await screen.waitFor("Denied.");
  expect(fake.decisions).toEqual([{ approvalId: "ap-1", approve: false, reason: "Hold" }]);
  await screen.close();
});
