// CLI and managed-image entry point. The default supports registered file Volumes.
import { startRuntime } from "./runtime-listener.mjs";

await startRuntime(process.argv[2]);
