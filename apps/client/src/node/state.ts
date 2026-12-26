/**
 * The main process's Gateway connection. One connection is current at a time; its `connectionId` is a generation counter the window sends
 * with every call. A call for an older generation is refused, and a result that arrives after
 * the connection changed is dropped, so nothing of one Gateway reaches a view of another.
 * Switching ends the Watch and every follow of the connection it replaces.
 */

import { hostname } from "node:os";
import {
  HostPhase,
  type WorkerHostStatus,
} from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import type {
  ApprovalDetails,
  InboxItem,
  NewProject,
  Project,
  Team,
  WorkBranch,
  WorkSession,
  WorkstreamPost,
} from "../model/coordination";
import type {
  AttemptDecisionName,
  Conversation,
  FollowUpdate,
  GatewayActivation,
  GatewayList,
  HostPhases,
  Message,
  MessagePage,
  NetworkLog,
  ReadMessages,
  RunEvent,
  RunFilesPlace,
  Schedule,
  ScheduleAction,
  Tag,
  TagActivity,
  WatchUpdate,
} from "../model/gateway";
import type { NewTag, TagOptions } from "../model/tag-admin";
import { CACHE_ERROR, type CacheScope, entryPath, readEntry, validKey, writeEntry } from "./cache";
import { conversation, event, message, messages, tag } from "./convert";
import * as coordination from "./coordination";
import { activity, networkLog, schedule } from "./details";
import { endpoint, gatewayOrigin, type Target } from "./endpoint";
import { CONNECT_FIRST, CONNECTION_CHANGED, checkBearer, rpc, rpcError, statusOf } from "./errors";
import { Cursor, runFollow } from "./follow";
import { type DiscoverLocal, discover, LOCAL, status } from "./local";
import { branchToFollow, optionsOf, putTagRequest, workspaceRequest } from "./new-tag";
import { loadProfiles, type Profiles, saveProfiles, storeDirectory } from "./profiles";
import { getProjectOverview } from "./project-overview";
import { place } from "./run-files";
import { Code } from "./sdk";
import { CALL, isAuthKey, MAX_PAGES, Session, type SessionOptions, type Tls } from "./session";
import type { Updates } from "./streams";
import { runWatch } from "./watch";

/** The most events one `ListEvents` call returns. */
const EVENT_PAGE = 32;

export interface GatewayStateOptions extends SessionOptions {
  /** `gateways.json`, which the CLI also reads. */
  readonly store: string;
  /** Where cached conversations live. */
  readonly cache: string;
  /** Finds the local Gateway with the app's CLI. */
  readonly discoverLocal: DiscoverLocal;
  /** The name this device enrolls under with a User's invite key; the host name by default. */
  readonly deviceName?: () => string;
}

/** A Gateway to connect to directly, as `GatewayState.connectTo` takes it. */
export interface DirectConnection {
  /** What the connection is shown as: `local` or the saved origin. */
  readonly shown: string;
  /** The cache identity: the origin, or `local` and the state directory. */
  readonly gateway: string;
  readonly url: string;
  readonly token: string;
  readonly tls?: Tls;
  /** The local services' state directory, for the local Gateway. */
  readonly localState?: string;
}

export interface DirectActivation {
  connectionId: string;
  principal: string;
  tags: Tag[];
  scope: CacheScope;
}

/** A stream the window receives until it stops. */
export interface Subscriber<U> extends Updates<U> {
  /** Runs once the window stops receiving: its stop call, or the window reset. */
  onEnd(stop: () => void): void;
  /** The stream ended on the main side; the window drops its callback. */
  end(): void;
}

/** A Worker Host phase by the name a status line shows it under. */
function hostPhase(phase: HostPhase): string {
  switch (phase) {
    case HostPhase.PENDING:
      return "pending";
    case HostPhase.READY:
      return "ready";
    case HostPhase.BUSY:
      return "busy";
    case HostPhase.SUPPRESSED:
      return "suppressed";
    case HostPhase.OFFLINE:
      return "unreachable";
    case HostPhase.DRAINING:
      return "draining";
    case HostPhase.REVOKED:
      return "revoked";
    default:
      return "unknown";
  }
}

interface Registration {
  id: string;
  stop: AbortController;
}

/** This machine's host name as a client name: letters, digits, hyphens, underscores and dots. */
export function deviceName(name: string = hostname()): string {
  const cleaned = [...name]
    .map((c) => (/^[A-Za-z0-9._-]$/u.test(c) ? c : "-"))
    .slice(0, 250)
    .join("");
  return cleaned === "" ? "device" : cleaned;
}

export class GatewayState {
  private generation = 0;
  private session: Session | undefined;
  private origin: string | undefined;
  private localState: string | undefined;
  private cacheScope: CacheScope | undefined;
  private watch: Registration | undefined;
  private watchEpoch = 0;
  private follows = new Map<string, AbortController>();
  private nextFollow = 0;
  /** Orders connection changes, as the Rust app's mutex did. */
  private changes: Promise<unknown> = Promise.resolve();

  constructor(private readonly options: GatewayStateOptions) {}

  private serial<T>(change: () => Promise<T>): Promise<T> {
    const run = this.changes.then(change, change);
    this.changes = run.catch(() => {});
    return run;
  }

  /** Drops the current connection: the window reloaded or closed. */
  disconnect(): void {
    this.replace();
  }

  /** Ends the current connection and returns the next generation. */
  private replace(): number {
    this.generation += 1;
    this.session?.close();
    this.session = undefined;
    this.origin = undefined;
    this.localState = undefined;
    this.cacheScope = undefined;
    this.watch?.stop.abort();
    this.watch = undefined;
    this.watchEpoch = 0;
    for (const follow of this.follows.values()) follow.abort();
    this.follows.clear();
    return this.generation;
  }

  /** Makes `session` current; exported for tests that need a session without a Gateway. */
  adopt(session: Session, origin: string, scope: CacheScope, localState?: string): string {
    const connectionId = String(this.replace());
    this.session = session;
    this.origin = origin;
    this.cacheScope = scope;
    this.localState = localState;
    return connectionId;
  }

  private currentSession(connectionId: string): Session {
    const session = this.session;
    if (session === undefined) throw CONNECT_FIRST;
    if (String(this.generation) !== connectionId) throw CONNECTION_CHANGED;
    return session;
  }

  /**
   * Runs `work` on the connection the window names, and returns its result only if that
   * connection is still current when it finishes.
   */
  private async call<T>(connectionId: string, work: (session: Session) => Promise<T>): Promise<T> {
    const session = this.currentSession(connectionId);
    let value: T;
    try {
      value = await work(session);
    } catch (error) {
      if (this.session !== session) throw CONNECTION_CHANGED;
      throw error;
    }
    if (this.session !== session) throw CONNECTION_CHANGED;
    return value;
  }

  // Connection

  private async list(profiles: Profiles): Promise<GatewayList> {
    return {
      profiles: profiles.gateways.map((entry) => ({ ...entry.profile })),
      active: profiles.active,
      local: await status(this.options.discoverLocal),
    };
  }

  savedGateways(): Promise<GatewayList> {
    return this.serial(async () => this.list(await loadProfiles(this.options.store)));
  }

  saveGateway(address: string, name: string, token: string): Promise<GatewayActivation> {
    return this.serial(async () => {
      const origin = gatewayOrigin(address);
      const target = endpoint(origin);
      await storeDirectory(this.options.store);
      const trimmed = name.trim();
      if ([...trimmed].length > 80 || /\p{Cc}/u.test(trimmed)) {
        throw "Enter a Gateway name of up to 80 characters.";
      }
      // A User's invite key joins this device once; only the enrolled credential is saved.
      let credential = token;
      if (isAuthKey(token)) {
        const joining = await Session.connect(target, token, this.options);
        try {
          credential = await joining.enroll(this.options.deviceName?.() ?? deviceName());
        } finally {
          joining.close();
        }
      }
      const profiles = await loadProfiles(this.options.store);
      const shown = trimmed === "" ? origin : trimmed;
      const stored = profiles.gateways.find((entry) => entry.profile.origin === origin);
      if (stored) {
        stored.profile.name = shown;
        if (credential !== "") stored.token = checkBearer(credential);
        return this.activate(profiles, origin, target, stored.token);
      }
      checkBearer(credential);
      profiles.gateways.push({ profile: { name: shown, origin }, token: credential });
      return this.activate(profiles, origin, target, credential);
    });
  }

  selectGateway(origin: string): Promise<GatewayActivation> {
    return this.serial(async () => {
      const profiles = await loadProfiles(this.options.store);
      const entry = profiles.gateways.find((saved) => saved.profile.origin === origin);
      if (!entry) throw "That Gateway is no longer saved.";
      let canonical: string;
      try {
        canonical = gatewayOrigin(origin);
      } catch {
        throw "The saved Gateway address is invalid.";
      }
      if (canonical !== origin) throw "The saved Gateway address is invalid.";
      return this.activate(profiles, origin, endpoint(origin), entry.token);
    });
  }

  /**
   * Connects to the local Gateway with the operator token its state directory holds now.
   * Nothing about it is saved, and no saved Gateway stays active, so the next launch opens the
   * local one again.
   */
  connectLocalGateway(): Promise<GatewayActivation> {
    return this.serial(async () => {
      const local = await discover(this.options.discoverLocal);
      const target = endpoint(local.url);
      const profiles = await loadProfiles(this.options.store);
      return this.activate(profiles, null, target, local.token, local.stateDirectory);
    });
  }

  /**
   * Connects to `connection` and makes it current without reading or changing the desktop's
   * saved Gateways: the terminal UI's own choice of Gateway, which may need TLS files.
   * `gateway` names the cache the connection's conversations belong to, with its principal.
   */
  connectTo(connection: DirectConnection): Promise<DirectActivation> {
    return this.serial(async () => {
      const generation = this.generation;
      const target = endpoint(connection.url);
      const session = await Session.connect(target, connection.token, this.options, connection.tls);
      try {
        const principal = await session.principal();
        const tags = await session.tags();
        if (this.generation !== generation) throw "The connection changed. Connect again.";
        const scope = { gateway: connection.gateway, principal };
        const connectionId = this.adopt(session, connection.shown, scope, connection.localState);
        return { connectionId, principal, tags, scope };
      } catch (error) {
        if (this.session !== session) session.close();
        throw error;
      }
    });
  }

  /**
   * Connects and makes the connection current. A saved `origin` becomes the active saved
   * Gateway; `null` is the local Gateway, which leaves none active.
   */
  private async activate(
    profiles: Profiles,
    origin: string | null,
    target: Target,
    token: string,
    localState?: string,
  ): Promise<GatewayActivation> {
    const generation = this.generation;
    // Cached conversations, and messages not yet sent, belong to this Gateway and principal.
    // The local Control Plane is told apart by its state directory, not its address: each
    // `supertag up` starts its Gateway on a new port, which would drop them all.
    const gateway = origin ?? `${LOCAL} ${localState ?? target.url}`;
    const session = await Session.connect(target, token, this.options);
    try {
      const principal = await session.principal();
      const tags = await session.tags();
      if (this.generation !== generation) throw "The connection changed. Connect again.";
      profiles.active = origin;
      await saveProfiles(this.options.store, profiles);
      const shown = origin ?? LOCAL;
      const connectionId = this.adopt(session, shown, { gateway, principal }, localState);
      return {
        gateways: await this.list(profiles),
        origin: shown,
        connectionId,
        tags,
        principal,
        release: session.release,
      };
    } catch (error) {
      if (this.session !== session) session.close();
      throw error;
    }
  }

  clearGateway(forget: string | undefined): Promise<GatewayList> {
    return this.serial(async () => {
      const profiles = await loadProfiles(this.options.store);
      if (forget !== undefined) {
        profiles.gateways = profiles.gateways.filter((entry) => entry.profile.origin !== forget);
      }
      if (forget === undefined || profiles.active === forget) profiles.active = null;
      await saveProfiles(this.options.store, profiles);
      if (forget === undefined || this.origin === forget) this.replace();
      return this.list(profiles);
    });
  }

  /**
   * The state directory of the local services this connection reaches, where `supertag
   * workspace add` adds a folder. Only the local Gateway has one.
   */
  async localStateOf(connectionId: string): Promise<string> {
    this.currentSession(connectionId);
    if (this.origin === LOCAL && this.localState !== undefined) return this.localState;
    throw "Only the local Gateway can add a folder of this Mac as a Workspace.";
  }

  // Conversations

  tags(connectionId: string): Promise<Tag[]> {
    return this.call(connectionId, (session) => session.tags());
  }

  /** The caller's conversation with each Tag it has talked to, the latest active first. */
  conversations(connectionId: string): Promise<Conversation[]> {
    return this.call(connectionId, async (session) => {
      const page = await rpc(() => session.client.conversations.listConversations({}, CALL));
      return page.conversations.map(conversation);
    });
  }

  /** Records that the caller read its conversation with a Tag up to a finished turn. */
  markRead(connectionId: string, tagId: string, order: number): Promise<Conversation> {
    return this.call(connectionId, async (session) =>
      conversation(
        await rpc(() =>
          session.client.conversations.markConversationRead({ tagId, order: BigInt(order) }, CALL),
        ),
      ),
    );
  }

  /** A page of a conversation, or only what changed after the copy `read` describes. */
  messages(connectionId: string, read: ReadMessages): Promise<MessagePage> {
    return this.call(connectionId, async (session) =>
      messages(
        await rpc(() =>
          session.client.conversations.listMessages(
            {
              tagId: read.tagId,
              limit: 50,
              cursor: read.cursor ?? "",
              after: BigInt(read.after ?? 0),
              conversationId: read.conversationId ?? "",
              refreshRunIds: read.refreshRunIds ?? [],
            },
            CALL,
          ),
        ),
      ),
    );
  }

  send(connectionId: string, tagId: string, text: string, operationId: string): Promise<Message> {
    return this.call(connectionId, async (session) =>
      message(
        await rpc(() =>
          session.client.conversations.sendMessage({ tagId, text, operationId }, CALL),
        ),
      ),
    );
  }

  message(connectionId: string, tagId: string, runId: string): Promise<Message> {
    return this.call(connectionId, async (session) =>
      message(await rpc(() => session.client.conversations.getMessage({ tagId, runId }, CALL))),
    );
  }

  /** A Run's events after `afterSequence`, oldest first, read page by page. */
  events(connectionId: string, runId: string, afterSequence: number): Promise<RunEvent[]> {
    return this.call(connectionId, async (session) => {
      const events: RunEvent[] = [];
      let after = afterSequence;
      for (let page = 0; page < MAX_PAGES; page++) {
        const listed = (
          await rpc(() =>
            session.client.operator.listEvents(
              { runId, afterSequence: BigInt(after), limit: EVENT_PAGE },
              CALL,
            ),
          )
        ).events;
        const full = listed.length >= EVENT_PAGE;
        const before = events.length;
        events.push(...listed.map(event).filter((read) => read.sequence > after));
        const last = events.at(-1);
        if (events.length === before || last === undefined) break;
        after = last.sequence;
        if (!full) break;
      }
      return events;
    });
  }

  organizationActivity(connectionId: string) {
    return this.call(connectionId, (session) => coordination.organizationActivity(session.client));
  }

  // Tags

  /** The Tag's activity, read fresh each time the panel asks. */
  tagActivity(connectionId: string, tagId: string): Promise<TagActivity> {
    return this.call(connectionId, async (session) =>
      activity(await rpc(() => session.client.operator.getTag({ tagId }, CALL))),
    );
  }

  private async hostOptions(session: Session): Promise<TagOptions> {
    const hosts: WorkerHostStatus[] = [];
    let cursor = "";
    for (let page = 0; page < MAX_PAGES; page++) {
      const listed = await rpc(() =>
        session.client.operator.listHosts({ limit: 100, cursor }, CALL),
      );
      hosts.push(...listed.hosts);
      if (listed.nextCursor === "" || listed.nextCursor === cursor) break;
      cursor = listed.nextCursor;
    }
    return optionsOf(hosts);
  }

  /**
   * How many of the Gateway's Worker Hosts are in each phase, such as `ready` or `offline`;
   * revoked ones are left out. Operators only: a client device is refused.
   */
  hostPhases(connectionId: string): Promise<HostPhases> {
    return this.call(connectionId, async (session) => {
      const phases: HostPhases = {};
      let cursor = "";
      for (let page = 0; page < MAX_PAGES; page++) {
        const listed = await rpc(() =>
          session.client.operator.listHosts({ limit: 100, cursor }, CALL),
        );
        for (const host of listed.hosts) {
          const phase = hostPhase(host.phase);
          if (phase !== "revoked") phases[phase] = (phases[phase] ?? 0) + 1;
        }
        if (listed.nextCursor === "" || listed.nextCursor === cursor) break;
        cursor = listed.nextCursor;
      }
      return phases;
    });
  }

  /** The harnesses and Workspaces of the Gateway's current Worker Hosts. Operators only. */
  tagOptions(connectionId: string): Promise<TagOptions> {
    return this.call(connectionId, (session) => this.hostOptions(session));
  }

  /** Creates a Tag, refusing an ID or name another Tag holds. */
  createTag(connectionId: string, newTag: NewTag): Promise<Tag> {
    return this.call(connectionId, async (session) => {
      // A harness its current hosts run no commands for gets none, as init's lead does. With
      // no host serving it yet, the host that will is not known, so it may run them. When the
      // hosts can't be listed, creating the Tag says why: only an operator may.
      const commands = await this.hostOptions(session).then(
        (options) => !(options.noCommands ?? []).includes(newTag.harness),
        () => true,
      );
      const request = putTagRequest(newTag, commands);
      const workspace = request.workspace;
      if (workspace && workspace.baseRef === "" && workspace.baseCommit === "") {
        const branch = branchToFollow(await session.rawTags(false), workspace.workspaceId);
        if (branch !== undefined) workspace.baseRef = branch;
      }
      const created = await rpc(
        () => session.client.operator.putTag(request, CALL),
        (error) => {
          switch (statusOf(error).code) {
            case Code.AlreadyExists:
              return "A Tag with that ID or name already exists.";
            case Code.PermissionDenied:
              return "Only an operator can create Tags.";
            default:
              return rpcError(error);
          }
        },
      );
      return tag(created);
    });
  }

  /**
   * Attaches a Workspace to an existing Tag, or detaches its Workspace when `workspaceId` is
   * undefined. Detaching leaves the Workspace and its branches intact.
   */
  setTagWorkspace(connectionId: string, tagId: string, workspaceId?: string): Promise<Tag> {
    return this.call(connectionId, async (session) => {
      const tags = await session.rawTags(false);
      const current = tags.find((entry) => entry.tagId === tagId);
      if (current === undefined) throw "That Tag was not found.";
      const updated = await rpc(
        () => session.client.operator.putTag(workspaceRequest(current, tags, workspaceId), CALL),
        (error) => {
          switch (statusOf(error).code) {
            case Code.AlreadyExists:
              return "The Tag changed meanwhile. Try again.";
            case Code.PermissionDenied:
              return "Only an operator can change a Tag's Workspace.";
            default:
              return rpcError(error);
          }
        },
      );
      return tag(updated);
    });
  }

  // Network log, Schedules

  /** The Tag's newest Attempts with a network log, newest first. */
  networkLogs(connectionId: string, tagId: string): Promise<NetworkLog[]> {
    return this.call(connectionId, async (session) =>
      (await rpc(() => session.client.networkLogs.list({ tagId, limit: 20 }, CALL))).logs.map(
        networkLog,
      ),
    );
  }

  /** The Tag's Schedules that have not finished, next due first. */
  schedules(connectionId: string, tagId: string): Promise<Schedule[]> {
    return this.call(connectionId, async (session) =>
      (
        await rpc(() => session.client.schedules.list({ tagId, includeFinished: false }, CALL))
      ).schedules.map(schedule),
    );
  }

  /** Pauses, resumes, or deletes (cancels) a Schedule. */
  changeSchedule(
    connectionId: string,
    scheduleId: string,
    action: ScheduleAction,
  ): Promise<Schedule> {
    return this.call(connectionId, async (session) => {
      const schedules = session.client.schedules;
      const change =
        action === "pause"
          ? () => schedules.pause({ scheduleId }, CALL)
          : action === "resume"
            ? () => schedules.resume({ scheduleId }, CALL)
            : action === "delete"
              ? () => schedules.delete({ scheduleId }, CALL)
              : undefined;
      if (change === undefined) throw "Choose pause, resume, or delete.";
      return schedule(await rpc(change));
    });
  }

  // Projects, the inbox, Teams, Work Sessions

  /** Every Project the caller can see, open and closed. */
  projects(connectionId: string): Promise<Project[]> {
    return this.call(connectionId, (session) => coordination.listProjects(session.client));
  }

  projectOverview(connectionId: string, projectId: string) {
    return this.call(connectionId, (session) => getProjectOverview(session.client, projectId));
  }

  project(connectionId: string, projectId: string): Promise<Project> {
    return this.call(connectionId, (session) => coordination.getProject(session.client, projectId));
  }

  /** Creates a Project; the same ID again starts one that could not start. */
  createProject(connectionId: string, created: NewProject): Promise<Project> {
    return this.call(connectionId, (session) =>
      coordination.createProject(session.client, created),
    );
  }

  /** Sends a follow-up to the Project's owner in its Session; returns the Run it queued. */
  messageProject(
    connectionId: string,
    projectId: string,
    text: string,
  ): Promise<{ runId: string; tagId: string }> {
    return this.call(connectionId, (session) =>
      coordination.messageProject(session.client, projectId, text),
    );
  }

  reviewProject(
    connectionId: string,
    projectId: string,
    approved: boolean,
    feedback: string,
  ): Promise<Project> {
    return this.call(connectionId, (session) =>
      coordination.reviewProject(session.client, projectId, approved, feedback),
    );
  }

  /** A Run's state and result, as a follow-up's reply is read. */
  runResult(connectionId: string, runId: string): Promise<{ state: string; result: string }> {
    return this.call(connectionId, (session) => coordination.runResult(session.client, runId));
  }

  steerRun(connectionId: string, runId: string, text: string, operationId: string) {
    return this.call(connectionId, (session) =>
      coordination.steerRun(session.client, runId, text, operationId),
    );
  }

  workSession(connectionId: string, workSessionId: string) {
    return this.call(connectionId, (session) =>
      coordination.getWorkSession(session.client, workSessionId),
    );
  }

  continueWorkSession(
    connectionId: string,
    work: Pick<WorkSession, "workSessionId">,
    text: string,
    operationId: string,
  ) {
    return this.call(connectionId, (session) =>
      coordination.continueWorkSession(session.client, work.workSessionId, text, operationId),
    );
  }

  cancelRun(connectionId: string, runId: string) {
    return this.call(connectionId, (session) => coordination.cancelRun(session.client, runId));
  }

  closeWorkSession(connectionId: string, workSessionId: string, discard: boolean) {
    return this.call(connectionId, (session) =>
      coordination.closeWorkSession(session.client, workSessionId, discard),
    );
  }

  /** The inbox items an operator decides. */
  inbox(connectionId: string): Promise<InboxItem[]> {
    return this.call(connectionId, (session) => coordination.listInbox(session.client));
  }

  approval(connectionId: string, approvalId: string): Promise<ApprovalDetails> {
    return this.call(connectionId, (session) =>
      coordination.getApproval(session.client, approvalId),
    );
  }

  answerQuestion(connectionId: string, runId: string, text: string): Promise<{ runId: string }> {
    return this.call(connectionId, (session) =>
      coordination.answerQuestion(session.client, runId, text),
    );
  }

  /** Decides about an uncertain turn from `app`, such as `desktop app`; see `resolveAttempt`. */
  resolveAttempt(
    connectionId: string,
    runId: string,
    attemptId: string,
    decision: AttemptDecisionName,
    app: string,
  ): Promise<{ state: string }> {
    return this.call(connectionId, async (session) =>
      coordination.resolveAttempt(
        session.client,
        runId,
        attemptId,
        decision,
        app,
        await session.principal(),
      ),
    );
  }

  decideApproval(
    connectionId: string,
    approvalId: string,
    approve: boolean,
    reason: string,
  ): Promise<ApprovalDetails> {
    return this.call(connectionId, (session) =>
      coordination.decideApproval(session.client, approvalId, approve, reason),
    );
  }

  teams(connectionId: string): Promise<Team[]> {
    return this.call(connectionId, (session) => coordination.listTeams(session.client));
  }

  workstreamPosts(connectionId: string, teamId: string): Promise<WorkstreamPost[]> {
    return this.call(connectionId, (session) =>
      coordination.workstreamPosts(session.client, teamId),
    );
  }

  /** The Work Sessions the turns of the Tag's Session started. */
  workSessions(connectionId: string, tagId: string, sessionId: string): Promise<WorkSession[]> {
    return this.call(connectionId, (session) =>
      coordination.listWorkSessions(session.client, tagId, sessionId),
    );
  }

  /** Where a Work Session's delivery is, to review it; nothing before it delivered a commit. */
  workBranch(connectionId: string, work: WorkSession): Promise<WorkBranch | undefined> {
    return this.call(connectionId, (session) => coordination.workBranch(session.client, work));
  }

  /** The commands and tools a Run ran. */
  runActivity(connectionId: string, runId: string): Promise<string[]> {
    return this.call(connectionId, (session) => coordination.runActivity(session.client, runId));
  }

  // Run files

  /**
   * Asks the Control Plane where the Run's files are, presenting this machine's identifier,
   * and remembers a local root for listing and reading.
   */
  locateRunFiles(connectionId: string, runId: string): Promise<RunFilesPlace> {
    return this.call(connectionId, async (session) => {
      const machineId = await this.options
        .discoverLocal()
        .then((local) => local.machineId ?? "")
        .catch(() => "");
      const located = await rpc(() => session.client.runFiles.locate({ runId, machineId }, CALL));
      return place(connectionId, runId, located.locations[0]);
    });
  }

  // Cache

  private scope(connectionId: string): CacheScope {
    if (String(this.generation) !== connectionId) throw CONNECTION_CHANGED;
    if (this.cacheScope === undefined) throw CONNECT_FIRST;
    return this.cacheScope;
  }

  /** The entry last cached under `key` for the current Gateway and principal, or null. */
  async cached(connectionId: string, key: string): Promise<unknown> {
    if (!validKey(key)) throw CACHE_ERROR;
    const value = await readEntry(entryPath(this.options.cache, this.scope(connectionId), key));
    return value === undefined ? null : value;
  }

  /** Replaces the entry under `key` for the current Gateway and principal. */
  async cache(connectionId: string, key: string, value: unknown): Promise<void> {
    if (!validKey(key)) throw CACHE_ERROR;
    await writeEntry(entryPath(this.options.cache, this.scope(connectionId), key), value);
  }

  // Watch and follows

  /**
   * Registers the Watch for `watchEpoch`, replacing an older one; a stale epoch is refused.
   * Exported for tests: `startWatch` runs it.
   */
  registerWatch(
    connectionId: string,
    watchEpoch: number,
  ): { id: string; session: Session; stop: AbortSignal } {
    const session = this.session;
    if (session === undefined || String(this.generation) !== connectionId) {
      throw CONNECTION_CHANGED;
    }
    if (watchEpoch <= this.watchEpoch) throw "The Watch subscription changed.";
    this.watch?.stop.abort();
    const id = `${connectionId}:${watchEpoch}`;
    const stop = new AbortController();
    this.watchEpoch = watchEpoch;
    this.watch = { id, stop };
    return { id, session, stop: stop.signal };
  }

  /** Starts the Watch, pushing to `updates` until stopped; returns its ID. */
  startWatch(connectionId: string, watchEpoch: number, updates: Subscriber<WatchUpdate>): string {
    const { id, session, stop } = this.registerWatch(connectionId, watchEpoch);
    updates.onEnd(() => this.stopWatch(id));
    void runWatch(session.client, stop, updates)
      .catch((error: unknown) => console.error("The Gateway Watch failed", error))
      .finally(() => updates.end());
    return id;
  }

  stopWatch(id: string): void {
    if (this.watch?.id === id) {
      this.watch.stop.abort();
      this.watch = undefined;
    }
  }

  /** Follows the caller's conversation with `read.tagId` from the copy `read` describes. */
  startFollow(connectionId: string, read: ReadMessages, updates: Subscriber<FollowUpdate>): string {
    const session = this.session;
    if (session === undefined || String(this.generation) !== connectionId) {
      throw CONNECTION_CHANGED;
    }
    this.nextFollow += 1;
    const id = `${connectionId}:follow:${this.nextFollow}`;
    const stop = new AbortController();
    this.follows.set(id, stop);
    updates.onEnd(() => this.stopFollow(id));
    void runFollow(session.client, new Cursor(read), stop.signal, updates)
      .catch((error: unknown) => console.error("A conversation follow failed", error))
      .finally(() => {
        if (this.follows.get(id) === stop) this.follows.delete(id);
        updates.end();
      });
    return id;
  }

  stopFollow(id: string): void {
    this.follows.get(id)?.abort();
    this.follows.delete(id);
  }

  /** Open follows of the current connection; for tests. */
  get openFollows(): number {
    return this.follows.size;
  }
}
