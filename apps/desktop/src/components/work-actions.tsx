import {
  canContinueWorkSession,
  describe,
  type Gateway,
  guidanceReceipt,
  type WorkSession,
} from "@supertag/client/model";
import { newOperationId } from "@supertag/client/react";
import { useState } from "react";
import { ApprovalCard, type ApprovalCardState, useApprovalCards } from "./needs-you";

type Props = { gateway: Gateway; work: WorkSession };

export function WorkApprovals({
  gateway,
  work,
  conversation,
}: Props & { conversation?: ApprovalCardState[] }) {
  const pending = (work.approvals ?? []).map((item) => ({ ...item, tagId: work.tagId }));
  const { cards, decide } = useApprovalCards(gateway, pending);
  return cards.map((card) => {
    const existing = conversation?.find((item) => item.approvalId === card.approvalId);
    if (existing)
      return existing.outcome ? null : (
        <div key={card.approvalId} className="work-links">
          <button
            type="button"
            onClick={() => document.getElementById(`approval-${card.approvalId}`)?.focus()}
          >
            Review approval · {card.summary}
          </button>
        </div>
      );
    return gateway.decideApproval && gateway.approval ? (
      <ApprovalCard key={card.approvalId} gateway={gateway} card={card} decide={decide} />
    ) : (
      <p key={card.approvalId}>
        Approval {card.approvalId} · {card.summary}
      </p>
    );
  });
}

const confirmations = {
  cancel: [
    "Cancel Run",
    "Stop this Run only. The Session stays open and queued work can still run.",
  ],
  close: [
    "Close Session",
    "Stop queued work and prevent new turns. The current Run can finish. Closing may start landing changes in the Workspace.",
  ],
  discard: [
    "Discard work",
    "Close the Session, stop current and queued work, and withdraw changes still waiting to land. This cannot undo actions already taken.",
  ],
} as const;
type Action = keyof typeof confirmations;

export function WorkActions({ gateway, work }: Props) {
  const [confirm, setConfirm] = useState<{ kind: Action; runId: string | undefined }>();
  const [busy, setBusy] = useState(false);
  const [receipt, setReceipt] = useState("");
  const [problem, setProblem] = useState("");
  const [closed, setClosed] = useState(false);
  const [cancelled, setCancelled] = useState<string>();
  const [draft, setDraft] = useState({ target: "", text: "", id: "" });
  const open = !closed && work.closedAtMs === undefined;
  const runId = work.runningRunId;
  // A Watch refresh can replace the active Run while the person types. Never retarget a draft.
  let target: string | undefined;
  if (runId && open && gateway.steerRun && !work.approvals?.length && runId !== cancelled)
    target = `run/${runId}`;
  if (!closed && gateway.continueWorkSession && canContinueWorkSession(work))
    target = `parent/${work.latestRunId}`;
  const message = draft.target === target ? draft.text : "";
  const confirmation = confirm && open && confirm.runId === runId ? confirm.kind : undefined;
  const execute = async (action: () => Promise<string>) => {
    if (busy) return;
    setBusy(true);
    setProblem("");
    setReceipt("");
    try {
      setReceipt(await action());
      setConfirm(undefined);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const send = () =>
    execute(async () => {
      const id = draft.id || newOperationId();
      setDraft({ ...draft, id });
      let status: string;
      if (runId && gateway.steerRun) {
        status = guidanceReceipt(await gateway.steerRun(runId, message.trim(), id));
      } else if (!runId && gateway.continueWorkSession) {
        await gateway.continueWorkSession(work, message.trim(), id);
        status = "Sent to the parent conversation.";
      } else throw "This connection cannot send guidance.";
      setDraft({ target: "", text: "", id: "" });
      return status;
    });
  const apply = () =>
    execute(async () => {
      if (confirmation === "cancel" && runId && gateway.cancelRun) {
        await gateway.cancelRun(runId);
        setCancelled(runId);
        return "Run cancelled.";
      }
      if ((confirmation === "close" || confirmation === "discard") && gateway.closeWorkSession) {
        await gateway.closeWorkSession(work.workSessionId, confirmation === "discard");
        setClosed(true);
        return confirmation === "discard" ? "Work discarded." : "Session closed.";
      }
      throw "This action is no longer available.";
    });
  const actions: Action[] = [];
  if (runId && gateway.cancelRun && runId !== cancelled) actions.push("cancel");
  if (gateway.closeWorkSession) actions.push("close", "discard");
  const label = runId ? "Guide Run" : work.question ? "Answer in parent" : "Ask parent to continue";
  return (
    <>
      {work.question && open && !runId && !target && (
        <p>Only the parent Session can relay this answer. You can’t reply from here.</p>
      )}
      {target && !confirmation && (
        <form
          className="needs-you-actions"
          onSubmit={(event) => {
            event.preventDefault();
            if (message.trim()) void send();
          }}
        >
          <input
            className="needs-you-reason"
            aria-label={label}
            placeholder={runId ? "Guide the current Run…" : "Message the parent conversation…"}
            value={message}
            disabled={busy}
            onChange={(event) => {
              setDraft({ target, text: event.target.value, id: "" });
              setProblem("");
            }}
          />
          <button type="submit" className="pill" disabled={!message.trim() || busy}>
            {problem && message ? "Retry" : label}
          </button>
        </form>
      )}
      {confirmation ? (
        <>
          <p>{confirmations[confirmation][1]}</p>
          <div className="needs-you-actions">
            <button type="button" className="pill" disabled={busy} onClick={() => void apply()}>
              Confirm {confirmations[confirmation][0]}
            </button>
            <button
              type="button"
              className="pill quiet"
              disabled={busy}
              onClick={() => {
                setConfirm(undefined);
                setProblem("");
              }}
            >
              Go back
            </button>
          </div>
        </>
      ) : (
        open &&
        actions.length > 0 && (
          <div className="work-links work-controls">
            {actions.map((kind) => (
              <button
                key={kind}
                type="button"
                disabled={busy}
                onClick={() => {
                  setConfirm({ kind, runId });
                  setProblem("");
                }}
              >
                {confirmations[kind][0]}
              </button>
            ))}
          </div>
        )
      )}
      {busy && <p role="status">Sending…</p>}
      {receipt && <p role="status">{receipt}</p>}
      {problem && <p role="alert">{problem}</p>}
    </>
  );
}
