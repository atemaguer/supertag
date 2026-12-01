export type {
  SplitExecutionBridge,
  SplitExecutionToolDefinition,
  SplitExecutionToolResult,
} from "./split-execution-bridge.js";

import type { TagApprovalRequirement } from "./domain/index.js";

export { ExecutionCleanupError } from "./process-supervision.js";

import { createHash } from "node:crypto";
import { lstat, readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import type { TaskResult as CoreTaskResult, JsonRecord } from "./domain/index.js";

export type TaskResult = CoreTaskResult;

export interface ResourceRef {
  readonly uri: string;
  readonly mediaType?: string;
  readonly digest?: string;
  readonly provenance?: JsonRecord;
  /** Catalog identity and selected entry path for an admitted artifact input. */
  readonly artifactId?: string;
  readonly path?: string;
}

export interface ArtifactRef extends ResourceRef {
  readonly id: string;
  readonly name?: string;
}

export interface SessionStateRef extends ResourceRef {
  readonly id: string;
  readonly format: string;
}

interface RuntimeInputBase {
  readonly id: string;
  readonly required: boolean;
  readonly sourceItemKey?: string;
}

export interface ToolAuthorization {
  readonly provider: string;
  readonly resources: readonly {
    readonly surfaceAccountId: string;
    readonly scope: string;
    readonly reference?: string;
  }[];
  /**
   * Granted actions on these resources that a Permission Set marks `approval: required`.
   * The Worker asks the Control Plane before forwarding each such call and fails closed.
   */
  readonly approvalRequired?: readonly ToolApprovalRequirement[];
  /** Opaque Worker-local handle for the Attempt's approval channel; never a credential. */
  readonly approvalChannel?: string;
  /**
   * Set for tools of one MCP server granted with `target: mcp`. The grants, not `resources`,
   * decide which tools and resources each call may use.
   */
  readonly mcp?: ToolMcpAuthorization;
}

/** The `target: mcp` grants and approval requirements that apply to one MCP server. */
export interface ToolMcpAuthorization {
  readonly server: string;
  readonly grants: readonly import("./domain/index.js").TagMcpGrant[];
  /** The grants marked `approval: required` that cover this server's tools. */
  readonly approvalRequired?: readonly Extract<TagApprovalRequirement, { target: "mcp" }>[];
}

export interface ToolApprovalRequirement {
  readonly surfaceAccountId: string;
  readonly scope: string;
  readonly action: string;
}

/** One semantically authorized operation, independent of its execution mechanism. */
export interface ToolOperation {
  readonly name: string;
  readonly effect: "read" | "write";
  readonly actions: readonly string[];
  readonly inputSchema?: JsonRecord;
  /** Declarative, provider-owned mapping from MCP arguments to an admitted resource. */
  readonly resourceArgumentPolicies?: readonly ToolResourceArgumentPolicy[];
}

export interface ToolResourceArgumentPolicy {
  readonly match: "scope" | "reference";
  readonly prefix?: string;
  readonly separator?: string;
  readonly components: readonly {
    /**
     * Alternative argument paths for one required resource component. A path names a top-level
     * argument, or a nested one with dots, such as `params.container_id`.
     */
    readonly arguments: readonly string[];
  }[];
  /**
   * Apply this policy only when the argument at `argument` equals `equals`. A call that matches
   * no policy names no checkable resource, so a resource-scoped grant refuses it.
   */
  readonly when?: { readonly argument: string; readonly equals: string };
}

/** The Task-scoped external capability a Harness may expose. */
export interface ToolCapability {
  readonly id: string;
  readonly provider: string;
  readonly operations: readonly ToolOperation[];
  readonly authorization: ToolAuthorization;
}

interface ToolRuntimeBindingBase {
  readonly name: string;
  readonly secretRefs?: readonly string[];
}

export type ToolRuntimeBinding =
  | (ToolRuntimeBindingBase & { readonly kind: "worker-local"; readonly handle: string })
  | (ToolRuntimeBindingBase & {
      readonly kind: "mcp-http";
      readonly url: string;
      readonly runtimeHeaders?: Readonly<Record<string, string>>;
    })
  | (ToolRuntimeBindingBase & {
      readonly kind: "mcp-stdio";
      readonly command: string;
      readonly args: readonly string[];
      readonly runtimeEnvironment?: Readonly<Record<string, string>>;
    })
  | (ToolRuntimeBindingBase & {
      readonly kind: "native";
      /** Worker-installed adapter identity, such as octokit or a custom function registry. */
      readonly adapter: string;
      readonly configuration: JsonRecord;
    });

export type ToolInput = RuntimeInputBase & {
  readonly kind: "tool";
  /**
   * Limits this capability to the Harness's root manager. Harness-native
   * children must not receive its binding or credential and cannot invoke it.
   * The Harness reports separately whether it can hard-isolate the schema.
   */
  readonly audience?: "manager";
  readonly capability: ToolCapability;
  readonly binding: ToolRuntimeBinding;
};

/** Describes a call using its provided, non-secret semantic capability envelope. */
export function describeToolCall(
  inputs: readonly ToolInput[],
  request: {
    readonly id: string;
    readonly binding: { readonly kind: ToolRuntimeBinding["kind"]; readonly name: string };
    readonly operation: string;
    readonly arguments?: unknown;
  },
): ToolCall {
  const tool = inputs.find((candidate) => {
    return (
      candidate.binding.kind === request.binding.kind &&
      candidate.binding.name === request.binding.name &&
      candidate.capability.operations.some((operation) => operation.name === request.operation)
    );
  });
  if (tool === undefined) {
    throw new Error(
      `Harness called unavailable ${request.binding.kind} operation ${request.binding.name}/${request.operation}`,
    );
  }
  const operation = tool.capability.operations.find(
    (candidate) => candidate.name === request.operation,
  );
  if (operation === undefined) throw new Error(`Missing tool operation ${request.operation}`);
  const argumentsRecord = boundedJsonRecord(request.arguments);
  return {
    id: request.id,
    capabilityId: tool.capability.id,
    provider: tool.capability.provider,
    binding: request.binding,
    operation: request.operation,
    effect: operation.effect,
    actions: operation.actions,
    resources: tool.capability.authorization.resources,
    ...(argumentsRecord === undefined ? {} : { arguments: argumentsRecord }),
  };
}

function boundedJsonRecord(value: unknown): JsonRecord | undefined {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return undefined;
  const serialized = JSON.stringify(value);
  if (serialized.length > 16_000) return { omitted: "arguments exceeded 16000 bytes" };
  return JSON.parse(serialized) as JsonRecord;
}

export interface ProcessOutputChunk {
  readonly stream: "stdout" | "stderr";
  readonly text: string;
}

export interface ProcessSpec {
  /** Keep bounded process stdin open for bidirectional protocols; incompatible with stdin. */
  readonly streamInput?: boolean;
  /**
   * Request lossless bounded live output; unsupported providers must reject. A consumer that falls
   * behind pauses the process at its output pipe, so read `output` while awaiting `wait()`.
   */
  readonly streamOutput?: boolean;
  readonly command: string;
  readonly args?: readonly string[];
  readonly cwd?: string;
  readonly environment?: Readonly<Record<string, string>>;
  /**
   * Start with exactly `environment` over the provider's base, without the variables a prepared
   * plan set. Sandbox environments honor it.
   */
  readonly replaceEnvironment?: boolean;
  readonly stdin?: string;
  readonly timeoutMs?: number;
}

export interface ProcessResult {
  readonly exitCode: number | null;
  readonly signal?: NodeJS.Signals;
  readonly stdout: string;
  readonly stderr: string;
}

export interface ProcessHandle {
  write?(bytes: Uint8Array): Promise<void>;
  endInput?(): Promise<void>;
  readonly output?: AsyncIterable<ProcessOutputChunk>;
  readonly pid?: number;
  wait(): Promise<ProcessResult>;
  kill(signal?: NodeJS.Signals): void;
}

export interface EnvironmentAccess {
  readonly id: string;
  readonly placement: "local" | "remote" | "managed";
  readonly rootDirectory: string;
  resolvePath(path: string): string;
  read(path: string): Promise<string>;
  spawn(process: ProcessSpec, signal?: AbortSignal): Promise<ProcessHandle>;
  dispose(reason: "completed" | "failed" | "cancelled"): Promise<void>;
}

/** Access used to host a Harness process and its private runtime state. */
export interface HarnessRuntime extends EnvironmentAccess {}

/** Access used for workspace operations requested by a Harness. */
export interface ExecutionEnvironment extends EnvironmentAccess {}

export interface ExecutionUsage {
  /** Cumulative reported tokens for this Attempt, excluding prior session history usage. */
  readonly inputTokens: number;
  readonly outputTokens: number;
  readonly cachedInputTokens: number;
  /** Tokens written to Cursor's prompt cache when the provider reports them. */
  readonly cacheWriteTokens?: number;
  /** Reasoning tokens are a subset of outputTokens. */
  readonly reasoningTokens?: number;
  readonly totalTokens: number;
  /** False when reports do not cover the full Attempt or every descendant, including interruptions. Not a billing guarantee. */
  readonly complete: boolean;
  /** Provider-reported actual charge, separate from Objective reservation maxCostMinor. */
  readonly reportedCost?: {
    readonly amountMinor: number;
    readonly currency: string;
    readonly estimated?: boolean;
  };
  /** Model the Harness has no price for, so tokens are recorded but cost is unknown. */
  readonly unpricedModel?: string;
}

export interface NativeAgentActivity {
  readonly id: string;
  readonly parentId?: string;
  readonly status: "running" | "completed" | "failed" | "interrupted";
}

/**
 * One shell command a harness runs itself, such as a Codex command execution or a Claude Code
 * Bash call. Report it when it starts and again when it ends, with the same id, so status views
 * can show what is running and for how long.
 */
export interface NativeCommandActivity {
  readonly id: string;
  /**
   * The command line. It is AI-authored and untrusted: the Worker removes control characters
   * and cuts it to 200 characters before it leaves the Worker.
   */
  readonly command: string;
  readonly status: "running" | "completed" | "failed";
}

export type HarnessEvent =
  | { readonly type: "usage.updated"; readonly usage: ExecutionUsage }
  | { readonly type: "agent.updated"; readonly agent: NativeAgentActivity }
  | { readonly type: "command.updated"; readonly command: NativeCommandActivity }
  | { readonly type: "output.delta"; readonly text: string }
  | {
      readonly type: "output.message";
      readonly text: string;
      /**
       * This is the Attempt's final response: nothing the harness reports after it, and no
       * cancellation or time limit that fires after it, changes the Attempt's outcome.
       * Claim a response at receipt with HarnessRunOptions.claimFinalResponse when delivery
       * may be delayed. Without a claim, the Worker must receive this event before cancellation.
       */
      readonly final?: boolean;
    }
  | {
      /**
       * Control `input` the harness acknowledged `accepted` but whose model never read it, because
       * the Attempt's final response came first and the harness stopped. Its sender treats it as
       * not delivered, so it falls back to the recipient's next turn.
       */
      readonly type: "input.withdrawn";
      readonly commandId: string;
    }
  | { readonly type: "progress.updated"; readonly progress: TaskProgress }
  | { readonly type: "result"; readonly result: TaskResult }
  | { readonly type: "artifact.created"; readonly artifact: ArtifactRef }
  | { readonly type: "session.updated"; readonly sessionState: SessionStateRef }
  | { readonly type: "tool.call.started"; readonly call: ToolCall }
  | {
      readonly type: "tool.call.completed";
      readonly call: ToolCall;
      readonly outcome?: ToolCallOutcome;
    }
  | {
      readonly type: "tool.call.failed";
      readonly call: ToolCall;
      readonly error: { readonly message: string };
    }
  | {
      readonly type: "approval.requested";
      readonly request: {
        readonly id: string;
        readonly description: string;
        readonly data?: JsonRecord;
      };
    };

export type TaskProgressItemStatus = "active" | "blocked" | "completed" | "pending";

/** A bounded, user-facing snapshot of the work currently underway. */
export interface TaskProgress {
  readonly summary: string;
  readonly items?: readonly {
    readonly id: string;
    readonly text: string;
    readonly status: TaskProgressItemStatus;
  }[];
}

/** Portable, bounded record of one harness-initiated external tool call. */
export interface ToolCall {
  readonly id: string;
  readonly capabilityId: string;
  readonly provider: string;
  readonly binding: {
    readonly kind: ToolRuntimeBinding["kind"];
    readonly name: string;
  };
  readonly operation: string;
  readonly effect: "read" | "write";
  readonly actions: readonly string[];
  readonly resources: readonly {
    readonly surfaceAccountId: string;
    readonly scope: string;
    readonly reference?: string;
  }[];
  readonly arguments?: JsonRecord;
}

/** Bounded, portable evidence returned by a successful external action. */
export interface ToolCallOutcome {
  readonly references: readonly string[];
}

const SAFE_PROCESS_ENVIRONMENT_KEYS = [
  "PATH",
  "HOME",
  "USER",
  "LOGNAME",
  "SHELL",
  "TMPDIR",
  "TMP",
  "TEMP",
  "LANG",
  "LC_ALL",
  "TERM",
  "SYSTEMROOT",
  "WINDIR",
  "PATHEXT",
  "COMSPEC",
] as const;

/** Projects only process-launch plumbing plus explicitly named credentials. */
export function minimalProcessEnvironment(
  environment: Readonly<Record<string, string | undefined>>,
  additionalKeys: readonly string[] = [],
): Readonly<Record<string, string>> {
  const allowed = new Set<string>([...SAFE_PROCESS_ENVIRONMENT_KEYS, ...additionalKeys]);
  return Object.fromEntries(
    Object.entries(environment).filter(
      (entry): entry is [string, string] => allowed.has(entry[0]) && entry[1] !== undefined,
    ),
  );
}

export async function digestContextPackage(
  root: string,
  limits: { readonly maxFiles: number; readonly maxBytes: number },
): Promise<string> {
  const rootStatus = await lstat(root).catch((error: unknown) => {
    throw new Error(`Context package path is unavailable: ${root}`, { cause: error });
  });
  if (!rootStatus.isDirectory() || rootStatus.isSymbolicLink()) {
    throw new Error(`Context package path must be a non-symbolic directory: ${root}`);
  }
  const hash = createHash("sha256");
  let files = 0;
  let bytes = 0;
  const visit = async (path: string, packagePath: string): Promise<void> => {
    const status = await lstat(path).catch((error: unknown) => {
      throw new Error(`Context package path is unavailable: ${root}`, { cause: error });
    });
    if (status.isSymbolicLink()) {
      throw new Error(`Context package cannot contain symbolic links: ${packagePath || "."}`);
    }
    if (status.isDirectory()) {
      hash.update(`directory\0${packagePath}\0`);
      for (const entry of (await readdir(path)).toSorted()) {
        await visit(join(path, entry), packagePath === "" ? entry : `${packagePath}/${entry}`);
      }
      return;
    }
    if (!status.isFile()) {
      throw new Error(`Context package contains unsupported entry: ${packagePath}`);
    }
    files += 1;
    bytes += status.size;
    if (files > limits.maxFiles || bytes > limits.maxBytes) {
      throw new Error(
        `Context package exceeds Worker limits (${limits.maxFiles} files, ${limits.maxBytes} bytes)`,
      );
    }
    hash.update(`file\0${packagePath}\0${status.mode & 0o777}\0${status.size}\0`);
    hash.update(await readFile(path));
    hash.update("\0");
  };
  await visit(root, "");
  return `sha256:${hash.digest("hex")}`;
}

export { cursorCostFields } from "./domain/index.js";
export {
  type SandboxInstance,
  sandboxExecutionEnvironment,
} from "./sandbox-environment.js";
