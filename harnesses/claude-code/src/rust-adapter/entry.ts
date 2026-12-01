import { parseArgs } from "node:util";
import { readBootstrap } from "@supertag/worker-sdk/internal/rust-harness";
import { runAdapter } from "./adapter.js";

const controller = new AbortController();
const stop = () => controller.abort();
process.on("SIGTERM", stop);
process.on("SIGINT", stop);
try {
  const { values } = parseArgs({
    options: {
      executable: { type: "string" },
      model: { type: "string" },
      "timeout-seconds": { type: "string" },
      "allow-unsandboxed-commands": { type: "boolean", default: false },
      "sandbox-commands": { type: "boolean", default: false },
    },
  });
  const seconds = Number(values["timeout-seconds"] ?? "600");
  if (!Number.isFinite(seconds) || seconds <= 0 || seconds > 86400)
    throw new Error("Invalid timeout");
  const bootstrap = await readBootstrap(process.stdin);
  await runAdapter(bootstrap, controller.signal, {
    ...(values.executable ? { executable: values.executable } : {}),
    ...(values.model ? { model: values.model } : {}),
    allowUnsandboxedCommands: values["allow-unsandboxed-commands"] === true,
    sandboxCommands: values["sandbox-commands"] === true,
    timeoutMs: seconds * 1000,
  });
} catch (error) {
  // Raw SDK, bootstrap, and transport errors may contain execution credentials, so the message is
  // never printed. The error's class, its code, and where it was thrown carry no message text.
  process.stderr.write(
    `Claude adapter could not complete its execution safely.${failureOrigin(error)}\n`,
  );
  process.exitCode = 1;
} finally {
  process.off("SIGTERM", stop);
  process.off("SIGINT", stop);
}

/** Names a failure without its message: ` (Class CODE at function (file:line:column))`. */
function failureOrigin(error: unknown): string {
  if (!(error instanceof Error)) return "";
  const parts: string[] = [];
  const name = error.constructor.name;
  if (/^[A-Za-z]{1,60}$/.test(name)) parts.push(name);
  const code = (error as { code?: unknown }).code;
  if (typeof code === "string" && /^[A-Z][A-Z0-9_]{1,40}$/.test(code)) parts.push(code);
  // A frame is kept only when it is nothing but an optional function name and a location.
  const frame = error.stack
    ?.split("\n")
    .map((line) => line.trim())
    .find((line) => /^at ([\w.$<>]+ )?\(?(file:\/\/)?[\w/.@+-]+:\d+:\d+\)?$/.test(line));
  if (frame) parts.push(frame);
  return parts.length > 0 ? ` (${parts.join(" ")})` : "";
}
