import {
  describe,
  type Gateway,
  type Message,
  type WorkSession,
  workOrigin,
  workState,
} from "@supertag/client/model";
import { useWorkSessions, type WatchFeed } from "@supertag/client/react";
import { ChevronRight } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type { ApprovalCardState, PendingApproval } from "./needs-you";
import { ProjectRow } from "./project-overview";
import { WorkActions, WorkApprovals } from "./work-actions";

export type ViewActivity = (runId: string, trigger: HTMLButtonElement) => void;
type Scope = { gateway: Gateway; watch?: WatchFeed; tagId: string };

export function useConversationWork(
  gateway: Gateway,
  watch: WatchFeed | undefined,
  tagId: string,
  messages: readonly Message[],
  approvals: readonly PendingApproval[],
) {
  const snapshot = useWorkSessions(
    { gateway, watch, tagId },
    messages.map((m) => m.run.sessionId),
  );
  return useMemo(() => {
    const grouped = new Map<string, WorkSession[]>();
    const loaded = new Set(messages.map((m) => m.run.runId));
    for (const row of snapshot?.rows ?? []) {
      const id = loaded.has(row.starterRunId) ? row.starterRunId : row.reportRunId;
      if (!id) continue;
      const items = grouped.get(id) ?? [];
      // The conversation has only scoped work. Join decisions the viewer already has
      // by their exact Run, including a running turn with a queued follow-up.
      const pending = approvals.filter(
        (item) =>
          item.tagId === row.tagId &&
          item.runId &&
          (item.runId === row.latestRunId || item.runId === row.runningRunId),
      );
      items.push(pending.length ? { ...row, approvals: pending } : row);
      grouped.set(id, items);
    }
    return grouped;
  }, [snapshot, messages, approvals]);
}

export function OpenWork(props: Scope & { onActivity?: ViewActivity }) {
  const state = useWorkSessions(props, "open");
  if (!state?.rows?.length)
    return (
      <p className="activity-status" role="status">
        {state?.error ?? (state?.rows ? "No open work Sessions." : "Loading work…")}
      </p>
    );
  return <WorkRows gateway={props.gateway} sessions={state.rows} onActivity={props.onActivity} />;
}

type RowProps = {
  gateway: Gateway;
  onActivity?: ViewActivity;
  approvals?: ApprovalCardState[];
  work: WorkSession;
};

export function WorkRows({
  gateway,
  sessions,
  onActivity,
  approvals,
}: Omit<RowProps, "work"> & { sessions: WorkSession[] }) {
  if (!sessions.length) return null;
  return (
    <div className="work-list">
      {sessions.map((work) => (
        <WorkRow
          key={JSON.stringify([gateway.scope, work.workSessionId])}
          work={work}
          gateway={gateway}
          onActivity={onActivity}
          approvals={approvals}
        />
      ))}
    </div>
  );
}

function WorkRow(props: RowProps) {
  const { work } = props;
  const [expanded, setExpanded] = useState(false);
  return (
    <div className="work-item">
      <button
        className="work-toggle"
        type="button"
        aria-expanded={expanded}
        onClick={() => setExpanded(!expanded)}
      >
        <ChevronRight aria-hidden size={14} />
        <span>{work.title}</span>
        <small>{workState(work)}</small>
      </button>
      {expanded && <WorkDetail {...props} />}
    </div>
  );
}

function WorkDetail({ work, gateway, onActivity, approvals }: RowProps) {
  const [detail, setDetail] = useState<{
    activity: string[];
    interventions?: WorkSession["interventions"];
    report?: string;
    error?: string;
  }>();
  const runId = work.runningRunId ?? work.latestRunId;
  useEffect(() => {
    let current = true;
    const report = work.reportRunId ? gateway.runResult?.(work.reportRunId) : undefined;
    void Promise.allSettled([
      gateway.runActivity?.(runId),
      report,
      gateway.workSession?.(work.workSessionId),
    ]).then(([events, result, session]) => {
      if (!current) return;
      setDetail({
        interventions: session.status === "fulfilled" ? session.value?.interventions : undefined,
        activity: events.status === "fulfilled" ? (events.value ?? []) : [],
        report: result.status === "fulfilled" ? result.value?.result : undefined,
        error:
          events.status === "rejected"
            ? describe(events.reason)
            : session.status === "rejected"
              ? describe(session.reason)
              : result.status === "rejected"
                ? describe(result.reason)
                : undefined,
      });
    });
    return () => {
      current = false;
    };
  }, [gateway, runId, work]);
  return (
    <div className="work-detail">
      {work.projectId && gateway.projectOverview && (
        <ProjectRow gateway={gateway} projectId={work.projectId} onActivity={onActivity} />
      )}
      <div>{workOrigin(work)}</div>
      {work.question && <p>{work.question}</p>}
      <WorkApprovals work={work} gateway={gateway} conversation={approvals} />
      {!detail && <p role="status">Loading activity…</p>}
      {detail?.error && <p role="status">{detail.error}</p>}
      {detail?.report && <p>{detail.report}</p>}
      {work.delivery?.headCommit && (
        <div>
          Commit <code>{work.delivery.headCommit.slice(0, 12)}</code>
        </div>
      )}
      <div className="work-events">{detail?.activity.slice(-3).join("\n")}</div>
      {detail?.interventions?.length ? (
        <details>
          <summary>Interventions · {detail.interventions.length}</summary>
          {detail.interventions.map((item) => (
            <div key={JSON.stringify(item)}>
              {new Date(item.atMs).toLocaleString()} · {item.actor} · {item.action}
              {item.runId && <> · Run {item.runId}</>}
            </div>
          ))}
        </details>
      ) : null}
      <WorkActions work={work} gateway={gateway} />
      {onActivity && (
        <div className="work-links">
          <button type="button" onClick={(e) => onActivity(runId, e.currentTarget)}>
            View Run activity
          </button>
          <button type="button" onClick={(e) => onActivity(work.starterRunId, e.currentTarget)}>
            View parent Run
          </button>
        </div>
      )}
    </div>
  );
}
