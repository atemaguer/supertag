import assert from "node:assert/strict";
import { test } from "node:test";
import { createApplication, createClient, runtimeClient } from "supertag-ai";
import { handleRuntime, RuntimeError } from "supertag-ai/runtime-server";

const url = "http://127.0.0.1:12345",
  apiKey = "stapp_" + "x".repeat(32);
test("subject resolution, reconnect and terminal state", async (t) => {
  const user = "subject";
  const app = createApplication({
    url,
    keyFor: async (id) => {
      assert.equal(id, user);
      return apiKey;
    },
  });
  await assert.rejects(app.asUser(" "));
  const client = await app.asUser(user);
  let calls = 0;
  t.mock.method(globalThis, "fetch", async (input, init) => {
    assert.equal(String(input), url + "/api/runtime/v1/messages/follow");
    assert.deepEqual(JSON.parse(init.body), { taskId: "id" });
    assert.equal(init.redirect, "error");
    return new Response(
      ++calls === 1
        ? "event: reconnect\n\n"
        : 'data: {"taskId":"id","state":"succeeded","reply":"yes"}\n\n',
    );
  });
  const replies = [];
  for await (const task of client.follow("id")) replies.push(task.reply);
  assert.deepEqual(replies, ["yes"]);
  assert.equal(calls, 2);
});
test("unknown routes, management keys and untrusted origins stay outside runtime", async () => {
  assert.throws(() => createClient({ url: "http://example.com", apiKey, user: "user" }));
  assert.throws(() => createClient({ url, apiKey: "stck_invalid", user: "user" }));
  for (const [path, status] of [
    ["operator", 404],
    ["messages", 401],
  ]) {
    const req = new Request(url + "/api/runtime/v1/" + path, {
      method: "POST",
      headers: { authorization: "Bearer stck_invalid" },
    });
    const res = await handleRuntime(req, () => assert.fail());
    assert.equal(res.status, status);
  }
});
test("adapter preserves scoped errors and hides operator diagnostics", async () => {
  for (const [error, status] of [
    [new RuntimeError(409, "Conflict"), 409],
    [Error("secret"), 502],
  ]) {
    const req = new Request(url + "/api/runtime/v1/messages", {
      method: "POST",
      headers: { authorization: "Bearer " + apiKey, "Content-Type": "application/json" },
      body: "{}",
    });
    const res = await handleRuntime(req, async () => {
      throw error;
    });
    assert.equal(res.status, status);
    assert(!(await res.text()).includes("secret"));
  }
});

test("only the server grant can opt Projects into file reads", async () => {
  const { invoke, scopeFor } = await import("supertag-ai/runtime-server");
  const scope = scopeFor({ user: "user", tag: "example" });
  const input = { user: "user", requestId: "first", outcome: "test" };
  const seen = [];
  const client = {
    projects: {
      createProject: async (request) => {
        seen.push(request.runtimeActions.actions);
        return { ...request, sessionId: "session", startingRunId: "run" };
      },
    },
    operator: {
      getRun: async () => ({ tagId: "example", sessionId: "session", runId: "run", state: 1 }),
    },
  };
  await invoke(client, "app", scope, "projects", input);
  await invoke(client, "app", { ...scope, projectFileRead: true }, "projects", input);
  await assert.rejects(
    invoke(client, "app", scope, "projects", { ...input, projectFileRead: true }),
  );
  assert.deepEqual(seen, [[], ["files:read"]]);
});

test("default Cloud endpoint and explicit self-hosted origin", async (t) => {
  const seen = [];
  t.mock.method(globalThis, "fetch", async (input, init) => {
    seen.push(String(input));
    assert.equal(init.redirect, "error");
    assert.equal(init.headers.authorization, "Bearer " + apiKey);
    return Response.json({ state: "succeeded", taskId: "id", reply: "done" });
  });
  const client = createClient({ apiKey, user: "test" });
  await client.send("id", "hello");
  for await (const task of client.follow("id")) assert.equal(task.reply, "done");
  const app = createApplication({ keyFor: async () => apiKey });
  await (await app.asUser("test")).project("id");
  await createClient({ apiKey, user: "test", baseURL: url }).task("id");
  await runtimeClient({ apiKey, user: "test" }).task("id");
  await runtimeClient(url, apiKey, "test").task("id");
  assert.deepEqual(seen, [
    "https://supertag.sh/api/runtime/v1/messages",
    "https://supertag.sh/api/runtime/v1/messages/get",
    "https://supertag.sh/api/runtime/v1/projects/get",
    url + "/api/runtime/v1/messages/get",
    "https://supertag.sh/api/runtime/v1/messages/get",
    url + "/api/runtime/v1/messages/get",
  ]);
  for (const baseURL of ["", null, "http://other.example", "https://other.example/users"])
    assert.throws(() => createClient({ apiKey, user: "test", baseURL }));
  assert.throws(() =>
    createClient({ apiKey, user: "test", baseURL: url, url: "https://other.example" }),
  );
});

test("key-bound resource access and legacy replay preserve native IDs", async () => {
  const { invoke, scopeFor } = await import("supertag-ai/runtime-server");
  const scope = scopeFor({ user: "alice", tag: "one", projectTag: "two" });
  const runs = new Map();
  const client = {
    operator: {
      submitRun: async (r) => {
        const value = { ...r, runId: r.operationId, state: 3, result: "ok" };
        runs.set(value.runId, value);
        return value;
      },
      getRun: async ({ runId }) => runs.get(runId),
      listEvents: async () => ({ events: [{ kind: 1, text: "secret", sequence: 1n }] }),
    },
    teams: {
      listTeams: async () => ({
        teams: [
          { teamId: "allowed", memberTagIds: ["one"] },
          { teamId: "no", memberTagIds: ["one", "other"] },
        ],
      }),
    },
    artifacts: {
      list: async () => ({ artifacts: [{ producer: { runId: "foreign" } }], nextBeforeOrder: 0n }),
    },
  };
  const call = (action, input, id = "app") => invoke(client, id, scope, action, input);
  const msg = { requestId: "first", text: "test" };
  const old = await call("messages", { user: "alice", ...msg });
  assert.deepEqual(await call("messages/send", { tagId: "one", ...msg }), old);
  const { sessionId } = await call("sessions/create", { requestId: "new" });
  const created = await call("messages/send", { sessionId, ...msg });
  assert.notEqual(created.runId, old.runId);
  const ref = { sessionId, runId: created.runId };
  assert.deepEqual(await call("runs/get", ref), created);
  assert.deepEqual(await call("events/list", ref), { events: [{ sequence: "1", kind: 1 }] });
  assert.deepEqual(await call("artifacts/list", ref), { artifacts: [], nextBefore: "0" });
  assert.deepEqual(await call("teams/list", {}), {
    teams: [{ teamId: "allowed", memberTagIds: ["one"] }],
  });
  for (const action of ["runs/get", "runs/cancel", "events/list", "artifacts/list"]) {
    await assert.rejects(call(action, ref, "foreign"), { status: 404 });
    await assert.rejects(call(action, { runId: created.runId }), { status: 404 });
  }
  await assert.rejects(call("messages", { ...msg, user: "bob" }), { status: 404 });
  await assert.rejects(call("messages/send", { ...msg, tagId: "other" }), { status: 404 });
  assert.equal(
    (await invoke(client, "new", scopeFor({ tag: "one" }), "messages", msg)).tagId,
    "one",
  );
});

test("key alone is enough for every resource group", async (t) => {
  const sdk = createClient({ apiKey });
  const seen = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal("user" in JSON.parse(init.body), false);
    seen.push(new URL(url).pathname.slice(16));
    return Response.json({});
  });
  const req = { requestId: "r", text: "hello" },
    ref = { runId: "run" };
  await sdk.tags.list();
  await sdk.sessions.create({ requestId: "s" });
  await sdk.messages.send(req);
  await sdk.runs.get(ref);
  await sdk.projects.create({ requestId: "r", outcome: "go" });
  await sdk.teams.list();
  await sdk.events.list(ref);
  await sdk.artifacts.list(ref);
  assert.deepEqual(seen, [
    "tags/list",
    "sessions/create",
    "messages/send",
    "runs/get",
    "projects",
    "teams/list",
    "events/list",
    "artifacts/list",
  ]);
});
