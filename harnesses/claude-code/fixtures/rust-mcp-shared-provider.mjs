// A stdio MCP server for tests of the host catalog servers a Worklet keeps running. No
// dependencies: newline-delimited JSON-RPC.
// Usage: node rust-mcp-shared-provider.mjs JOURNAL [start=MS] [list-error]
//
// Each launch writes JOURNAL.PID.launch with its process ID and environment, and each call
// appends a line to JOURNAL. The tools drive the behaviour a test needs:
//   echo {value, delay}  answers `value` after `delay` milliseconds
//   crash                exits without answering
//   hang                 never answers
//   garbage              writes a line that is not JSON
//   grow                 adds the tool `extra` and announces that the list changed
import { appendFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const [journal, ...options] = process.argv.slice(2);
const option = (name) =>
  options.find((value) => value.startsWith(`${name}=`))?.slice(name.length + 1);
const audit = (value) => appendFileSync(journal, `${JSON.stringify(value)}\n`);
writeFileSync(
  `${journal}.${process.pid}.launch`,
  JSON.stringify({ pid: process.pid, env: process.env }),
);

const send = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const tools = ["echo", "crash", "hang", "garbage", "grow", "publish"];
const ready = new Promise((resolve) => setTimeout(resolve, Number(option("start") ?? 0)));

const lines = createInterface({ input: process.stdin });
lines.on("line", async (line) => {
  await ready;
  const request = JSON.parse(line);
  if (request.id === undefined || request.method === undefined) return;
  const answer = (result) => send({ jsonrpc: "2.0", id: request.id, result });
  if (request.method === "initialize")
    return answer({
      protocolVersion: "2025-06-18",
      capabilities: { tools: { listChanged: true } },
      serverInfo: { name: "shared-fixture", version: "1" },
    });
  if (request.method === "tools/list") {
    audit({ listed: tools.length, pid: process.pid });
    return answer({
      tools: tools.map((name) => ({ name, inputSchema: { type: "object" } })),
    });
  }
  if (request.method === "tools/call") {
    const { name, arguments: args } = request.params;
    audit({ tool: name, arguments: args, meta: request.params._meta, pid: process.pid });
    if (name === "crash") process.exit(1);
    if (name === "hang") return;
    if (name === "garbage") return process.stdout.write("not json\n");
    if (name === "grow") {
      tools.push("extra");
      send({ jsonrpc: "2.0", method: "notifications/tools/list_changed" });
    }
    if (args?.delay) await new Promise((resolve) => setTimeout(resolve, args.delay));
    return answer({ content: [{ type: "text", text: String(args?.value ?? name) }] });
  }
  send({ jsonrpc: "2.0", id: request.id, error: { code: -32601, message: "Method not found" } });
});
lines.on("close", () => {
  audit({ closed: true, pid: process.pid });
  process.exit(0);
});
