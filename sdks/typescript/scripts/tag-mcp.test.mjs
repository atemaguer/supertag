import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { createClient } from "supertag-ai";
import { localAttachments } from "./runtime-attachments.mjs";
import { tagMcp } from "./tag-mcp.mjs";

const owner = { tag: "alice", user: "a" },
  origin = "https://provider.test",
  bearer = randomBytes(32).toString("hex");
const input = { user: "a", name: "calendar", bearer, url: origin + "/mcp" };
const attach = "tags/mcp/attach",
  list = "tags/mcp/list",
  detach = "tags/mcp/detach";
function fixture() {
  const key = crypto.subtle.importKey("raw", randomBytes(32), "AES-GCM", false, [
    "encrypt",
    "decrypt",
  ]);
  let raw, mode;
  const calls = [];
  const send = async (url, init) => {
    assert.equal(url, input.url);
    assert.equal(init.headers.authorization, "Bearer " + bearer);
    assert.equal(init.redirect, "manual");
    const { id, method, params } = JSON.parse(init.body);
    calls.push(method);
    if (mode === "redirect") return Response.redirect("https://other.test");
    if (method !== "initialize") assert.equal(init.headers["mcp-session-id"], "test");
    if (method === "notifications/initialized") return new Response(null, { status: 202 });
    if (method === "tools/list" && !params.cursor)
      return new Response(
        "data: " +
          JSON.stringify({
            jsonrpc: "2.0",
            id,
            result: { tools: [{ name: "events" }], nextCursor: "2" },
          }) +
          "\r\n\r\n",
        { headers: { "content-type": "text/event-stream" } },
      );
    const result =
      method === "initialize"
        ? { protocolVersion: "2025-06-18" }
        : method === "tools/list"
          ? { tools: [{ name: "people" }] }
          : { content: [{ text: mode === "echo" ? bearer : "success" }] };
    return Response.json({ jsonrpc: "2.0", id, result }, { headers: { "mcp-session-id": "test" } });
  };
  return {
    send,
    calls,
    setMode: (s) => (mode = s),
    raw: () => Buffer.from(raw),
    open: (scope = "one") =>
      tagMcp({
        scope,
        key: () => key,
        load: () => raw,
        save: (v) => (raw = v),
        origins: [origin],
        send,
      }),
  };
}
function call(handle, name) {
  return new Request("https://runtime.test/_tag_mcp", {
    method: "POST",
    headers: { authorization: "Bearer " + handle, "mcp-session-id": "test" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 5, method: "tools/call", params: { name } }),
  });
}
test("paged JSON/SSE discovery, encrypted recovery, immediate revocation and replacement", async () => {
  const f = fixture(),
    r = f.open();
  assert.deepEqual((await r.handle(attach, input, owner)).tools, ["events", "people"]);
  assert.deepEqual(f.calls, [
    "initialize",
    "notifications/initialized",
    "tools/list",
    "tools/list",
  ]);
  assert(!f.raw().includes(bearer));
  await assert.rejects(f.open("other").mounts());
  const recovered = f.open(),
    [{ handle }] = await recovered.mounts();
  const view = JSON.stringify(await recovered.handle(list, { user: "a" }, owner));
  assert(!view.includes(handle) && !view.includes(bearer));
  await assert.rejects(r.relay(call(handle, "unlisted")), { status: 403 });
  assert.equal((await recovered.relay(call(handle, "events"))).status, 200);
  f.setMode("echo");
  await assert.rejects(r.relay(call(handle, "events")), { status: 502 });
  f.setMode("redirect");
  await assert.rejects(r.handle(attach, input, owner), { status: 502 });
  assert.equal((await r.mounts())[0].handle, handle);
  f.setMode(null);
  await r.handle(attach, { ...input, allowedTools: ["events"] }, owner);
  await assert.rejects(r.relay(call(handle, "events")), { status: 401 });
  const next = (await r.mounts())[0].handle;
  await assert.rejects(r.relay(call(next, "people")), { status: 403 });
  for (let i = 0; i < 2; i++) await r.handle(detach, { user: "a", name: "calendar" }, owner);
  await assert.rejects(r.relay(call(next, "events")), { status: 401 });
  assert.deepEqual(await f.open().mounts(), []);
});
test("rejects foreign identities, unsafe targets and malformed grants before discovery", async () => {
  const f = fixture(),
    r = f.open();
  for (const patch of [
    { user: "b" },
    { tagId: "alice" },
    { name: "x/y" },
    { bearer: "\n" },
    { url: origin + "?" },
    { url: origin + "#x" },
    { url: "https://x@provider.test" },
    { url: "https://127.0.0.1" },
    { url: "https://other.test" },
    { url: "http://provider.test" },
    { allowedTools: ["*"] },
    { allowedTools: [] },
  ]) {
    await assert.rejects(r.handle(attach, { ...input, ...patch }, owner));
  }
  const d = { ...owner, deployment: true };
  await assert.rejects(r.handle(list, { user: "a" }, d), { status: 403 });
  await assert.rejects(r.handle(list, { tagId: "project" }, d), { status: 403 });
  assert.deepEqual(await r.handle(list, { tagId: "alice" }, d), { servers: [] });
  assert.equal(f.calls.length, 0);
});
test("private local restart, grant binding, scoped catalog and file cleanup", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "runtime-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const f = fixture(),
    keyFile = join(dir, "key");
  writeFileSync(keyFile, randomBytes(32), { mode: 0o600 });
  t.mock.method(globalThis, "fetch", f.send);
  const grant = { ...owner, id: "a".repeat(32), projectTag: "project" };
  const config = {
    directory: dir,
    keyFile,
    origins: [origin],
    relay: "http://127.0.0.1:8000/_tag_mcp",
    privateTags: [{ ...owner, grantId: grant.id, permissionSet: "private" }],
  };
  let permissions;
  const start = () =>
    localAttachments(config, {
      operator: { getTag: () => ({ permissionSetIds: ["private"] }) },
      policy: {
        getPermissionSet: () => ({ revision: 2n, setId: "private" }),
        putPermissionSet: (p) => {
          assert.equal(p.expectedRevision, 2n);
          permissions = p.permissionSet.permissions;
        },
      },
    });
  const a = start();
  for (const patch of [
    { projectTag: "alice" },
    { id: "other" },
    { tag: "project" },
    { user: "other" },
  ])
    await assert.rejects(async () => a.invoke({ ...grant, ...patch }, attach, input), {
      status: 403,
    });
  await a.invoke(grant, attach, input);
  const b = start();
  await b.restore();
  const file = join(dir, "alice", "catalog.json"),
    raw = readFileSync(file, "utf8");
  assert(!raw.includes(bearer));
  const [server] = JSON.parse(raw).servers;
  assert.equal(permissions[0].action, server.name + "/*");
  assert.equal(statSync(server.headerFile.Authorization).mode & 0o777, 0o600);
  await b.invoke(grant, detach, { user: "a", name: input.name });
  assert(!existsSync(server.headerFile.Authorization));
  assert.deepEqual(permissions, []);
});
test("SDK selects user or private tag ID without exposing either credential in a URL", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    calls.push([url, JSON.parse(init.body)]);
    return Response.json({});
  });
  const baseURL = "https://runtime.test";
  await createClient({ apiKey: "stapp_test", baseURL, user: "a" }).tags.mcp.attach(input);
  const api = createClient({ apiKey: "stdep_test", baseURL }).forTag("alice").tags.mcp;
  await api.list();
  await api.detach("calendar");
  assert.deepEqual(
    calls.map((c) => c[0]),
    ["attach", "list", "detach"].map((n) => baseURL + "/api/runtime/v1/tags/mcp/" + n),
  );
  assert.deepEqual(
    calls.map((c) => c[1]),
    [input, { tagId: "alice" }, { tagId: "alice", name: "calendar" }],
  );
});
