import { spawn } from "node:child_process";
import { isAbsolute } from "node:path";
import {
  HOOK_EVENTS,
  type HookCallback,
  type HookCallbackMatcher,
  type HookEvent,
  type HookInput,
  type HookJSONOutput,
} from "@anthropic-ai/claude-agent-sdk";

/**
 * mascc's record of this Task Attempt's checkout: the Worklet attached the checkout to the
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
}

/** The variables the Worker sets on the adapter when, and only when, the checkout is attached. */
export const MASCC_VARIABLES = {
  executable: "SUPERTAG_MASCC",
  repository: "SUPERTAG_MASCC_REPO",
  workspace: "SUPERTAG_MASCC_WORKSPACE",
  agent: "SUPERTAG_MASCC_AGENT",
  task: "SUPERTAG_MASCC_TASK",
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
  };
  if (
    !isAbsolute(mascc.executable) ||
    !isAbsolute(mascc.repository) ||
    !mascc.workspace ||
    !mascc.task
  )
    return undefined;
  return mascc;
}

export interface MasccCall {
  readonly timeoutMs?: number;
  /**
   * Where `PATH` and `HOME` come from: the adapter's own environment, which is the Worker
   * Host's. mascc keeps its state under the operator's home and needs the host's git, so this is
   * never the private home and narrowed `PATH` Claude Code's own processes get.
   */
  readonly environment?: NodeJS.ProcessEnv;
  /** Aborting stops a call in flight, which then has no answer. */
  readonly signal?: AbortSignal;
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
 * Runs `mascc hook --agent claude-code` on one hook input and says what it printed, how it ended
 * and how long it took. A timeout, a start failure, a non-zero exit, or no output is no answer;
 * it never throws.
 *
 * mascc runs in its own process group, so a process it leaves behind is never one the adapter
 * failed to clean up, and a call that timed out is killed with whatever it started.
 */
export function masccHook(
  mascc: Mascc,
  input: unknown,
  { timeoutMs = MASCC_TIMEOUT_MS, environment = process.env, signal }: MasccCall = {},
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
      child = spawn(mascc.executable, ["hook", "--agent", "claude-code"], {
        cwd: mascc.repository,
        detached: true,
        stdio: ["pipe", "pipe", "pipe"],
        env: {
          ...(environment["PATH"] ? { PATH: environment["PATH"] } : {}),
          ...(environment["HOME"] ? { HOME: environment["HOME"] } : {}),
          MASCC_REPO: mascc.repository,
          MASCC_WORKSPACE: mascc.workspace,
          MASCC_AGENT: mascc.agent,
          MASCC_TASK: mascc.task,
          MASCC_HARNESS: "claude-code",
          // An unknown repository or workspace is an error mascc names, not a guess from cwd.
          MASCC_STRICT: "1",
          // The whole answer: what mascc would show the agent, and its warnings as data.
          MASCC_ANSWER: "full",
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
  const conflicts = new Map<string, MasccConflict>();
  for (const warning of warnings.slice(0, MAX_WARNINGS)) {
    const conflict = conflictOf(warning);
    if (conflict && !conflicts.has(conflict.id)) conflicts.set(conflict.id, conflict);
  }
  // Seen only to be counted: a decision of mascc's never reaches Claude Code.
  const decided =
    (isRecord(output) && output["permissionDecision"] !== undefined) ||
    parsed["decision"] !== undefined ||
    parsed["continue"] === false;
  return {
    ...(context ? { context } : {}),
    warnings: warnings.length,
    conflicts: [...conflicts.values()],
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

export interface MasccRecorder {
  /** Asks the attached mascc about one hook input. */
  readonly ask: MasccAsk;
  /** Reports the turn's summary line, once, when mascc was called at all. */
  finish(): void;
}

/**
 * Asks the attached mascc about each hook input and keeps how each call went. Its answer's
 * message for the agent is what `ask` resolves to. Each conflict warning in an answer is reported
 * through `reportConflict`, once per warning in the turn, and the first one recorded for a Session
 * adds a sentence saying the turn may message it. Through `report`, the adapter's standard error
 * unless given, go a line for each of the turn's first failing calls and, at `finish`, one
 * summary line, which the Worker writes to the Worker Host log.
 */
export function masccRecorder(
  mascc: Mascc,
  call: MasccCall = {},
  report: (line: string) => void = (line) => void process.stderr.write(line),
  reportConflict?: ReportConflict,
): MasccRecorder {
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
    ask: async (input) => {
      const result = await masccHook(mascc, input, call);
      const line = masccCallLine(input.hook_event_name, result);
      calls.push({ event: line.split(" ")[2] ?? "unknown", exit: result.exit, ms: result.ms });
      if (result.exit !== 0 && failures++ < MAX_FAILURE_LINES) tell(line);
      const answer = readAnswer(result.answer, input.hook_event_name);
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
      if (!context) return undefined;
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

/**
 * Asks mascc about one hook input; resolves to the message that may reach the model, or nothing.
 * It is text for the model's context and nothing else: {@link readAnswer} has dropped the rest.
 */
export type MasccAsk = (input: HookInput) => Promise<string | undefined>;

/**
 * What Claude Code gets when the permission hook allowed a tool call and mascc was asked: the
 * permission hook's own decision, with mascc's message as `additionalContext`. Only that message
 * comes from mascc. The decision, its reason, and anything else stay the permission hook's, so
 * mascc can neither allow nor deny a tool call, nor stop the turn.
 */
function withContext(decision: HookJSONOutput, context: string | undefined): HookJSONOutput {
  const output = "hookSpecificOutput" in decision ? decision.hookSpecificOutput : undefined;
  if (!context || output?.hookEventName !== "PreToolUse") return decision;
  const own = output.additionalContext;
  return {
    ...decision,
    hookSpecificOutput: {
      ...output,
      additionalContext: own ? `${own}\n\n${context}` : context,
    },
  };
}

function allows(decision: HookJSONOutput): boolean {
  const output = "hookSpecificOutput" in decision ? decision.hookSpecificOutput : undefined;
  return (
    output?.hookEventName === "PreToolUse" &&
    "permissionDecision" in output &&
    output.permissionDecision === "allow"
  );
}

/**
 * The one PreToolUse callback of an attached Attempt: the permission hook decides, and mascc
 * hears only of the calls it allowed. A call the permission hook did not allow never reaches
 * mascc. mascc's message, when it has one, joins the allowed call as context.
 */
export function observedPermissionHook(permission: HookCallback, ask: MasccAsk): HookCallback {
  return async (input, ...rest) => {
    const decision = await permission(input, ...rest);
    if (!allows(decision)) return decision;
    let context: string | undefined;
    try {
      context = await ask(input);
    } catch {
      context = undefined;
    }
    return withContext(decision, context);
  };
}

/** The events mascc hears besides PreToolUse, where the Agent SDK in use has them: PostToolBatch
 * is newer than the others. Each takes `additionalContext` in its answer. Claude Code is killed after the final result, so Stop and SessionEnd
 * would not arrive reliably and are left out; capture does not depend on them. */
export const MASCC_OBSERVED_EVENTS: readonly string[] = [
  "PostToolUse",
  "PostToolUseFailure",
  "PostToolBatch",
  "SessionStart",
  "UserPromptSubmit",
];

/**
 * Callbacks that tell mascc of each observed event. Each gives Claude Code mascc's message as
 * the event's `additionalContext`, which every observed event takes, and nothing else.
 */
export function masccObservers(
  ask: MasccAsk,
  known: readonly string[] = HOOK_EVENTS,
): Partial<Record<HookEvent, HookCallbackMatcher[]>> {
  const observe: HookCallback = async (input) => {
    let context: string | undefined;
    try {
      context = await ask(input);
    } catch {
      context = undefined;
    }
    const event = input.hook_event_name;
    if (!context || !MASCC_OBSERVED_EVENTS.includes(event)) return {};
    return {
      hookSpecificOutput: { hookEventName: event, additionalContext: context },
    } as HookJSONOutput;
  };
  return Object.fromEntries(
    MASCC_OBSERVED_EVENTS.filter((event) => known.includes(event)).map((event) => [
      event,
      [{ hooks: [observe] }],
    ]),
  );
}

/**
 * The Attempt's hooks: the permission hook alone, or, when the checkout is attached to mascc
 * (`ask`), the permission hook with mascc behind it and the observers around it. mascc adds
 * context to what the model sees and decides nothing.
 */
export function attemptHooks(
  permission: HookCallback,
  ask: MasccAsk | undefined,
): Partial<Record<HookEvent, HookCallbackMatcher[]>> {
  if (!ask) return { PreToolUse: [{ hooks: [permission] }] };
  return {
    ...masccObservers(ask),
    PreToolUse: [{ hooks: [observedPermissionHook(permission, ask)] }],
  };
}
