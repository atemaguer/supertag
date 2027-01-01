// Stateless JSON Streamable HTTP, behind an authenticated Worklet-only binding.
// The owner chooses a distinct credential per Tag and enables includeRunId.
export async function memoryTool(req, authenticate) {
  const response = (status, body) =>
    new Response(body && JSON.stringify(body), {
      status,
      headers: { "cache-control": "no-store", "content-type": "application/json" },
    });
  const url = new URL(req.url);
  if (
    req.method !== "POST" ||
    url.search ||
    req.headers.has("origin") ||
    req.headers.get("content-type")?.split(";")[0] !== "application/json"
  )
    return response(400);
  const key = /^Bearer ([a-zA-Z0-9_-]{32,256})$/.exec(req.headers.get("authorization") || "")?.[1];
  const binding = key && (await authenticate(key));
  if (!binding) return response(401);
  const data = await req.json().catch(() => null);
  if (data?.jsonrpc !== "2.0" || Array.isArray(data)) return response(400);
  const { method, id, params } = data;
  if (id === undefined && method === "notifications/initialized") return response(202);
  if (!Number.isSafeInteger(id) && typeof id !== "string") return response(400);
  const result = (value) => response(200, { id, jsonrpc: "2.0", result: value });
  if (method === "initialize")
    return result({
      protocolVersion: ["2025-11-25", "2025-06-18", "2025-03-26"].includes(params?.protocolVersion)
        ? params.protocolVersion
        : "2025-06-18",
      serverInfo: { name: "private-memory", version: "1.0.0" },
      capabilities: { tools: {} },
    });
  if (method === "ping") return result({});
  if (method === "tools/list")
    return result({
      tools: [
        {
          name: "write_memory",
          description:
            "Save a complete Markdown note at an explicitly writable memory path for this Run.",
          inputSchema: {
            type: "object",
            additionalProperties: false,
            required: ["path", "value"],
            properties: {
              path: { type: "string", maxLength: 512 },
              value: { type: "string", minLength: 1, maxLength: 2000 },
            },
          },
        },
      ],
    });
  if (method !== "tools/call" || params?.name !== "write_memory")
    return response(200, {
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: "Unknown method" },
    });
  const runId = req.headers.get("x-supertag-run-id");
  if (!runId) return response(403);
  try {
    const receipt = await binding.write(runId, params.arguments);
    return result({ content: [{ type: "text", text: JSON.stringify(receipt) }] });
  } catch {
    return result({
      isError: true,
      content: [{ type: "text", text: "Write refused. Do not claim the change was saved." }],
    });
  }
}
