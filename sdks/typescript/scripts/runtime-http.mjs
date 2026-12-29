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

const [configFile] = process.argv.slice(2);
function load() {
  if (statSync(configFile).mode & 0o077) throw new Error("Runtime config must be private");
  return JSON.parse(readFileSync(configFile, "utf8"));
}
const { gateway, port } = load();
if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Invalid port");
const server = createServer(async (req, res) => {
  try {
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
      const client = createGatewayClient({ url: gateway, token: operatorToken });
      try {
        if (grant.deployment) return await invokeDeployment(client, grant, action, input);
        return await invoke(
          client,
          grant.id,
          {
            ...scopeFor({ ...grant, tag: grant.tag ?? grant.personalTag }),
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
server.listen(port, "127.0.0.1", () => console.log("Runtime listening on loopback", port));
