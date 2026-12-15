/**
 * An operator's mascc, as a Node harness adapter reports to it: the attachment the Worker named,
 * one `mascc hook` call with its limit, what of its answer may reach the model, the conflicts it
 * names, and the per-Attempt record of how the calls went. Claude Code reports its own hook
 * payloads (`--agent claude-code`); every other harness reports mascc's harness-neutral events
 * (`--agent generic`). Nothing here decides a tool call: mascc adds context and no more.
 */
import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";
import type { SplitExecutionBridge } from "../split-execution-bridge.js";

/**
 * mascc's record of this Attempt's checkout: the Worklet attached the checkout to the
 * operator's mascc (`mascc workspace attach`) and names it here. Present only then.
 */
export interface Mascc {
  /** The operator's mascc executable, an absolute path. */
  readonly executable: string;
  /** The repository the Workspace maps, where mascc keeps its store. */
  readonly repository: string;
  /** The id mascc gave the attached checkout. */
  readonly workspace: string;
  /** The Tag's name. */
  readonly agent: string;
  /** The Session's key in mascc: its Tag's id and its own, `TAG/SESSION`. */
  readonly task: string;
  /**
   * The Worker Host's own `HOME` and `PATH`, which every call to mascc runs with: mascc keeps its
   * state under the operator's home and needs the host's git. The Worker names them because an
   * adapter's own environment may hold neither. Nothing else of them is used: they never reach
   * the harness or a tool.
   */
  readonly home?: string;
  readonly path?: string;
  /**
   * A remote Workspace's mascc store on the Worker Host, and the host as mascc names it on that
   * remote: `MASCC_STORE` and `MASCC_MACHINE` on every call. Absent for a local Workspace.
   */
  readonly store?: string;
  readonly machine?: string;
}

/** The variables the Worker sets on the adapter when, and only when, the checkout is attached. */
export const MASCC_VARIABLES = {
  executable: "SUPERTAG_MASCC",
  repository: "SUPERTAG_MASCC_REPO",
  workspace: "SUPERTAG_MASCC_WORKSPACE",
  agent: "SUPERTAG_MASCC_AGENT",
  task: "SUPERTAG_MASCC_TASK",
  home: "SUPERTAG_MASCC_HOME",
  path: "SUPERTAG_MASCC_PATH",
  store: "SUPERTAG_MASCC_STORE",
  machine: "SUPERTAG_MASCC_MACHINE",
} as const;

/** How long one `mascc hook` call may take before it is killed and counts as no answer. */
export const MASCC_TIMEOUT_MS = 10_000;
const MAX_ANSWER_BYTES = 1024 * 1024;
/** The most of mascc's standard error that is read, and of its first line that is reported. */
const MAX_REASON_BYTES = 4096;
const MAX_REASON_CHARACTERS = 200;

/** The attachment the Worker named, or nothing when the checkout is not attached. */
export function masccFromEnvironment(environment: NodeJS.ProcessEnv): Mascc | undefined {
  const read = (key: keyof typeof MASCC_VARIABLES) => environment[MASCC_VARIABLES[key]] ?? "";
  const mascc = {
    executable: read("executable"),
    repository: read("repository"),
    workspace: read("workspace"),
    agent: read("agent"),
    task: read("task"),
    ...(read("home") ? { home: read("home") } : {}),
    ...(read("path") ? { path: read("path") } : {}),
    ...(read("store") ? { store: read("store") } : {}),
    ...(read("machine") ? { machine: read("machine") } : {}),
  };
  if (
    !isAbsolute(mascc.executable) ||
    !isAbsolute(mascc.repository) ||
    !mascc.workspace ||
    !mascc.task ||
    (mascc.store !== undefined && !isAbsolute(mascc.store))
  )
    return undefined;
  return mascc;
}

export interface MasccCall {
  readonly timeoutMs?: number;
  /** Aborting stops a call in flight, which then has no answer. */
  readonly signal?: AbortSignal;
  /**
   * The form of the event on standard input: Claude Code's own hook payload, the default, or
   * mascc's harness-neutral event.
   */
  readonly agent?: "claude-code" | "generic";
}

/** How one `mascc hook` call ended: its exit code, or why it has none. */
export type MasccExit = number | "timeout" | "spawn error" | "stopped";

export interface MasccResult {
  /** What mascc printed, when it exited 0 and printed something. */
  readonly answer?: string;
  readonly exit: MasccExit;
  /** How long the call took, in milliseconds. */
  readonly ms: number;
  /** The first line mascc wrote to standard error, when it exited non-zero and wrote one. */
  readonly reason?: string;
}

/** The first line of `text` that says something, without control characters, cut short. */
function firstLine(text: string): string | undefined {
  for (const line of text.split("\n")) {
    // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are removed
    const clean = line.replace(/[\u0000-\u001f\u007f-\u009f]/g, "").trim();
    if (clean) return clean.slice(0, MAX_REASON_CHARACTERS);
  }
  return undefined;
}

/**
 * Runs `mascc hook --agent claude-code`, or `--agent generic`, on one event and says what it
 * printed, how it ended and how long it took. A timeout, a start failure, a non-zero exit, or no output is no answer;
 * it never throws.
 *
 * mascc runs in its own process group, so a process it leaves behind is never one the adapter
 * failed to clean up, and a call that timed out is killed with whatever it started.
 */
export function masccHook(
  mascc: Mascc,
  input: unknown,
  { timeoutMs = MASCC_TIMEOUT_MS, signal, agent = "claude-code" }: MasccCall = {},
): Promise<MasccResult> {
  const started = performance.now();
  return new Promise((resolve) => {
    let settled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let errors = "";
    const settle = (exit: MasccExit, answer?: string) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener("abort", stopped);
      const reason = typeof exit === "number" && exit !== 0 ? firstLine(errors) : undefined;
      resolve({
        ...(exit === 0 && answer ? { answer } : {}),
        exit,
        ms: Math.round(performance.now() - started),
        ...(reason ? { reason } : {}),
      });
    };
    let child: ReturnType<typeof spawn> | undefined;
    const stop = (exit: MasccExit) => {
      try {
        // The whole group: mascc and anything it started.
        if (child?.pid) process.kill(-child.pid, "SIGKILL");
      } catch {
        child?.kill("SIGKILL");
      }
      child?.stdout?.destroy();
      child?.stderr?.destroy();
      settle(exit);
    };
    const stopped = () => stop("stopped");
    if (signal?.aborted) return settle("stopped");
    let payload: string;
    try {
      payload = JSON.stringify(input);
      child = spawn(mascc.executable, ["hook", "--agent", agent], {
        cwd: mascc.repository,
        detached: true,
        stdio: ["pipe", "pipe", "pipe"],
        env: {
          // The Worker Host's own, as the Worker named them, and never the adapter's: an adapter
          // may run with no home, or with a private one.
          ...(mascc.path ? { PATH: mascc.path } : {}),
          ...(mascc.home ? { HOME: mascc.home } : {}),
          MASCC_REPO: mascc.repository,
          MASCC_WORKSPACE: mascc.workspace,
          MASCC_AGENT: mascc.agent,
          MASCC_TASK: mascc.task,
          MASCC_HARNESS: agent,
          // An unknown repository or workspace is an error mascc names, not a guess from cwd.
          MASCC_STRICT: "1",
          // The whole answer: what mascc would show the agent, and its warnings as data.
          MASCC_ANSWER: "full",
          // A remote Workspace's store, which mascc creates at the first call that names it.
          ...(mascc.store ? { MASCC_STORE: mascc.store } : {}),
          ...(mascc.machine ? { MASCC_MACHINE: mascc.machine } : {}),
        },
      });
    } catch {
      return settle("spawn error");
    }
    const chunks: Buffer[] = [];
    let size = 0;
    timer = setTimeout(() => stop("timeout"), timeoutMs);
    signal?.addEventListener("abort", stopped, { once: true });
    child.on("error", () => settle("spawn error"));
    child.stdin?.on("error", () => {});
    child.stdout?.on("error", () => {});
    child.stderr?.on("error", () => {});
    child.stderr?.on("data", (chunk: Buffer) => {
      if (errors.length < MAX_REASON_BYTES) errors += chunk.toString("utf8");
    });
    child.stdout?.on("data", (chunk: Buffer) => {
      size += chunk.length;
      if (size > MAX_ANSWER_BYTES) stop("stopped");
      else chunks.push(chunk);
    });
    child.on("close", (code) =>
      settle(code ?? "stopped", Buffer.concat(chunks).toString("utf8").trim()),
    );
    child.stdin?.end(payload);
  });
}

/**
 * One line about one mascc call for the adapter's standard error, its diagnostics: the hook
 * event, how the call ended, how long it took, and mascc's own reason when it exited non-zero.
 * Nothing of it reaches the model or a conversation.
 */
export function masccCallLine(event: unknown, { exit, ms, reason }: MasccResult): string {
  const name = typeof event === "string" ? event.replace(/[^A-Za-z]/g, "").slice(0, 40) : "";
  return `mascc hook ${name || "unknown"} exit=${exit} ${ms}ms${reason ? `: ${reason}` : ""}\n`;
}

/** The failing calls of one turn that get a line of their own before the summary. */
const MAX_FAILURE_LINES = 5;

interface MasccCallRecord {
  readonly event: string;
  readonly exit: MasccExit;
  readonly ms: number;
}

function percentile(sorted: readonly number[], share: number): number {
  return sorted[Math.max(0, Math.ceil(sorted.length * share) - 1)] ?? 0;
}

function durations(calls: readonly MasccCallRecord[]): string {
  const sorted = calls.map((call) => call.ms).sort((a, b) => a - b);
  return `p50=${percentile(sorted, 0.5)} p95=${percentile(sorted, 0.95)} max=${sorted.at(-1) ?? 0}`;
}

/** What of mascc's answers reached the turn. */
export interface MasccPassed {
  /** The answers whose message was passed to the model. */
  readonly passed: number;
  /** The warnings mascc listed in its answers. */
  readonly warnings: number;
  /** The conflict warnings SuperTag recorded, each once. */
  readonly conflicts: number;
  /**
   * The answers that carried a decision, which was dropped: a mascc policy with deny or ask
   * rules answers with one, and it has no effect on a Tag.
   */
  readonly decisionsIgnored: number;
}

/**
 * The turn's one summary line: how many calls, how many failed and how, what reached the turn,
 * and how long the calls took, in all and for each hook event.
 */
export function masccSummaryLine(
  calls: readonly MasccCallRecord[],
  { passed, warnings, conflicts, decisionsIgnored }: MasccPassed = {
    passed: 0,
    warnings: 0,
    conflicts: 0,
    decisionsIgnored: 0,
  },
): string {
  const failures = new Map<string, number>();
  const events = new Map<string, MasccCallRecord[]>();
  for (const call of calls) {
    if (call.exit !== 0) {
      const how = typeof call.exit === "number" ? `exit ${call.exit}` : call.exit;
      failures.set(how, (failures.get(how) ?? 0) + 1);
    }
    events.set(call.event, [...(events.get(call.event) ?? []), call]);
  }
  const failed = [...failures].map(([how, count]) => `${how} x${count}`).join(", ");
  const failedCount = calls.filter((call) => call.exit !== 0).length;
  const byEvent = [...events]
    .map(([event, of]) => ` | ${event} n=${of.length} ${durations(of)}`)
    .join("");
  return `mascc hooks: calls=${calls.length} failed=${failedCount}${failed ? ` (${failed})` : ""} passed=${passed} warnings=${warnings} conflicts=${conflicts} decisions_ignored=${decisionsIgnored} ms ${durations(calls)}${byEvent}\n`;
}

/** The most of one answer's message that reaches the model, in UTF-8 bytes. */
export const MAX_CONTEXT_BYTES = 8 * 1024;
/** The warnings of one answer that are read, and the conflicts of one turn that are reported. */
const MAX_WARNINGS = 64;
const MAX_REPORTED = 256;
/** The Sessions one answer may tell the turn it can message. */
const MAX_SENTENCES = 4;

/** Text for the model: no control characters but newlines and tabs. */
function printable(text: string): string {
  // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are removed
  return text.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");
}

/** One bounded line of a warning's field, or nothing when it is no string. */
function field(value: unknown, limit: number): string {
  if (typeof value !== "string") return "";
  return printable(value).replace(/\s+/g, " ").trim().slice(0, limit);
}

function bounded(text: string): string {
  if (Buffer.byteLength(text) <= MAX_CONTEXT_BYTES) return text;
  // A character cut in half decodes to U+FFFD, which is dropped.
  const cut = Buffer.from(text).subarray(0, MAX_CONTEXT_BYTES).toString("utf8");
  return `${cut.replace(/\uFFFD+$/u, "")}\n[The rest of mascc's message was cut.]`;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** A warning of severity `conflict` that names another Session. */
export interface MasccConflict {
  /** The warning's id, or, when mascc gave none, what it is about. */
  readonly id: string;
  /** The other Session, from its key in mascc, `TAG/SESSION`. */
  readonly tagId: string;
  readonly sessionId: string;
  /** The path both changed and what conflicts, when the warning says; else empty. */
  readonly path: string;
  readonly label: string;
  /** The first and last conflicting line, when the warning names them. */
  readonly lines?: readonly [number, number];
}

function conflictOf(warning: unknown): MasccConflict | undefined {
  if (!isRecord(warning) || warning["severity"] !== "conflict") return undefined;
  const other = warning["other"];
  const task = isRecord(other) ? other["task"] : undefined;
  if (typeof task !== "string" || task.length > 513 || /\p{Cc}/u.test(task)) return undefined;
  // A Tag's id holds no slash, so the first one ends it.
  const slash = task.indexOf("/");
  if (slash < 1 || slash === task.length - 1) return undefined;
  const line = (value: unknown): value is number =>
    typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 0xffffffff;
  const span = warning["lines"];
  const lines =
    Array.isArray(span) && span.length === 2 && line(span[0]) && line(span[1]) && span[0] <= span[1]
      ? ([span[0], span[1]] as const)
      : undefined;
  const path = field(warning["path"], 1024);
  const label = field(warning["label"], 200);
  return {
    id: field(warning["id"], 200) || `${task} ${path} ${label}`.slice(0, 200),
    tagId: task.slice(0, slash),
    sessionId: task.slice(slash + 1),
    path,
    label,
    ...(lines ? { lines } : {}),
  };
}

/** The conflict warnings among an answer's warnings, each once. */
function conflictsOf(warnings: readonly unknown[]): MasccConflict[] {
  const conflicts = new Map<string, MasccConflict>();
  for (const warning of warnings.slice(0, MAX_WARNINGS)) {
    const conflict = conflictOf(warning);
    if (conflict && !conflicts.has(conflict.id)) conflicts.set(conflict.id, conflict);
  }
  return [...conflicts.values()];
}

/** What of one answer SuperTag uses: mascc's message for the agent and its conflict warnings. */
export interface MasccAnswer {
  /** mascc's `additionalContext`, without control characters, at most 8 KiB. */
  readonly context?: string;
  /** How many warnings the answer lists. */
  readonly warnings: number;
  readonly conflicts: readonly MasccConflict[];
  /** The answer carried a permission decision, a block or a stop, which is dropped. */
  readonly decision?: true;
}

/**
 * Reads what mascc printed for one hook event: Claude Code hook JSON whose `hookSpecificOutput`
 * may carry `additionalContext`, and, from a mascc that lists them, `mascc.warnings`. Nothing
 * else of the answer is read: not a permission decision, not `decision` or `continue`, and never
 * a warning's `text`. An answer that is no JSON object is no answer; an unknown or misshapen
 * field is skipped.
 */
export function readAnswer(answer: string | undefined, event: string): MasccAnswer {
  const none: MasccAnswer = { warnings: 0, conflicts: [] };
  if (!answer) return none;
  let parsed: unknown;
  try {
    parsed = JSON.parse(answer);
  } catch {
    return none;
  }
  if (!isRecord(parsed)) return none;
  const output = parsed["hookSpecificOutput"];
  const named = isRecord(output) ? output["hookEventName"] : undefined;
  // An answer to another event than the one asked about is not passed.
  const raw =
    isRecord(output) && (named === undefined || named === event)
      ? output["additionalContext"]
      : undefined;
  const context = typeof raw === "string" ? bounded(printable(raw)).trim() : "";
  const extension = parsed["mascc"];
  const listed = isRecord(extension) ? extension["warnings"] : undefined;
  const warnings = Array.isArray(listed) ? listed : [];
  // Seen only to be counted: a decision of mascc's never reaches Claude Code.
  const decided =
    (isRecord(output) && output["permissionDecision"] !== undefined) ||
    parsed["decision"] !== undefined ||
    parsed["continue"] === false;
  return {
    ...(context ? { context } : {}),
    warnings: warnings.length,
    conflicts: conflictsOf(warnings),
    ...(decided ? { decision: true as const } : {}),
  };
}

/** The Session a recorded conflict lets this turn message. */
export interface RecordedConflict {
  /** How `message_session` names it. */
  readonly session: string;
  /** What it is, in the Control Plane's words, such as `Tag reviewer's Work Session "Fix"`. */
  readonly description: string;
}

/**
 * Reports one conflict warning to the Worker, which records it with the Control Plane. Nothing
 * when it was not recorded: the other Session is unknown or closed, or the report failed.
 */
export type ReportConflict = (conflict: MasccConflict) => Promise<RecordedConflict | undefined>;

/** The Worker's call that records a conflict, as much of it as the report needs. */
export interface ConflictReports {
  reportSessionConflict(
    request: {
      otherTagId: string;
      otherSessionId: string;
      warningId: string;
      path: string;
      label: string;
      firstLine?: number;
      lastLine?: number;
    },
    options: { timeoutMs: number; signal?: AbortSignal },
  ): Promise<{ recorded: boolean; session: string; description: string }>;
}

/** How long one conflict report may hold a hook before the turn goes on without it. */
const REPORT_TIMEOUT_MS = 3_000;

/** A {@link ReportConflict} that asks the supervising Worker once, without retrying. */
export function conflictReporter(mailbox: ConflictReports, signal?: AbortSignal): ReportConflict {
  return async (conflict) => {
    const recorded = await mailbox.reportSessionConflict(
      {
        otherTagId: conflict.tagId,
        otherSessionId: conflict.sessionId,
        warningId: conflict.id,
        path: conflict.path,
        label: conflict.label,
        ...(conflict.lines ? { firstLine: conflict.lines[0], lastLine: conflict.lines[1] } : {}),
      },
      { timeoutMs: REPORT_TIMEOUT_MS, ...(signal ? { signal } : {}) },
    );
    const session = field(recorded.session, 513);
    if (!recorded.recorded || !session) return undefined;
    return { session, description: field(recorded.description, 300) || "another Session" };
  };
}

/** The one sentence that tells the turn it may message the Session a conflict names. */
export function conflictSentence(conflict: MasccConflict, recorded: RecordedConflict): string {
  const where = conflict.path ? ` in ${conflict.path}` : "";
  const what = conflict.label ? ` (${conflict.label})` : "";
  return `SuperTag: the conflict${where}${what} is with ${recorded.description}. You may message that Session with the message_session tool, giving session ${JSON.stringify(recorded.session)}; it reaches no other Session.`;
}

/** How an Attempt's calls to mascc are made, recorded and answered. */
interface Recording {
  /**
   * Asks mascc about one event, named for the record, and resolves to what may reach the model.
   * With `unheard`, nothing can reach it now: the answer's conflicts are still reported, and the
   * call resolves to nothing and counts no message as passed.
   */
  ask(event: string, input: unknown, unheard?: boolean): Promise<string | undefined>;
  finish(): void;
}

/**
 * Asks the attached mascc about each event and keeps how each call went. Its answer's message
 * for the agent, as `read` finds it, is what `ask` resolves to. Each conflict warning in an
 * answer is reported through `reportConflict`, once per warning in the turn, and the first one
 * recorded for a Session adds a sentence saying the turn may message it. Through `report`, the
 * adapter's standard error unless given, go a line for each of the turn's first failing calls
 * and, at `finish`, one summary line, which the Worker writes to the Worker Host log.
 */
function recording(
  mascc: Mascc,
  call: MasccCall,
  report: (line: string) => void,
  reportConflict: ReportConflict | undefined,
  read: (answer: string | undefined, event: string) => MasccAnswer,
): Recording {
  const calls: MasccCallRecord[] = [];
  const passed = { passed: 0, warnings: 0, conflicts: 0, decisionsIgnored: 0 };
  /** The warnings reported this turn, and the Sessions the turn was told it may message. */
  const reported = new Set<string>();
  const told = new Set<string>();
  let failures = 0;
  let finished = false;
  const tell = (line: string) => {
    try {
      report(line);
    } catch {}
  };
  return {
    ask: async (event, input, unheard = false) => {
      const result = await masccHook(mascc, input, call);
      const line = masccCallLine(event, result);
      calls.push({ event: line.split(" ")[2] ?? "unknown", exit: result.exit, ms: result.ms });
      if (result.exit !== 0 && failures++ < MAX_FAILURE_LINES) tell(line);
      const answer = read(result.answer, event);
      passed.warnings += answer.warnings;
      if (answer.decision) passed.decisionsIgnored++;
      const sentences: string[] = [];
      for (const conflict of answer.conflicts) {
        if (!reportConflict || reported.has(conflict.id) || reported.size >= MAX_REPORTED) continue;
        reported.add(conflict.id);
        let recorded: RecordedConflict | undefined;
        try {
          recorded = await reportConflict(conflict);
        } catch {
          recorded = undefined;
        }
        if (!recorded) continue;
        passed.conflicts++;
        if (told.has(recorded.session) || sentences.length >= MAX_SENTENCES) continue;
        told.add(recorded.session);
        sentences.push(conflictSentence(conflict, recorded));
      }
      const context = [answer.context, ...sentences].filter(Boolean).join("\n\n");
      if (!context || unheard) return undefined;
      passed.passed++;
      return context;
    },
    finish: () => {
      if (finished || calls.length === 0) return;
      finished = true;
      tell(masccSummaryLine(calls, passed));
    },
  };
}

/** Where a call's diagnostics go unless a caller says otherwise: the adapter's standard error. */
const toStandardError = (line: string) => void process.stderr.write(line);

export interface MasccRecorder {
  /** Asks the attached mascc about one Claude Code hook input. */
  readonly ask: (input: { readonly hook_event_name: string }) => Promise<string | undefined>;
  /** Reports the turn's summary line, once, when mascc was called at all. */
  finish(): void;
}

/**
 * The record of a Claude Code Attempt, which reports its own hook payloads: see
 * {@link recording}.
 */
export function masccRecorder(
  mascc: Mascc,
  call: MasccCall = {},
  report: (line: string) => void = toStandardError,
  reportConflict?: ReportConflict,
): MasccRecorder {
  const record = recording(mascc, call, report, reportConflict, readAnswer);
  return {
    ask: (input) => record.ask(input.hook_event_name, input),
    finish: record.finish,
  };
}

/**
 * The session a harness reports to mascc as, in harness-neutral events: one per SuperTag
 * Session, the same in every turn, since mascc keeps the warnings it holds for a session until
 * that session next reports. It is made from the Session's key and holds no slash: mascc reads
 * `SESSION/AGENT` as a subagent of `SESSION`, and a Session's key is `TAG/SESSION`.
 */
export function masccSession(mascc: Pick<Mascc, "task">): string {
  return `supertag-${createHash("sha256").update(mascc.task).digest("hex").slice(0, 32)}`;
}

/** What a tool call does, whatever its harness calls it. */
export type GenericTool = "read" | "write" | "exec" | "search" | "other";

/**
 * One harness-neutral event for `mascc hook --agent generic`: a session or turn starting, a tool
 * call about to run (`pre`) or ended (`post`), the calls of one model response all ended
 * (`batch`), or the turn ended (`stop`). A harness sends only the moments it really has.
 */
export interface GenericEvent {
  readonly event: "start" | "prompt" | "pre" | "post" | "batch" | "stop";
  /** The same id for every event of one SuperTag Session, across its turns: {@link masccSession}. */
  readonly session: string;
  /** The agent's directory; relative paths are taken from it. */
  readonly cwd?: string;
  /** The same id at a call's `pre` and `post`. */
  readonly call?: string;
  readonly tool?: GenericTool;
  /** The tool's own name in its harness. */
  readonly name?: string;
  /** `read`, `write`: the files. `search`: where it searched. */
  readonly paths?: readonly string[];
  /** `read`: per path, the first and last line read, or null for the whole file. */
  readonly lines?: readonly (readonly [number, number] | null)[];
  /** `exec`: the shell text. */
  readonly command?: string;
  /** `search`: what was searched for, and the files it was limited to. */
  readonly pattern?: string;
  readonly glob?: string;
  /** `post`: false when the call failed. */
  readonly ok?: boolean;
  /** `post` of an `exec`: what it printed. */
  readonly output?: string;
  /** `batch`: the ids of its calls. */
  readonly calls?: readonly string[];
}

/** The most of a command's output that goes to mascc, which reads it for a test run's result. */
const MAX_OUTPUT_CHARACTERS = 32 * 1024;

/**
 * Reads what mascc printed for one generic event: `context`, the text for the agent, and
 * `warnings`. A `decision` to deny or ask is seen only to be counted; mascc's `reason` and a
 * warning's `text` are never read. An answer that is no JSON object is no answer.
 */
export function readGenericAnswer(answer: string | undefined): MasccAnswer {
  const none: MasccAnswer = { warnings: 0, conflicts: [] };
  if (!answer) return none;
  let parsed: unknown;
  try {
    parsed = JSON.parse(answer);
  } catch {
    return none;
  }
  if (!isRecord(parsed)) return none;
  const raw = parsed["context"];
  const context = typeof raw === "string" ? bounded(printable(raw)).trim() : "";
  const listed = parsed["warnings"];
  const warnings = Array.isArray(listed) ? listed : [];
  const decided = parsed["decision"] === "deny" || parsed["decision"] === "ask";
  return {
    ...(context ? { context } : {}),
    warnings: warnings.length,
    conflicts: conflictsOf(warnings),
    ...(decided ? { decision: true as const } : {}),
  };
}

export interface GenericRecorder {
  /**
   * Tells the attached mascc of one event and resolves to the message that may reach the
   * model, or nothing. A failing call resolves to nothing and never throws. `unheard` says the
   * harness has no way to give the model anything at this point: see {@link recording}.
   */
  event(event: GenericEvent, options?: { readonly unheard?: boolean }): Promise<string | undefined>;
  /** Reports the turn's summary line, once, when mascc was called at all. */
  finish(): void;
}

/**
 * The record of an Attempt whose harness reports mascc's harness-neutral events: see
 * {@link recording}. Every event names `harness`, the harness as people call it, such as
 * `Cursor`, and a command's output is cut before it is sent.
 */
export function genericRecorder(
  mascc: Mascc,
  harness: string,
  call: MasccCall = {},
  report: (line: string) => void = toStandardError,
  reportConflict?: ReportConflict,
): GenericRecorder {
  const record = recording(
    mascc,
    { ...call, agent: "generic" },
    report,
    reportConflict,
    readGenericAnswer,
  );
  return {
    event: async (event, options) => {
      try {
        return await record.ask(
          event.event,
          {
            ...event,
            harness,
            ...(event.output === undefined
              ? {}
              : { output: event.output.slice(0, MAX_OUTPUT_CHARACTERS) }),
          },
          options?.unheard,
        );
      } catch {
        return undefined;
      }
    },
    finish: record.finish,
  };
}

/** A workspace tool call as mascc's `pre` and `post` describe it, without the event and ids. */
export type GenericCall = Pick<
  GenericEvent,
  "tool" | "name" | "paths" | "lines" | "command" | "pattern" | "glob"
>;

/** The most files of one patch that are named to mascc. */
const MAX_PATCH_PATHS = 256;

/**
 * The files a patch in the `*** Begin Patch` form changes, each once and as the patch writes
 * them: every file it adds, updates or deletes, and where it moves one to. Harnesses whose
 * models write files with an `apply_patch` tool name the files nowhere else.
 */
export function patchPaths(patch: string): string[] {
  const paths = new Set<string>();
  for (const line of patch.split("\n")) {
    // A header starts its line: the same words inside a file's added or kept lines follow a
    // `+`, `-` or space.
    const header = /^\*\*\* (?:(?:Add|Update|Delete) File|Move to): (.+)$/.exec(line.trimEnd());
    const path = header?.[1]?.trim();
    if (path && paths.size < MAX_PATCH_PATHS) paths.add(path);
  }
  return [...paths];
}

/**
 * What one of SuperTag's own workspace tools does, for mascc: `read` with the lines it asks
 * for, `write` and `edit` as a write, `command` as shell text, `grep` as a search. Listing a
 * directory or matching file names reads no file's content, so `ls` and `glob` are `other`. A
 * call whose input names no file or command is `other` too: mascc records that it happened.
 */
export function workspaceToolCall(name: string, input: unknown): GenericCall {
  const given = isRecord(input) ? input : {};
  const text = (key: string) => {
    const value = given[key];
    return typeof value === "string" && value ? value : undefined;
  };
  const path = text("file_path");
  if (name === "read" && path) {
    const whole = (value: unknown): value is number =>
      typeof value === "number" && Number.isInteger(value) && value >= 1;
    const offset = whole(given["offset"]) ? given["offset"] : 1;
    const limit = given["limit"];
    // A read from a line on, with no limit, ends where the tool's own limit ends it: unknown.
    const lines = whole(limit) ? ([offset, offset + limit - 1] as const) : null;
    return { tool: "read", name, paths: [path], lines: [lines] };
  }
  if ((name === "write" || name === "edit") && path) return { tool: "write", name, paths: [path] };
  const command = text("command");
  if (name === "command" && command) return { tool: "exec", name, command };
  const pattern = text("pattern");
  if (name === "grep" && pattern) {
    const [where, glob] = [text("path"), text("glob")];
    return {
      tool: "search",
      name,
      pattern,
      ...(where ? { paths: [where] } : {}),
      ...(glob ? { glob } : {}),
    };
  }
  return { tool: "other", name };
}

/**
 * SuperTag's workspace tools with mascc told of each call before and after it runs. What mascc
 * answers is added to the tool's result, which is how the model reads it mid-turn. A `pre`
 * answer never stops or changes the call: the Run's permissions already decided it.
 */
export function observedExecutor<Executor extends Pick<SplitExecutionBridge, "call">>(
  executor: Executor,
  recorder: Pick<GenericRecorder, "event">,
  { session, cwd }: { readonly session: string; readonly cwd: string },
): Executor {
  // mascc keys calls across its whole store, so an id must not repeat in another Session or in
  // this Session's next Attempt.
  const prefix = randomUUID();
  let calls = 0;
  const call: SplitExecutionBridge["call"] = async (name, input, signal) => {
    const described = workspaceToolCall(name, input);
    const id = `${prefix}-${++calls}`;
    const before = await recorder.event({ event: "pre", session, cwd, call: id, ...described });
    let outcome: Awaited<ReturnType<SplitExecutionBridge["call"]>>;
    try {
      outcome = await executor.call(name, input, signal);
    } catch (error) {
      await recorder.event({ event: "post", session, cwd, call: id, ...described, ok: false });
      throw error;
    }
    const after = await recorder.event({
      event: "post",
      session,
      cwd,
      call: id,
      ...described,
      ok: !outcome.isError,
      ...(described.tool === "exec" ? { output: outcome.text } : {}),
    });
    const context = [before, after].filter(Boolean).join("\n\n");
    return context ? { ...outcome, text: `${outcome.text}\n\n${context}` } : outcome;
  };
  // Everything but `call` stays the executor's own, called on the executor itself.
  return new Proxy(executor, {
    get(target, key) {
      if (key === "call") return call;
      const value: unknown = Reflect.get(target, key, target);
      return typeof value === "function" ? value.bind(target) : value;
    },
  });
}
