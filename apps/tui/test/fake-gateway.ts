/**
 * An in-memory Gateway for screen tests and benches: the services the terminal UI calls,
 * served through `createRouterTransport`, so `GatewayState`, the follow and the Watch run their
 * real code against it. A test drives it: a Tag replies, streams text, or a message arrives.
 */
import { Code, ConnectError, createClient, createRouterTransport } from "@connectrpc/connect";
import { Enrollments } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/placement_pb";
import {
  ProjectAttentionKind,
  ProjectOverviews,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/project_overview_pb";
import {
  ApprovalState,
  AttemptCleanup,
  AttemptDecision,
  type ConversationMessage,
  Conversations,
  type FollowConversationResponse,
  HarnessKind,
  HostPhase,
  Inbox,
  type InboxItemKind,
  LiveInputState,
  LiveInputs,
  NetworkLogs,
  Operator,
  OperatorEvents,
  ProjectStatus,
  Projects,
  type RunEvent,
  RunEventKind,
  RunState,
  Teams,
  type WatchEvent,
  WatchKind,
  WorkSessionCloseReason,
  WorkSessions,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import {
  ScheduleState,
  Schedules,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/schedules_pb";
import { WorkspaceLandings } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/workspace_landings_pb";
import type { CacheScope } from "../../client/src/node/cache";
import { type GatewayClient, Session } from "../../client/src/node/index";

type Init<T> = Partial<T> & Record<string, unknown>;

export interface FakeTag {
  tagId: string;
  name?: string;
  lead?: boolean;
  instructions?: string;
  harnessKind?: HarnessKind;
  allowedActions?: string[];
  workspaceId?: string;
}

export interface FakeProject {
  projectId: string;
  ownerTagId: string;
  outcome: string;
  status?: ProjectStatus;
  budgetLimitMinor?: bigint;
  budgetCurrency?: string;
  reportedSpendMinor?: bigint;
  startingRunId?: string;
  completionSummary?: string;
}

export interface FakeInboxItem {
  key: string;
  kind: InboxItemKind;
  runId: string;
  projectId?: string;
  reason?: string;
  question?: string;
  approval?: {
    approvalId: string;
    tagId: string;
    action: string;
    resource: string;
    summary: string;
  };
  attemptId?: string;
  uncertainAttempt?: {
    tagId: string;
    sessionId: string;
    blockedRuns: number;
    executionReport: { cleanup: AttemptCleanup; complete: boolean };
    autoResolveAtMs?: bigint;
    heldReason?: string;
  };
}

export interface FakeWorkSession {
  workSessionId: string;
  title: string;
  tagId: string;
  parentSessionId: string;
  latestRunId: string;
  latestRunState: RunState;
  runningRunId?: string;
  question?: string;
  interventions?: { actor: string; action: string; runId: string; atMs: bigint }[];
  projectId?: string;
  reportRunId?: string;
  headCommit?: string;
  baseCommit?: string;
  pullRequest?: string;
}

interface Turn {
  runId: string;
  order: number;
  prompt: string;
  state: RunState;
  result?: string;
  sentAtMs: number;
  events: { sequence: number; kind: RunEventKind; text: string }[];
  /** An uncertain turn's Attempt, which a decision names. */
  attemptId?: string;
}

/** Waits until a value is pushed or `signal` aborts. */
class Queue<T> {
  private items: T[] = [];
  private wake: (() => void) | undefined;
  private failure: Error | undefined;
  push(item: T) {
    this.items.push(item);
    this.wake?.();
  }
  /** Ends the stream with `error`, as a Gateway that went away does. */
  fail(error: Error) {
    this.failure = error;
    this.wake?.();
  }
  async *drain(signal: AbortSignal): AsyncGenerator<T> {
    for (;;) {
      while (this.items.length) yield this.items.shift() as T;
      if (this.failure) throw this.failure;
      if (signal.aborted) return;
      await new Promise<void>((resolve) => {
        this.wake = resolve;
        signal.addEventListener("abort", () => resolve(), { once: true });
      });
      this.wake = undefined;
      if (signal.aborted) return;
    }
  }
}

export class FakeGateway {
  readonly tags: FakeTag[];
  private turns = new Map<string, Turn[]>();
  private follows = new Map<string, Set<Queue<Init<FollowConversationResponse>>>>();
  private watches = new Set<Queue<Init<WatchEvent>>>();
  private nextRun = 0;
  /** While true, the Watch fails as a Gateway that stopped answering does. */
  private watchDown = false;
  /** Messages the Gateway accepted, in order. */
  readonly sent: { tagId: string; text: string; operationId: string }[] = [];
  /** When set, `SendMessage` fails with this message. */
  refuseSends: string | undefined;
  /** When true, a sent message gets an automatic reply. */
  autoReply = true;
  projectDetails: Record<string, unknown> = {};
  projects: FakeProject[] = [];
  /** Projects created through the Gateway, in order, with each request. */
  readonly createdProjects: Record<string, unknown>[] = [];
  /** When set, `CreateProject` answers with no started turn this many times. */
  unstartedProjects = 0;
  inbox: FakeInboxItem[] = [];
  readonly answers: { runId: string; text: string }[] = [];
  readonly decisions: { approvalId: string; approve: boolean; reason: string }[] = [];
  /** Decisions about uncertain Attempts, in order. */
  readonly resolutions: {
    runId: string;
    attemptId: string;
    decision: AttemptDecision;
    evidence: string;
    confirmedStopped: boolean;
  }[] = [];
  /** What the execution report of an uncertain Run says of cleanup. */
  uncertainCleanup = AttemptCleanup.CONFIRMED;
  readonly reviews: { projectId: string; approved: boolean; feedback: string }[] = [];
  teams: { teamId: string; name: string; memberTagIds: string[] }[] = [];
  posts: { postId: string; teamId: string; authorTagId: string; body: string; sequence: number }[] =
    [];
  workSessions: FakeWorkSession[] = [];
  readonly guidance: { runId: string; text: string; operationId: string }[] = [];
  refuseGuidance = false;
  readonly cancelled: string[] = [];
  readonly closures: { workSessionId: string; discard: boolean }[] = [];
  /** Activity lines of a Run, for `ListEvents`. */
  activity = new Map<string, string[]>();
  schedules: { scheduleId: string; tagId: string; note: string; state: ScheduleState }[] = [];
  networkLogs: {
    tagId: string;
    runId: string;
    allowed: number;
    denied: number;
    requests: { method: string; origin: string; path: string; allowed: boolean; reason?: string }[];
  }[] = [];
  /** Worker Hosts and the harnesses and Workspaces they offer. */
  hosts: { hostId: string; harnesses: HarnessKind[]; workspaces: string[] }[] = [
    { hostId: "laptop", harnesses: [HarnessKind.CODEX], workspaces: [] },
  ];
  /** Tags created through the Gateway, with each `PutTag` request. */
  readonly putTags: Record<string, unknown>[] = [];
  /** Follow-ups submitted to Projects' owners, answered at once. */
  readonly submitted: { tagId: string; sessionId: string; prompt: string; runId: string }[] = [];

  constructor(
    tags: FakeTag[],
    readonly principal = "operator:local",
  ) {
    this.tags = [...tags];
  }

  turnsOf(tagId: string): Turn[] {
    let turns = this.turns.get(tagId);
    if (!turns) {
      turns = [];
      this.turns.set(tagId, turns);
    }
    return turns;
  }

  /** Adds a finished turn: the person's prompt and the Tag's reply. */
  addTurn(tagId: string, prompt: string, result: string, sentAtMs = Date.now()) {
    const turns = this.turnsOf(tagId);
    const turn: Turn = {
      runId: `run-${++this.nextRun}`,
      order: turns.length + 1,
      prompt,
      state: RunState.SUCCEEDED,
      result,
      sentAtMs,
      events: [],
    };
    turns.push(turn);
    return turn;
  }

  private message(tagId: string, turn: Turn): Init<ConversationMessage> {
    return {
      run: {
        runId: turn.runId,
        tagId,
        sessionId: `conversation/${tagId}`,
        prompt: turn.prompt,
        state: turn.state,
        ...(turn.result !== undefined ? { result: turn.result } : {}),
        ...(turn.attemptId !== undefined ? { attemptId: turn.attemptId } : {}),
      } as never,
      order: BigInt(turn.order),
      sentAtMs: BigInt(turn.sentAtMs),
      events: turn.events.map((event) => ({
        sequence: BigInt(event.sequence),
        kind: event.kind,
        text: event.text,
        runId: turn.runId,
      })) as never as RunEvent[],
    };
  }

  private page(tagId: string, turns: Turn[], incremental: boolean) {
    return {
      messages: [...turns].reverse().map((turn) => this.message(tagId, turn)) as never,
      nextCursor: "",
      conversationId: `conversation-${tagId}`,
      incremental,
    };
  }

  private conversation(tagId: string) {
    const turns = this.turnsOf(tagId);
    const last = turns.at(-1);
    return {
      tagId,
      conversationId: `conversation-${tagId}`,
      sessionId: `conversation/${tagId}`,
      preview: last?.result ?? last?.prompt ?? "",
      previewFromTag: last?.result !== undefined,
      lastActivityAtMs: BigInt(last?.sentAtMs ?? 0),
      latestOrder: BigInt(last?.order ?? 0),
      readOrder: BigInt(this.read.get(tagId) ?? 0),
      unreadCount: turns.filter(
        (turn) => turn.result !== undefined && turn.order > (this.read.get(tagId) ?? 0),
      ).length,
      working: turns.some(
        (turn) => turn.state === RunState.RUNNING || turn.state === RunState.QUEUED,
      ),
    };
  }

  private read = new Map<string, number>();

  /** Pushes the turn's current state to every follow of its conversation, and a Watch change. */
  changed(tagId: string, turn: Turn, texts: { runId: string; text: string }[] = []) {
    for (const follow of this.follows.get(tagId) ?? []) {
      follow.push({ messages: this.page(tagId, [turn], true) as never, waits: [], texts } as never);
    }
    for (const watch of this.watches) {
      watch.push({
        resumeToken: `t${Date.now()}`,
        update: {
          case: "change",
          value: { kind: 3, tagId, sessionId: `conversation/${tagId}`, reason: 2 },
        },
      } as never);
    }
  }

  /** The Gateway stops answering the Watch (`true`), or answers again (`false`). */
  watchUnavailable(down: boolean) {
    this.watchDown = down;
    if (down)
      for (const watch of this.watches) watch.fail(new ConnectError("gone", Code.Unavailable));
  }

  /** Tells every Watch that `kind` changed, as a Project, Team or Work Session change does. */
  notify(change: {
    kind: WatchKind;
    tagId?: string;
    sessionId?: string;
    projectId?: string;
    teamId?: string;
  }) {
    for (const watch of this.watches) {
      watch.push({
        resumeToken: `t${Date.now()}`,
        update: { case: "change", value: { reason: 2, id: "x", ...change } },
      } as never);
    }
  }

  private projectMessage(project: FakeProject) {
    return {
      projectId: project.projectId,
      ownerTagId: project.ownerTagId,
      sessionId: `project/${project.projectId}`,
      outcome: project.outcome,
      status: project.status ?? ProjectStatus.WORKING,
      revision: 1n,
      ongoing: false,
      startingRunId: project.startingRunId ?? "",
      ...(project.budgetLimitMinor !== undefined
        ? { budgetLimitMinor: project.budgetLimitMinor, budgetCurrency: project.budgetCurrency }
        : {}),
      ...(project.reportedSpendMinor !== undefined
        ? { reportedSpendMinor: project.reportedSpendMinor }
        : {}),
      ...(project.completionSummary ? { completionSummary: project.completionSummary } : {}),
      createdBy: "operator:local",
    };
  }

  private workSessionMessage(work: FakeWorkSession) {
    return {
      workSessionId: work.workSessionId,
      title: work.title,
      parentTagId: work.tagId,
      parentSessionId: work.parentSessionId,
      starterRunId: "starter",
      tagId: work.tagId,
      latestRunId: work.latestRunId,
      latestRunState: work.latestRunState,
      runningRunId: work.runningRunId,
      question: work.question ? { text: work.question } : undefined,
      projectId: work.projectId,
      ...(work.reportRunId
        ? { reportRunId: work.reportRunId, reportRunState: RunState.SUCCEEDED }
        : {}),
      ...(work.headCommit
        ? {
            workspaceDelivery: {
              workspaceId: "app",
              baseCommit: work.baseCommit ?? "",
              headCommit: work.headCommit,
              committed: true,
              changedFiles: 2n,
            },
          }
        : {}),
      createdOrder: 1n,
    };
  }

  /** Streams `text` as the text the running turn is writing. */
  writing(tagId: string, runId: string, text: string) {
    for (const follow of this.follows.get(tagId) ?? []) {
      follow.push({ waits: [], texts: [{ runId, text }] } as never);
    }
  }

  /** The running turn finishes with `result`. */
  finish(tagId: string, runId: string, result: string) {
    const turn = this.turnsOf(tagId).find((candidate) => candidate.runId === runId);
    if (!turn) throw new Error(`no turn ${runId}`);
    turn.state = RunState.SUCCEEDED;
    turn.result = result;
    this.changed(tagId, turn, [{ runId, text: "" }]);
  }

  /** The Attempt of `runId` while its turn or inbox item is uncertain. */
  uncertainRun(runId: string): string | undefined {
    for (const turns of this.turns.values()) {
      const turn = turns.find((each) => each.runId === runId);
      if (turn?.state === RunState.UNCERTAIN) return turn.attemptId;
    }
    return this.inbox.find((item) => item.runId === runId && item.uncertainAttempt)?.attemptId;
  }

  /** A `GatewayClient` over this fake. */
  client(): GatewayClient {
    const fake = this;
    const transport = createRouterTransport((router) => {
      router.service(Enrollments, {
        whoAmI: () => ({ principal: fake.principal, role: 1 }),
      } as never);
      router.service(Operator, {
        cancelRun: ({ runId }: { runId: string }) => {
          fake.cancelled.push(runId);
          return { runId, state: RunState.CANCELLED };
        },
        listTags: () => ({
          tags: fake.tags.map((tag) => ({
            tagId: tag.tagId,
            name: tag.name ?? tag.tagId,
            instructions: tag.instructions ?? "Process requests",
            allowedActions: tag.allowedActions ?? [],
            revision: 1n,
            harnessKind: tag.harnessKind ?? HarnessKind.CODEX,
            lead: tag.lead ?? false,
            ...(tag.workspaceId
              ? { workspace: { workspaceId: tag.workspaceId, baseRef: "main", baseCommit: "" } }
              : {}),
          })),
          nextCursor: "",
        }),
        listHosts: () => ({
          hosts: fake.hosts.map((host) => ({
            hostId: host.hostId,
            phase: HostPhase.READY,
            harnessKind: host.harnesses[0] ?? HarnessKind.UNSPECIFIED,
            harnesses: host.harnesses.slice(1).map((harnessKind) => ({ harnessKind })),
            workspaceIds: host.workspaces,
          })),
          nextCursor: "",
        }),
        listEvents: (request: { runId: string; afterSequence: bigint }) => ({
          events: (fake.activity.get(request.runId) ?? [])
            .map((text, index) => ({
              runId: request.runId,
              sequence: BigInt(index + 1),
              kind: RunEventKind.ACTIVITY,
              text,
            }))
            .filter((event) => event.sequence > request.afterSequence),
        }),
        putTag: (request: Record<string, unknown> & { tagId: string; name?: string }) => {
          fake.putTags.push(request);
          fake.tags.push({ tagId: request.tagId, name: request.name || request.tagId });
          return {
            tagId: request.tagId,
            name: request.name || request.tagId,
            instructions: "",
            allowedActions: request["allowedActions"] ?? [],
            revision: 1n,
            harnessKind: request["harnessKind"] ?? HarnessKind.CODEX,
            lead: false,
          };
        },
        getTag: (request: { tagId: string }) => ({
          tagId: request.tagId,
          attention: { windowDays: 7, posted: 4, read: 3, answered: 1, quiet: 2 },
          idleProjects: [],
        }),
        resolveAttempt: (request: {
          runId: string;
          attemptId: string;
          decision: AttemptDecision;
          evidence: string;
          confirmedStopped: boolean;
        }) => {
          fake.resolutions.push({
            runId: request.runId,
            attemptId: request.attemptId,
            decision: request.decision,
            evidence: request.evidence,
            confirmedStopped: request.confirmedStopped,
          });
          fake.inbox = fake.inbox.filter((item) => item.runId !== request.runId);
          for (const [tagId, turns] of fake.turns) {
            const turn = turns.find((each) => each.runId === request.runId);
            if (!turn) continue;
            turn.state =
              request.decision === AttemptDecision.RETRY ? RunState.QUEUED : RunState.FAILED;
            delete turn.attemptId;
            fake.changed(tagId, turn);
          }
          return {
            runId: request.runId,
            attemptId: request.attemptId,
            decision: request.decision,
            evidence: request.evidence,
          };
        },
        submitRun: (request: { tagId: string; sessionId: string; prompt: string }) => {
          const runId = `run-${++fake.nextRun}`;
          fake.submitted.push({ ...request, runId });
          return {
            runId,
            tagId: request.tagId,
            sessionId: request.sessionId,
            state: RunState.QUEUED,
          };
        },
        getRun: (request: { runId: string }) => {
          if (request.runId === "fallback") return { runId: request.runId, state: RunState.QUEUED };
          const uncertain = fake.uncertainRun(request.runId);
          if (uncertain)
            return {
              runId: request.runId,
              state: RunState.UNCERTAIN,
              attemptId: uncertain,
              executionReport: { cleanup: fake.uncertainCleanup, complete: true },
            };
          const submitted = fake.submitted.find((run) => run.runId === request.runId);
          if (submitted)
            return {
              runId: request.runId,
              tagId: submitted.tagId,
              state: RunState.SUCCEEDED,
              result: `Noted: ${submitted.prompt}`,
            };
          return {
            runId: request.runId,
            state: RunState.SUCCEEDED,
            result: `The report of ${request.runId}`,
          };
        },
      } as never);
      router.service(ProjectOverviews, {
        getProjectOverview: (request: { projectId: string }) => {
          const found = fake.projects.find((project) => project.projectId === request.projectId);
          if (!found) throw new ConnectError("no Project", Code.NotFound);
          return {
            project: fake.projectMessage(found),
            attention:
              found.status === ProjectStatus.READY_FOR_REVIEW
                ? [{ kind: ProjectAttentionKind.REVIEW, message: "Ready for review" }]
                : [],
            ...fake.projectDetails,
          };
        },
      } as never);
      router.service(Projects, {
        listProjects: (request: { afterId: string }) => ({
          projects: fake.projects
            .filter((project) => !request.afterId || project.projectId > request.afterId)
            .map((project) => fake.projectMessage(project)),
        }),
        getProject: (request: { projectId: string }) => {
          const found = fake.projects.find((project) => project.projectId === request.projectId);
          if (!found) throw new ConnectError("no Project", Code.NotFound);
          return fake.projectMessage(found);
        },
        createProject: (
          request: Record<string, unknown> & {
            projectId: string;
            ownerTagId: string;
            outcome: string;
          },
        ) => {
          fake.createdProjects.push(request);
          let found = fake.projects.find((project) => project.projectId === request.projectId);
          if (!found) {
            found = {
              projectId: request.projectId,
              ownerTagId: request.ownerTagId,
              outcome: request.outcome,
              ...(request["budgetLimitMinor"] !== undefined
                ? {
                    budgetLimitMinor: request["budgetLimitMinor"] as bigint,
                    budgetCurrency: request["budgetCurrency"] as string,
                  }
                : {}),
            };
            fake.projects.push(found);
          }
          if (fake.unstartedProjects > 0) fake.unstartedProjects--;
          else found.startingRunId ||= `run-${++fake.nextRun}`;
          return fake.projectMessage(found);
        },
        reviewProject: (request: { projectId: string; approved: boolean; feedback: string }) => {
          fake.reviews.push({
            projectId: request.projectId,
            approved: request.approved,
            feedback: request.feedback,
          });
          const found = fake.projects.find((project) => project.projectId === request.projectId);
          if (!found) throw new ConnectError("no Project", Code.NotFound);
          found.status = request.approved ? ProjectStatus.COMPLETED : ProjectStatus.WORKING;
          return fake.projectMessage(found);
        },
      } as never);
      router.service(Inbox, {
        listItems: () => ({
          asOfMs: BigInt(Date.now()),
          items: fake.inbox.map((item) => ({
            key: item.key,
            occurrence: "1",
            kind: item.kind,
            projectId: item.projectId ?? "",
            runId: item.runId,
            operatorEligible: true,
            actionableSinceMs: BigInt(Date.now()),
            reason: item.reason ?? "",
            ...(item.question
              ? {
                  question: {
                    text: item.question,
                    askedAtMs: BigInt(Date.now()),
                    truncated: false,
                  },
                }
              : {}),
            ...(item.approval ? { approval: item.approval } : {}),
            ...(item.attemptId ? { attemptId: item.attemptId } : {}),
            ...(item.uncertainAttempt ? { uncertainAttempt: item.uncertainAttempt } : {}),
          })),
          nextCursor: "",
        }),
        getApproval: (request: { approvalId: string }) => {
          const item = fake.inbox.find(
            (entry) => entry.approval?.approvalId === request.approvalId,
          );
          const decided = fake.decisions.find((entry) => entry.approvalId === request.approvalId);
          return {
            approvalId: request.approvalId,
            action: item?.approval?.action ?? "workstream:post",
            resource: item?.approval?.resource ?? "",
            summary: item?.approval?.summary ?? "",
            canonicalArgumentsJson: '{"body":"The rollout is ready."}',
            state: decided
              ? decided.approve
                ? ApprovalState.APPROVED
                : ApprovalState.DENIED
              : ApprovalState.PENDING,
          };
        },
        answerQuestion: (request: { runId: string; text: string }) => {
          fake.answers.push({ runId: request.runId, text: request.text });
          fake.inbox = fake.inbox.filter((item) => item.runId !== request.runId);
          return { runId: `run-${++fake.nextRun}` };
        },
        decideApproval: (request: { approvalId: string; approve: boolean; reason: string }) => {
          fake.decisions.push({
            approvalId: request.approvalId,
            approve: request.approve,
            reason: request.reason,
          });
          const item = fake.inbox.find(
            (entry) => entry.approval?.approvalId === request.approvalId,
          );
          fake.inbox = fake.inbox.filter((entry) => entry !== item);
          return {
            approvalId: request.approvalId,
            action: item?.approval?.action ?? "workstream:post",
            resource: item?.approval?.resource ?? "",
            summary: item?.approval?.summary ?? "",
            canonicalArgumentsJson: "{}",
            state: request.approve ? ApprovalState.APPROVED : ApprovalState.DENIED,
          };
        },
      } as never);
      router.service(Teams, {
        listTeams: () => ({
          teams: fake.teams.map((team) => ({ ...team, revision: 1n })),
          nextCursor: "",
        }),
        listWorkstreamPosts: (request: { team: string }) => ({
          posts: fake.posts
            .filter((post) => post.teamId === request.team)
            .map((post) => ({
              ...post,
              toTagIds: [],
              sourceRunId: "",
              sequence: BigInt(post.sequence),
              createdAtMs: BigInt(Date.now()),
            })),
          nextCursor: "",
        }),
      } as never);
      router.service(LiveInputs, {
        queueInput: ({
          runId,
          text,
          operationId,
        }: {
          runId: string;
          text: string;
          operationId: string;
        }) => {
          fake.guidance.push({ runId, text, operationId });
          if (fake.refuseGuidance) throw new ConnectError("Receipt lost", Code.Unavailable);
          return { state: LiveInputState.REJECTED, followerRunId: "fallback" };
        },
      } as never);
      const getWork = (id: string) => {
        const work = fake.workSessions.find((entry) => entry.workSessionId === id);
        if (!work) throw new ConnectError("Missing work", Code.NotFound);
        return { ...fake.workSessionMessage(work), interventions: work.interventions };
      };
      router.service(WorkSessions, {
        get: ({ workSessionId }: { workSessionId: string }) => getWork(workSessionId),
        close: ({ workSessionId, discard }: { workSessionId: string; discard: boolean }) => {
          fake.closures.push({ workSessionId, discard });
          return {
            ...getWork(workSessionId),
            closedAtMs: 1n,
            closeReason: discard
              ? WorkSessionCloseReason.DISCARDED
              : WorkSessionCloseReason.OPERATOR,
          };
        },
        list: (request: { parentTagId: string; parentSessionId: string }) => ({
          workSessions: fake.workSessions
            .filter(
              (work) =>
                work.tagId === request.parentTagId &&
                (!request.parentSessionId || work.parentSessionId === request.parentSessionId),
            )
            .map((work) => fake.workSessionMessage(work)),
          nextCursor: "",
        }),
      } as never);
      router.service(WorkspaceLandings, {
        list: (request: { sessionId: string }) => {
          const work = fake.workSessions.find((entry) => entry.workSessionId === request.sessionId);
          return {
            landings: work?.pullRequest
              ? [
                  {
                    landingId: "landing-1",
                    sessionId: work.workSessionId,
                    branch: "",
                    target: "main",
                    createdOrder: 1n,
                    pullRequest: { repository: "acme/app", number: 7n, url: work.pullRequest },
                  },
                ]
              : [],
          };
        },
      } as never);
      const scheduleMessage = (schedule: (typeof fake.schedules)[number]) => ({
        scheduleId: schedule.scheduleId,
        tagId: schedule.tagId,
        note: schedule.note,
        state: schedule.state,
        atMs: BigInt(Date.now() + 3_600_000),
        createdBy: "run:1",
        fireCount: 0n,
        missedCount: 0n,
      });
      const changeSchedule =
        (state: ScheduleState | undefined) => (request: { scheduleId: string }) => {
          const schedule = fake.schedules.find((entry) => entry.scheduleId === request.scheduleId);
          if (!schedule) throw new ConnectError("no Schedule", Code.NotFound);
          if (state === undefined)
            fake.schedules = fake.schedules.filter((entry) => entry !== schedule);
          else schedule.state = state;
          fake.notify({ kind: WatchKind.SCHEDULE, tagId: schedule.tagId });
          return scheduleMessage(schedule);
        };
      router.service(Schedules, {
        list: (request: { tagId: string }) => ({
          schedules: fake.schedules
            .filter((schedule) => schedule.tagId === request.tagId)
            .map(scheduleMessage),
        }),
        pause: changeSchedule(ScheduleState.PAUSED),
        resume: changeSchedule(ScheduleState.ACTIVE),
        delete: changeSchedule(undefined),
      } as never);
      router.service(NetworkLogs, {
        list: (request: { tagId: string }) => ({
          logs: fake.networkLogs
            .filter((log) => log.tagId === request.tagId)
            .map((log) => ({
              runId: log.runId,
              attemptId: `${log.runId}-1`,
              log: {
                allowed: BigInt(log.allowed),
                denied: BigInt(log.denied),
                unrecorded: 0n,
                requests: log.requests.map((request) => ({
                  atMs: BigInt(Date.now()),
                  method: request.method,
                  origin: request.origin,
                  path: request.path,
                  allowed: request.allowed,
                  reason: request.reason ?? "",
                  status: request.allowed ? 200 : 0,
                  credential: "",
                })),
              },
            })),
        }),
      } as never);
      router.service(Conversations, {
        listConversations: () => ({
          conversations: fake.tags
            .filter((tag) => fake.turnsOf(tag.tagId).length > 0)
            .map((tag) => fake.conversation(tag.tagId)),
        }),
        listMessages: (request: { tagId: string; after: bigint; conversationId: string }) => {
          const turns = fake.turnsOf(request.tagId);
          if (request.conversationId) {
            return fake.page(
              request.tagId,
              turns.filter((turn) => turn.order > Number(request.after)),
              true,
            );
          }
          return fake.page(request.tagId, turns.slice(-50), false);
        },
        sendMessage: (request: { tagId: string; text: string; operationId: string }) => {
          if (fake.refuseSends) throw new Error(fake.refuseSends);
          fake.sent.push({
            tagId: request.tagId,
            text: request.text,
            operationId: request.operationId,
          });
          const turns = fake.turnsOf(request.tagId);
          const turn: Turn = {
            runId: `run-${++fake.nextRun}`,
            order: turns.length + 1,
            prompt: request.text,
            state: RunState.RUNNING,
            sentAtMs: Date.now(),
            events: [],
          };
          turns.push(turn);
          queueMicrotask(() => {
            fake.changed(request.tagId, turn);
            if (fake.autoReply)
              setTimeout(
                () => fake.finish(request.tagId, turn.runId, `Process requests: ${request.text}`),
                5,
              );
          });
          return fake.message(request.tagId, turn);
        },
        markConversationRead: (request: { tagId: string; order: bigint }) => {
          fake.read.set(request.tagId, Number(request.order));
          return fake.conversation(request.tagId);
        },
        async *followConversation(
          request: { tagId: string; after: bigint; conversationId: string },
          context: { signal: AbortSignal },
        ) {
          const queue = new Queue<Init<FollowConversationResponse>>();
          let set = fake.follows.get(request.tagId);
          if (!set) {
            set = new Set();
            fake.follows.set(request.tagId, set);
          }
          set.add(queue);
          try {
            const turns = fake.turnsOf(request.tagId);
            yield {
              messages: request.conversationId
                ? fake.page(
                    request.tagId,
                    turns.filter((turn) => turn.order > Number(request.after)),
                    true,
                  )
                : fake.page(request.tagId, turns.slice(-50), false),
              waits: [],
              texts: [],
            };
            yield* queue.drain(context.signal);
          } finally {
            set.delete(queue);
          }
        },
      } as never);
      router.service(OperatorEvents, {
        async *watch(_request: unknown, context: { signal: AbortSignal }) {
          if (fake.watchDown) throw new ConnectError("gone", Code.Unavailable);
          const queue = new Queue<Init<WatchEvent>>();
          fake.watches.add(queue);
          try {
            yield { resumeToken: "t0", update: { case: "heartbeat", value: {} } };
            yield* queue.drain(context.signal);
          } finally {
            fake.watches.delete(queue);
          }
        },
      } as never);
    });
    const services = {
      operator: createClient(Operator, transport),
      conversations: createClient(Conversations, transport),
      events: createClient(OperatorEvents, transport),
      enrollments: createClient(Enrollments, transport),
      projectOverviews: createClient(ProjectOverviews, transport),
      projects: createClient(Projects, transport),
      inbox: createClient(Inbox, transport),
      teams: createClient(Teams, transport),
      workSessions: createClient(WorkSessions, transport),
      liveInputs: createClient(LiveInputs, transport),
      workspaceLandings: createClient(WorkspaceLandings, transport),
      schedules: createClient(Schedules, transport),
      networkLogs: createClient(NetworkLogs, transport),
      negotiate: async () => 7,
      close: () => {},
    };
    return services as unknown as GatewayClient;
  }

  /** A session over this fake, as `GatewayState.adopt` takes it. */
  session(): Session {
    return new Session(this.client());
  }

  scope(gateway = "local test"): CacheScope {
    return { gateway, principal: this.principal };
  }
}
