import type {
  AttemptDecisionName,
  Gateway,
  RunEvent,
  Message as TagMessage,
} from "@supertag/client/model";
import { dividerLabel, fromOperator, RUNNING, turnNotice, turnView } from "@supertag/client/model";
import { useTurnEvents } from "@supertag/client/react";
import { Check, Copy, ListTree } from "lucide-react";
import { useEffect, useState } from "react";
import { defaultRehypePlugins } from "streamdown";
import { Message, MessageContent, MessageResponse } from "./ai-elements/message";
import { ExternalLink } from "./external-link";

/**
 * Streamdown's plugins, except that a link it would block, such as a relative path to a file in
 * the repository (`README.md`), shows as its text rather than with a "[blocked]" marker.
 */
const [harden, hardening] = defaultRehypePlugins["harden"] as [
  (options: Record<string, unknown>) => unknown,
  Record<string, unknown>,
];
const REHYPE_PLUGINS = [
  ...Object.entries(defaultRehypePlugins)
    .filter(([name]) => name !== "harden")
    .map(([, plugin]) => plugin),
  [harden, { ...hardening, linkBlockPolicy: "text-only" }],
] as NonNullable<Parameters<typeof MessageResponse>[0]["rehypePlugins"]>;

import { Button } from "./ui/button";
import { WorkedFor, workedForMs } from "./worked-for";

/**
 * A conversation entry that shows its turn's messages and what it is doing, as the conversation's
 * follow pushes them, and why it still waits for a Worker Host while it is queued or, running, for
 * the Worker Host holding its Session's last delivery.
 */
export function LiveConversationEntry(
  props: Omit<Parameters<typeof ConversationEntry>[0], "events"> & {
    readEvents: Gateway["events"];
  },
) {
  const { message, wait, answers, ...entry } = props;
  const joined = fromOperator(message) && message.liveInput?.state === "accepted";
  // A message that joined a turn shows nothing of its own; the last of them shows that turn's reply.
  const turn = answers ?? (joined ? undefined : message);
  const events = useTurnEvents(props.readEvents, turn ? { ...turn, runId: turn.run.runId } : {});
  // A queued turn waits for a Worker Host; a running one may wait for the host holding its
  // Session's last delivery. The follow clears a reason once it no longer holds.
  const waiting =
    turn && (turn.run.state === "queued" || turn.run.waitingForHolder) ? wait : undefined;
  return (
    <ConversationEntry
      {...entry}
      message={message}
      answers={answers}
      events={events}
      wait={waiting}
    />
  );
}

export function ConversationEntry({
  message,
  answers,
  replyLater,
  events = [],
  wait,
  writing,
  activeRun,
  delivery,
  divider,
  work,
  onActivity,
  resolveAttempt,
}: {
  work?: React.ReactNode;
  message: TagMessage;
  /**
   * The turn this message joined, when it is the last message that joined it: its reply shows
   * here, after every message it answers.
   */
  answers?: TagMessage;
  /** Shows only the person's message: its reply shows after a later message that joined it. */
  replyLater?: boolean;
  /** The turn's recorded events, for the messages the Tag wrote and what it is doing. */
  events?: readonly RunEvent[];
  /** Why the queued turn has not started, such as a Worker Host slot an uncertain Attempt keeps. */
  wait?: string;
  /** The text of the message the Tag is writing now, shown as it is written. */
  writing?: string;
  /** The delivery of the operator's message, shown when it is their last one. */
  delivery?: string;
  /** When a time divider precedes this exchange: its time in milliseconds since the epoch. */
  divider?: number;
  activeRun?: string;
  onActivity(runId: string, trigger: HTMLButtonElement): void;
  /** Decides about the turn when it is uncertain: run it again, or record it as failed. */
  resolveAttempt?: Gateway["resolveAttempt"];
}) {
  const prompt = message.run.prompt;
  const own = fromOperator(message);
  // The reply shown here: the joined turn's, after its last joined message.
  const shown = answers ?? message;
  const { run, workSessionReportId, scheduleId } = shown;
  const report = workSessionReportId !== undefined;
  const scheduled = scheduleId !== undefined;
  const input = !answers && fromOperator(message) ? message.liveInput : undefined;
  const notice = turnNotice(run.state, input?.state);
  const joined = input?.state === "accepted";
  const activityRun = joined ? input.runId : run.runId;
  const turn = turnView(joined ? [] : events, run.result);
  const working = RUNNING.has(run.state);
  // The message the Tag is writing streams into its own bubble until it is recorded.
  const written = !joined && !run.result && writing?.trim() ? writing : undefined;
  const bubbles = [
    ...turn.messages.map((text) => ({ text, className: "tag-message" })),
    ...(written ? [{ text: written, className: "tag-message writing" }] : []),
    ...(run.result && !joined ? [{ text: run.result, className: "result-text" }] : []),
  ];
  // While the turn runs the Tag is typing, after whatever it has written so far, until its result.
  const typing = working && !joined && !run.result;
  const openActivity = (trigger: HTMLButtonElement) => onActivity(activityRun, trigger);
  // A turn that took a while says so under its reply, as a way to its activity.
  const worked = joined ? undefined : workedForMs(shown);
  const activity = {
    expanded: activeRun === activityRun,
    controls: activeRun ? "activity" : undefined,
    open: openActivity,
  };
  return (
    <>
      {divider !== undefined && (
        <div className="time-divider" title={new Date(divider).toLocaleString()}>
          {dividerLabel(divider)}
        </div>
      )}
      <article className="exchange">
        {own && prompt?.startsWith("[Delivery receipt] ") ? (
          <details className="past-receipt">
            <summary>Delivery receipt · archived</summary>
            {prompt}
          </details>
        ) : (
          own && (
            <Message from="user" className="user-turn">
              <span className="visually-hidden">You</span>
              <Bubble text={prompt ?? ""} className="prompt-text" tail />
              {delivery && (
                <div className="delivery" data-delivery={delivery}>
                  {delivery}
                </div>
              )}
            </Message>
          )
        )}
        {!replyLater && (
          <Message from="assistant" className="tag-turn">
            <span className="visually-hidden">{run.tagId}</span>
            {bubbles.map((bubble, index) => (
              <Bubble
                // Messages are append-only, so their position is their identity.
                // biome-ignore lint/suspicious/noArrayIndexKey: see above.
                key={index}
                text={bubble.text}
                markdown
                className={bubble.className}
                tail={!typing && index === bubbles.length - 1}
                // A settled reply opens its activity from its last bubble's actions.
                activity={!typing && index === bubbles.length - 1 ? activity : undefined}
              />
            ))}
            {!typing && bubbles.length > 0 && worked !== undefined && (
              <WorkedFor
                ms={worked}
                expanded={activity.expanded}
                controls={activity.controls}
                onOpen={openActivity}
              />
            )}
            {typing && (
              // The dots alone say the Tag is working, as in a messaging app. They open the turn's
              // activity, and only their label names the current step.
              <div className="typing" role="status">
                <button
                  type="button"
                  className="typing-button"
                  aria-label={`${run.tagId} is working${turn.status ? `: ${turn.status}` : ""} · View Run activity`}
                  aria-expanded={activeRun === activityRun}
                  aria-controls={activeRun ? "activity" : undefined}
                  onClick={(event) => openActivity(event.currentTarget)}
                >
                  <span className="bubble typing-bubble tail" aria-hidden>
                    <span className="working-dots">
                      <span />
                      <span />
                      <span />
                    </span>
                  </span>
                </button>
                {wait && <p className="run-wait">{wait}</p>}
              </div>
            )}
            {work}
            {report && (
              <div className="turn-meta">
                <span className="report-label">
                  Work Session report
                  {message.workSessionClosed ? ` · closed: ${message.workSessionClosed}` : ""}
                </span>
              </div>
            )}
            {scheduled && (
              // The Tag speaks because it asked to be woken, not because the operator wrote.
              <div className="turn-meta">
                <span className="report-label">Scheduled</span>
              </div>
            )}
            {/* A settled turn says something here only when it did not simply succeed, or when it
              has no bubble whose actions open its activity. */}
            {!typing && (notice || bubbles.length === 0) && (
              <div className="turn-meta">
                <Button
                  variant="ghost"
                  className="run-status"
                  data-state={run.state}
                  data-tone={notice?.tone ?? "muted"}
                  aria-label={`${notice?.text ?? "Completed"} · View Run activity`}
                  aria-expanded={activity.expanded}
                  aria-controls={activity.controls}
                  onClick={(event) => openActivity(event.currentTarget)}
                >
                  <span className="status-dot" aria-hidden />
                  {notice?.text ?? "View activity"}
                </Button>
              </div>
            )}
            {run.state === "uncertain" && run.attemptId && resolveAttempt && (
              <UncertainTurn runId={run.runId} attemptId={run.attemptId} resolve={resolveAttempt} />
            )}
          </Message>
        )}
      </article>
    </>
  );
}

/**
 * What an uncertain turn offers its owner: the Session runs no later turn until someone decides,
 * so the turn can run again or be recorded as failed. The Gateway accepts either only once the
 * Worker Host confirmed the turn stopped, and says so otherwise.
 */
export function UncertainTurn({
  runId,
  attemptId,
  resolve,
}: {
  runId: string;
  attemptId: string;
  resolve: NonNullable<Gateway["resolveAttempt"]>;
}) {
  const [busy, setBusy] = useState<AttemptDecisionName | undefined>();
  const [problem, setProblem] = useState("");
  const decide = (decision: AttemptDecisionName) => {
    if (busy) return;
    setBusy(decision);
    setProblem("");
    resolve(runId, attemptId, decision).then(
      () => setBusy(undefined),
      (error: unknown) => {
        setBusy(undefined);
        setProblem(typeof error === "string" ? error : "Could not record the decision.");
      },
    );
  };
  return (
    <div className="turn-meta uncertain-turn">
      <p className="uncertain-help">
        SuperTag lost track of this turn, so it doesn't know whether it finished. Your next messages
        wait until you decide.
      </p>
      <div className="uncertain-actions">
        <Button
          variant="outline"
          size="sm"
          disabled={busy !== undefined}
          onClick={() => decide("retry")}
        >
          {busy === "retry" ? "Retrying…" : "Retry"}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          disabled={busy !== undefined}
          onClick={() => decide("failed")}
        >
          {busy === "failed" ? "Marking failed…" : "Mark failed"}
        </Button>
      </div>
      {problem && (
        <p className="uncertain-problem" role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}

/** One message bubble, with a copy action beside it on hover. */
export function Bubble({
  text,
  markdown,
  className,
  tail,
  activity,
}: {
  text: string;
  /** The Tag writes markdown; the operator's text shows as typed. */
  markdown?: boolean;
  className: string;
  /** The last bubble of a group, which gets the tail corner. */
  tail?: boolean;
  /** Opens the turn's Run activity from the bubble's actions. */
  activity?: { expanded: boolean; controls?: string; open(trigger: HTMLButtonElement): void };
}) {
  return (
    <div className="bubble-row">
      <MessageContent className={`bubble ${className}${tail ? " tail" : ""}`}>
        {markdown ? (
          <MessageResponse
            className="markdown"
            components={{ a: ExternalLink }}
            rehypePlugins={REHYPE_PLUGINS}
          >
            {text}
          </MessageResponse>
        ) : (
          text
        )}
      </MessageContent>
      <div className="bubble-actions">
        <CopyText text={text} />
        {activity && (
          <Button
            variant="ghost"
            size="icon"
            className="icon-button"
            aria-label="View Run activity"
            title="View Run activity"
            aria-expanded={activity.expanded}
            aria-controls={activity.controls}
            onClick={(event) => activity.open(event.currentTarget)}
          >
            <ListTree size={14} aria-hidden />
          </Button>
        )}
      </div>
    </div>
  );
}

export function CopyText({ text, label = "Copy message" }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1_500);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <Button
      variant="ghost"
      size="icon"
      className="icon-button"
      aria-label={copied ? "Copied" : label}
      title={copied ? "Copied" : label}
      onClick={() =>
        navigator.clipboard.writeText(text).then(
          () => setCopied(true),
          () => {},
        )
      }
    >
      {copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
    </Button>
  );
}
