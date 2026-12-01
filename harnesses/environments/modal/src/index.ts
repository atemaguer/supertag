import type { SandboxExecParams } from "modal";

/** The binary-stream subset of the native Modal SDK used by this adapter. */
export interface ModalProcessClient {
  readonly stdin: { writeBytes(bytes: Uint8Array): Promise<void>; close(): Promise<void> };
  readonly stdout: ReadableStream<Uint8Array>;
  readonly stderr: ReadableStream<Uint8Array>;
  wait(): Promise<number>;
}
export interface ModalSandboxClient {
  readonly sandboxId: string;
  exec(
    command: string[],
    options: SandboxExecParams & { mode: "binary" },
  ): Promise<ModalProcessClient>;
  terminate(options: { wait: true }): Promise<number>;
}
