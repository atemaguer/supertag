import type { ProcessOutputChunk, ProcessResult, SandboxInstance } from "@supertag/worker-sdk";
import { FILE_HELPER } from "./files.js";
import type { ModalSandboxClient } from "./index.js";

export function adaptModal(sandbox: ModalSandboxClient): SandboxInstance {
  let termination: Promise<boolean> | undefined;
  const terminate = () =>
    (termination ??= sandbox
      .terminate({ wait: true })
      .then(() => true)
      .catch((error) => {
        termination = undefined;
        throw error;
      }));
  async function read(path: string, maximumBytes: number): Promise<Uint8Array> {
    const process = await sandbox.exec(
      ["python3", "-c", FILE_HELPER, "read", path, String(maximumBytes), String(0o600)],
      { mode: "binary", timeoutMs: 30_000 },
    );
    const output = collect(process.stdout, maximumBytes);
    const errors = collect(process.stderr, 8192);
    const completion = Promise.all([output, errors, process.wait()]);
    void completion.catch(() => {});
    await process.stdin.close();
    const [bytes, , exitCode] = await completion;
    if (exitCode !== 0) throw new Error("Modal read failed for a bounded, non-symlink file path");
    return bytes;
  }
  const instance: SandboxInstance = {
    id: sandbox.sandboxId,
    read: (path, options) => read(path, options.maximumBytes),
    async start(spec, options) {
      options.signal?.throwIfAborted();
      if (spec.streamInput && spec.stdin !== undefined)
        throw new Error("Choose streamInput or stdin, not both");
      const process = await sandbox.exec([spec.command, ...(spec.args ?? [])], {
        mode: "binary",
        ...(spec.cwd ? { workdir: spec.cwd } : {}),
        ...(spec.environment ? { env: { ...spec.environment } } : {}),
        ...(spec.timeoutMs === undefined ? {} : { timeoutMs: spec.timeoutMs }),
      });
      const stdout = forward(process.stdout, "stdout", options.onOutput);
      const stderr = forward(process.stderr, "stderr", options.onOutput);
      const completion: Promise<ProcessResult> = Promise.all([stdout, stderr, process.wait()]).then(
        ([out, err, exitCode]) => ({ exitCode, stdout: out, stderr: err }),
      );
      void completion.catch(() => {});
      if (spec.stdin !== undefined)
        await process.stdin.writeBytes(new TextEncoder().encode(spec.stdin));
      if (!spec.streamInput) await process.stdin.close();
      return {
        wait: () => completion,
        terminate,
        ...(spec.streamInput
          ? {
              write: (bytes: Uint8Array) => process.stdin.writeBytes(bytes),
              endInput: () => process.stdin.close(),
            }
          : {}),
      };
    },
    terminate,
  };
  return instance;
}
export async function collect(
  stream: ReadableStream<Uint8Array>,
  maximum: number,
): Promise<Uint8Array> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maximum) {
        await reader.cancel();
        throw new Error("Modal file transport exceeded its byte bound");
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const output = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return output;
}
async function forward(
  stream: ReadableStream<Uint8Array>,
  name: "stdout" | "stderr",
  emit: (chunk: ProcessOutputChunk) => void | Promise<void>,
): Promise<string> {
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  let tail = "";
  const push = async (text: string) => {
    if (!text) return;
    tail = (tail + text).slice(-32000);
    // Modal output streams are pull-based: not reading propagates backpressure to the sandbox.
    await emit({ stream: name, text });
  };
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      await push(decoder.decode(value, { stream: true }));
    }
    await push(decoder.decode());
    return tail;
  } finally {
    reader.releaseLock();
  }
}
