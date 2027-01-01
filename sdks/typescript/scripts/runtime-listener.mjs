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
  { resolveVolume, createOnboarding, createClient = createGatewayClient } = {},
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
  // Operator-installed only. Pin the entire installation across asynchronous
  // callbacks, including the Volume mapping and the owner namespace.
  let onboarding;
  if (createOnboarding) {
    const active = () => JSON.stringify(load()) === JSON.stringify(settings);
    function privateClient({ installation, tag, owner, digest, sources }) {
      const grant = settings.grants.find((g) => g.id === installation);
      if (
        !volumes ||
        !grant ||
        grant.deployment ||
        !grant.projectTag ||
        grant.tag !== tag ||
        grant.user !== owner ||
        !/^[a-f0-9]{12,64}$/.test(installation) ||
        settings.grants.some((g) => g.digest === digest) ||
        settings.mcp?.privateTags.some((g) => g.tag === tag) ||
        !sources.every((s) => grant.memoryPaths?.includes(s.path))
      ) {
        throw Error("Invalid onboarding installation");
      }
      const call = async (action, input) => {
        if (!active()) throw new RuntimeError(403, "Installation changed.");
        const client = createClient({ url: gateway, token: settings.operatorToken });
        try {
          if (action === "tags/memory/recall") {
            const info = await client.operator.getTag({ tagId: tag });
            if (
              info.memory !== false ||
              info.tagId !== tag ||
              info.volume ||
              info.workspace?.workspaceId ||
              !info.allowedActions?.every((x) => x === "files:read") ||
              !active()
            )
              throw new RuntimeError(403, "Learning requires an isolated read-only Tag.");
          }
          return await invoke(
            client,
            installation,
            { ...scopeFor(grant), ...volumes.bind(grant, settings.grants) },
            action,
            input,
          );
        } finally {
          client.close();
        }
      };
      return {
        tags: {
          memory: {
            read: (path) => call("tags/memory/read", { path }),
            put: (input) => call("tags/memory/put", input),
            forget: (input) => call("tags/memory/forget", input),
            recall: ({ paths, requestId, text }) =>
              call("tags/memory/recall", { paths, requestId, text }),
          },
        },
        runs: { get: (input) => call("runs/get", input) },
      };
    }
    try {
      onboarding = await createOnboarding({ privateClient, active });
    } catch (e) {
      volumes?.close();
      throw e;
    }
  }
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
        if (action.startsWith("tags/onboarding/")) {
          if (!onboarding || !key.startsWith("stapp_"))
            throw new RuntimeError(403, "Onboarding unavailable.");
          try {
            return await onboarding.invoke(
              createHash("sha256").update(key).digest("hex"),
              action.slice("tags/onboarding/".length),
              input,
            );
          } catch (error) {
            throw new RuntimeError(
              [400, 401, 403, 404, 409, 422, 429, 503].includes(error?.status) ? error.status : 502,
              "Onboarding request refused.",
            );
          }
        }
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
  server.once("close", async () => {
    await onboarding?.close();
    volumes?.close();
  });
  return server.listen(port, "127.0.0.1", () => console.log("Runtime listening on loopback", port));
}
