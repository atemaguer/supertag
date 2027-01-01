import { createHash } from "node:crypto";
import { RuntimeError } from "supertag-ai/runtime-server";
import { memoryTool } from "./memory-tools.mjs";
import { scopedMarkdown, volumeMemory } from "./volume-memory.mjs";

const hash = (key) => createHash("sha256").update(key).digest("hex");
const deny = () => {
  throw new RuntimeError(403, "Invalid private Volume binding.");
};

// Load new mappings on a clean restart. Revocation is effective on the next request.
export async function openVolumes(settings, load, createClient, resolveVolume) {
  const { gateway, operatorToken, grants, memoryVolumes } = settings;
  if (settings.memoryFile || !Array.isArray(memoryVolumes) || !memoryVolumes.length) deny();
  const client = createClient({ url: gateway, token: operatorToken });
  const stores = new Map(),
    keys = new Map();
  try {
    for (const mapping of memoryVolumes) {
      const { grantId, toolDigest, volumeId, source, revision } = mapping;
      const grant = grants.find((g) => g.id === grantId);
      if (
        !grant ||
        !volumeId ||
        (source !== undefined &&
          ("root" in mapping || !source || typeof resolveVolume !== "function")) ||
        stores.has(grantId) ||
        keys.has(toolDigest) ||
        !/^[a-f0-9]{64}$/.test(toolDigest) ||
        grants.some((g) => g.digest === toolDigest) ||
        memoryVolumes.some(
          (m) =>
            m !== mapping &&
            (m.volumeId === volumeId ||
              (source === undefined ? m.root === mapping.root : m.source === source)),
        )
      )
        deny();
      const active = () => {
        const live = load();
        return (
          JSON.stringify(live.grants) === JSON.stringify(grants) &&
          JSON.stringify(live.memoryVolumes) === JSON.stringify(memoryVolumes)
        );
      };
      let volume;
      if (source === undefined) {
        volume = await volumeMemory(client, mapping, grants);
      } else {
        const registered = await client.volumes.get({ volumeId });
        if (
          !Number.isSafeInteger(revision) ||
          revision < 1 ||
          registered.volumeId !== volumeId ||
          registered.revision !== BigInt(revision) ||
          registered.source !== source
        )
          deny();
        // Only operator code resolves a registered Volume. No storage credentials
        // or provider options travel through the Runtime API.
        volume = scopedMarkdown(client, grants, await resolveVolume(registered), active);
      }
      const scope = volume.bind(grant);
      stores.set(grantId, { scope, active });
      keys.set(toolDigest, {
        write(id, args) {
          if (!active()) deny();
          return volume.write(grant, id, args, active);
        },
      });
    }
  } catch (error) {
    client.close?.();
    throw error;
  }
  return {
    close: () => client.close(),
    bind(grant) {
      const entry = stores.get(grant.id);
      if (!entry) return {};
      if (!entry.active()) deny();
      return entry.scope;
    },
    tool: (req) => memoryTool(req, (key) => keys.get(hash(key))),
  };
}
