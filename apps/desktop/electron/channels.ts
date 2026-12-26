/**
 * The one table of what the window may ask the main process: the app's commands, plus the
 * shell's own notification, badge and link channels. The preload
 * generates `window.supertag` from it, the main process registers exactly one guarded handler per
 * entry, and the renderer's type of `window.supertag` derives from it, so a missing or extra
 * handler is a type error.
 *
 * Every call keeps one contract: it resolves with the result, or rejects with one
 * user-facing string, never an upstream message.
 */
import type {
  AddedWorkspace,
  ApprovalDetails,
  AttemptDecisionName,
  Conversation,
  FollowUpdate,
  GatewayActivation,
  GatewayList,
  GuidanceReceipt,
  HarnessMemory,
  HarnessMemoryList,
  HostPhases,
  InboxItem,
  LocalUpgrade,
  Message,
  MessagePage,
  NetworkLog,
  NewTag,
  OrganizationEvent,
  Project,
  ProjectOverview,
  ReadMessages,
  RestartStep,
  RunEvent,
  RunFileEntry,
  RunFilesPlace,
  Schedule,
  ScheduleAction,
  Tag,
  TagActivity,
  TagOptions,
  WatchUpdate,
  WorkSession,
} from "@supertag/client/model";
import type { SetupCheck } from "../src/gateway";
import type { UpdateStatus } from "./update-state";

/** A call that takes no arguments; the window passes `{}`. */
export type NoArgs = Record<string, never>;

/** A call: its argument object and what it resolves with. */
export interface Call<A, R> {
  args: A;
  result: R;
}

/** A call that also pushes updates to a callback until its stop call, or the window resets. */
export interface Stream<A, R, U> extends Call<A, R> {
  update: U;
}

/** A stream that is only its call's progress: it ends when the call does. */
export interface Progress<A, R, U> extends Stream<A, R, U> {
  progress: true;
}

/** One native notification. A newer one with the same key replaces the earlier. */
export interface NotificationRequest {
  key: string;
  tagId: string;
  title: string;
  body: string;
}

interface Connected {
  connectionId: string;
}

export interface Commands {
  // Connection
  listGateways: Call<NoArgs, GatewayList>;
  saveGateway: Call<{ gateway: string; name: string; token: string }, GatewayActivation>;
  selectGateway: Call<{ origin: string }, GatewayActivation>;
  connectLocalGateway: Call<NoArgs, GatewayActivation>;
  clearGateway: Call<{ forget?: string }, GatewayList>;
  // Watch
  startGatewayWatch: Stream<Connected & { watchEpoch: number }, string, WatchUpdate>;
  stopGatewayWatch: Call<{ watchId: string }, void>;
  // Conversations
  listConversations: Call<Connected, Conversation[]>;
  listMessages: Call<Connected & { read: ReadMessages }, MessagePage>;
  sendMessage: Call<Connected & { tagId: string; text: string; operationId: string }, Message>;
  getMessage: Call<Connected & { tagId: string; runId: string }, Message>;
  listRunEvents: Call<Connected & { runId: string; afterSequence: number }, RunEvent[]>;
  markConversationRead: Call<Connected & { tagId: string; order: number }, Conversation>;
  // Follow
  startConversationFollow: Stream<Connected & { read: ReadMessages }, string, FollowUpdate>;
  stopConversationFollow: Call<{ followId: string }, void>;
  // Tags
  listTags: Call<Connected, Tag[]>;
  listProjects: Call<Connected, Project[]>;
  projectOverview: Call<Connected & { projectId: string }, ProjectOverview>;
  listWorkSessions: Call<Connected & { tagId: string; sessionId: string }, WorkSession[]>;
  runActivity: Call<Connected & { runId: string }, string[]>;
  workSession: Call<Connected & { workSessionId: string }, WorkSession>;
  steerRun: Call<Connected & { runId: string; text: string; operationId: string }, GuidanceReceipt>;
  continueWorkSession: Call<
    Connected & { workSessionId: string; text: string; operationId: string },
    { runId: string }
  >;
  cancelRun: Call<Connected & { runId: string }, void>;
  closeWorkSession: Call<Connected & { workSessionId: string; discard: boolean }, WorkSession>;
  runResult: Call<Connected & { runId: string }, { state: string; result: string }>;
  organizationActivity: Call<Connected, OrganizationEvent[]>;
  tagActivity: Call<Connected & { tagId: string }, TagActivity>;
  listTagOptions: Call<Connected, TagOptions>;
  /** How many Worker Hosts are in each phase; refused for a connection that is not an operator. */
  hostPhases: Call<Connected, HostPhases>;
  createTag: Call<Connected & { tag: NewTag }, Tag>;
  /** Attaches a Workspace to a Tag, or detaches its Workspace when `workspaceId` is absent. */
  setTagWorkspace: Call<Connected & { tagId: string; workspaceId?: string }, Tag>;
  /** Local Gateway only: picks a folder and adds its repository as a Workspace. */
  addLocalWorkspace: Call<Connected, AddedWorkspace | null>;
  // Memory
  /** The Tag's memory this machine's Worker Hosts keep; none for a shared Gateway. */
  listHarnessMemory: Call<Connected & { tagId: string }, HarnessMemoryList>;
  /** Local Gateway only: removes one memory, or a proposed change, from its harness's files. */
  deleteHarnessMemory: Call<Connected & { memoryId: string }, HarnessMemory>;
  // Network log
  listNetworkLogs: Call<Connected & { tagId: string }, NetworkLog[]>;
  // Schedules
  listSchedules: Call<Connected & { tagId: string }, Schedule[]>;
  changeSchedule: Call<Connected & { scheduleId: string; action: ScheduleAction }, Schedule>;
  // Approval requests
  /** What waits on an operator; refused for a connection that is not one. */
  listInbox: Call<Connected, InboxItem[]>;
  getApproval: Call<Connected & { approvalId: string }, ApprovalDetails>;
  decideApproval: Call<
    Connected & { approvalId: string; approve: boolean; reason: string },
    ApprovalDetails
  >;
  // Uncertain turns
  resolveAttempt: Call<
    Connected & { runId: string; attemptId: string; decision: AttemptDecisionName },
    { state: string }
  >;
  // Run files
  locateRunFiles: Call<Connected & { runId: string }, RunFilesPlace>;
  listRunFiles: Call<Connected & { runId: string; path: string }, RunFileEntry[]>;
  readRunFile: Call<
    Connected & { runId: string; path: string },
    { path: string; text: string; size: number }
  >;
  revealRunFile: Call<Connected & { runId: string; path: string }, void>;
  // Cache
  readCache: Call<Connected & { key: string }, unknown>;
  writeCache: Call<Connected & { key: string; value: unknown }, void>;
  // Local services
  localStartNeeded: Call<NoArgs, boolean>;
  startLocalServices: Call<NoArgs, boolean>;
  localCliProblem: Call<NoArgs, string | null>;
  localGatewayUpgrade: Call<NoArgs, LocalUpgrade | null>;
  restartLocalServices: Progress<NoArgs, void, RestartStep>;
  /** This launch is the first after the app updated itself, so the local services restart. */
  localUpdatePending: Call<NoArgs, boolean>;
  // Onboarding
  checkSetup: Call<{ directory?: string; harness?: string }, SetupCheck>;
  chooseSetupFolder: Call<NoArgs, string | null>;
  setUpSupertag: Call<{ directory: string; harness: string }, unknown>;
  // The shell: notifications, the Dock badge, web links
  notify: Call<NotificationRequest, void>;
  setBadge: Call<{ count: number }, void>;
  openExternal: Call<{ url: string }, void>;
  // The app's own updates; `onUpdateStatus` hears each change.
  updateStatus: Call<NoArgs, UpdateStatus>;
  checkForUpdates: Call<NoArgs, void>;
  /** Restarts into a downloaded update, or else opens the release page. */
  installUpdate: Call<NoArgs, void>;
}

export type Channel = keyof Commands;

type Kind<C> =
  C extends Progress<unknown, unknown, unknown>
    ? "progress"
    : C extends Stream<unknown, unknown, unknown>
      ? "stream"
      : "call";

/**
 * Each channel and whether it streams: `stream` until its stop call, `progress` until the call
 * returns. The runtime half of `Commands`.
 */
export const CHANNELS = {
  listGateways: "call",
  saveGateway: "call",
  selectGateway: "call",
  connectLocalGateway: "call",
  clearGateway: "call",
  startGatewayWatch: "stream",
  stopGatewayWatch: "call",
  listConversations: "call",
  listMessages: "call",
  sendMessage: "call",
  getMessage: "call",
  listRunEvents: "call",
  markConversationRead: "call",
  startConversationFollow: "stream",
  stopConversationFollow: "call",
  listTags: "call",
  listProjects: "call",
  projectOverview: "call",
  listWorkSessions: "call",
  runActivity: "call",
  workSession: "call",
  steerRun: "call",
  continueWorkSession: "call",
  cancelRun: "call",
  closeWorkSession: "call",
  runResult: "call",
  organizationActivity: "call",
  tagActivity: "call",
  listTagOptions: "call",
  hostPhases: "call",
  createTag: "call",
  setTagWorkspace: "call",
  addLocalWorkspace: "call",
  listHarnessMemory: "call",
  deleteHarnessMemory: "call",
  listNetworkLogs: "call",
  listSchedules: "call",
  changeSchedule: "call",
  listInbox: "call",
  getApproval: "call",
  decideApproval: "call",
  resolveAttempt: "call",
  locateRunFiles: "call",
  listRunFiles: "call",
  readRunFile: "call",
  revealRunFile: "call",
  readCache: "call",
  writeCache: "call",
  localStartNeeded: "call",
  startLocalServices: "call",
  localCliProblem: "call",
  localGatewayUpgrade: "call",
  restartLocalServices: "progress",
  localUpdatePending: "call",
  checkSetup: "call",
  chooseSetupFolder: "call",
  setUpSupertag: "call",
  notify: "call",
  setBadge: "call",
  openExternal: "call",
  updateStatus: "call",
  checkForUpdates: "call",
  installUpdate: "call",
} as const satisfies { [K in Channel]: Kind<Commands[K]> };

/** The IPC channel a table entry is invoked on. */
export const invokeChannel = (name: Channel) => `supertag:${name}`;
/** Main pushes `(key, update)` here for a stream the preload opened under `key`. */
export const STREAM_UPDATE = "supertag:stream";
/** Main says a stream ended: its stop call, or the window reset. */
export const STREAM_END = "supertag:stream-end";
/** Main says a notification was clicked, with its Tag ID. */
export const NOTIFICATION_CLICK = "supertag:notification-click";
/** Main says the app's update status changed, with the new one. */
export const UPDATE_STATUS = "supertag:update-status";

/** Main says "Settings…" was chosen in the app menu. */
export const OPEN_SETTINGS = "supertag:open-settings";

/** What a handler sends back over IPC; the preload turns an error into a rejected string. */
export type Reply<R> = { ok: true; value: R } | { ok: false; error: string };

type Method<C> =
  C extends Stream<infer A, infer R, infer U>
    ? (args: A, onUpdate: (update: U) => void) => Promise<R>
    : C extends Call<infer A, infer R>
      ? (args: A) => Promise<R>
      : never;

/** `window.supertag`: one method per channel, and what main tells the window unasked. */
export type SupertagApi = { readonly [K in Channel]: Method<Commands[K]> } & {
  /** Calls `open` with the Tag of each clicked notification, until the returned stop. */
  readonly onNotificationClick: (open: (tagId: string) => void) => () => void;
  /** Calls `changed` with each new update status, until the returned stop. */
  readonly onUpdateStatus: (changed: (status: UpdateStatus) => void) => () => void;
  /** Calls `open` each time "Settings…" is chosen in the app menu, until the returned stop. */
  readonly onOpenSettings: (open: () => void) => () => void;
};
