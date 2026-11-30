import { createHash } from "node:crypto";

export function digest(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

export function cleanCommand(...args: string[]): string[] {
  return ["/usr/bin/env", "-i", "PATH=/usr/local/bin:/usr/bin:/bin", "LANG=C.UTF-8", ...args];
}

/** Exactly `byteLength` bytes of a sandbox transfer file. */
export async function readTransfer(
  sandbox: {
    readTransfer(path: string, signal: AbortSignal): Promise<ReadableStream<Uint8Array>>;
  },
  path: string,
  byteLength: number,
  signal: AbortSignal,
): Promise<Uint8Array> {
  const stream = await sandbox.readTransfer(path, signal);
  const reader = stream.getReader();
  const abort = () => {
    void reader.cancel().catch(() => undefined);
  };
  signal.addEventListener("abort", abort, { once: true });
  const bytes = new Uint8Array(byteLength);
  try {
    let offset = 0;
    while (true) {
      signal.throwIfAborted();
      const { value, done } = await reader.read();
      if (done) break;
      if (value.byteLength > byteLength - offset)
        throw new Error("Workspace tree exceeds its receipt");
      bytes.set(value, offset);
      offset += value.byteLength;
    }
    signal.throwIfAborted();
    if (offset !== byteLength) throw new Error("Workspace tree is shorter than its receipt");
    return bytes;
  } finally {
    signal.removeEventListener("abort", abort);
    await reader.cancel().catch(() => undefined);
    reader.releaseLock();
  }
}
