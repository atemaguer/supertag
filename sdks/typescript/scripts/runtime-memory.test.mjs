import assert from "node:assert/strict";
import { mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { runtimeClient } from "supertag-ai";
import { handleRuntime, invoke, scopeFor } from "supertag-ai/runtime-server";
import { localMemory } from "./runtime-memory.mjs";

const path = "/memory/self/preferences",
  other = "/memory/peers/abc-123/preferences";
const grant = {
  tag: "writer",
  projectTag: "planning",
  id: "app",
  user: "owner",
  digest: "x",
  memoryPaths: [path, "/memory/peers/{id}/preferences"],
};
function setup(t) {
  const dir = mkdtempSync(join(tmpdir(), "st-memory-"));
  const file = join(dir, "store.db");
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const open = () => {
    const store = localMemory(file);
    t.after(() => store.close());
    return store;
  };
  const store = open();
  assert.equal(statSync(file).mode & 0o777, 0o600);
  const calls = [];
  const client = {
    operator: {
      async getTag({ tagId }) {
        return { tagId, memory: false };
      },
      async submitRun(run) {
        calls.push(run);
        return { ...run, runId: String(calls.length), state: 1 };
      },
      async getRun({ runId }) {
        return { ...calls[Number(runId) - 1], runId, state: 3, result: "ok" };
      },
    },
  };
  const execute = (action, body, g = grant, db = store) =>
    invoke(client, g.id, { ...scopeFor(g), ...db.bind(g, [g]) }, action, body);
  const call = (action, ...args) => execute("tags/memory/" + action, ...args);
  return { calls, call, open, store, execute, client };
}
test("durable compare-and-swap, stale writers and tombstone replay", async (t) => {
  const { call, open } = setup(t);
  const second = open();
  assert.deepEqual(await call("read", { path }), {
    path,
    revision: 0,
    deleted: false,
    value: null,
  });
  const put = { path, value: "original", expectedRevision: 0 };
  const race = await Promise.allSettled([
    call("put", put),
    call("put", { ...put, value: "different" }, grant, second),
  ]);
  assert.deepEqual(
    race.map((r) => r.status),
    ["fulfilled", "rejected"],
  );
  assert.equal(race[1].reason.status, 409);
  assert.equal(
    (await call("put", { path, value: "new", expectedRevision: 1 }, grant, second)).revision,
    2,
  );
  await assert.rejects(call("forget", { path, expectedRevision: 1 }), { status: 409 });
  await call("put", { path: other, value: "keep", expectedRevision: 0 });
  await call("forget", { path, expectedRevision: 2 });
  await assert.rejects(call("put", { ...put, expectedRevision: 2 }, grant, second), {
    status: 409,
  });
  await assert.rejects(call("put", put), { status: 409 });
  assert.deepEqual(await call("read", { path }, grant, open()), {
    path,
    revision: 3,
    deleted: true,
    value: null,
  });
  assert.equal((await call("read", { path: other })).value, "keep");
});
test("private Tag, owner, grant and layout are all enforced", async (t) => {
  const { call, store, calls } = setup(t);
  await call("put", { path, value: "private", expectedRevision: 0 });
  for (const patch of [{ tag: "other" }, { id: "second" }, { user: "another" }]) {
    assert.equal((await call("read", { path }, { ...grant, ...patch })).value, null);
  }
  for (const body of [
    { path, user: "spoof" },
    { path, tagId: "other" },
    { path, projectRequestId: "project" },
    { path, sessionId: "x" },
  ]) {
    await assert.rejects(call("read", body));
  }
  for (const p of [
    "/memory/other",
    "/memory/peers/../preferences",
    "/memory/peers/a%2fb/preferences",
    "/memory/peers/a/b/preferences",
    "/memory/self/preferences/",
    "/memory/self/preferences\n",
  ]) {
    await assert.rejects(call("read", { path: p }));
  }
  for (const g of [
    { ...grant, projectTag: grant.tag },
    { ...grant, deployment: true },
    { ...grant, memoryPaths: ["/memory/*"] },
  ]) {
    assert.throws(() => store.bind(g, [g]), { status: 403 });
  }
  assert.throws(() => store.bind(grant, [grant, { id: "different", projectTag: grant.tag }]), {
    status: 403,
  });
  await assert.rejects(call("read", { path }, { ...grant, memoryPaths: undefined }), {
    status: 403,
  });
  assert.equal(calls.length, 0);
});
test("fresh recall sees current selected values only and refuses stale or append requests", async (t) => {
  const { call, calls, execute } = setup(t);
  const recall = (revision) =>
    call("recall", {
      paths: [{ path, revision }],
      requestId: "r" + revision,
      text: "What is current?",
    });
  await call("put", { path: other, value: "unselected", expectedRevision: 0 });
  await recall(0);
  await call("put", { path, value: "first", expectedRevision: 0 });
  await recall(1);
  await call("put", { path, value: "second", expectedRevision: 1 });
  await assert.rejects(recall(1), { status: 409 });
  await recall(2);
  await call("forget", { path, expectedRevision: 2 });
  const run = await recall(3);
  assert.equal(calls.length, 4);
  assert.equal(new Set(calls.map((r) => r.sessionId)).size, 4);
  assert.match(calls[1].prompt, /first/);
  assert.match(calls[2].prompt, /second/);
  assert.doesNotMatch(calls[2].prompt, /first/);
  assert.doesNotMatch(calls[3].prompt, /first|second|preferences/);
  for (const c of calls) assert.doesNotMatch(c.prompt, /unselected/);
  const ref = { sessionId: run.sessionId, runId: run.runId };
  assert.equal((await execute("runs/get", ref)).reply, "ok");
  await assert.rejects(execute("runs/get", ref, { ...grant, user: "other" }), { status: 404 });
  await assert.rejects(
    execute("messages/send", { sessionId: run.sessionId, text: "append", requestId: "more" }),
    { status: 404 },
  );
  await assert.rejects(execute("runs/get", { ...ref, runId: "1" }), { status: 404 });
});
test("SDK through authenticated HTTP handler", async (t) => {
  const { execute } = setup(t);
  const apiKey = "stapp_" + "a".repeat(64);
  t.mock.method(globalThis, "fetch", async (url, init) =>
    handleRuntime(new Request(url, init), (key, action, input) => {
      assert.equal(key, apiKey);
      return execute(action, input);
    }),
  );
  const client = runtimeClient({ baseURL: "http://127.0.0.1:12345", apiKey, user: "owner" });
  const memory = client.tags.memory;
  await memory.put({ path, value: "private", expectedRevision: 0 });
  assert.equal((await memory.read(path)).value, "private");
  await memory.forget({ path, expectedRevision: 1 });
  const { sessionId, runId } = await memory.recall({
    requestId: "once",
    text: "check",
    paths: [{ path, revision: 2 }],
  });
  assert.equal((await client.runs.get({ sessionId, runId })).state, "succeeded");
});

test("refuses native note carryover, mixed stale references and malformed content before admission", async (t) => {
  const { call, client, calls } = setup(t);
  const input = {
    requestId: "one",
    text: "Read only these",
    paths: [
      { path, revision: 0 },
      { path: other, revision: 0 },
    ],
  };
  await call("put", { path: other, value: "secret", expectedRevision: 0 });
  await assert.rejects(call("recall", input), { status: 409 });
  await assert.rejects(call("put", { path, value: "bad\u0000note", expectedRevision: 0 }), {
    status: 400,
  });
  await assert.rejects(call("put", { path, value: "bad\ud800", expectedRevision: 0 }), {
    status: 400,
  });
  await assert.rejects(call("recall", { ...input, paths: [input.paths[0], input.paths[0]] }), {
    status: 400,
  });
  input.paths[1].revision = 1;
  client.operator.getTag = async ({ tagId }) => ({ tagId, memory: true });
  await assert.rejects(call("recall", input), { status: 403 });
  assert.equal(calls.length, 0);
});
