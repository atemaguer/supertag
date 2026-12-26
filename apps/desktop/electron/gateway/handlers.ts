/**
 * The Gateway channels of the table, on the main process's {@link GatewayState}. Each checks
 * its arguments' types before anything runs.
 */
import type { NewTag, ReadMessages, ScheduleAction } from "@supertag/client/model";
import type { GatewayState } from "@supertag/client/node";
import { forget, runFiles } from "@supertag/client/node";
import type { Handlers } from "../ipc";

export const INVALID_REQUEST = "The app sent an invalid request.";

function text(value: unknown): string {
  if (typeof value !== "string") throw INVALID_REQUEST;
  return value;
}

function optionalText(value: unknown): string | undefined {
  return value === undefined || value === null ? undefined : text(value);
}

/** A u64 the window sends as a number. */
function whole(value: unknown): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw INVALID_REQUEST;
  }
  return value;
}

function optionalWhole(value: unknown): number | undefined {
  return value === undefined || value === null ? undefined : whole(value);
}

function record(value: unknown): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) throw INVALID_REQUEST;
  return value as Record<string, unknown>;
}

function readMessages(value: unknown): ReadMessages {
  const read = record(value);
  const refresh = read["refreshRunIds"] ?? [];
  if (!Array.isArray(refresh)) throw INVALID_REQUEST;
  const checked: ReadMessages = { tagId: text(read["tagId"]), refreshRunIds: refresh.map(text) };
  const cursor = optionalText(read["cursor"]);
  const after = optionalWhole(read["after"]);
  const conversationId = optionalText(read["conversationId"]);
  if (cursor !== undefined) checked.cursor = cursor;
  if (after !== undefined) checked.after = after;
  if (conversationId !== undefined) checked.conversationId = conversationId;
  return checked;
}

function newTag(value: unknown): NewTag {
  const tag = record(value);
  const checked: NewTag = { tagId: text(tag["tagId"]), harness: text(tag["harness"]) };
  for (const key of ["name", "workspaceId", "workspaceRef", "workspaceCommit"] as const) {
    const found = optionalText(tag[key]);
    if (found !== undefined) checked[key] = found;
  }
  const sessions = optionalWhole(tag["maxWorkSessions"]);
  if (sessions !== undefined) {
    if (sessions > 0xffff_ffff) throw INVALID_REQUEST;
    checked.maxWorkSessions = sessions;
  }
  const web = tag["webAccess"];
  if (web !== undefined && typeof web !== "boolean") throw INVALID_REQUEST;
  if (web !== undefined) checked.webAccess = web;
  return checked;
}

export interface GatewayShell {
  /** Shows a file in Finder or the file manager. */
  reveal(path: string): void;
}

type GatewayChannels =
  | "listGateways"
  | "saveGateway"
  | "selectGateway"
  | "connectLocalGateway"
  | "clearGateway"
  | "startGatewayWatch"
  | "stopGatewayWatch"
  | "listConversations"
  | "listMessages"
  | "sendMessage"
  | "getMessage"
  | "listRunEvents"
  | "markConversationRead"
  | "startConversationFollow"
  | "stopConversationFollow"
  | "listTags"
  | "listProjects"
  | "projectOverview"
  | "listWorkSessions"
  | "runActivity"
  | "workSession"
  | "steerRun"
  | "continueWorkSession"
  | "cancelRun"
  | "closeWorkSession"
  | "runResult"
  | "organizationActivity"
  | "tagActivity"
  | "listTagOptions"
  | "hostPhases"
  | "createTag"
  | "setTagWorkspace"
  | "listNetworkLogs"
  | "listSchedules"
  | "changeSchedule"
  | "listInbox"
  | "getApproval"
  | "decideApproval"
  | "resolveAttempt"
  | "locateRunFiles"
  | "listRunFiles"
  | "readRunFile"
  | "revealRunFile"
  | "readCache"
  | "writeCache";

export function gatewayHandlers(
  state: GatewayState,
  shell: GatewayShell,
  cacheRoot: string,
): Pick<Handlers, GatewayChannels> {
  return {
    listGateways: () => state.savedGateways(),
    saveGateway: (args) => state.saveGateway(text(args.gateway), text(args.name), text(args.token)),
    selectGateway: (args) => state.selectGateway(text(args.origin)),
    connectLocalGateway: () => state.connectLocalGateway(),
    async clearGateway(args) {
      const origin = optionalText(args.forget);
      const listed = await state.clearGateway(origin);
      if (origin !== undefined) await forget(cacheRoot, origin);
      return listed;
    },
    async startGatewayWatch(args, stream) {
      return state.startWatch(text(args.connectionId), whole(args.watchEpoch), {
        send: (update) => {
          if (stream.ended) return false;
          stream.send(update);
          return true;
        },
        onEnd: (stop) => stream.onEnd(stop),
        end: () => stream.end(),
      });
    },
    async stopGatewayWatch(args) {
      state.stopWatch(text(args.watchId));
    },
    listConversations: (args) => state.conversations(text(args.connectionId)),
    listMessages: (args) => state.messages(text(args.connectionId), readMessages(args.read)),
    sendMessage: (args) =>
      state.send(
        text(args.connectionId),
        text(args.tagId),
        text(args.text),
        text(args.operationId),
      ),
    getMessage: (args) =>
      state.message(text(args.connectionId), text(args.tagId), text(args.runId)),
    listRunEvents: (args) =>
      state.events(text(args.connectionId), text(args.runId), whole(args.afterSequence)),
    markConversationRead: (args) =>
      state.markRead(text(args.connectionId), text(args.tagId), whole(args.order)),
    async startConversationFollow(args, stream) {
      return state.startFollow(text(args.connectionId), readMessages(args.read), {
        send: (update) => {
          if (stream.ended) return false;
          stream.send(update);
          return true;
        },
        onEnd: (stop) => stream.onEnd(stop),
        end: () => stream.end(),
      });
    },
    async stopConversationFollow(args) {
      state.stopFollow(text(args.followId));
    },
    listTags: (args) => state.tags(text(args.connectionId)),
    listProjects: (args) => state.projects(text(args.connectionId)),
    projectOverview: (args) => state.projectOverview(text(args.connectionId), text(args.projectId)),
    listWorkSessions: (args) =>
      state.workSessions(text(args.connectionId), text(args.tagId), text(args.sessionId)),
    runActivity: (args) => state.runActivity(text(args.connectionId), text(args.runId)),
    workSession: (args) => state.workSession(text(args.connectionId), text(args.workSessionId)),
    steerRun: (args) =>
      state.steerRun(
        text(args.connectionId),
        text(args.runId),
        text(args.text),
        text(args.operationId),
      ),
    continueWorkSession: (args) =>
      state.continueWorkSession(
        text(args.connectionId),
        { workSessionId: text(args.workSessionId) },
        text(args.text),
        text(args.operationId),
      ),
    cancelRun: (args) => state.cancelRun(text(args.connectionId), text(args.runId)),
    closeWorkSession(args) {
      // Both choices have consequences. Never infer landing or discard from a missing flag.
      if (typeof args.discard !== "boolean") throw INVALID_REQUEST;
      return state.closeWorkSession(
        text(args.connectionId),
        text(args.workSessionId),
        args.discard,
      );
    },
    runResult: (args) => state.runResult(text(args.connectionId), text(args.runId)),
    organizationActivity: (args) => state.organizationActivity(text(args.connectionId)),
    tagActivity: (args) => state.tagActivity(text(args.connectionId), text(args.tagId)),
    listTagOptions: (args) => state.tagOptions(text(args.connectionId)),
    hostPhases: (args) => state.hostPhases(text(args.connectionId)),
    createTag: (args) => state.createTag(text(args.connectionId), newTag(args.tag)),
    setTagWorkspace: (args) =>
      state.setTagWorkspace(
        text(args.connectionId),
        text(args.tagId),
        args.workspaceId === undefined ? undefined : text(args.workspaceId),
      ),
    listNetworkLogs: (args) => state.networkLogs(text(args.connectionId), text(args.tagId)),
    listSchedules: (args) => state.schedules(text(args.connectionId), text(args.tagId)),
    changeSchedule: (args) =>
      state.changeSchedule(
        text(args.connectionId),
        text(args.scheduleId),
        text(args.action) as ScheduleAction,
      ),
    listInbox: (args) => state.inbox(text(args.connectionId)),
    getApproval: (args) => state.approval(text(args.connectionId), text(args.approvalId)),
    decideApproval(args) {
      // Only a literal true approves: anything else from the window is a denial.
      const approve = args.approve === true;
      const reason = text(args.reason).trim();
      if (!approve && !reason) throw "Say why it is denied.";
      return state.decideApproval(text(args.connectionId), text(args.approvalId), approve, reason);
    },
    resolveAttempt(args) {
      const decision = text(args.decision);
      if (decision !== "retry" && decision !== "failed") throw "Choose retry or failed.";
      return state.resolveAttempt(
        text(args.connectionId),
        text(args.runId),
        text(args.attemptId),
        decision,
        "desktop app",
      );
    },
    locateRunFiles: (args) => state.locateRunFiles(text(args.connectionId), text(args.runId)),
    listRunFiles: (args) =>
      runFiles.list(text(args.connectionId), text(args.runId), text(args.path)),
    readRunFile: (args) =>
      runFiles.read(text(args.connectionId), text(args.runId), text(args.path)),
    async revealRunFile(args) {
      const file = await runFiles.absolute(
        text(args.connectionId),
        text(args.runId),
        text(args.path),
      );
      try {
        shell.reveal(file);
      } catch {
        throw "Could not show the file in Finder.";
      }
    },
    readCache: (args) => state.cached(text(args.connectionId), text(args.key)),
    writeCache: (args) => state.cache(text(args.connectionId), text(args.key), args.value),
  };
}
