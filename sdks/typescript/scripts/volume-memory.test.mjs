import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { invoke, scopeFor } from "supertag-ai/runtime-server";
import { openVolumes } from "./memory-bindings.mjs";
import { volumeMemory } from "./volume-memory.mjs";

const about = "/memory/ABOUT.md",
  person = "/memory/people/A.md";
const grant = {
  tag: "owner",
  user: "one",
  projectTag: "team",
  id: "a".repeat(32),
  digest: "b".repeat(64),
  memoryPaths: [about, "/memory/people/{id}.md"],
};
const hash = (s) => createHash("sha256").update(s).digest("hex");
const denied = (e) => [400, 403, 404, 409].includes(e.status);
async function setup(t) {
  const root = mkdtempSync(join(realpathSync(tmpdir()), "st-notes-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const runs = new Map(),
    spec = { volumeId: "private", root, revision: 1 };
  const client = {
    volumes: {
      get: async () => ({ volumeId: "private", revision: 1n, source: pathToFileURL(root).href }),
    },
    operator: {
      getTag: async () => ({ tagId: "owner", memory: false }),
      submitRun: async (r) => {
        const run = { ...r, state: 2, runId: "run-" + runs.size };
        runs.set(run.runId, run);
        return run;
      },
      getRun: async ({ runId }) => runs.get(runId),
    },
  };
  const volume = await volumeMemory(client, spec, [grant]);
  const call = (op, body) =>
    invoke(
      client,
      grant.id,
      { ...scopeFor(grant), ...volume.bind(grant) },
      "tags/memory/" + op,
      body,
    );
  return { root, volume, spec, runs, client, call };
}
test("a registered file Volume persists Markdown with case-sensitive IDs, tombstones and CAS", async (t) => {
  const { root, client, volume, spec, call } = await setup(t);
  await assert.rejects(volumeMemory(client, { ...spec, revision: 2 }, [grant]), denied);
  const value = "# Heading\n\n- data";
  await call("put", { path: person, expectedRevision: 0, value });
  const file = readdirSync(root, { recursive: true }).find((p) => p.endsWith("A.md"));
  assert.ok(readFileSync(join(root, file), "utf8").endsWith(value));
  assert.equal((await call("read", { path: person.toLowerCase() })).value, null);
  const fresh = await volumeMemory(client, spec, [grant]);
  const read = () =>
    invoke(client, grant.id, { ...scopeFor(grant), ...fresh.bind(grant) }, "tags/memory/read", {
      path: person,
    });
  assert.equal((await read()).value, value);
  await call("forget", { path: person, expectedRevision: 1 });
  assert.equal((await read()).deleted, true);
  assert(!readFileSync(join(root, file), "utf8").includes(value));
  await assert.rejects(call("put", { path: person, expectedRevision: 1, value }), denied);
  for (const bad of [
    "../x",
    "/memory/people/...md",
    "/memory/people/A",
    "/memory/people/../B.md",
    "/memory/people/A.md/extra",
    "/memory/people/%2f.md",
  ])
    await assert.rejects(call("read", { path: bad }), denied);
  for (const value of ["abc\u202e", "line\r", "a".repeat(2001), "a\x7f"])
    await assert.rejects(call("put", { path: about, expectedRevision: 0, value }), denied);
  assert.throws(() => volume.bind({ ...grant }), denied);
  rmSync(join(root, file));
  symlinkSync("/dev/null", join(root, file));
  await assert.rejects(read(), denied);
});
test("only a running authorized Tag may edit the selected revision once, even on concurrent calls", async (t) => {
  const { runs, call, volume } = await setup(t);
  await call("put", { path: about, value: "hidden-marker-375", expectedRevision: 0 });
  const body = { requestId: "1", text: "edit", paths: [{ path: person, revision: 0 }] };
  await assert.rejects(call("recall", { ...body, writePaths: [about] }), denied);
  const { runId } = await call("recall", { ...body, writePaths: [person] });
  assert(!runs.get(runId).prompt.includes("hidden-marker-375"));
  const edit = { path: person, value: "a" };
  await assert.rejects(volume.write(grant, runId, { ...edit, path: about }), denied);
  await assert.rejects(volume.write(grant, runId, { ...edit, runId }), denied);
  await assert.rejects(volume.write({ ...grant }, runId, edit), denied);
  const both = await Promise.allSettled([
    volume.write(grant, runId, edit),
    volume.write(grant, runId, edit),
  ]);
  assert.equal(both.filter((r) => r.status === "fulfilled").length, 1);
  assert.equal((await call("read", { path: person })).lastWriterRunId, runId);
  await call("recall", { ...body, requestId: "2", paths: [{ path: person, revision: 1 }] });
  await assert.rejects(volume.write(grant, "run-1", edit), denied);
  await call("recall", {
    ...body,
    requestId: "3",
    paths: [{ path: person, revision: 1 }],
    writePaths: [person],
  });
  runs.get("run-2").state = 3;
  await assert.rejects(volume.write(grant, "run-2", edit), denied);
  assert.equal((await call("read", { path: person })).revision, 1);
});
test("tool bearer alone cannot write, grants are revoked on config changes", async (t) => {
  const { spec, client } = await setup(t);
  const key = "x".repeat(64);
  const settings = {
    grants: [grant],
    memoryVolumes: [{ ...spec, grantId: grant.id, toolDigest: hash(key) }],
  };
  const live = structuredClone(settings);
  const api = await openVolumes(
    settings,
    () => live,
    () => client,
  );
  const request = (token, id) =>
    api.tool(
      new Request("http://localhost/_memory_tool", {
        method: "POST",
        headers: {
          "content-type": "application/json",
          authorization: "Bearer " + token,
          ...(id && { "x-supertag-run-id": id }),
        },
        body: JSON.stringify({
          id: 1,
          jsonrpc: "2.0",
          method: "tools/call",
          params: { name: "write_memory", arguments: { path: about, value: "secret" } },
        }),
      }),
    );
  assert.equal((await request("y".repeat(64))).status, 401);
  assert.equal((await request(key)).status, 403);
  const run = await invoke(
    client,
    grant.id,
    { ...scopeFor(grant), ...api.bind(grant) },
    "tags/memory/recall",
    { requestId: "abc", text: "edit", paths: [{ path: about, revision: 0 }], writePaths: [about] },
  );
  live.grants = [];
  const r = await (await request(key, run.runId)).json();
  assert(r.result.isError);
  assert(!JSON.stringify(r).includes("secret"));
});
test("revocation during a running-state lookup closes the write window", async (t) => {
  const { client, call, volume } = await setup(t);
  const { runId } = await call("recall", {
    requestId: "race",
    text: "edit",
    paths: [{ path: about, revision: 0 }],
    writePaths: [about],
  });
  let active = true;
  const get = client.operator.getRun;
  client.operator.getRun = async (input) => {
    active = false;
    return get(input);
  };
  await assert.rejects(
    volume.write(grant, runId, { path: about, value: "refused" }, () => active),
    denied,
  );
  assert.equal((await call("read", { path: about })).revision, 0);
});

test("verifyWrite checks the current path, writer and revision without replaying a Run", async (t) => {
  const { runtimeClient } = await import("supertag-ai");
  const { memory } = runtimeClient({ apiKey: "stapp_fixture", baseURL: "http://localhost" }).tags;
  const before = { path: about, revision: 1 };
  const saved = {
    path: about,
    revision: 2,
    deleted: false,
    value: "updated",
    lastWriterRunId: "our-run",
  };
  let row = saved;
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "http://localhost/api/runtime/v1/tags/memory/read");
    assert.deepEqual(JSON.parse(init.body), { path: about });
    return Response.json(row);
  });
  assert.deepEqual(await memory.verifyWrite("our-run", before), saved);
  for (const patch of [
    { revision: 1 },
    { revision: 3 },
    { lastWriterRunId: "another-run" },
    { path: person },
    { deleted: true, value: null },
    { lastWriterRunId: null },
  ]) {
    row = { ...saved, ...patch };
    await assert.rejects(memory.verifyWrite("our-run", before), (e) => e.status === 409);
  }
});

test("remote Volumes are pinned, scoped to active Runs and never fall back to disk", async (t) => {
  const { client } = await setup(t);
  const source = "s3://demo-private/memory/v1/one",
    key = "m".repeat(48);
  const pin = { volumeId: "remote", revision: 1n, source };
  const settings = {
    grants: [grant],
    memoryVolumes: [
      { grantId: grant.id, source, volumeId: "remote", revision: 1, toolDigest: hash(key) },
    ],
  };
  let live = settings,
    writes = 0,
    opens = 0,
    row;
  client.volumes.get = async () => pin;
  const remote = {
    async snapshot(_, paths) {
      return paths.map(
        (path) => row ?? { path, revision: 0, value: null, deleted: false, lastWriterRunId: null },
      );
    },
    async change(_, path, expected, value, lastWriterRunId = null, canCommit) {
      await Promise.resolve();
      if (!canCommit() || expected !== (row?.revision ?? 0)) return;
      writes++;
      row = {
        path,
        revision: expected + 1,
        value,
        deleted: value === null,
        lastWriterRunId,
      };
      return row;
    },
  };
  const resolve = async (volume) => {
    assert.deepEqual(volume, pin);
    opens++;
    return remote;
  };
  const open = (config, resolve) =>
    openVolumes(
      config,
      () => live,
      () => client,
      resolve,
    );
  await assert.rejects(open(settings), denied);
  for (const override of [
    { source: source + "-wrong" },
    { volumeId: "wrong" },
    { revision: 2 },
    { root: "/tmp" },
  ]) {
    await assert.rejects(
      open(
        { ...settings, memoryVolumes: [{ ...settings.memoryVolumes[0], ...override }] },
        resolve,
      ),
      denied,
    );
  }
  assert.equal(opens, 0);
  const binding = await open(settings, resolve);
  const scope = { ...scopeFor(grant), ...binding.bind(grant) };
  const call = (action, body) => invoke(client, grant.id, scope, "tags/memory/" + action, body);
  await assert.rejects(call("read", { path: person, user: "other" }), denied);
  const { runId } = await call("recall", {
    requestId: "remote",
    paths: [{ path: person, revision: 0 }],
    writePaths: [person],
    text: "edit",
  });
  const write = async (run, path = person) => {
    const resp = await binding.tool(
      new Request("http://localhost/_memory_tool", {
        method: "POST",
        headers: {
          authorization: "Bearer " + key,
          "x-supertag-run-id": run,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          method: "tools/call",
          params: { name: "write_memory", arguments: { path, value: "private" } },
        }),
      }),
    );
    return (await resp.json()).result;
  };
  assert((await write("other")).isError);
  assert((await write(runId, about)).isError);
  const race = await Promise.all([write(runId), write(runId)]);
  assert.equal(race.filter((v) => !v.isError).length, 1);
  assert.equal(writes, 1);
  assert.equal((await call("read", { path: person })).lastWriterRunId, runId);
  live = { ...settings, grants: [] };
  assert((await write(runId)).isError);
  await assert.rejects(call("read", { path: person }), denied);
  assert.equal(writes, 1);
});

test("failed asynchronous Volume writes cannot produce a positive tool receipt", async (t) => {
  const { client } = await setup(t);
  const { scopedMarkdown } = await import("./volume-memory.mjs");
  const store = {
    snapshot: async () => [],
    change: async () => {
      throw Error("provider unavailable");
    },
  };
  const api = scopedMarkdown(client, [grant], store);
  const run = { runId: "r", tagId: grant.tag, state: 2, sessionId: "s" };
  client.operator.getRun = async () => run;
  api.bind(grant).memory.allowWrites(run, "owner", [{ path: person, revision: 0 }]);
  const write = () => api.write(grant, run.runId, { path: person, value: "private" });
  await assert.rejects(write());
  store.change = async () => ({
    path: person,
    value: "private",
    deleted: false,
    revision: 1,
    lastWriterRunId: "wrong",
  });
  await assert.rejects(write(), denied);
});

test("a provider cannot add credential metadata to a public record", async () => {
  const { scopedMarkdown } = await import("./volume-memory.mjs");
  const note = {
    path: person,
    revision: 1,
    deleted: false,
    value: "private",
    lastWriterRunId: null,
  };
  const store = {
    snapshot: async () => [{ ...note, hidden: "secret" }],
    change: async () => ({ ...note, hidden: "secret" }),
  };
  const { memory } = scopedMarkdown({}, [grant], store).bind(grant);
  assert.deepEqual(await memory.snapshot("owner", [person]), [note]);
  assert.deepEqual(await memory.change("owner", person, 0, "private"), note);
  store.snapshot = async () => [{ ...note, lastWriterRunId: { hidden: "secret" } }];
  await assert.rejects(memory.snapshot("owner", [person]), denied);
});
