import { createHash } from "node:crypto";
import type { GatewayClient } from "./gateway-client.js";

import type { Binding } from "./runtime.js";
export type { Binding } from "./runtime.js";
export type Scope = { tag: string; projectTag: string; userHash: string; projectFileRead?: boolean };
export class RuntimeError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}
const hash = (...parts: string[]) =>
  createHash("sha256").update(JSON.stringify(parts)).digest("hex");
const validUser = (user: unknown): user is string =>
  typeof user === "string" && user.length <= 256 && !!user.trim();
export function scopeFor(binding: Binding): Scope {
  const { user, tag, projectTag = tag } = binding;
  if (
    !validUser(user) ||
    ![tag, projectTag].every((tag) => typeof tag === "string" && /^[a-z][a-z0-9-]{0,62}$/.test(tag))
  )
    throw new RuntimeError(400, "Provide a user and a valid Tag ID.");
  return { userHash: hash(user), tag, projectTag };
}

type Input = Record<string, unknown>;
const states = [
  "unknown",
  "queued",
  "running",
  "succeeded",
  "failed",
  "cancelled",
  "running",
  "uncertain",
];
const statuses = [
  "unknown",
  "working",
  "blocked",
  "limited",
  "ready_for_review",
  "completed",
  "cancelled",
];
function shape(body: Input, fields: string[]) {
  if (
    Object.keys(body).length !== fields.length ||
    !fields.every((k) => typeof body[k] === "string" && body[k].trim())
  )
    throw new RuntimeError(400, "Invalid runtime request.");
}
function hidden(): never {
  throw new RuntimeError(404, "No such runtime resource.");
}
export async function invoke(...args: Parameters<typeof dispatch>) {
  try {
    return await dispatch(...args);
  } catch (error) {
    // Connect codes from the Gateway. Never send raw upstream details to apps.
    const code = (error as { code?: number })?.code;
    if (code === 5) hidden();
    if (code === 6) throw new RuntimeError(409, "Request ID already used with different input.");
    if (code === 3) throw new RuntimeError(400, "Invalid runtime request.");
    throw error;
  }
}
async function dispatch(
  client: GatewayClient,
  appId: string,
  scope: Scope,
  action: string,
  input: unknown,
) {
  if (!input || typeof input !== "object" || Array.isArray(input))
    throw new RuntimeError(400, "Expected JSON object.");
  const body = input as Input;
  if (!validUser(body["user"]) || hash(body["user"]) !== scope.userHash) hidden();
  const sessionId = "runtime/" + appId + "/" + scope.userHash.slice(0, 24);
  const { tag, projectTag } = scope;
  const reply = (run: { runId: string; state: number; result?: string | undefined }) => ({
    taskId: run.runId,
    state: states[run.state] ?? "unknown",
    reply: run.state === 3 ? (run.result ?? "") : null,
  });
  if (action === "messages/get" || action === "messages/cancel") {
    shape(body, ["user", "taskId"]);
    if ((body["taskId"] as string).length > 128) hidden();
    const run = await client.operator.getRun({ runId: body["taskId"] as string });
    if (run.sessionId !== sessionId || run.tagId !== tag) hidden();
    return reply(
      action === "messages/cancel" ? await client.operator.cancelRun({ runId: run.runId }) : run,
    );
  }
  const follow =
    action === "projects/messages" ||
    action === "projects/messages/get" ||
    action === "projects/messages/cancel";
  const requestId = follow ? body["projectRequestId"] : body["requestId"];
  if (typeof requestId !== "string" || !/^[a-zA-Z0-9_.:-]{1,128}$/.test(requestId))
    throw new RuntimeError(400, "Missing or invalid requestId.");
  const operationId = hash(appId, scope.userHash, action, requestId);
  if (action === "messages") {
    shape(body, ["user", "requestId", "text"]);
    const prompt = body["text"] as string;
    if (prompt.length > 32000) throw new RuntimeError(400, "Message too long.");
    return reply(await client.operator.submitRun({ tagId: tag, sessionId, operationId, prompt }));
  }
  if (!follow && action !== "projects" && action !== "projects/get") hidden();
  const projectId = "app-" + hash(appId, scope.userHash, "projects", requestId).slice(0, 32);
  const create = action === "projects";
  if (!follow) shape(body, create ? ["user", "requestId", "outcome"] : ["user", "requestId"]);
  const outcome = body["outcome"] as string;
  if (create && outcome.length > 8000) throw new RuntimeError(400, "Outcome too long.");
  const project = create
    ? await client.projects.createProject({
        projectId,
        operationId,
        ownerTagId: projectTag,
        outcome,
        // Only the trusted grant resolver may opt in. Never take permissions from the request.
        runtimeActions: { actions: scope.projectFileRead === true ? ["files:read"] : [] },
      })
    : await client.projects.getProject({ projectId });
  if (project.projectId !== projectId || project.ownerTagId !== projectTag) hidden();
  const view = (run: Awaited<ReturnType<typeof client.operator.getRun>>) => {
    if (run.tagId !== projectTag || run.sessionId !== project.sessionId) hidden();
    return { projectId, status: statuses[project.status] ?? "unknown", ...reply(run) };
  };
  if (action === "projects/messages") {
    shape(body, ["user", "projectRequestId", "requestId", "text"]);
    if (
      !/^[a-zA-Z0-9_.:-]{1,128}$/.test(body["requestId"] as string) ||
      (body["text"] as string).length > 32000
    )
      throw new RuntimeError(400, "Invalid Project message.");
    return view(
      await client.operator.submitRun({
        tagId: projectTag,
        sessionId: project.sessionId,
        operationId: hash(operationId, body["requestId"] as string),
        prompt: body["text"] as string,
      }),
    );
  }
  if (follow) {
    shape(body, ["user", "projectRequestId", "taskId"]);
    if ((body["taskId"] as string).length > 128) hidden();
  }
  const run = await client.operator.getRun({
    runId: follow ? (body["taskId"] as string) : project.startingRunId,
  });
  const checked = view(run);
  return action === "projects/messages/cancel"
    ? view(await client.operator.cancelRun({ runId: checked.taskId }))
    : checked;
}

const paths = new Set([
  "messages",
  "messages/get",
  "messages/cancel",
  "messages/follow",
  "projects",
  "projects/get",
  "projects/messages",
  "projects/messages/get",
  "projects/messages/cancel",
]);
type Execute = (key: string, action: string, input: unknown) => Promise<{ state: string }>;
export async function handleRuntime(req: Request, execute: Execute): Promise<Response> {
  const prefix = "/api/runtime/v1/",
    path = new URL(req.url).pathname;
  const action = path.slice(prefix.length);
  const json = (status: number, value: unknown) =>
    Response.json(value, { status, headers: { "cache-control": "private, no-store" } });
  if (req.method !== "POST" || !path.startsWith(prefix) || !paths.has(action))
    return json(404, { error: "Unknown route." });
  const key = /^Bearer (stapp_[a-zA-Z0-9_.-]{24,512})$/.exec(
    req.headers.get("authorization") ?? "",
  )?.[1];
  if (!key) return json(401, { error: "Application key required." });
  if (req.headers.get("content-type")?.split(";")[0] !== "application/json")
    return json(415, { error: "Expected JSON." });
  try {
    const reader = req.body?.getReader(),
      decoder = new TextDecoder();
    let bytes = 0,
      body = "";
    if (!reader) return json(400, { error: "Empty request." });
    for (;;) {
      const part = await reader.read();
      if (part.done) break;
      bytes += part.value.byteLength;
      if (bytes > 262144) {
        await reader.cancel();
        return json(413, { error: "Request too large." });
      }
      body += decoder.decode(part.value, { stream: true });
    }
    let input: unknown;
    try {
      input = JSON.parse(body + decoder.decode());
    } catch {
      return json(400, { error: "Invalid JSON." });
    }
    const streaming = action === "messages/follow";
    const read = () => execute(key, streaming ? "messages/get" : action, input);
    let result = await read();
    if (!streaming) return json(200, result);
    const encoder = new TextEncoder();
    let initial = true,
      stopped = false;
    const until = Date.now() + 25000;
    return new Response(
      new ReadableStream<Uint8Array>({
        async pull(controller) {
          if (!initial) {
            await new Promise((resolve) => setTimeout(resolve, 750));
            if (stopped || req.signal.aborted || Date.now() > until) {
              if (!stopped) {
                if (!req.signal.aborted) controller.enqueue(encoder.encode("event: reconnect\n\n"));
                controller.close();
              }
              return;
            }
            try {
              result = await read();
            } catch {
              controller.close();
              return;
            }
          }
          if (stopped) return;
          initial = false;
          controller.enqueue(encoder.encode("data: " + JSON.stringify(result) + "\n\n"));
          if (!["running", "queued"].includes(result.state)) controller.close();
        },
        cancel() {
          stopped = true;
        },
      }),
      { headers: { "content-type": "text/event-stream", "cache-control": "private, no-store" } },
    );
  } catch (error) {
    return error instanceof RuntimeError
      ? json(error.status, { error: error.message })
      : json(502, { error: "Runtime unavailable." });
  }
}
