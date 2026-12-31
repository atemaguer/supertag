// Portable registry for a single private Tag. Serialize mutations per scope.
// Only the runtime has the vault key. Workers receive independent revocable handles.
const enc = new TextEncoder();
const fail = (status) => {
  throw Object.assign(Error("MCP operation refused"), { status });
};
const id = /^[a-z0-9_-]{1,48}$/;
const tool = /^[A-Za-z0-9_.-]{1,128}$/;
const hex = (b) => Array.from(b, (v) => v.toString(16).padStart(2, "0")).join("");
const random = () => hex(crypto.getRandomValues(new Uint8Array(32)));
const validToken = (s) => typeof s === "string" && /^[A-Za-z0-9._~+/-]{16,4096}={0,2}$/.test(s);
const validTool = (s) => typeof s === "string" && tool.test(s);
export const validUrl = (url, origins) => {
  if (typeof url !== "string" || url.length > 1024 || !URL.canParse(url) || /[?#@\\\s]/.test(url))
    fail(400);
  const u = new URL(url);
  if (
    u.protocol !== "https:" ||
    u.username ||
    u.password ||
    u.port ||
    !u.hostname.includes(".") ||
    /\.\d+$|\.$|\.(internal|local|localhost)$/.test(u.hostname)
  )
    fail(400);
  // Operator-controlled public origins only. Never perform discovery against caller-selected networks.
  if (!Array.isArray(origins) || !origins.includes(u.origin)) fail(403);
  return u.href;
};
const expose = ({ name, url, tools, allowedTools }) => ({
  name,
  url,
  tools,
  ...(allowedTools ? { allowedTools } : {}),
});
async function read(res, id) {
  if (!res.ok || !res.body) fail(502);
  const sse = res.headers.get("content-type")?.startsWith("text/event-stream");
  const reader = res.body.getReader(),
    decoder = new TextDecoder();
  let text = "",
    size = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > 524288) fail(502);
      text += decoder.decode(value, { stream: true });
      if (sse) {
        const frames = text.split(/\r?\n\r?\n/);
        text = frames.pop();
        for (const frame of frames) {
          const data = frame
            .split(/\r?\n/)
            .filter((x) => x.startsWith("data:"))
            .map((x) => x.slice(5).trimStart())
            .join("\n");
          if (data) {
            const m = JSON.parse(data);
            if (m.id === id) return m;
          }
        }
      }
    }
    return JSON.parse(text + decoder.decode());
  } finally {
    void reader.cancel().catch(() => {});
  }
}
async function rpc(send, entry, msg, session, version, signal) {
  const headers = {
    authorization: "Bearer " + entry.bearer,
    "content-type": "application/json",
    accept: "application/json, text/event-stream",
  };
  if (session) headers["mcp-session-id"] = session;
  if (version) headers["mcp-protocol-version"] = version;
  const res = await send(entry.url, {
    method: "POST",
    headers,
    body: JSON.stringify(msg),
    signal,
    redirect: "manual",
    credentials: "omit",
    cache: "no-store",
  });
  if (!res.ok) fail(502);
  if (msg.id === undefined) {
    void res.body?.cancel();
    return {};
  }
  const data = await read(res, msg.id);
  if (data?.id !== msg.id || data.jsonrpc !== "2.0") fail(502);
  return { data, session: res.headers.get("mcp-session-id") };
}
async function discover(send, entry) {
  const signal = AbortSignal.timeout(4600);
  const init = await rpc(
    send,
    entry,
    {
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: "2025-06-18",
        capabilities: {},
        clientInfo: { name: "supertag", version: "0.5.0" },
      },
    },
    null,
    null,
    signal,
  );
  const version = init.data.result?.protocolVersion;
  if (!/^\d{4}-\d{2}-\d{2}$/.test(version)) fail(502);
  const call = (msg) => rpc(send, entry, { jsonrpc: "2.0", ...msg }, init.session, version, signal);
  await call({ method: "notifications/initialized" });
  const names = new Set();
  let cursor;
  for (let page = 0; page < 8; page++) {
    const { data } = await call({
      method: "tools/list",
      id: 2 + page,
      params: cursor ? { cursor } : {},
    });
    if (!Array.isArray(data.result?.tools)) fail(502);
    for (const t of data.result.tools) {
      if (!validTool(t?.name) || names.has(t.name) || names.size >= 128) fail(502);
      names.add(t.name);
    }
    cursor = data.result.nextCursor;
    if (!cursor) {
      if (!names.size || entry.allowedTools?.some((n) => !names.has(n))) fail(422);
      return [...names].filter((n) => !entry.allowedTools || entry.allowedTools.includes(n));
    }
    if (typeof cursor !== "string" || cursor.length > 1024) fail(502);
  }
  fail(502);
}
export const mcpActions = ["tags/mcp/attach", "tags/mcp/detach", "tags/mcp/list"];
export function tagMcp({ scope, key, load, save, origins, send = fetch }) {
  const aad = enc.encode("runtime-tag-mcp/v1/" + scope);
  const decode = async (raw) => {
    if (!raw) return [];
    const bytes = new Uint8Array(raw);
    return JSON.parse(
      new TextDecoder().decode(
        await crypto.subtle.decrypt(
          { name: "AES-GCM", iv: bytes.slice(0, 12), additionalData: aad },
          await key(),
          bytes.slice(12),
        ),
      ),
    );
  };
  const encode = async (entries) => {
    const iv = crypto.getRandomValues(new Uint8Array(12)),
      data = enc.encode(JSON.stringify(entries));
    if (data.length > 94000) fail(413);
    const cipher = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv, additionalData: aad },
      await key(),
      data,
    );
    const bytes = new Uint8Array(12 + cipher.byteLength);
    bytes.set(iv);
    bytes.set(new Uint8Array(cipher), 12);
    await save(bytes.buffer);
  };
  const entries = async () => decode(await load());
  const handle = async (action, input, { tag, user, deployment, legacy = false }) => {
    if (
      !mcpActions.includes(action) ||
      !tag ||
      !input ||
      typeof input !== "object" ||
      Array.isArray(input)
    )
      fail(400);
    const { tagId, user: subject, name, bearer, allowedTools } = input;
    if (deployment && !(legacy && subject !== undefined)) {
      if (subject !== undefined || tagId !== tag) fail(403);
    } else if (tagId !== undefined || subject !== user) fail(403);
    const attach = action === mcpActions[0],
      list = action === mcpActions[2];
    const fields = [
      tagId !== undefined ? "tagId" : "user",
      ...(list ? [] : ["name"]),
      ...(attach ? ["url", "bearer", "allowedTools"] : []),
    ];
    if (
      Object.keys(input).some((k) => !fields.includes(k)) ||
      (!list && (typeof name !== "string" || !id.test(name)))
    )
      fail(400);
    const all = await entries();
    if (list) return { servers: all.map(expose) };
    const others = all.filter((s) => s.name !== name);
    if (!attach) {
      if (others.length !== all.length) await encode(others);
      return { detached: true };
    }
    if (others.length >= 12) fail(409);
    if (
      !validToken(bearer) ||
      (allowedTools !== undefined &&
        (!Array.isArray(allowedTools) ||
          !allowedTools.length ||
          allowedTools.length > 128 ||
          !allowedTools.every(validTool) ||
          new Set(allowedTools).size !== allowedTools.length))
    )
      fail(400);
    const entry = {
      name,
      url: validUrl(input.url, origins),
      bearer,
      allowedTools,
      handle: random(),
    };
    if (name.includes(bearer) || entry.url.includes(bearer)) fail(400);
    entry.tools = await discover(send, entry);
    if (entry.tools.some((x) => x.includes(bearer))) fail(400);
    await encode([...others, entry]);
    return expose(entry);
  };
  const mounts = async () =>
    (await entries()).map(({ handle, allowedTools }) => ({
      handle,
      allowedTools,
      alias: "link-" + handle.slice(0, 20),
    }));
  // Recheck membership on every dispatch so old catalogs lose authority at detach.
  const relay = async (req) => {
    const auth = req.headers.get("authorization");
    if (!/^Bearer [a-f0-9]{64}$/.test(auth ?? "")) fail(401);
    const msg = await req.json();
    const entry = (await entries()).find((e) => auth === "Bearer " + e.handle);
    if (!entry) fail(401);
    validUrl(entry.url, origins);
    if (
      !msg ||
      msg.jsonrpc !== "2.0" ||
      !["initialize", "notifications/initialized", "tools/list", "tools/call", "ping"].includes(
        msg.method,
      )
    )
      fail(403);
    const permits = (n) => validTool(n) && entry.tools.includes(n);
    if (msg.method === "tools/call" && (msg.id == null || !permits(msg.params?.name))) fail(403);
    const { session, data } = await rpc(
      send,
      entry,
      msg,
      req.headers.get("mcp-session-id"),
      req.headers.get("mcp-protocol-version"),
      AbortSignal.timeout(11000),
    );
    if (!data) return new Response(null, { status: 202 });
    if (msg.method === "tools/list" && data.result)
      data.result.tools = data.result.tools.filter((t) => permits(t.name));
    const out = JSON.stringify(data);
    if (out.includes(entry.bearer) || out.includes(entry.handle) || session?.includes(entry.bearer))
      fail(502);
    return new Response(out, {
      headers: {
        "content-type": "application/json",
        "cache-control": "no-store",
        ...(session ? { "mcp-session-id": session } : {}),
      },
    });
  };
  return { handle, relay, mounts };
}
