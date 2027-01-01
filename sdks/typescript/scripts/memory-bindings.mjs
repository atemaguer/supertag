import { createHash } from "node:crypto";
import { RuntimeError } from "supertag-ai/runtime-server";
import { memoryTool } from "./memory-tools.mjs";
import { volumeMemory } from "./volume-memory.mjs";

const hash = (key) => createHash("sha256").update(key).digest("hex");
const deny = () => {
  throw new RuntimeError(403, "Invalid private Volume binding.");
};

// Load new mappings on a clean restart. Revocation is effective on the next request.
export async function openVolumes(settings, load, createClient) {
  const { gateway, operatorToken, grants, memoryVolumes } = settings;
  if (settings.memoryFile || !Array.isArray(memoryVolumes) || !memoryVolumes.length) deny();
  const client = createClient({ url: gateway, token: operatorToken });
  const stores = new Map(),
    keys = new Map();
  for (const mapping of memoryVolumes) {
    const { grantId, toolDigest } = mapping;
    const grant = grants.find((g) => g.id === grantId);
    if (
      !grant ||
      stores.has(grantId) ||
      keys.has(toolDigest) ||
      !/^[a-f0-9]{64}$/.test(toolDigest) ||
      grants.some((g) => g.digest === toolDigest) ||
      memoryVolumes.some(
        (m) => m !== mapping && (m.volumeId === mapping.volumeId || m.root === mapping.root),
      )
    )
      deny();
    const volume = await volumeMemory(client, mapping, grants);
    const scope = volume.bind(grant);
    const active = () => {
      const live = load();
      return (
        JSON.stringify(live.grants) === JSON.stringify(grants) &&
        JSON.stringify(live.memoryVolumes) === JSON.stringify(memoryVolumes)
      );
    };
    stores.set(grantId, { scope, active });
    keys.set(toolDigest, {
      write(id, args) {
        if (!active()) deny();
        return volume.write(grant, id, args, active);
      },
    });
  }
  return {
    bind(grant) {
      const entry = stores.get(grant.id);
      if (!entry) return {};
      if (!entry.active()) deny();
      return entry.scope;
    },
    tool: (req) => memoryTool(req, (key) => keys.get(hash(key))),
  };
}
