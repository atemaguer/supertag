import { appendFileSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/**
 * What a harness adapter leaves in its Task Attempt's trace directory, which the Worker ships:
 * the harness's own records as append-only JSONL under `raw/` while the turn runs, and their
 * normalized form, one ATIF v1.8 document (Harbor's Agent Trajectory Interchange Format), as
 * `trace.atif.json` when the harness stops. An adapter knows nothing of where a trace is kept.
 */
export const ATIF_SCHEMA_VERSION = "ATIF-v1.8";
/** The variable naming the Attempt's trace directory, and the files in it. */
export const TRACE_DIRECTORY = "SUPERTAG_TRACE_DIRECTORY";
const NORMALIZED = "trace.atif.json";
const RAW = "raw";

type Json = Record<string, unknown>;

export interface TraceResult {
  source_call_id?: string;
  content: string;
  subagent_trajectory_ref?: { trajectory_id: string }[];
  extra?: Json;
}

export interface TraceToolCall {
  tool_call_id: string;
  function_name: string;
  arguments: Json;
  extra?: Json;
}

export interface TraceStep {
  step_id: number;
  timestamp?: string;
  source: "system" | "user" | "agent";
  model_name?: string;
  message: string;
  reasoning_content?: string;
  tool_calls?: TraceToolCall[];
  observation?: { results: TraceResult[] };
  metrics?: Json;
  /** 0 for an agent step that called no model. */
  llm_call_count?: number;
  extra?: Json;
}

export interface Trajectory {
  schema_version: string;
  session_id?: string;
  trajectory_id?: string;
  agent: { name: string; version: string; model_name?: string };
  steps: TraceStep[];
  final_metrics?: Json;
  subagent_trajectories?: Trajectory[];
  extra?: Json;
}

/** The Task Attempt a trace belongs to, which its `extra.supertag` names. */
export interface TraceAttempt {
  tagId: string;
  sessionId: string;
  taskId: string;
  attemptId: string;
}

/**
 * Appends whole lines to `raw/<file>` of the Attempt's trace directory, making it first. A
 * trace that cannot be written never fails the turn: the failure is the return value.
 */
export function appendRawRecords(directory: string, file: string, lines: string): boolean {
  try {
    const raw = join(directory, RAW);
    mkdirSync(raw, { recursive: true, mode: 0o700 });
    appendFileSync(join(raw, file), lines, { mode: 0o600 });
    return true;
  } catch {
    return false;
  }
}

/**
 * Writes the turn's normalized trace into the Attempt's trace directory, naming the Task Attempt
 * it belongs to in `extra.supertag`, with every string through `redact`. It is written whole
 * under another name first, so the Worker never reads half a document.
 */
export function writeTrace(
  directory: string,
  trace: Trajectory,
  attempt: TraceAttempt,
  redact: (value: string) => string,
) {
  const document: Trajectory = {
    ...trace,
    extra: {
      ...trace.extra,
      supertag: {
        tag_id: attempt.tagId,
        session_id: attempt.sessionId,
        task_id: attempt.taskId,
        attempt_id: attempt.attemptId,
      },
    },
  };
  mkdirSync(directory, { recursive: true, mode: 0o700 });
  const staged = join(directory, `.${NORMALIZED}`);
  writeFileSync(
    staged,
    JSON.stringify(document, (_key, value: unknown) =>
      typeof value === "string" ? redact(value) : value,
    ),
    { mode: 0o600 },
  );
  renameSync(staged, join(directory, NORMALIZED));
}
