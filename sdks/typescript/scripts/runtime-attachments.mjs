import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { reconcileCatalog } from "./tag-catalog.mjs";
import { tagMcp } from "./tag-mcp.mjs";

// Single writer, colocated Worklet. The operator preassigns each dedicated
// PermissionSet and configures a separate catalog directory for that Tag.
export function localAttachments(config, client) {
  const stores = new Map();
  const { directory, keyFile, privateTags, origins, relay } = config;
  mkdirSync(directory, { mode: 0o700, recursive: true });
  if (statSync(directory).mode & 0o077 || statSync(keyFile).mode & 0o077)
    throw Error("Private paths required");
  const endpoint = new URL(relay);
  if (
    !Array.isArray(origins) ||
    !Array.isArray(privateTags) ||
    endpoint.pathname !== "/_tag_mcp" ||
    endpoint.href !== endpoint.origin + "/_tag_mcp" ||
    (endpoint.protocol !== "https:" &&
      !(
        endpoint.protocol === "http:" &&
        ["localhost", "127.0.0.1", "[::1]"].includes(endpoint.hostname)
      ))
  )
    throw Error("Invalid MCP relay");
  const key = crypto.subtle.importKey("raw", readFileSync(keyFile), "AES-GCM", false, [
    "encrypt",
    "decrypt",
  ]);
  for (const { tag, permissionSet, grantId, deployment = false, user } of privateTags) {
    if (
      !/^[a-z][a-z0-9-]{0,62}$/.test(tag) ||
      !permissionSet ||
      !grantId ||
      stores.has(tag) ||
      privateTags.filter((p) => p.permissionSet === permissionSet).length !== 1
    )
      throw Error("Invalid private binding");
    const dir = join(directory, tag),
      file = join(dir, "vault");
    mkdirSync(dir, { mode: 0o700, recursive: true });
    if (statSync(dir).mode & 0o077) throw Error("Private catalog required");
    const registry = tagMcp({
      key: () => key,
      scope: JSON.stringify([grantId, tag]),
      origins,
      load: () => (existsSync(file) ? readFileSync(file) : null),
      save: (bytes) => {
        const tmp = file + "." + randomUUID();
        writeFileSync(tmp, new Uint8Array(bytes), { mode: 0o600, flag: "wx" });
        renameSync(tmp, file);
      },
    });
    const sync = async () => {
      const v = await client.operator.getTag({ tagId: tag });
      if (v.retiredAtMs !== undefined || !v.permissionSetIds.includes(permissionSet))
        throw Error("Missing private policy");
      await reconcileCatalog(
        join(dir, "catalog.json"),
        relay + "/" + tag,
        await registry.mounts(),
        { servers: [], permissions: [] },
        async (permissions) => {
          const current = await client.policy.getPermissionSet({ reference: permissionSet });
          if (
            current.permissions?.length === permissions.length &&
            permissions.every((p, i) => {
              const item = current.permissions[i];
              return (
                item.target === 3 && item.action === p.action && !item.deny && !item.exclude?.length
              );
            })
          )
            return;
          await client.policy.putPermissionSet({
            operationId: randomUUID(),
            expectedRevision: current.revision,
            permissionSet: {
              name: current.name,
              setId: current.setId,
              approvers: current.approvers,
              permissions: permissions.map((p) => ({ ...p, target: 3 })),
            },
          });
        },
      );
    };
    stores.set(tag, { registry, grantId, deployment, user, sync });
  }
  let chain = Promise.resolve();
  return {
    async restore() {
      for (const s of stores.values()) await s.sync();
    },
    async relay(req, tag) {
      try {
        return (await stores.get(tag)?.registry.relay(req)) ?? new Response(null, { status: 404 });
      } catch (e) {
        return new Response(null, { status: [401, 403].includes(e?.status) ? e.status : 502 });
      }
    },
    invoke(grant, action, input) {
      const tag = grant.deployment ? input?.tagId : (grant.tag ?? grant.personalTag);
      const s = stores.get(tag);
      if (
        !s ||
        s.grantId !== grant.id ||
        s.deployment !== !!grant.deployment ||
        (!s.deployment && (!grant.projectTag || grant.projectTag === tag || s.user !== grant.user))
      )
        throw Object.assign(Error(), { status: 403 });
      const execute = async () => {
        const result = await s.registry.handle(action, input, {
          tag,
          user: s.user,
          deployment: s.deployment,
        });
        if (action !== "tags/mcp/list") await s.sync();
        return result;
      };
      const job = chain.then(execute);
      chain = job.catch(() => {});
      return job;
    },
  };
}
