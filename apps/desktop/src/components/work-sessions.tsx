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

export type ViewActivity = (runId: string, trigger: HTMLButtonElement) => void;
type Scope = { gateway: Gateway; watch?: WatchFeed; tagId: string };

export function useConversationWork(
  gateway: Gateway,
  watch: WatchFeed | undefined,
  tagId: string,
  messages: readonly Message[],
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
      items.push(row);
      grouped.set(id, items);
    }
    return grouped;
  }, [snapshot, messages]);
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

type RowProps = { gateway: Gateway; onActivity?: ViewActivity; work: WorkSession };

export function WorkRows({
  gateway,
  sessions,
  onActivity,
}: Omit<RowProps, "work"> & { sessions: WorkSession[] }) {
  if (!sessions.length) return null;
  return (
    <div className="work-list">
      {sessions.map((work) => (
        <WorkRow key={work.workSessionId} work={work} gateway={gateway} onActivity={onActivity} />
      ))}
    </div>
  );
}

function WorkRow({ work, gateway, onActivity }: RowProps) {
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
      {expanded && (
        <WorkDetail
          key={JSON.stringify([
            work.latestRunId,
            work.runningRunId,
            work.latestRunState,
            work.reportRunState,
            work.reportRunId,
          ])}
          work={work}
          gateway={gateway}
          onActivity={onActivity}
        />
      )}
    </div>
  );
}

function WorkDetail({ work, gateway, onActivity }: RowProps) {
  const [detail, setDetail] = useState<{ activity: string[]; report?: string; error?: string }>();
  const runId = work.runningRunId ?? work.latestRunId;
  useEffect(() => {
    let current = true;
    const report = work.reportRunId ? gateway.runResult?.(work.reportRunId) : undefined;
    void Promise.allSettled([gateway.runActivity?.(runId), report]).then(([events, result]) => {
      if (!current) return;
      setDetail({
        activity: events.status === "fulfilled" ? (events.value ?? []) : [],
        report: result.status === "fulfilled" ? result.value?.result : undefined,
        error:
          events.status === "rejected"
            ? describe(events.reason)
            : result.status === "rejected"
              ? describe(result.reason)
              : undefined,
      });
    });
    return () => {
      current = false;
    };
  }, [gateway, runId, work.reportRunId]);
  return (
    <div className="work-detail">
      <div>{workOrigin(work)}</div>
      {work.question && <p>{work.question}</p>}
      {work.approvals?.map((item) => (
        <p key={item.approvalId}>
          Approval {item.approvalId} · {item.summary}
        </p>
      ))}
      {!detail && <p role="status">Loading activity…</p>}
      {detail?.error && <p role="status">{detail.error}</p>}
      {detail?.report && <p>{detail.report}</p>}
      {work.delivery?.headCommit && (
        <div>
          Commit <code>{work.delivery.headCommit.slice(0, 12)}</code>
        </div>
      )}
      <div className="work-events">{detail?.activity.slice(-3).join("\n")}</div>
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
