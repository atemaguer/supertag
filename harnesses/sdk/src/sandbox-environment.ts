import { posix } from "node:path";
import { MAX_ARTIFACT_BYTES } from "./artifact-store.js";
import type {
  ExecutionEnvironment,
  ProcessHandle,
  ProcessOutputChunk,
  ProcessResult,
  ProcessSpec,
} from "./index.js";
import {
  ExecutionCleanupError,
  ProcessInputWriter,
  ProcessOutputBuffer,
} from "./process-supervision.js";

export interface SandboxProcess {
  readonly pid?: number;
  wait(): Promise<ProcessResult>;
  write?(bytes: Uint8Array): Promise<void>;
  endInput?(): Promise<void>;
  /** True confirms termination; false must never be treated as successful cleanup. */
  terminate(): Promise<boolean>;
}
export interface SandboxInstance {
  readonly id: string;
  /** Enforce the bound and reject symbolic links in every path component before reading. */
  read(path: string, options: { maximumBytes: number; rejectSymlinks: true }): Promise<Uint8Array>;
  /**
   * Deliver output in order through `onOutput`. When it returns a promise, the consumer is
   * applying backpressure: read no further output for this process until it settles.
   */
  start(
    spec: ProcessSpec,
    options: {
      signal?: AbortSignal;
      onOutput(chunk: ProcessOutputChunk): void | Promise<void>;
    },
  ): Promise<SandboxProcess>;
  /** True confirms the entire sandbox stopped. */
  terminate(): Promise<boolean>;
}
export interface SandboxExecutionEnvironmentOptions {
  readonly id: string;
  readonly maxOutputCharacters?: number;
}
/**
 * The execution environment of a sandbox the caller already created, rooted at `rootDirectory`
 * inside it, such as a Workspace checkout. Disposing it terminates the sandbox. Stopping one of
 * its processes, by kill, timeout, or cancellation, terminates only that process: the caller owns
 * the sandbox until it disposes it, for example after committing the checkout.
 */
export function sandboxExecutionEnvironment(
  sandbox: SandboxInstance,
  rootDirectory: string,
  options: SandboxExecutionEnvironmentOptions,
): ExecutionEnvironment {
  const root = posix.normalize(rootDirectory);
  if (!posix.isAbsolute(root) || root === "/")
    throw new Error("Sandbox root must be an absolute non-root path");
  return new SandboxEnvironment(sandbox, root, options);
}
class SandboxEnvironment implements ExecutionEnvironment {
  readonly placement = "remote" as const;
  readonly id: string;
  readonly #inputWriters = new Set<ProcessInputWriter>();
  #disposed = false;
  #disposing: Promise<void> | undefined;
  constructor(
    readonly sandbox: SandboxInstance,
    readonly rootDirectory: string,
    readonly options: SandboxExecutionEnvironmentOptions,
  ) {
    this.id = `${options.id}:${sandbox.id}`;
  }
  resolvePath(path: string): string {
    if (this.#disposed) throw new Error(`Execution Environment ${this.id} has been disposed`);
    const result = posix.resolve(this.rootDirectory, path),
      relative = posix.relative(this.rootDirectory, result);
    if (relative === ".." || relative.startsWith("../") || posix.isAbsolute(relative))
      throw new Error(`Environment path escapes its root: ${path}`);
    return result;
  }
  async read(path: string): Promise<string> {
    const bytes = await this.sandbox.read(this.resolvePath(path), {
      maximumBytes: MAX_ARTIFACT_BYTES,
      rejectSymlinks: true,
    });
    if (bytes.byteLength > MAX_ARTIFACT_BYTES)
      throw new Error("Sandbox read exceeds artifact bound");
    return new TextDecoder().decode(bytes);
  }
  async spawn(spec: ProcessSpec, signal?: AbortSignal): Promise<ProcessHandle> {
    if (spec.streamInput && spec.stdin !== undefined)
      throw new Error("Choose streamInput or stdin, not both");
    signal?.throwIfAborted();
    const controller = new AbortController();
    const combined = signal ? AbortSignal.any([signal, controller.signal]) : controller.signal;
    const output = spec.streamOutput ? new ProcessOutputBuffer() : undefined;
    let stdout = "",
      stderr = "";
    const maximum = this.options.maxOutputCharacters ?? 32000;
    const timer =
      spec.timeoutMs === undefined
        ? undefined
        : setTimeout(
            () => controller.abort(new Error("Sandbox process timed out")),
            spec.timeoutMs,
          );
    let process: SandboxProcess;
    try {
      process = await this.sandbox.start(
        {
          ...spec,
          cwd: this.resolvePath(spec.cwd ?? "."),
          environment: { ...spec.environment },
        },
        {
          signal: combined,
          onOutput: (chunk) => {
            if (chunk.stream === "stdout") stdout = (stdout + chunk.text).slice(-maximum);
            else stderr = (stderr + chunk.text).slice(-maximum);
            try {
              // Backends that await this pause at high water; others meet the hard cap.
              if (output && !output.push(chunk)) return output.drained();
            } catch (error) {
              controller.abort(error);
            }
            return undefined;
          },
        },
      );
    } catch (error) {
      clearTimeout(timer);
      throw error;
    }
    if (spec.streamInput && (!process.write || !process.endInput)) {
      clearTimeout(timer);
      await terminateProcess(this.sandbox, process);
      throw new Error("Sandbox backend did not provide process input streaming");
    }
    const writer = spec.streamInput
      ? new ProcessInputWriter({
          write: (bytes) =>
            process.write
              ? process.write(bytes)
              : Promise.reject(new Error("Missing process input")),
          end: () =>
            process.endInput
              ? process.endInput()
              : Promise.reject(new Error("Missing process input")),
        })
      : undefined;
    if (writer) this.#inputWriters.add(writer);
    let stopping: Promise<void> | undefined;
    let rejectStopped!: (reason: unknown) => void;
    const stopped = new Promise<never>((_resolve, reject) => {
      rejectStopped = reject;
    });
    void stopped.catch(() => {});
    // The sandbox outlives its processes, so stopping one terminates only that process.
    const stop = () => (stopping ??= terminateProcess(this.sandbox, process));
    const abort = () => {
      writer?.revoke(combined.reason);
      void stop().then(
        () => rejectStopped(combined.reason ?? new Error("Sandbox process cancelled")),
        rejectStopped,
      );
    };
    combined.addEventListener("abort", abort, { once: true });
    if (combined.aborted) abort();
    const waiting = (async () => {
      try {
        const result = await Promise.race([process.wait(), stopped]);
        // An observed exit confirms a single process stopped, even if terminate lost the race.
        if (stopping) await stopping.catch(() => undefined);
        combined.throwIfAborted();
        return {
          ...result,
          stdout: stdout || result.stdout.slice(-maximum),
          stderr: stderr || result.stderr.slice(-maximum),
        };
      } catch (error) {
        if (stopping) await stopping;
        throw error;
      } finally {
        clearTimeout(timer);
        combined.removeEventListener("abort", abort);
        writer?.revoke(new Error("Process exited"));
        if (writer) this.#inputWriters.delete(writer);
        output?.close();
      }
    })();
    void waiting.catch(() => {});
    const handle: ProcessHandle = {
      ...(process.pid === undefined ? {} : { pid: process.pid }),
      ...(output ? { output } : {}),
      ...(writer
        ? { write: (bytes: Uint8Array) => writer.write(bytes), endInput: () => writer.end() }
        : {}),
      wait: () => waiting,
      kill: () => {
        // Only this process: wait() resolves with its exit once termination is confirmed, and
        // rejects with a cleanup error when the backend cannot confirm it.
        writer?.revoke(new Error("Sandbox process killed"));
        void stop().catch(rejectStopped);
      },
    };
    return handle;
  }
  async dispose(): Promise<void> {
    for (const writer of this.#inputWriters) writer.revoke();
    if (this.#disposed) return;
    this.#disposing ??= terminate(this.sandbox)
      .then(() => {
        this.#disposed = true;
      })
      .catch((error) => {
        this.#disposing = undefined;
        throw error;
      });
    await this.#disposing;
  }
}

/** Terminates one sandbox process, never the sandbox, waiting at most 5 seconds for confirmation. */
async function terminateProcess(sandbox: SandboxInstance, process: SandboxProcess): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const confirmed = await Promise.race([
      process.terminate(),
      new Promise<never>((_resolve, reject) => {
        timer = setTimeout(() => reject(new Error("Sandbox process termination timed out")), 5000);
      }),
    ]);
    if (!confirmed) throw new Error("Sandbox process termination was not confirmed");
  } catch (cause) {
    throw new ExecutionCleanupError(
      `Sandbox ${sandbox.id} process ${process.pid ?? "(no pid)"} termination was not confirmed`,
      { cause },
    );
  } finally {
    clearTimeout(timer);
  }
}

async function terminate(sandbox: SandboxInstance): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const confirmed = await Promise.race([
      sandbox.terminate(),
      new Promise<never>((_resolve, reject) => {
        timer = setTimeout(() => reject(new Error("Sandbox termination timed out")), 5000);
      }),
    ]);
    if (!confirmed) throw new Error("Sandbox termination was not confirmed");
  } catch (cause) {
    throw new ExecutionCleanupError(`Sandbox ${sandbox.id} cleanup was not confirmed`, { cause });
  } finally {
    clearTimeout(timer);
  }
}
