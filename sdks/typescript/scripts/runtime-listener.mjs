// Loopback HTTP adapter. Place behind authenticated TLS ingress for remote use.

import { createHash } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { Readable } from "node:stream";
import { createGatewayClient } from "supertag-ai/gateway-client";
import {
  handleRuntime,
  invoke,
  invokeDeployment,
  RuntimeError,
  scopeFor,
} from "supertag-ai/runtime-server";

import { localAttachments } from "./runtime-attachments.mjs";

export async function startRuntime(
  configFile,
  { resolveVolume, createClient = createGatewayClient } = {},
) {
  function load() {
    if (statSync(configFile).mode & 0o077) throw new Error("Runtime config must be private");
    return JSON.parse(readFileSync(configFile, "utf8"));
  }
  const settings = load();
  const { gateway, port } = settings;
  if (
    resolveVolume &&
    (!Array.isArray(settings.memoryVolumes) ||
      !settings.memoryVolumes.length ||
      settings.memoryFile ||
      settings.memoryVolumes.some((mapping) => !mapping.source || "root" in mapping))
  )
    throw Error("An explicit provider requires pinned Volumes.");
  const memory = settings.memoryFile
    ? (await import("./runtime-memory.mjs")).localMemory(settings.memoryFile)
    : null;

  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Invalid port");
  if (settings.mcp) {
    for (const { tag, grantId, deployment = false, user } of settings.mcp.privateTags) {
      const g = settings.grants.find((g) => g.id === grantId);
      if (
        !g ||
        !!g.deployment !== deployment ||
        (!deployment && ((g.tag ?? g.personalTag) !== tag || g.user !== user || !g.projectTag)) ||
        settings.grants.some(
          (other) =>
            other.projectTag === tag || (other !== g && (other.tag ?? other.personalTag) === tag),
        )
      )
        throw Error("MCP requires an exclusive private Tag");
    }
  }
  const attachments = settings.mcp
    ? localAttachments(settings.mcp, createClient({ url: gateway, token: settings.operatorToken }))
    : null;
  await attachments?.restore();
  const volumes = settings.memoryVolumes
    ? await (await import("./memory-bindings.mjs")).openVolumes(
        settings,
        load,
        createClient,
        resolveVolume,
      )
    : undefined;
  const server = createServer(async (req, res) => {
    try {
      if (volumes && req.method === "POST" && req.url === "/_memory_tool") {
        const r = await volumes.tool(
          new Request("http://127.0.0.1/_memory_tool", {
            method: "POST",
            headers: req.headers,
            body: Readable.toWeb(req),
            duplex: "half",
          }),
        );
        res.writeHead(r.status, Object.fromEntries(r.headers));
        res.end(Buffer.from(await r.arrayBuffer()));
        return;
      }
      if (attachments && req.method === "POST" && req.url.startsWith("/_tag_mcp/")) {
        const r = await attachments.relay(
          new Request("http://127.0.0.1" + req.url, {
            method: "POST",
            headers: req.headers,
            body: Readable.toWeb(req),
            duplex: "half",
          }),
          req.url.slice("/_tag_mcp/".length),
        );
        res.writeHead(r.status, Object.fromEntries(r.headers));
        res.end(Buffer.from(await r.arrayBuffer()));
        return;
      }
      if (req.method !== "POST" || !req.url.startsWith("/api/runtime/v1/")) {
        res.writeHead(404).end();
        return;
      }
      const abort = new AbortController();
      res.on("close", () => abort.abort());
      const request = new Request("http://127.0.0.1" + req.url, {
        method: "POST",
        headers: req.headers,
        body: Readable.toWeb(req),
        duplex: "half",
        signal: abort.signal,
      });
      const response = await handleRuntime(request, async (key, action, input) => {
        const { grants, operatorToken } = load();
        const digest = createHash("sha256").update(key).digest("hex");
        const grant = grants.find((g) => g.digest === digest);
        if (!grant || (grant.deployment === true) !== key.startsWith("stdep_"))
          throw new RuntimeError(401, "Invalid app key.");
        if (!/^[a-f0-9]{12,64}$/.test(grant.id)) throw new RuntimeError(503, "Invalid grant.");
        if (action.startsWith("tags/mcp/")) {
          if (!attachments) throw new RuntimeError(403, "Tag attachments disabled.");
          try {
            return await attachments.invoke(grant, action, input);
          } catch (error) {
            throw new RuntimeError(
              [400, 403, 409, 413, 422].includes(error?.status) ? error.status : 502,
              "MCP operation refused.",
            );
          }
        }
        const client = createClient({ url: gateway, token: operatorToken });
        try {
          if (grant.deployment) return await invokeDeployment(client, grant, action, input);
          return await invoke(
            client,
            grant.id,
            {
              ...scopeFor({ ...grant, tag: grant.tag ?? grant.personalTag }),
              ...memory?.bind(grant, grants),
              ...volumes?.bind(grant, grants),
              projectFileRead: grant.projectFileRead === true,
            },
            action,
            input,
          );
        } finally {
          client.close();
        }
      });
      res.writeHead(response.status, Object.fromEntries(response.headers));
      if (!response.body) {
        res.end();
        return;
      }
      const stream = Readable.fromWeb(response.body);
      res.on("close", () => stream.destroy());
      stream.on("error", () => res.destroy()).pipe(res);
    } catch {
      if (!res.headersSent) res.writeHead(503);
      res.end();
    }
  });
  server.once("close", () => volumes?.close());
  return server.listen(port, "127.0.0.1", () => console.log("Runtime listening on loopback", port));
}
