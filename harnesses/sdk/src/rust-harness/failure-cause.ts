import { Code, ConnectError } from "@connectrpc/connect";
import { ProcessInventoryUnavailableError } from "../process-inventory.js";
import { ExecutionCleanupError } from "../process-supervision.js";

type ErrorClass = abstract new (...args: never[]) => Error;

/**
 * Why an adapter stopped, in words that cannot hold a credential. An adapter that fails outside
 * its Task's completion prints one fixed sentence, because an SDK, bootstrap or transport error
 * may quote a key. That sentence alone cannot say what failed, so this adds, for each error in
 * the cause chain: its class name, a gRPC status or Node error code and system call when it has
 * one, and its message only when its class is one SuperTag wrote, whose messages are fixed text
 * with at most a process ID, a `/proc` path or a sandbox ID. `known` names more such classes.
 */
export function failureCause(error: unknown, known: readonly ErrorClass[] = []): string {
  const ours = [ExecutionCleanupError, ProcessInventoryUnavailableError, ...known];
  const links: string[] = [];
  const seen = new Set<unknown>();
  for (let link = error; links.length < 6 && !seen.has(link); ) {
    seen.add(link);
    if (!(link instanceof Error)) {
      links.push(
        link === undefined || link === null ? "nothing thrown" : `a thrown ${typeof link}`,
      );
      break;
    }
    let text = /^[A-Za-z][A-Za-z0-9]{0,63}$/.test(link.name) ? link.name : "Error";
    const { code, syscall } = link as { code?: unknown; syscall?: unknown };
    if (link instanceof ConnectError) text += ` [${Code[link.code] ?? "Unknown"}]`;
    else if (typeof code === "string" && /^[A-Z][A-Z0-9_]{1,47}$/.test(code)) text += ` [${code}]`;
    if (typeof syscall === "string" && /^[a-z0-9_]{1,24}$/.test(syscall)) text += ` (${syscall})`;
    if (ours.some((type) => link instanceof type))
      text += `: ${link.message.replace(/[^\x20-\x7e]/g, " ").slice(0, 200)}`;
    links.push(text);
    if (link.cause === undefined) break;
    link = link.cause;
  }
  return links.join(" <- ");
}
