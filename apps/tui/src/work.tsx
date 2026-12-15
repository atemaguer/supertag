/**
 * Work Sessions (↑ on an empty message): the longer work the conversation's turns started, each
 * with its state, the latest selected. Enter expands one: its Session, its latest Run, the
 * commands and tools that Run ran, its report, and what it delivered. A Work Session that
 * delivered a branch can be reviewed: `d` shows `git diff BASE...BRANCH` computed in the
 * directory the terminal UI started in (the Gateway keeps no repository contents), `o` opens its
 * pull request. Esc goes back, from a diff to the list.
 */
import {
  describe,
  type WorkBranch,
  type WorkDiff,
  type WorkSession,
  workOrigin,
  workState,
} from "@supertag/client/model";
import { useWorkSessions, type WatchFeed } from "@supertag/client/react";
import { useEffect, useRef, useState } from "react";
import type { TuiGateway } from "./connection";
import { clip, safe } from "./text";
import { color, type KeyEvent, pasteOnOneLine, type ScrollBoxRenderable, useKeyboard } from "./ui";

interface Detail {
  activity?: string[];
  report?: string;
  branch?: WorkBranch | null;
}

interface WorkProps {
  gateway: TuiGateway;
  watch: WatchFeed | undefined;
  tagId: string;
  /** The Sessions of the conversation's turns, whose Work Sessions are listed. */
  sessionIds: readonly string[];
  width: number;
  height: number;
  onClose(): void;
  operator: boolean;
  onProject(id: string): void;
}

export function WorkSessions(props: WorkProps) {
  const [all, setAll] = useState(false);
  return (
    <WorkList key={all ? "tag" : "conversation"} {...props} all={all} toggle={() => setAll(!all)} />
  );
}

function WorkList({
  operator,
  onProject,
  all,
  toggle,
  gateway,
  watch,
  tagId,
  sessionIds,
  width,
  height,
  onClose,
}: WorkProps & { all: boolean; toggle(): void }) {
  const snapshot = useWorkSessions({ gateway, tagId, watch }, all ? "open" : sessionIds);
  const sessions = snapshot?.rows;
  const [problem, setProblem] = useState("");
  const [selection, setSelection] = useState<string | undefined>();
  const [expanded, setExpanded] = useState<string | undefined>();
  const [details, setDetails] = useState<Record<string, Detail>>({});
  const [diff, setDiff] = useState<{ work: WorkSession; branch: WorkBranch; result?: WorkDiff }>();
  const [steering, setSteering] = useState<WorkSession | undefined>();
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const list = sessions ?? [];
  const position = list.findIndex((work) => work.workSessionId === selection);
  const at = position >= 0 ? position : all ? 0 : list.length - 1;
  const selected = list[at];

  // An expanded Work Session reads its activity, report and branch once per latest Run.
  const open = list.find((work) => work.workSessionId === expanded);
  const openKey = open
    ? `${open.runningRunId ?? ""}:${open.latestRunState}:${open.reportRunId ?? ""}:${open.workSessionId}:${open.latestRunId}:${open.reportRunState ?? ""}`
    : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: read again only when its Run moves.
  useEffect(() => {
    if (!open) return;
    let stopped = false;
    const id = open.workSessionId;
    setDetails((prior) => ({ ...prior, [id]: {} }));
    const merge = (part: Detail) =>
      !stopped && setDetails((prior) => ({ ...prior, [id]: { ...prior[id], ...part } }));
    void gateway.runActivity(open.runningRunId ?? open.latestRunId).then(
      (activity) => merge({ activity }),
      () => {},
    );
    if (open.reportRunId)
      void gateway.runResult(open.reportRunId).then(
        (run) => merge({ report: run.result }),
        () => {},
      );
    void gateway.workBranch(open).then(
      (branch) => merge({ branch: branch ?? null }),
      () => merge({ branch: null }),
    );
    return () => {
      stopped = true;
    };
  }, [gateway, openKey]);

  const branchOf = (work: WorkSession | undefined) =>
    work ? (details[work.workSessionId]?.branch ?? undefined) : undefined;
  const showDiff = async (work: WorkSession) => {
    const branch = branchOf(work) ?? (await gateway.workBranch(work).catch(() => undefined));
    if (!branch) {
      setProblem("This Work Session has not delivered a branch yet.");
      return;
    }
    setDiff({ work, branch });
    const result = await gateway.diff(branch);
    setDiff((prior) =>
      prior?.work.workSessionId === work.workSessionId ? { ...prior, result } : prior,
    );
  };
  const openPullRequest = (work: WorkSession | undefined) => {
    const url =
      branchOf(work)?.pullRequest ?? (diff?.work === work ? diff?.branch.pullRequest : undefined);
    if (!url) {
      setProblem("This Work Session has no pull request.");
      return;
    }
    try {
      gateway.open(url);
      setProblem(`Opened ${url}`);
    } catch (error) {
      setProblem(describe(error));
    }
  };

  const scroll = useRef<ScrollBoxRenderable>(null);
  useKeyboard((event: KeyEvent) => {
    if (steering) {
      if (event.name === "escape" && !sending) setSteering(undefined);
      return;
    }
    if (diff) {
      const box = scroll.current;
      const page = Math.max(1, (box?.viewport.height ?? 10) - 2);
      if (event.name === "escape") setDiff(undefined);
      else if (event.name === "down" || event.name === "j") box?.scrollBy(1);
      else if (event.name === "up" || event.name === "k") box?.scrollBy(-1);
      else if (event.name === "pagedown" || event.name === "space") box?.scrollBy(page);
      else if (event.name === "pageup") box?.scrollBy(-page);
      else if (event.name === "o") openPullRequest(diff.work);
      return;
    }
    if (event.name === "escape") onClose();
    else if (event.name === "a" && operator) toggle();
    else if (event.name === "p" && selected?.projectId) onProject(selected.projectId);
    else if (selected && ["up", "down", "j", "k"].includes(event.name)) {
      setExpanded(undefined);
      const step = event.name === "down" || event.name === "j" ? 1 : -1;
      setSelection(list[Math.max(0, Math.min(at + step, list.length - 1))]?.workSessionId);
    } else if ((event.name === "return" || event.name === "enter") && selected) {
      setSelection(selected.workSessionId);
      setExpanded((prior) =>
        prior === selected.workSessionId ? undefined : selected.workSessionId,
      );
    } else if (event.name === "d" && selected) void showDiff(selected);
    else if (event.name === "o" && selected) openPullRequest(selected);
    else if (event.name === "s" && selected && selected.runningRunId) {
      setSteering(selected);
      setDraft("");
    }
  });

  const sendSteering = async (text: string) => {
    if (!steering || !text.trim() || sending) return;
    setSending(true);
    try {
      const receipt = await gateway.steerRun(
        steering.runningRunId ?? steering.latestRunId,
        text.trim(),
      );
      setProblem(
        receipt.state === "pending"
          ? "Message offered to the running Run."
          : `Message ${receipt.state}; follow-up Run ${receipt.followerRunId}.`,
      );
      setSteering(undefined);
      setDraft("");
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setSending(false);
    }
  };

  const inner = Math.max(20, width - 4);
  if (diff) {
    const result = diff.result;
    return (
      <box
        width={width}
        height={height}
        flexDirection="column"
        border
        borderColor={color.focus}
        backgroundColor="#151515"
        title={`Diff · ${clip(diff.work.title || diff.work.workSessionId, 40)}`}
      >
        <text fg={color.muted}>{clip(`Branch ${diff.branch.branch}`, inner)}</text>
        {result?.note ? <text fg={color.warning}>{safe(result.note)}</text> : null}
        {!result ? <text fg={color.muted}>Computing the diff with git…</text> : null}
        {result?.reason ? (
          <>
            <text fg={color.warning}>{safe(result.reason)}</text>
            {diff.branch.pullRequest ? (
              <text fg={color.text}>Pull request: {safe(diff.branch.pullRequest)}</text>
            ) : null}
          </>
        ) : null}
        {result?.text !== undefined ? (
          <scrollbox ref={scroll} flexGrow={1} minHeight={0}>
            {result.text === "" ? <text fg={color.muted}>No changes.</text> : null}
            {result.text
              .split("\n")
              .slice(0, 20_000)
              .map((line, position) => (
                <text
                  // biome-ignore lint/suspicious/noArrayIndexKey: a diff's lines never move.
                  key={position}
                  fg={
                    line.startsWith("+++") || line.startsWith("---")
                      ? color.strong
                      : line.startsWith("+")
                        ? color.you
                        : line.startsWith("-")
                          ? color.error
                          : line.startsWith("@@")
                            ? color.accent
                            : color.text
                  }
                >
                  {safe(line) || " "}
                </text>
              ))}
          </scrollbox>
        ) : (
          <box flexGrow={1} />
        )}
        <text fg={color.faint}>
          ↑ ↓ PgUp PgDn scroll{diff.branch.pullRequest ? " · o open the pull request" : ""} · Esc
          back
        </text>
      </box>
    );
  }
  const rows = Math.max(1, height - (expanded ? 20 : 6));
  const start = Math.max(0, Math.min(list.length - rows, at - Math.floor(rows / 2)));
  return (
    <box
      width={width}
      maxHeight={height}
      flexDirection="column"
      border
      borderColor={color.focus}
      backgroundColor="#151515"
      title={all ? `Work Sessions · ${tagId} · open` : "Work Sessions · conversation"}
    >
      {sessions === undefined && !snapshot?.error && !problem ? (
        <text fg={color.muted}>Loading Work Sessions…</text>
      ) : null}
      {sessions?.length === 0 ? (
        <text fg={color.muted}>
          {all
            ? "No open work Sessions for this Tag."
            : "No turn of this conversation started a Work Session."}
        </text>
      ) : null}
      {list.length > rows ? (
        <text fg={color.muted}>
          {at + 1} of {list.length}
        </text>
      ) : null}
      {list.slice(start, start + rows).map((work, offset) => {
        const position = offset + start;
        const state = workState(work);
        const isOpen = work.workSessionId === expanded;
        const detail = details[work.workSessionId];
        return (
          <box key={work.workSessionId} flexDirection="column">
            <text
              fg={position === at ? color.strong : color.text}
              bg={position === at ? color.selected : undefined}
            >
              {isOpen ? "▾ " : "▸ "}
              {clip(work.title || work.workSessionId, Math.max(10, inner - state.length - 4))}
              <span fg={state.startsWith("waiting") ? color.warning : color.muted}> {state}</span>
            </text>
            {isOpen ? (
              <box flexDirection="column" paddingLeft={2}>
                <text fg={color.muted}>
                  {clip(`Session ${work.workSessionId} · ${work.tagId}`, inner - 2)}
                </text>
                <text fg={color.muted}>{clip(workOrigin(work), inner - 2)}</text>
                {work.runningRunId && work.runningRunId !== work.latestRunId ? (
                  <text fg={color.muted}>Running {safe(work.runningRunId)}</text>
                ) : null}
                <text fg={color.muted}>
                  Latest Run {safe(work.latestRunId)} · {work.latestRunState}
                </text>
                {work.approvals?.map((approval) => (
                  <text key={approval.approvalId} fg={color.warning}>
                    {clip(`Approval ${approval.approvalId} · ${approval.summary}`, inner - 2)}
                  </text>
                ))}
                {work.question ? <text fg={color.warning}>Asks: {safe(work.question)}</text> : null}
                {(detail?.activity ?? []).slice(-8).map((line, index) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: activity is append-only.
                  <text key={index} fg={color.faint}>
                    {clip(`› ${line}`, inner - 2)}
                  </text>
                ))}
                {detail?.report ? (
                  <text fg={color.text}>Report: {clip(detail.report, (inner - 10) * 3)}</text>
                ) : null}
                {work.delivery ? (
                  <text fg={color.muted}>
                    Delivered {work.delivery.changedFiles}{" "}
                    {work.delivery.changedFiles === 1 ? "file" : "files"}
                    {work.delivery.headCommit ? ` at ${work.delivery.headCommit.slice(0, 12)}` : ""}
                  </text>
                ) : null}
              </box>
            ) : null}
            {branchOf(work) ? (
              <text fg={color.accent} paddingLeft={2}>
                {clip(`Branch ${branchOf(work)?.branch}`, inner - 22)}
                <span fg={color.faint}>
                  {"   d diff"}
                  {branchOf(work)?.pullRequest ? "  o open" : ""}
                </span>
              </text>
            ) : null}
          </box>
        );
      })}
      {snapshot?.error ? <text fg={color.warning}>{safe(snapshot.error)}</text> : null}
      {problem ? <text fg={color.warning}>{safe(problem)}</text> : null}
      {steering ? (
        <box
          border
          borderColor={color.focus}
          height={3}
          title={`Steer ${clip(steering.title, 30)}`}
        >
          <input
            focused
            onPaste={pasteOnOneLine}
            value={draft}
            onInput={setDraft}
            onSubmit={(value: string) => void sendSteering(String(value))}
            placeholder="Message for this running work Session"
          />
        </box>
      ) : null}
      <text fg={color.faint}>
        ↑ ↓ move · Enter expand{operator ? (all ? " · a conversation" : " · a all open") : ""}
        {selected?.projectId ? " · p Project" : ""}
        {selected?.runningRunId ? " · s steer" : ""} · Esc back
      </text>
    </box>
  );
}
