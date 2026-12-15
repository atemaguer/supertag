/**
 * The work around conversations, kept current: the Gateway's Projects, the inbox items waiting
 * on an operator, and its Teams. The Watch says when a Project, a Team, or a turn outside a
 * conversation changed; while it is down they are read every few seconds, and the inbox, which
 * has no Watch of its own, is also read on a slow timer. A connection that may not read one of
 * them (a client device, for the inbox) shows none of it.
 */
import { useCallback, useEffect, useState } from "react";
import type { InboxItem, Project, Team, WorkSession } from "../model/coordination";
import { describe } from "../model/errors";
import type { Gateway, WatchUpdate } from "../model/gateway";
import type { ProjectOverview } from "../model/project-overview";
import { useWatchRefresh, type WatchFeed } from "./watch";

export interface Coordination {
  projects: Project[];
  inbox: InboxItem[];
  teams: Team[];
  /** Whether a first read finished. */
  loaded: boolean;
  /** Reads everything again now, as after acting on an item. */
  refresh(): void;
}

const READ_INTERVAL = 5_000;
const INBOX_INTERVAL = 15_000;

const affects = (update: WatchUpdate) =>
  update.kind === "project" ||
  update.kind === "team" ||
  update.kind === "work" ||
  update.kind === "conversation";

export function useCoordination(
  gateway: Gateway,
  watch: WatchFeed | undefined,
  connected: boolean,
): Coordination {
  const [projects, setProjects] = useState<Project[]>([]);
  const [inbox, setInbox] = useState<InboxItem[]>([]);
  const [teams, setTeams] = useState<Team[]>([]);
  const [loaded, setLoaded] = useState(false);
  const read = useCallback(
    async (signal: AbortSignal) => {
      if (!connected) return false;
      const settle = async <T>(call: (() => Promise<T>) | undefined, set: (value: T) => void) => {
        if (!call) return true;
        try {
          const value = await call();
          if (!signal.aborted) set(value);
          return true;
        } catch {
          return false;
        }
      };
      const results = await Promise.all([
        settle(gateway.projects?.bind(gateway), setProjects),
        settle(gateway.inbox?.bind(gateway), setInbox),
        settle(gateway.teams?.bind(gateway), setTeams),
      ]);
      if (!signal.aborted) setLoaded(true);
      // A refusal (a client device's inbox) is not retried faster than the Watch asks.
      return results.some(Boolean) ? undefined : false;
    },
    [gateway, connected],
  );
  const request = useWatchRefresh(read, READ_INTERVAL, watch, affects);
  useEffect(() => {
    if (!connected) return;
    const timer = setInterval(request, INBOX_INTERVAL);
    return () => clearInterval(timer);
  }, [connected, request]);
  return { projects, inbox, teams, loaded, refresh: request };
}

/** Empty means no visible parents. Only "open" requests Tag-wide work. */
export function useWorkSessions(
  { gateway, watch, tagId }: { gateway: Gateway; watch?: WatchFeed | undefined; tagId: string },
  ids: readonly string[] | "open",
) {
  const parents =
    ids === "open" ? undefined : JSON.stringify([...new Set(ids.filter(Boolean))].sort());
  // Only the operator's Tag panel omits the parent scope entirely.
  // Never retry a denied conversation read at Tag scope.
  const [snapshot, setSnapshot] = useState<{
    gateway: Gateway;
    tagId: string;
    parents: string | undefined;
    rows?: WorkSession[];
    error?: string;
  }>();
  const read = useCallback(
    async (signal: AbortSignal) => {
      const scope = { gateway, tagId, parents };
      try {
        let rows: WorkSession[];
        if (parents === undefined) {
          if (!gateway.openWorkSessions) return;
          rows = await gateway.openWorkSessions(tagId);
        } else {
          const list = gateway.workSessions?.bind(gateway);
          if (!list) return;
          const ids = JSON.parse(parents) as string[];
          rows = (await Promise.all(ids.map((id) => list(tagId, id)))).flat();
        }
        if (!signal.aborted)
          setSnapshot({
            ...scope,
            rows: [...new Map(rows.map((w) => [w.workSessionId, w])).values()],
          });
      } catch (error) {
        if (!signal.aborted) setSnapshot({ ...scope, error: describe(error) });
        return false;
      }
    },
    [gateway, tagId, parents],
  );
  const affected = useCallback(
    (update: WatchUpdate) =>
      (update.kind === "conversation" || update.kind === "work") && update.tagId === tagId,
    [tagId],
  );
  useWatchRefresh(read, 5000, watch, affected);
  return snapshot?.gateway === gateway && snapshot.tagId === tagId && snapshot.parents === parents
    ? snapshot
    : undefined;
}

/** One expanded Project. Hide a previous Gateway's data even before the next read starts. */
export function useProjectOverview(
  gateway: Gateway,
  watch: WatchFeed | undefined,
  projectId: string,
) {
  const [snapshot, setSnapshot] = useState<{
    gateway: Gateway;
    projectId: string;
    view?: ProjectOverview;
    error?: string;
  }>();
  const read = useCallback(
    async (signal: AbortSignal) => {
      if (!gateway.projectOverview) return;
      try {
        const view = await gateway.projectOverview(projectId);
        if (!signal.aborted) setSnapshot({ gateway, projectId, view });
      } catch (error) {
        if (!signal.aborted) setSnapshot({ gateway, projectId, error: describe(error) });
        return false;
      }
    },
    [gateway, projectId],
  );
  const affected = useCallback(
    (update: WatchUpdate) =>
      update.kind === "work" || (update.kind === "project" && update.projectId === projectId),
    [projectId],
  );
  const refresh = useWatchRefresh(read, READ_INTERVAL, watch, affected);
  const current =
    snapshot?.gateway === gateway && snapshot.projectId === projectId ? snapshot : undefined;
  return { view: current?.view, error: current?.error, refresh };
}
