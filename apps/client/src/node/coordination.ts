/**
 * Projects, the operator inbox, Teams and their Workstreams, and Work Sessions, read and acted
 * on through one Gateway client and converted to the view types of `@supertag/client/model`.
 * `GatewayState` runs these on its current connection.
 */
import { createHash, randomUUID } from "node:crypto";
import {
  ApprovalScope,
  ApprovalState,
  AttemptCleanup,
  AttemptDecision,
  InboxItemKind,
  LiveInputState,
  ProjectStatus,
  type Approval as ProtoApproval,
  type InboxItem as ProtoInboxItem,
  type Project as ProtoProject,
  type Team as ProtoTeam,
  type WorkSession as ProtoWorkSession,
  type WorkstreamPost as ProtoWorkstreamPost,
  RunEventKind,
  RunState,
  WorkSessionCloseReason,
} from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import type {
  ApprovalDetails,
  InboxItem,
  InboxKind,
  NewProject,
  Project,
  Team,
  UncertainAttempt,
  WorkBranch,
  WorkSession,
  WorkstreamPost,
} from "../model/coordination";
import { canContinueWorkSession, resolutionEvidence } from "../model/coordination";
import type { AttemptDecisionName, OrganizationEvent } from "../model/gateway";
import { closeReason, compact, enumName, num, optionalNum } from "./convert";
import { rpc, rpcError, statusOf } from "./errors";
import { Code, type GatewayClient } from "./sdk";
import { CALL, MAX_PAGES } from "./session";

const STATUSES: Record<number, Project["status"]> = {
  [ProjectStatus.WORKING]: "working",
  [ProjectStatus.BLOCKED]: "blocked",
  [ProjectStatus.LIMITED]: "limited",
  [ProjectStatus.READY_FOR_REVIEW]: "ready_for_review",
  [ProjectStatus.COMPLETED]: "completed",
  [ProjectStatus.CANCELLED]: "cancelled",
};

export function project(value: ProtoProject): Project {
  const limit = optionalNum(value.budgetLimitMinor);
  return compact({
    projectId: value.projectId,
    ownerTagId: value.ownerTagId,
    sessionId: value.sessionId,
    outcome: value.outcome,
    status: STATUSES[value.status] ?? "unspecified",
    revision: num(value.revision),
    ongoing: value.ongoing,
    startingRunId: value.startingRunId,
    deadlineMs: optionalNum(value.deadlineMs),
    budget:
      limit === undefined ? undefined : { minor: limit, currency: value.budgetCurrency ?? "" },
    spentMinor: optionalNum(value.reportedSpendMinor),
    pausedAtMs: optionalNum(value.pausedAtMs),
    idleSinceMs: optionalNum(value.idleSinceMs),
    completionSummary: value.completionSummary || undefined,
    createdBy: value.createdBy,
  } as Project);
}

const KINDS: Record<number, InboxKind> = {
  [InboxItemKind.QUESTION]: "question",
  [InboxItemKind.APPROVAL]: "approval",
  [InboxItemKind.PROJECT_BUDGET]: "budget",
  [InboxItemKind.PROJECT_LIMIT]: "limit",
  [InboxItemKind.RUN_ATTENTION]: "attention",
  [InboxItemKind.MCP_LOGIN]: "mcp_login",
  [InboxItemKind.TEAM_HALT]: "team_halt",
  [InboxItemKind.CREDENTIAL_EXPIRY]: "credential_expiry",
};

/** What the execution report says of an Attempt's cleanup, as one word: `confirmed`. */
function cleanupWord(value: AttemptCleanup | undefined): string {
  return enumName(AttemptCleanup, value ?? AttemptCleanup.UNSPECIFIED);
}

function uncertainAttempt(
  value: NonNullable<ProtoInboxItem["uncertainAttempt"]>,
): UncertainAttempt {
  const autoResolveAtMs = num(value.autoResolveAtMs);
  return compact({
    tagId: value.tagId,
    sessionId: value.sessionId,
    blockedRuns: value.blockedRuns,
    cleanup: cleanupWord(value.executionReport?.cleanup),
    complete: value.executionReport?.complete ?? false,
    autoResolveAtMs: autoResolveAtMs > 0 ? autoResolveAtMs : undefined,
    heldReason: value.heldReason || undefined,
  } as UncertainAttempt);
}

export function inboxItem(item: ProtoInboxItem): InboxItem {
  const approval = item.approval;
  let summary = approval?.action ?? "";
  if (approval?.resource) summary += ` on ${approval.resource}`;
  if (approval?.summary && approval.summary !== summary) summary += ` · ${approval.summary}`;
  return compact({
    key: item.key,
    kind: KINDS[item.kind] ?? "attention",
    projectId: item.projectId,
    runId: item.runId,
    attemptId: item.attemptId,
    reason: item.reason,
    actionableSinceMs: num(item.actionableSinceMs),
    question: item.question
      ? {
          text: item.question.text,
          askedAtMs: num(item.question.askedAtMs),
          truncated: item.question.truncated,
        }
      : undefined,
    approval: approval
      ? { approvalId: approval.approvalId, tagId: approval.tagId, summary }
      : undefined,
    uncertain: item.uncertainAttempt ? uncertainAttempt(item.uncertainAttempt) : undefined,
  } as InboxItem);
}

export function approvalDetails(value: ProtoApproval): ApprovalDetails {
  let args = value.canonicalArgumentsJson;
  try {
    args = JSON.stringify(JSON.parse(args), null, 2);
  } catch {
    // Shown as the Gateway sent it.
  }
  return {
    approvalId: value.approvalId,
    action: value.action,
    resource: value.resource,
    summary: value.summary,
    arguments: args,
    pending: value.state === ApprovalState.PENDING,
    state: enumName(ApprovalState, value.state),
  };
}

export function team(value: ProtoTeam): Team {
  return compact({
    teamId: value.teamId,
    name: value.name || value.teamId,
    memberTagIds: [...value.memberTagIds],
    revision: num(value.revision),
  } as Team);
}

export function workstreamPost(value: ProtoWorkstreamPost): WorkstreamPost {
  return {
    postId: value.postId,
    teamId: value.teamId,
    authorTagId: value.authorTagId,
    toTagIds: [...value.toTagIds],
    body: value.body,
    sequence: num(value.sequence),
    createdAtMs: num(value.createdAtMs),
  };
}

export function workSession(value: ProtoWorkSession): WorkSession {
  const delivery = value.workspaceDelivery;
  const question = value.question;
  return compact({
    workSessionId: value.workSessionId,
    title: value.title,
    tagId: value.tagId,
    parentTagId: value.parentTagId,
    interventions: value.interventions?.length
      ? value.interventions.map(({ actor, action, runId, atMs }) => ({
          actor,
          action,
          runId,
          atMs: num(atMs),
        }))
      : undefined,
    parentSessionId: value.parentSessionId,
    starterRunId: value.starterRunId,
    latestRunId: value.latestRunId,
    latestRunState: enumName(RunState, value.latestRunState),
    runningRunId: value.runningRunId,
    reportRunId: value.reportRunId,
    reportRunState:
      value.reportRunId === undefined ? undefined : enumName(RunState, value.reportRunState),
    projectId: value.projectId,
    delivery:
      delivery && (delivery.headCommit !== "" || delivery.workspaceId !== "")
        ? {
            workspaceId: delivery.workspaceId,
            baseCommit: delivery.baseCommit,
            headCommit: delivery.headCommit,
            committed: delivery.committed,
            changedFiles: num(delivery.changedFiles),
          }
        : undefined,
    question:
      question && question.text !== "" && question.answerRunId === undefined
        ? question.text
        : undefined,
    closedAtMs: optionalNum(value.closedAtMs),
    closeReason: value.closedAtMs === undefined ? undefined : closeReason(value.closeReason),
  } as WorkSession);
}

/** An operation ID for a call the Gateway accepts at most once. */
export const operationId = () => randomUUID();

/** The open Projects the caller can see, a page at a time. */
export async function listProjects(client: GatewayClient): Promise<Project[]> {
  const PAGE = 50;
  const found: Project[] = [];
  let after = "";
  for (let page = 0; page < MAX_PAGES; page++) {
    const listed = (
      await rpc(() => client.projects.listProjects({ limit: PAGE, afterId: after }, CALL))
    ).projects;
    found.push(...listed.map(project));
    const last = listed.at(-1)?.projectId;
    if (listed.length < PAGE || last === undefined || last === after) break;
    after = last;
  }
  return found;
}

export async function getProject(client: GatewayClient, projectId: string) {
  const read = await rpc(() => client.projects.getProject({ projectId }, CALL));
  if (read.projectId !== projectId) throw "The Gateway returned a different Project.";
  return project(read);
}

/** A refusal the Gateway words for the person, such as an owner with no Worker Host, is shown. */
function said(error: unknown): string {
  const { code, message } = statusOf(error);
  if (code === Code.FailedPrecondition || code === Code.NotFound) {
    const reason = [...message.replace(/\p{Cc}/gu, "")].slice(0, 400).join("").trim();
    if (reason !== "") return reason;
  }
  if (code === Code.PermissionDenied) return "Only an operator can do that.";
  return rpcError(error);
}

/**
 * Creates a Project, which starts its owner's first turn. The same ID again is the same
 * request, so a retry after it could not start starts it rather than making another.
 */
export async function createProject(client: GatewayClient, created: NewProject) {
  const read = await rpc(
    () =>
      client.projects.createProject(
        {
          operationId: created.projectId,
          projectId: created.projectId,
          ownerTagId: created.ownerTagId,
          outcome: created.outcome,
          ...(created.budget
            ? {
                budgetLimitMinor: BigInt(created.budget.minor),
                budgetCurrency: created.budget.currency,
              }
            : {}),
        },
        CALL,
      ),
    said,
  );
  return project(read);
}

/** Sends a follow-up to a Project's owner in the Project's Session; returns its Run. */
export async function messageProject(client: GatewayClient, projectId: string, text: string) {
  const read = await getProject(client, projectId);
  const run = await rpc(
    () =>
      client.operator.submitRun(
        {
          tagId: read.ownerTagId,
          sessionId: read.sessionId,
          operationId: operationId(),
          prompt: text,
        },
        CALL,
      ),
    said,
  );
  return { runId: run.runId, tagId: run.tagId };
}

/** Approves a Project ready for review, or asks for changes with feedback. */
export async function reviewProject(
  client: GatewayClient,
  projectId: string,
  approved: boolean,
  feedback: string,
) {
  return project(
    await rpc(
      () =>
        client.projects.reviewProject(
          { projectId, operationId: operationId(), approved, feedback },
          CALL,
        ),
      said,
    ),
  );
}

/** What a Run says now: its state and, once it finished, its result. */
export async function runResult(client: GatewayClient, runId: string) {
  const run = await rpc(() => client.operator.getRun({ runId }, CALL));
  return { state: enumName(RunState, run.state), result: run.result ?? "" };
}

/** Briefly wait for a live receipt. A slow or unavailable receipt never undoes admission. */
export async function steerRun(
  client: GatewayClient,
  runId: string,
  text: string,
  operationId: string,
) {
  let input = await rpc(() => client.liveInputs.queueInput({ runId, text, operationId }, CALL));
  for (let attempt = 0; attempt < 4; attempt++) {
    if (input.state !== LiveInputState.PENDING && input.state !== LiveInputState.DISPATCHING) break;
    await new Promise((resolve) => setTimeout(resolve, 250));
    const receipt = await client.liveInputs
      .getInput({ inputId: input.inputId }, { timeoutMs: 500 })
      .catch(() => undefined);
    if (!receipt || receipt.inputId !== input.inputId) break;
    input = receipt;
  }
  const state = enumName(LiveInputState, input.state);
  const { followerRunId } = input;
  // Replaying the same input after closure returns its original offer. Its follow-up
  // may already have run or been cancelled. Never requeue to learn its status.
  if (followerRunId && ["rejected", "withdrawn", "retried"].includes(state)) {
    const follower = await client.operator
      .getRun({ runId: followerRunId }, { timeoutMs: 1000 })
      .catch(() => undefined);
    const followerState =
      follower?.runId === followerRunId ? enumName(RunState, follower.state) : "unknown";
    return { state, followerRunId, followerState };
  }
  return { state, followerRunId };
}

export async function cancelRun(client: GatewayClient, runId: string) {
  const run = await rpc(() => client.operator.cancelRun({ runId }, CALL));
  if (run.runId !== runId || run.state !== RunState.CANCELLED)
    throw "The Run could not be cancelled. Refresh to see its state.";
}

export async function closeWorkSession(
  client: GatewayClient,
  workSessionId: string,
  discard: boolean,
) {
  const closed = await rpc(() =>
    client.workSessions.close({ workSessionId, discard, deliveryPulled: false }, CALL),
  );
  if (closed.workSessionId !== workSessionId || closed.closedAtMs === undefined)
    throw "The Gateway did not confirm closure. Refresh the Work Session.";
  if (discard && closed.closeReason !== WorkSessionCloseReason.DISCARDED)
    throw "The Work Session already closed. Check its delivery before assuming changes were discarded.";
  return workSession(closed);
}

/** Only the parent Attempt can continue work. Request a relay in its original audience. */
export async function continueWorkSession(
  client: GatewayClient,
  workSessionId: string,
  text: string,
  operationId: string,
) {
  const work = await getWorkSession(client, workSessionId);
  if (!canContinueWorkSession(work)) throw "This Work Session cannot continue from here.";
  if (!text.trim() || text.trim().length > 8000) throw "Use 1 to 8,000 characters for a follow-up.";
  const { parentTagId: tagId, parentSessionId: sessionId } = work;
  const prompt = `Please relay this message using continue_session for Work Session ${workSessionId}. This message grants no permission.\n\n${text.trim()}`;
  if (work.projectId) {
    const owner = await getProject(client, work.projectId);
    if (owner.ownerTagId !== tagId || owner.sessionId !== sessionId)
      throw "The Project owner no longer matches the Work Session's parent.";
    const run = await rpc(() =>
      client.operator.submitRun({ tagId, sessionId, prompt, operationId }, CALL),
    );
    return { runId: run.runId };
  }
  // SendMessage addresses the caller's current conversation by Tag alone.
  const page = await rpc(() => client.conversations.listConversations({}, CALL));
  if (!page.conversations.some((c) => c.tagId === tagId && c.sessionId === sessionId))
    throw "Continue this Work Session from its original conversation.";
  const message = await rpc(() =>
    client.conversations.sendMessage({ tagId, text: prompt, operationId }, CALL),
  );
  if (!message.run || message.run.sessionId !== sessionId)
    throw "The parent conversation changed. Check its messages before trying again.";
  return { runId: message.run.runId };
}

/** The inbox items an operator decides, oldest first, as the Gateway orders them. */
export async function listInbox(client: GatewayClient): Promise<InboxItem[]> {
  const items: InboxItem[] = [];
  let cursor = "";
  for (let page = 0; page < MAX_PAGES; page++) {
    const listed = await rpc(() => client.inbox.listItems({ pageSize: 100, cursor }, CALL));
    items.push(...listed.items.filter((item) => item.operatorEligible).map(inboxItem));
    if (listed.nextCursor === "" || listed.nextCursor === cursor) break;
    cursor = listed.nextCursor;
  }
  return items;
}

export async function getApproval(client: GatewayClient, approvalId: string) {
  const read = await rpc(() => client.inbox.getApproval({ approvalId }, CALL));
  if (read.approvalId !== approvalId) throw "The Gateway returned a different approval.";
  return approvalDetails(read);
}

/** Answers a question; the owner's next turn in the same Session reads it. */
export async function answerQuestion(client: GatewayClient, runId: string, text: string) {
  const run = await rpc(
    () => client.inbox.answerQuestion({ runId, operationId: operationId(), text }, CALL),
    said,
  );
  return { runId: run.runId };
}

/**
 * Decides about an uncertain Attempt from `app`, as `principal`, once its Worker Host
 * confirmed it stopped: the Gateway refuses a decision without that confirmation from anyone but
 * an operator who checked the host, so the app never claims it. The evidence names the app, the
 * caller, and the execution report's cleanup and completeness.
 */
export async function resolveAttempt(
  client: GatewayClient,
  runId: string,
  attemptId: string,
  decision: AttemptDecisionName,
  app: string,
  principal: string,
): Promise<{ state: string }> {
  const run = await rpc(() => client.operator.getRun({ runId }, CALL));
  if (enumName(RunState, run.state) !== "uncertain" || run.attemptId !== attemptId)
    throw "This turn no longer waits for a decision.";
  const report = run.executionReport;
  if (report?.cleanup !== AttemptCleanup.CONFIRMED)
    throw `Its Worker Host has not confirmed this turn stopped. An operator who checked the host can resolve it: supertag run resolve-attempt ${runId} ${attemptId} --decision ${decision} --confirmed-stopped --evidence TEXT`;
  const evidence = resolutionEvidence(app, principal, {
    cleanup: cleanupWord(report.cleanup),
    complete: report.complete,
  });
  await rpc(
    () =>
      client.operator.resolveAttempt(
        {
          runId,
          attemptId,
          operationId: operationId(),
          decision: decision === "retry" ? AttemptDecision.RETRY : AttemptDecision.FAILED,
          evidence,
          confirmedStopped: false,
        },
        CALL,
      ),
    said,
  );
  return { state: decision === "retry" ? "queued" : "failed" };
}

/** Approves an approval request once, or denies it with a reason. */
export async function decideApproval(
  client: GatewayClient,
  approvalId: string,
  approve: boolean,
  reason: string,
) {
  return approvalDetails(
    await rpc(
      () =>
        client.inbox.decideApproval(
          {
            approvalId,
            operationId: operationId(),
            approve,
            scope: approve ? ApprovalScope.ONCE : ApprovalScope.UNSPECIFIED,
            reason,
          },
          CALL,
        ),
      said,
    ),
  );
}

export async function listTeams(client: GatewayClient): Promise<Team[]> {
  const teams: Team[] = [];
  let cursor = "";
  for (let page = 0; page < MAX_PAGES; page++) {
    const listed = await rpc(() => client.teams.listTeams({ limit: 100, cursor }, CALL));
    teams.push(...listed.teams.map(team));
    if (listed.nextCursor === "" || listed.nextCursor === cursor) break;
    cursor = listed.nextCursor;
  }
  return teams;
}

/** A Team's newest Workstream posts, oldest first: at most `limit`. */
export async function workstreamPosts(
  client: GatewayClient,
  teamId: string,
  limit = 20,
): Promise<WorkstreamPost[]> {
  const posts: WorkstreamPost[] = [];
  let cursor = "";
  for (let page = 0; page < MAX_PAGES; page++) {
    const listed = await rpc(() =>
      client.teams.listWorkstreamPosts({ team: teamId, limit: 100, cursor }, CALL),
    );
    posts.push(...listed.posts.map(workstreamPost));
    if (listed.nextCursor === "" || listed.nextCursor === cursor) break;
    cursor = listed.nextCursor;
  }
  return posts.sort((a, b) => a.sequence - b.sequence).slice(-limit);
}

/** The Work Sessions the turns of a Tag's Session started, the oldest first. */
export async function listWorkSessions(
  client: GatewayClient,
  parentTagId: string,
  parentSessionId: string,
): Promise<WorkSession[]> {
  const found: WorkSession[] = [];
  let cursor = "";
  for (let page = 0; page < MAX_PAGES; page++) {
    const listed = await rpc(() =>
      client.workSessions.list({ parentTagId, parentSessionId, limit: 100, cursor }, CALL),
    );
    found.push(...listed.workSessions.map(workSession));
    if (listed.nextCursor === "" || listed.nextCursor === cursor) break;
    cursor = listed.nextCursor;
  }
  // A continuation can move a row between pages. Keep a single row per Session.
  const sessions = [...new Map(found.map((work) => [work.workSessionId, work])).values()];
  if (!parentSessionId && sessions.length) {
    // Only the operator's open list may query the operator inbox. Never associate
    // requests by Tag or Project alone: several Sessions can be waiting there.
    const byRun = new Map(sessions.map((work) => [work.latestRunId, work]));
    for (const work of sessions) if (work.runningRunId) byRun.set(work.runningRunId, work);
    for (const item of await listInbox(client)) {
      const work = byRun.get(item.runId);
      if (work && item.approval && item.approval.tagId === work.tagId) {
        work.approvals ??= [];
        work.approvals.push({
          approvalId: item.approval.approvalId,
          summary: item.approval.summary,
        });
      }
    }
  }
  return sessions;
}

export async function getWorkSession(client: GatewayClient, workSessionId: string) {
  const read = await rpc(() => client.workSessions.get({ workSessionId }, CALL));
  if (read.workSessionId !== workSessionId) throw "The Gateway returned a different Work Session.";
  return workSession(read);
}

/**
 * The branch a Session's changes land on, as the Control Plane and Worker Host name it:
 * `supertag/session/` and the SHA-256 of the JSON pair `[tag, session]`.
 */
export function sessionBranch(tagId: string, sessionId: string): string {
  const pair = JSON.stringify([tagId, sessionId]);
  return `supertag/session/${createHash("sha256").update(pair).digest("hex")}`;
}

/**
 * Where a Work Session's delivered changes are: its branch, the commits the Worker recorded, and
 * the pull request its latest review landing opened. Nothing before it delivered a commit.
 */
export async function workBranch(
  client: GatewayClient,
  work: WorkSession,
): Promise<WorkBranch | undefined> {
  const delivery = work.delivery;
  if (!delivery || delivery.headCommit === "" || delivery.headCommit === delivery.baseCommit) {
    return undefined;
  }
  const branch: WorkBranch = {
    branch: sessionBranch(work.tagId, work.workSessionId),
    baseCommit: delivery.baseCommit,
    headCommit: delivery.headCommit,
  };
  const landings = await client.workspaceLandings
    .list({ sessionId: work.workSessionId, limit: 20 }, CALL)
    .then((listed) => listed.landings)
    .catch(() => []);
  const latest = [...landings].sort((a, b) => Number(b.createdOrder - a.createdOrder));
  const reviewed = latest.find((landing) => landing.pullRequest?.url);
  if (reviewed?.pullRequest?.url) branch.pullRequest = reviewed.pullRequest.url;
  const target = latest.find((landing) => landing.target !== "")?.target;
  if (target) branch.baseRef = target;
  const landed = latest.find((landing) => landing.branch !== "")?.branch;
  if (landed) branch.branch = landed;
  return branch;
}

/** The commands and tools a Run ran, as its activity lines, oldest first. */
export async function runActivity(client: GatewayClient, runId: string): Promise<string[]> {
  const lines: string[] = [];
  let after = 0n;
  for (let page = 0; page < MAX_PAGES; page++) {
    const listed = (
      await rpc(() => client.operator.listEvents({ runId, afterSequence: after, limit: 32 }, CALL))
    ).events;
    for (const event of listed) {
      if (event.sequence > after) after = event.sequence;
      if (event.kind === RunEventKind.ACTIVITY && event.text.trim() !== "") lines.push(event.text);
    }
    if (listed.length < 32) break;
  }
  return lines;
}

/** Expose activity, never raw Run prompts, replies, instructions or direct messages. */
export async function organizationActivity(client: GatewayClient): Promise<OrganizationEvent[]> {
  const [projects, page] = await Promise.all([
    listProjects(client),
    rpc(() => client.operator.listRuns({ limit: 100 }, CALL)),
  ]);
  const rows: OrganizationEvent[] = projects.map((p) => ({
    id: `project-${p.projectId}`,
    tagId: p.ownerTagId,
    kind: "Project",
    state: p.status,
    at: 0,
    detail: p.projectId,
  }));
  for (const run of page.runs) {
    const session = run.sessionId;
    if (session.startsWith("conversation/")) continue;
    const project = projects.find((p) => p.sessionId === session && p.ownerTagId === run.tagId);
    const delivery = run.workspaceDelivery;
    let kind = "Run";
    if (project) kind = "Project update";
    else if (session.startsWith("work/")) kind = "Work Session";
    else if (session.startsWith("inbox:")) kind = "Internal message";
    else if (session.startsWith("memory:")) kind = "Memory review";
    else if (session.startsWith("system-")) kind = "System update";
    else if (session.startsWith("discover-")) kind = "Discovery";
    else if (session.startsWith("staffing-")) kind = "Team selection";
    else if (session.startsWith("delegate-")) kind = "Delegation";
    else if (session.startsWith("evaluation-")) kind = "Retrospective";
    else if (session.startsWith("publish-")) kind = "Publication decision";
    else if (session.startsWith("merge-")) kind = "Merge decision";
    else if (session.startsWith("ci-")) kind = "CI review";
    const link =
      kind === "System update"
        ? run.result?.match(/https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/)?.[0]
        : undefined;
    rows.push({
      id: run.runId,
      tagId: run.tagId,
      kind,
      state: enumName(RunState, run.state),
      at: Number(run.finishedAtMs ?? run.startedAtMs ?? run.acceptedAtMs ?? 0),
      detail: [
        project?.projectId ?? run.workspace?.workspaceId,
        delivery?.committed ? delivery.headCommit.slice(0, 8) : undefined,
        link,
      ]
        .filter(Boolean)
        .join(" · "),
    });
  }
  return rows.sort((a, b) => b.at - a.at);
}
