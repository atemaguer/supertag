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

/**
 * One line for a turn's calls to mascc: how many, how many did not exit 0 and how, and their
 * durations in milliseconds, overall and for each hook event.
 */
export function masccSummaryLine(calls: readonly MasccCallRecord[]): string {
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
  return `mascc hooks: calls=${calls.length} failed=${failedCount}${failed ? ` (${failed})` : ""} ms ${durations(calls)}${byEvent}\n`;
}

export interface MasccRecorder {
  /** Asks the attached mascc about one hook input. */
  readonly ask: MasccAsk;
  /** Reports the turn's summary line, once, when mascc was called at all. */
  finish(): void;
}

/**
 * Asks the attached mascc about each hook input and keeps how each call went. Through `report`,
 * the adapter's standard error unless given, go a line for each of the turn's first failing calls
 * and, at `finish`, one summary line, which the Worker writes to the Worker Host log.
 */
export function masccRecorder(
  mascc: Mascc,
  call: MasccCall = {},
  report: (line: string) => void = (line) => void process.stderr.write(line),
): MasccRecorder {
  const calls: MasccCallRecord[] = [];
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
      return result.answer;
    },
    finish: () => {
      if (finished || calls.length === 0) return;
      finished = true;
      tell(masccSummaryLine(calls));
    },
  };
}

/** Asks mascc about one hook input; resolves to what it printed, or nothing. */
export type MasccAsk = (input: HookInput) => Promise<string | undefined>;

/**
 * What the model's harness gets when the permission hook allowed a tool call and mascc was asked.
 * mascc only observes for now: its answer is dropped, and its `additionalContext` or
 * `permissionDecision` never reaches Claude Code. Passing warnings on changes this function alone.
 */
function withAnswer(decision: HookJSONOutput, _answer: string | undefined): HookJSONOutput {
  return decision;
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
 * hears only of the calls it allowed. A call the permission hook did not allow never reaches mascc.
 */
export function observedPermissionHook(permission: HookCallback, ask: MasccAsk): HookCallback {
  return async (input, ...rest) => {
    const decision = await permission(input, ...rest);
    if (!allows(decision)) return decision;
    let answer: string | undefined;
    try {
      answer = await ask(input);
    } catch {
      answer = undefined;
    }
    return withAnswer(decision, answer);
  };
}

/** The events mascc hears besides PreToolUse, where the Agent SDK in use has them: PostToolBatch
 * is newer than the others. Claude Code is killed after the final result, so Stop and SessionEnd
 * would not arrive reliably and are left out; capture does not depend on them. */
export const MASCC_OBSERVED_EVENTS: readonly string[] = [
  "PostToolUse",
  "PostToolUseFailure",
  "PostToolBatch",
  "SessionStart",
  "UserPromptSubmit",
];

/** Callbacks that tell mascc of each observed event and change nothing for Claude Code. */
export function masccObservers(
  ask: MasccAsk,
  known: readonly string[] = HOOK_EVENTS,
): Partial<Record<HookEvent, HookCallbackMatcher[]>> {
  const observe: HookCallback = async (input) => {
    try {
      await ask(input);
    } catch {}
    return {};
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
 * (`ask`), the permission hook with mascc observing behind it and the observers around it.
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
