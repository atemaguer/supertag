import { parseArgs } from "node:util";
import { failureCause, readBootstrap } from "@supertag/worker-sdk/internal/rust-harness";
import { ProcessTreeError } from "../process-tree.js";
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
  // Raw SDK, bootstrap, and transport errors may contain execution credentials.
  process.stderr.write("Claude adapter could not complete its execution safely.\n");
  // The cause names error classes and codes, never an SDK's or a transport's own message.
  process.stderr.write(`Cause: ${failureCause(error, [ProcessTreeError])}\n`);
  process.exitCode = 1;
} finally {
  process.off("SIGTERM", stop);
  process.off("SIGINT", stop);
}
