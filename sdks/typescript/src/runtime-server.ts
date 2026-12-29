import { createHash } from "node:crypto";
import type { GatewayClient } from "./gateway-client.js";

import type { Binding } from "./runtime.js";

export type { Binding } from "./runtime.js";
export type Scope = {
  tag: string;
  projectTag: string;
  userHash: string;
  projectFileRead?: boolean;
};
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
    (user !== undefined && !validUser(user)) ||
    ![tag, projectTag].every((tag) => typeof tag === "string" && /^[a-z][a-z0-9-]{0,62}$/.test(tag))
  )
    throw new RuntimeError(400, "Invalid grant binding.");
  return {
    userHash: user === undefined ? hash("runtime", "key-scope") : hash(user),
    tag,
    projectTag,
  };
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
  const { user, ...body } = input as Input;
  // Older grants keep the same namespace even after clients omit the redundant assertion.
  if (user !== undefined && (!validUser(user) || hash(user) !== scope.userHash)) hidden();
  const root = "runtime/" + appId + "/" + scope.userHash.slice(0, 24);
  const { tag, projectTag } = scope;
  const sessionId = body["sessionId"] ?? root;
  if (
    typeof sessionId !== "string" ||
    (sessionId !== root &&
      !(
        sessionId.startsWith(root + "/") && /^[a-f0-9]{32}$/.test(sessionId.slice(root.length + 1))
      ))
  )
    hidden();
  const checkTag = (allowed: string) => {
    if ("tagId" in body && body["tagId"] !== allowed) hidden();
    delete body["tagId"];
  };
  if (action === "tags/list" || action === "teams/list") {
    shape(body, []);
    const allowed = new Set([tag, projectTag]);
    if (action === "tags/list") return { tags: [...allowed].map((tagId) => ({ tagId })) };
    const teams = new Map<string, { teamId: string; memberTagIds: string[] }>();
    for (const t of allowed) {
      const list = await client.teams.listTeams({ memberTagId: t, limit: 100 });
      for (const team of list.teams)
        if (team.memberTagIds.includes(t) && team.memberTagIds.every((id) => allowed.has(id)))
          teams.set(team.teamId, { teamId: team.teamId, memberTagIds: team.memberTagIds });
    }
    return { teams: [...teams.values()] };
  }
  if (action === "sessions/create") {
    checkTag(tag);
    shape(body, ["requestId"]);
    const id = body["requestId"] as string;
    if (!/^[a-zA-Z0-9_.:-]{1,128}$/.test(id)) throw new RuntimeError(400, "Invalid request ID");
    // The Gateway materializes a conversation on the first Run.
    return {
      tagId: tag,
      sessionId: root + "/" + hash(appId, scope.userHash, action, id).slice(0, 32),
    };
  }
  if (action === "messages/send") {
    checkTag(tag);
    delete body["sessionId"];
    action = "messages";
  }
  if (action === "projects") checkTag(projectTag);
  const reply = (run: {
    runId: string;
    tagId: string;
    sessionId: string;
    state: number;
    result?: string | undefined;
  }) => ({
    runId: run.runId,
    tagId: run.tagId,
    sessionId: run.sessionId,
    taskId: run.runId,
    state: states[run.state] ?? "unknown",
    reply: run.state === 3 ? (run.result ?? "") : null,
  });
  if (["runs/get", "runs/cancel", "events/list", "artifacts/list"].includes(action)) {
    const { runId, projectRequestId } = body;
    const fields = ["runId"];
    if ("sessionId" in body) fields.push("sessionId");
    if ("projectRequestId" in body) fields.push("projectRequestId");
    if (action === "events/list" && "after" in body) fields.push("after");
    if (action === "artifacts/list" && "before" in body) fields.push("before");
    shape(body, fields);
    if (typeof runId !== "string" || runId.length > 128) hidden();
    let expected = sessionId,
      owner = tag;
    if (projectRequestId !== undefined) {
      if (
        typeof projectRequestId !== "string" ||
        !/^[a-zA-Z0-9_.:-]{1,128}$/.test(projectRequestId) ||
        "sessionId" in body
      )
        hidden();
      const projectId =
        "app-" + hash(appId, scope.userHash, "projects", projectRequestId).slice(0, 32);
      const project = await client.projects.getProject({ projectId });
      if (project.projectId !== projectId || project.ownerTagId !== projectTag) hidden();
      expected = project.sessionId;
      owner = projectTag;
    }
    const run = await client.operator.getRun({ runId });
    if (run.runId !== runId || run.tagId !== owner || run.sessionId !== expected) hidden();
    if (action === "runs/get") return reply(run);
    if (action === "runs/cancel") return reply(await client.operator.cancelRun({ runId }));
    const cursor = String(body["after"] ?? body["before"] ?? "0");
    if (!/^\d{1,19}$/.test(cursor)) throw new RuntimeError(400, "Invalid cursor");
    if (action === "events/list") {
      const { events } = await client.operator.listEvents({
        runId,
        afterSequence: BigInt(cursor),
        limit: 100,
      });
      return { events: events.map((e) => ({ sequence: String(e.sequence), kind: e.kind })) };
    }
    const result = await client.artifacts.list({ runId, beforeOrder: BigInt(cursor), limit: 100 });
    return {
      artifacts: result.artifacts
        .filter(
          (a) =>
            a.producer?.runId === runId &&
            a.producer.tagId === owner &&
            a.producer.sessionId === expected,
        )
        .map((a) => ({
          artifactId: a.artifactId,
          fileCount: a.fileCount,
          byteLength: String(a.byteLength),
        })),
      nextBefore: String(result.nextBeforeOrder),
    };
  }
  if (action === "messages/get" || action === "messages/cancel") {
    shape(body, ["taskId"]);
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
  const operationId =
    sessionId === root
      ? hash(appId, scope.userHash, action, requestId)
      : hash(appId, scope.userHash, action, sessionId, requestId);
  if (action === "messages") {
    shape(body, ["requestId", "text"]);
    const prompt = body["text"] as string;
    if (prompt.length > 32000) throw new RuntimeError(400, "Message too long.");
    return reply(await client.operator.submitRun({ tagId: tag, sessionId, operationId, prompt }));
  }
  if (!follow && action !== "projects" && action !== "projects/get") hidden();
  const projectId = "app-" + hash(appId, scope.userHash, "projects", requestId).slice(0, 32);
  const create = action === "projects";
  if (!follow) shape(body, create ? ["requestId", "outcome"] : ["requestId"]);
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
    shape(body, ["projectRequestId", "requestId", "text"]);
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
    shape(body, ["projectRequestId", "taskId"]);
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
  "tags/list",
  "teams/list",
  "sessions/create",
  "messages/send",
  "runs/get",
  "runs/cancel",
  "events/list",
  "artifacts/list",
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
type Execute = (key: string, action: string, input: unknown) => Promise<object>;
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
          if (!("state" in result) || !["running", "queued"].includes(String(result.state)))
            controller.close();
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
