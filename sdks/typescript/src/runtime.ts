import type { LearningStatus, OnboardingStart } from "./learning.js";

export type { LearningStatus, OnboardingStart } from "./learning.js";
// Server-side only. A management key must never be installed in a runtime client.
export type Binding = { user?: string; tag: string; projectTag?: string };
export type MemoryEntry = {
  path: string;
  revision: number;
  value: string | null;
  deleted: boolean;
  lastWriterRunId?: string | null;
};
export type MemoryRevision = Pick<MemoryEntry, "path" | "revision">;
export type McpRegistration = {
  name: string;
  url: string;
  tools: string[];
  allowedTools?: string[];
};
export type McpAttachment = { name: string; url: string; bearer: string; allowedTools?: string[] };
export type Task = {
  taskId: string;
  state: "unknown" | "queued" | "running" | "succeeded" | "failed" | "cancelled" | "uncertain";
  reply: string | null;
};
export type Session = { tagId: string; sessionId: string };
export type Run = Task & Session & { runId: string };
export type RunRef = { runId: string; sessionId?: string; projectRequestId?: string };
export type Message = { requestId: string; text: string };
export type Project = Run & {
  projectId: string;
  status:
    | "unknown"
    | "working"
    | "blocked"
    | "limited"
    | "ready_for_review"
    | "completed"
    | "cancelled";
};
export class RuntimeClientError extends Error {
  readonly status: number;
  constructor(status: number) {
    super("SuperTag runtime request failed (" + status + ")");
    this.status = status;
  }
}

function transport(origin: string, key: string, prefix: string) {
  const url = new URL(origin);
  if (
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash ||
    (url.protocol !== "https:" &&
      !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))
  )
    throw new Error("Expected an HTTPS origin or local test server");
  if (!key.startsWith(prefix) || key.length === prefix.length || /\s/.test(key))
    throw new Error("Wrong credential type");
  return async function call<T>(path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
    const r = await fetch(url.origin + path, {
      method: body === undefined ? "DELETE" : "POST",
      redirect: "error",
      credentials: "omit",
      ...(signal ? { signal } : {}),
      headers: { authorization: "Bearer " + key, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!r.ok) throw new RuntimeClientError(r.status);
    return (await r.json()) as T;
  };
}
export type RuntimeOptions = Endpoint & { apiKey: string; user?: string };
export function runtimeClient(options: RuntimeOptions): ReturnType<typeof buildClient>;
export function runtimeClient(
  origin: string,
  key: string,
  user?: string,
): ReturnType<typeof buildClient>;
export function runtimeClient(options: RuntimeOptions | string, key?: string, user?: string) {
  if (typeof options !== "string")
    return buildClient(endpoint(options), options.apiKey, options.user);
  if (!key) throw new Error("Missing runtime credentials");
  return buildClient(options, key, user);
}

type TagSettings = {
  name?: string;
  instructions?: string;
  harness?: "codex" | "claude_code" | "openai_agents" | "opencode" | "cursor";
};
type TagView = { tagId: string; name: string; revision: string; harness: TagSettings["harness"] };
function buildClient(origin: string, key: string, user?: string, bound?: string) {
  const call = transport(origin, key, key.startsWith("stdep_") ? "stdep_" : "stapp_");
  const base = "/api/runtime/v1/";
  const target = bound === undefined ? {} : { tagId: bound };
  const post = <T>(action: string, payload: object, signal?: AbortSignal) =>
    call<T>(base + action, { ...payload, user, ...target }, signal);
  const send = (message: Message & { sessionId?: string; tagId?: string }, signal?: AbortSignal) =>
    post<Run>("messages/send", message, signal);
  const learn = (op: string, input: object = {}) =>
    post<LearningStatus>("tags/onboarding/" + op, input);
  return {
    tags: {
      onboarding: {
        start: (input: OnboardingStart) => learn("start", input),
        observe: (input: { requestId: string; source: string }) => learn("observe", input),
        status: () => learn("status"),
        review: (input: {
          requestId: string;
          proposalId: string;
          decision: "approve" | "reject";
        }) => learn("review", input),
        forget: (input: { requestId: string; path: string; expectedRevision: number }) =>
          learn("forget", input),
        stop: () => learn("stop"),
      },
      memory: {
        read: (path: string) => post<MemoryEntry>("tags/memory/read", { path }),
        // A model can describe an edit without making it. Check the live version by Run ID.
        verifyWrite: async (runId: string, before: MemoryRevision) => {
          const { path, revision } = before;
          if (
            !runId ||
            !Number.isSafeInteger(revision) ||
            revision < 0 ||
            !Number.isSafeInteger(revision + 1)
          )
            throw new RuntimeClientError(400);
          const row = await post<MemoryEntry>("tags/memory/read", { path });
          if (
            row.path !== path ||
            row.revision !== revision + 1 ||
            row.lastWriterRunId !== runId ||
            row.deleted !== false ||
            typeof row.value !== "string" ||
            !row.value.trim()
          )
            throw new RuntimeClientError(409);
          return row;
        },
        put: (input: { path: string; value: string; expectedRevision: number }) =>
          post<MemoryEntry>("tags/memory/put", input),
        forget: (input: { path: string; expectedRevision: number }) =>
          post<MemoryEntry>("tags/memory/forget", input),
        recall: (
          input: Message & { paths: MemoryRevision[]; writePaths?: string[] },
          signal?: AbortSignal,
        ) => post<Run>("tags/memory/recall", input, signal),
      },
      mcp: {
        attach: (input: McpAttachment, signal?: AbortSignal) =>
          post<McpRegistration>("tags/mcp/attach", input, signal),
        list: (signal?: AbortSignal) =>
          post<{ servers: McpRegistration[] }>("tags/mcp/list", {}, signal),
        detach: (name: string, signal?: AbortSignal) =>
          post<{ detached: boolean }>("tags/mcp/detach", { name }, signal),
      },
      create: (
        input: TagSettings & {
          instructions: string;
          requestId: string;
          placement?: { isolation?: "shared" | "grouped" | "dedicated"; group?: string };
        },
      ) => post<TagView>("tags/create", input),
      get: (tagId: string) => post<TagView>("tags/get", { tagId }),
      update: (tagId: string, input: TagSettings & { expectedRevision: string }) =>
        post<TagView>("tags/update", { ...input, tagId }),
      list: () => post<{ tags: { tagId: string }[] }>("tags/list", {}),
      sendMessage: (tagId: string, message: Message, signal?: AbortSignal) =>
        send({ ...message, tagId }, signal),
    },
    sessions: {
      create: (input: { requestId: string; tagId?: string }) =>
        post<Session>("sessions/create", input),
      sendMessage: (sessionId: string, message: Message, signal?: AbortSignal) =>
        send({ ...message, sessionId }, signal),
    },
    messages: { send },
    runs: {
      get: (ref: RunRef, signal?: AbortSignal) => post<Run>("runs/get", ref, signal),
      cancel: (ref: RunRef) => post<Run>("runs/cancel", ref),
    },
    projects: {
      create: (
        input: { requestId: string; outcome: string; tagId?: string },
        signal?: AbortSignal,
      ) => post<Project>("projects", input, signal),
      get: (requestId: string, signal?: AbortSignal) =>
        post<Project>("projects/get", { requestId }, signal),
      sendMessage: (projectRequestId: string, message: Message, signal?: AbortSignal) =>
        post<Project>("projects/messages", { ...message, projectRequestId }, signal),
    },
    events: {
      list: (ref: RunRef & { after?: string }) =>
        post<{ events: { sequence: string; kind: number }[] }>("events/list", ref),
    },
    artifacts: {
      list: (ref: RunRef & { before?: string }) =>
        post<{
          artifacts: { artifactId: string; fileCount: number; byteLength: string }[];
          nextBefore: string;
        }>("artifacts/list", ref),
    },
    teams: {
      list: () => post<{ teams: { teamId: string; memberTagIds: string[] }[] }>("teams/list", {}),
    },
    cancel: (taskId: string) => call<Task>(base + "messages/cancel", { ...target, user, taskId }),
    cancelProjectTask: (projectRequestId: string, taskId: string) =>
      call<Project>(base + "projects/messages/cancel", {
        ...target,
        user,
        projectRequestId,
        taskId,
      }),
    follow: (taskId: string, signal?: AbortSignal) =>
      follow(origin, key, { ...target, user, taskId }, signal),
    send: (requestId: string, text: string, signal?: AbortSignal) =>
      call<Task>(base + "messages", { ...target, user, requestId, text }, signal),
    task: (taskId: string, signal?: AbortSignal) =>
      call<Task>(base + "messages/get", { ...target, user, taskId }, signal),
    createProject: (requestId: string, outcome: string, signal?: AbortSignal) =>
      call<Project>(base + "projects", { ...target, user, requestId, outcome }, signal),
    sendProjectMessage: (
      projectRequestId: string,
      requestId: string,
      text: string,
      signal?: AbortSignal,
    ) =>
      call<Project>(
        base + "projects/messages",
        { ...target, user, projectRequestId, requestId, text },
        signal,
      ),
    projectTask: (projectRequestId: string, taskId: string, signal?: AbortSignal) =>
      call<Project>(
        base + "projects/messages/get",
        { ...target, user, projectRequestId, taskId },
        signal,
      ),
    project: (requestId: string, signal?: AbortSignal) =>
      call<Project>(base + "projects/get", { ...target, user, requestId }, signal),
  };
}

type Endpoint = {
  baseURL?: string;
  /** @deprecated Use baseURL. */
  url?: string;
};
function endpoint(options: Endpoint) {
  if (options.baseURL !== undefined && options.url !== undefined && options.baseURL !== options.url)
    throw new Error("Conflicting runtime URLs");
  const origin = options.baseURL ?? options.url ?? "https://supertag.sh";
  if (options.baseURL === null || options.url === null || typeof origin !== "string")
    throw new Error("Invalid runtime URL");
  return origin;
}

export function createClient(options: RuntimeOptions) {
  return {
    ...runtimeClient(options),
    forTag: (tagId: string) => buildClient(endpoint(options), options.apiKey, options.user, tagId),
  };
}
// Resolve a credential only after the application authenticates its own user.
// Each server rechecks the selected subject on every operation.
export function createApplication(
  options: Endpoint & {
    keyFor: (subject: string) => Promise<string>;
  },
) {
  return {
    async asUser(subject: string) {
      if (!subject.trim() || subject.length > 256) throw new Error("Invalid application subject");
      return createClient({
        baseURL: endpoint(options),
        apiKey: await options.keyFor(subject),
      });
    },
  };
}

async function* follow(
  origin: string,
  key: string,
  body: object,
  signal?: AbortSignal,
): AsyncGenerator<Task> {
  if (new URL(origin).origin === "https://supertag.sh") {
    const read = transport(origin, key, key.startsWith("stdep_") ? "stdep_" : "stapp_");
    for (;;) {
      const task = await read<Task>("/api/runtime/v1/messages/get", body, signal);
      yield task;
      if (!["running", "queued"].includes(task.state)) return;
      await new Promise<void>((resolve, reject) => {
        signal?.throwIfAborted();
        const abort = () => {
          clearTimeout(timer);
          reject(signal?.reason);
        };
        const timer = setTimeout(() => {
          signal?.removeEventListener("abort", abort);
          resolve();
        }, 1000);
        signal?.addEventListener("abort", abort, { once: true });
      });
    }
  }
  for (;;) {
    const reconnect = yield* followWindow(origin, key, body, signal);
    if (!reconnect) return;
  }
}

async function* followWindow(
  origin: string,
  key: string,
  body: object,
  signal?: AbortSignal,
): AsyncGenerator<Task, boolean> {
  const response = await fetch(new URL("/api/runtime/v1/messages/follow", origin), {
    method: "POST",
    redirect: "error",
    credentials: "omit",
    headers: { authorization: "Bearer " + key, "content-type": "application/json" },
    body: JSON.stringify(body),
    ...(signal ? { signal } : {}),
  });
  if (!response.ok || !response.body) throw new RuntimeClientError(response.status);
  const reader = response.body.getReader(),
    decoder = new TextDecoder();
  let buffer = "";
  try {
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) throw new RuntimeClientError(502);
      buffer += decoder.decode(chunk.value, { stream: true });
      let pos = buffer.indexOf("\n\n");
      while (pos >= 0) {
        const event = buffer.slice(0, pos);
        buffer = buffer.slice(pos + 2);
        if (event === "event: reconnect") return true;
        if (event.startsWith("data: ")) {
          const task = JSON.parse(event.slice(6)) as Task;
          yield task;
          if (!["running", "queued"].includes(task.state)) return false;
        }
        pos = buffer.indexOf("\n\n");
      }
    }
  } finally {
    await reader.cancel();
  }
}
