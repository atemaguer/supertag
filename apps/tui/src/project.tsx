/**
 * Projects: the view of one (what `supertag describe project` shows, kept current), where
 * `m` sends its owner a follow-up and, while it is ready for review, `a` approves it and `c` asks
 * for changes; and the form `/new-project` opens to create one owned by the selected Tag, with a
 * budget. A created Project starts its owner's first turn; when it could not start, `r`
 * starts it once that is fixed.
 */
import {
  describe,
  formatMoney,
  newProjectId,
  type Project,
  parseBudget,
  projectHold,
  statusLabel,
} from "@supertag/client/model";
import { useProjectOverview, type WatchFeed } from "@supertag/client/react";
import { useEffect, useRef, useState } from "react";
import type { TuiGateway } from "./connection";
import { clip, safe } from "./text";
import { color, type KeyEvent, pasteOnOneLine, type ScrollBoxRenderable, useKeyboard } from "./ui";

const date = (ms: number) =>
  new Date(ms).toLocaleString("en-US", {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });

/** The lines describing a Project, as `supertag describe project` does. */
export function projectLines(project: Project, tagName: (tagId: string) => string): string[] {
  const hold = projectHold(project);
  const lines = [
    `${project.projectId} · ${statusLabel(project.status)}${hold && hold !== project.status && hold !== "review" ? ` · ${hold}` : ""}${project.ongoing ? " · ongoing" : ""}`,
    `Owner: ${tagName(project.ownerTagId)}`,
  ];
  const budget = project.budget;
  const spent = project.spentMinor;
  if (budget) {
    const used = spent ?? 0;
    lines.push(
      `Budget: ${formatMoney(used, budget.currency)} of ${formatMoney(budget.minor, budget.currency)} spent · ${formatMoney(budget.minor - used, budget.currency)} left`,
    );
  } else if (spent !== undefined) {
    lines.push(`Spent: ${spent} minor units · no budget`);
  } else lines.push("No budget");
  if (project.deadlineMs !== undefined) lines.push(`Deadline: ${date(project.deadlineMs)}`);
  if (project.pausedAtMs !== undefined) lines.push(`Paused since ${date(project.pausedAtMs)}`);
  if (project.idleSinceMs !== undefined)
    lines.push(
      `Idle since ${date(project.idleSinceMs)}: its owner's last turn left nothing running`,
    );
  if (project.createdBy) lines.push(`Created by ${project.createdBy}`);
  if (!project.startingRunId) lines.push("Its first turn has not started.");
  return lines;
}

interface Exchange {
  text: string;
  runId?: string;
  state?: string;
  result?: string;
  error?: string;
}

function RunResult({ gateway, runId }: { gateway: TuiGateway; runId: string }) {
  const [result, setResult] = useState("Loading Run…");
  useEffect(() => {
    let current = true;
    void gateway.runResult(runId).then(
      (run) => {
        if (current) setResult([run.state, run.result].filter(Boolean).join("\n"));
      },
      (error) => {
        if (current) setResult(describe(error));
      },
    );
    return () => {
      current = false;
    };
  }, [gateway, runId]);
  return <text fg={color.text}>{safe(result)}</text>;
}

export function ProjectView({
  gateway,
  watch,
  project: listed,
  focused,
  tagName,
  onChanged,
}: {
  gateway: TuiGateway;
  watch: WatchFeed | undefined;
  project: Project;
  focused: boolean;
  tagName(tagId: string): string;
  onChanged(): void;
}) {
  const id = listed.projectId;
  const { view, error: overviewError, refresh } = useProjectOverview(gateway, watch, id);
  const scroll = useRef<ScrollBoxRenderable>(null);
  const [selectedRun, selectRun] = useState<string>();
  const runs = [
    ...new Set(
      view?.sections.flatMap((section) =>
        section.lines.flatMap((line) => (line.runId ? [line.runId] : [])),
      ),
    ),
  ];
  const selectedIndex = selectedRun ? runs.indexOf(selectedRun) : -1;
  const [project, setProject] = useState(listed);
  const [mode, setMode] = useState<"view" | "message" | "changes">("view");
  const [draft, setDraft] = useState("");
  const [feedback, setFeedback] = useState("");
  const [exchange, setExchange] = useState<Exchange | undefined>();
  const [problem, setProblem] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => setProject(listed), [listed]);
  useEffect(() => {
    if (view) setProject(view.project);
  }, [view]);

  // The follow-up's reply: read until its turn finishes.
  const runId = exchange?.runId;
  const finished = exchange?.result !== undefined;
  useEffect(() => {
    if (!runId || finished) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const run = await gateway.runResult(runId);
        if (stopped) return;
        const done = ["succeeded", "failed", "cancelled"].includes(run.state);
        setExchange((prior) =>
          prior && prior.runId === runId
            ? { ...prior, state: run.state, ...(done ? { result: run.result } : {}) }
            : prior,
        );
        if (done) return;
      } catch {
        // Read again on the next tick.
      }
      if (!stopped) timer = setTimeout(poll, 1_000);
    };
    void poll();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [gateway, runId, finished]);

  async function send(text: string) {
    const trimmed = text.trim();
    if (!trimmed || busy) return;
    setBusy(true);
    setProblem("");
    try {
      const sent = await gateway.messageProject(id, trimmed);
      refresh();
      setExchange({ text: trimmed, runId: sent.runId, state: "queued" });
      setDraft("");
      setMode("view");
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  }

  async function review(approved: boolean, text: string) {
    if (busy) return;
    setBusy(true);
    setProblem("");
    try {
      setProject(await gateway.reviewProject(id, approved, text.trim()));
      refresh();
      setFeedback("");
      setMode("view");
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  }

  const reviewable = project.status === "ready_for_review";
  const canApprove = reviewable && view?.canApprove;
  useKeyboard((key: KeyEvent) => {
    if (!focused || key.ctrl || key.meta) return;
    if (mode !== "view") {
      if (key.name === "escape") setMode("view");
      return;
    }
    const page = Math.max(1, (scroll.current?.viewport.height ?? 2) - 2);
    if (key.name === "pagedown") scroll.current?.scrollBy(page);
    if (key.name === "pageup") scroll.current?.scrollBy(-page);
    if (selectedIndex >= 0) {
      if (key.name === "escape" || key.name === "v") selectRun(undefined);
      if (key.name === "down") selectRun(runs[(selectedIndex + 1) % runs.length]);
      if (key.name === "up") selectRun(runs[(selectedIndex + runs.length - 1) % runs.length]);
      return;
    }
    if (key.name === "v") selectRun(runs[0]);
    if (key.name === "m") setMode("message");
    else if (canApprove && key.name === "a") void review(true, "");
    else if (reviewable && key.name === "c") setMode("changes");
  });

  if (selectedRun && selectedIndex >= 0)
    return (
      <box flexDirection="column" minHeight={0} flexGrow={1}>
        <text fg={color.strong}>
          Run {safe(selectedRun)} · {selectedIndex + 1} of {runs.length}
        </text>
        <scrollbox key={selectedRun} ref={scroll} flexGrow={1} minHeight={0}>
          <RunResult gateway={gateway} runId={selectedRun} />
        </scrollbox>
        <text fg={color.faint}>↑ ↓ other Runs · PgUp/PgDn scroll · Esc back</text>
      </box>
    );

  const owner = tagName(project.ownerTagId);
  return (
    <box
      flexDirection="column"
      flexGrow={1}
      minHeight={0}
      minWidth={0}
      paddingLeft={1}
      paddingRight={1}
    >
      <scrollbox ref={scroll} flexGrow={1} minHeight={0}>
        <text fg={color.strong}>{safe(project.outcome)}</text>
        {projectLines(project, tagName).map((line) => (
          <text key={line} fg={color.muted}>
            {safe(line)}
          </text>
        ))}
        {overviewError && <text fg={color.error}>{safe(overviewError)}</text>}
        {view?.sections.map(({ heading, lines }) => (
          <box key={heading} flexDirection="column" marginTop={1}>
            <text fg={color.strong}>{heading}</text>
            {lines.map(({ text, runId }) => (
              <text key={JSON.stringify([text, runId])} fg={color.text}>
                {safe(text)}
                {runId ? ` · Run ${safe(runId)}` : ""}
              </text>
            ))}
          </box>
        ))}
        {!view && project.completionSummary ? (
          <box flexDirection="column" marginTop={1}>
            <text fg={color.faint}>{reviewable ? "Ready for review" : "Summary"}</text>
            <text fg={color.text}>{safe(project.completionSummary)}</text>
          </box>
        ) : null}
      </scrollbox>
      {exchange ? (
        <box flexDirection="column" marginTop={1}>
          <text fg={color.you}>You: {safe(exchange.text)}</text>
          {exchange.result !== undefined ? (
            <text fg={color.text}>
              {safe(owner)}: {safe(exchange.result || `(${exchange.state})`)}
            </text>
          ) : (
            <text fg={color.faint}>
              {safe(owner)} {exchange.state === "running" ? "is working…" : "has it queued…"}
            </text>
          )}
        </box>
      ) : null}
      {problem ? <text fg={color.error}>{safe(problem)}</text> : null}
      {mode === "message" || mode === "changes" ? (
        <box
          border
          borderColor={focused ? color.focus : color.border}
          height={3}
          flexShrink={0}
          title={mode === "message" ? `Message ${clip(owner, 30)}` : "What should change?"}
        >
          <input
            onPaste={pasteOnOneLine}
            focused={focused}
            placeholder={
              mode === "message" ? "A follow-up for the owner" : "Feedback for the owner"
            }
            value={mode === "message" ? draft : feedback}
            onInput={(value: string) => (mode === "message" ? setDraft(value) : setFeedback(value))}
            onSubmit={(value: string) =>
              mode === "message" ? void send(String(value)) : void review(false, String(value))
            }
          />
        </box>
      ) : null}
      <text fg={color.faint} flexShrink={0}>
        {busy
          ? "Waiting for the Gateway…"
          : mode === "view"
            ? `PgUp/PgDn scroll · m message ${clip(owner, 20)}${canApprove ? " · a approve" : ""}${reviewable ? " · c request changes" : ""}${runs.length ? " · v view Runs" : ""}${draft ? " (draft kept)" : ""}`
            : "Enter send · Esc back (the draft is kept)"}
      </text>
    </box>
  );
}

const FIELDS = ["Outcome", "Budget"] as const;

/**
 * The new Project form, for a Project `owner` owns: its outcome and a budget such as
 * `300 USD` or `$12.50` (empty: none). ↑ ↓ move between fields, Enter moves on and, on the
 * budget, creates it.
 */
export function ProjectForm({
  gateway,
  owner,
  ownerName,
  width,
  onShow,
  onClose,
}: {
  gateway: TuiGateway;
  owner: string;
  ownerName: string;
  width: number;
  onShow(projectId: string): void;
  onClose(): void;
}) {
  // The field in front, also as a ref: keys can land before the next render.
  const [field, showField] = useState(0);
  const at = useRef(0);
  const setField = (next: number) => {
    at.current = Math.max(0, Math.min(FIELDS.length - 1, next));
    showField(at.current);
  };
  const [outcome, setOutcome] = useState("");
  const [budget, setBudget] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [created, setCreated] = useState<Project | undefined>();
  const id = useRef<string | undefined>(undefined);

  async function create() {
    if (busy) return;
    const text = outcome.trim();
    if (!text) {
      setProblem("Say the outcome the Project is for.");
      setField(0);
      return;
    }
    let money: ReturnType<typeof parseBudget>;
    try {
      money = parseBudget(budget);
    } catch (error) {
      setProblem(String(error));
      setField(1);
      return;
    }
    id.current ??= newProjectId(text);
    setBusy(true);
    setProblem("");
    try {
      setCreated(
        await gateway.createProject({
          projectId: id.current,
          ownerTagId: owner,
          outcome: text,
          ...(money ? { budget: money } : {}),
        }),
      );
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  }

  useKeyboard((key: KeyEvent) => {
    if (busy) return;
    if (key.name === "escape") {
      onClose();
      return;
    }
    if (created) {
      if (key.name === "return" || key.name === "enter") {
        onClose();
        onShow(created.projectId);
      } else if (key.name === "r" && !created.startingRunId) void create();
      return;
    }
    if (key.name === "up") setField(at.current - 1);
    else if (key.name === "down" || key.name === "tab") setField(at.current + 1);
    else if (key.name === "return" || key.name === "enter") {
      if (at.current === FIELDS.length - 1) void create();
      else setField(at.current + 1);
    }
  });

  return (
    <box
      width={width}
      flexDirection="column"
      border
      borderColor={color.focus}
      backgroundColor="#151515"
      title={`New Project for ${clip(ownerName, 30)}`}
    >
      {created ? (
        <>
          <text fg={color.strong}>Created Project {safe(created.projectId)}.</text>
          {created.startingRunId ? (
            <text fg={color.text}>
              {safe(ownerName)} took its first turn as Run {safe(created.startingRunId)}.
            </text>
          ) : (
            <text fg={color.warning}>
              It did not start. Once that is fixed, press r to start it.
            </text>
          )}
          {problem ? <text fg={color.error}>{safe(problem)}</text> : null}
          <text fg={color.faint}>
            {busy
              ? "Waiting for the Gateway…"
              : `Enter shows the Project${created.startingRunId ? "" : " · r starts it"} · Esc back`}
          </text>
        </>
      ) : (
        <>
          <text fg={color.muted}>It works in the Workspace configured on {safe(ownerName)}.</text>
          {FIELDS.map((label, position) => (
            <box key={label} flexDirection="row" height={1}>
              <text fg={position === field ? color.strong : color.muted} width={9}>
                {label}
              </text>
              <box width={Math.max(10, width - 13)} height={1}>
                <input
                  onPaste={pasteOnOneLine}
                  focused={position === field}
                  placeholder={
                    position === 0
                      ? "What should be true when it is done"
                      : "optional: 300 USD or $12.50"
                  }
                  value={position === 0 ? outcome : budget}
                  onInput={(value: string) =>
                    position === 0 ? setOutcome(value) : setBudget(value)
                  }
                />
              </box>
            </box>
          ))}
          {problem ? <text fg={color.error}>{safe(problem)}</text> : null}
          <text fg={color.faint}>
            {busy ? "Creating…" : "↑ ↓ fields · Enter next, then creates · Esc back"}
          </text>
        </>
      )}
    </box>
  );
}
