import {
  type GenericCall,
  type GenericEvent,
  type GenericRecorder,
  patchPaths,
} from "@supertag/worker-sdk/internal/rust-harness";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * What one of OpenCode's own tools does, for mascc: `read` of a file, `bash` as shell text,
 * `grep` as a search, and every tool that changes files as a write of those files. Which tools
 * those are depends on the model: OpenCode gives some `edit` and `write`, each naming one file,
 * and others `apply_patch`, whose files are named only in the patch's text. `multiedit` and
 * `patch` are what older versions called the same two. A file is named as the tool was given
 * it, absolute or relative to the checkout.
 *
 * `glob` and `list` read no file's content, so they are `other`, as is every tool that touches
 * no file and a call that names none: mascc records that the call happened. OpenCode's stream
 * does not say which lines a `read` took, so none are named.
 */
export function openCodeToolCall(name: string, input: unknown): GenericCall {
  const given = isRecord(input) ? input : {};
  const text = (key: string) => {
    const value = given[key];
    return typeof value === "string" && value ? value : undefined;
  };
  // `filePath` in the tools `opencode run` gives a model; `path` in OpenCode's newer ones.
  const path = text("filePath") ?? text("path");
  if (name === "read" && path) return { tool: "read", name, paths: [path] };
  if ((name === "edit" || name === "write" || name === "multiedit") && path)
    return { tool: "write", name, paths: [path] };
  if (name === "apply_patch" || name === "patch") {
    const paths = patchPaths(text("patchText") ?? "");
    return paths.length > 0 ? { tool: "write", name, paths } : { tool: "other", name };
  }
  const command = text("command");
  if (name === "bash" && command) return { tool: "exec", name, command };
  const pattern = text("pattern");
  if (name === "grep" && pattern) {
    const where = text("path");
    return { tool: "search", name, pattern, ...(where ? { paths: [where] } : {}) };
  }
  return { tool: "other", name };
}

/**
 * Tells mascc what an OpenCode turn did, from the lines `opencode run --format json` prints.
 * OpenCode shows a tool call only once it has ended, so mascc hears `post` for each call that
 * completed or failed, and `batch` when a model step's calls are all done; it never hears `pre`.
 * Nothing can be said to the model while `opencode run` works, so what mascc answers to these
 * events reaches nobody: the conflicts in it are still recorded, and the Session's next turn is
 * told of them.
 *
 * `line` never blocks OpenCode's stream: events are sent one after another behind it, in order.
 * `settled` resolves once every event so far was sent.
 */
export function openCodeObserver(
  recorder: Pick<GenericRecorder, "event">,
  { session, cwd }: Pick<GenericEvent, "session" | "cwd">,
) {
  const seen = new Set<string>();
  let step: string[] = [];
  let sending: Promise<unknown> = Promise.resolve();
  const send = (event: GenericEvent) => {
    sending = sending.then(() => recorder.event(event, { unheard: true }));
  };
  return {
    line(line: string): void {
      let record: unknown;
      try {
        record = JSON.parse(line);
      } catch {
        return;
      }
      if (!isRecord(record) || !isRecord(record["part"])) return;
      const part = record["part"];
      if (record["type"] === "step_finish") {
        // The calls of one model response have all ended.
        if (part["reason"] === "tool-calls" && step.length > 0)
          send({ event: "batch", session, ...(cwd ? { cwd } : {}), calls: step });
        step = [];
        return;
      }
      const state = part["state"];
      const [tool, call] = [part["tool"], part["callID"]];
      if (
        record["type"] !== "tool_use" ||
        typeof tool !== "string" ||
        typeof call !== "string" ||
        !call ||
        !isRecord(state) ||
        (state["status"] !== "completed" && state["status"] !== "error") ||
        seen.has(call)
      )
        return;
      seen.add(call);
      step.push(call);
      const described = openCodeToolCall(tool, state["input"]);
      const output = state["status"] === "error" ? state["error"] : state["output"];
      send({
        event: "post",
        session,
        ...(cwd ? { cwd } : {}),
        call,
        ...described,
        ok: state["status"] === "completed",
        ...(described.tool === "exec" && typeof output === "string" ? { output } : {}),
      });
    },
    async settled(): Promise<void> {
      await sending;
    },
  };
}
