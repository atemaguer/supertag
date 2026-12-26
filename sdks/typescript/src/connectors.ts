import { createHash } from "node:crypto";

/** Discovery is descriptive. Only an operator's installation grants confer access. */
export type Capability =
  | { kind: "surface"; name: string }
  | { kind: "source"; name: string }
  | { kind: "mcp"; name: string; effect: "read" | "write" };
export type Connector = { id: string; capabilities: readonly Capability[] };
export type Installation = {
  id: string;
  connector: string;
  owner: string;
  resource: string;
  grants: readonly { tag: string; kind: Capability["kind"]; name: string; host: string }[];
};
export type Principal = { owner: string; tag: string; host: string };
export type Observation = {
  resource: string;
  id: string;
  type: string;
  data: Record<string, unknown>;
  /** Set only by an adapter that verified addressing and the external identity. */
  address?: { surface: string; tag: string; thread: string; actor: string; content?: string };
};

function check(value: string) {
  if (typeof value !== "string" || !value.trim() || value.length > 512 || /[\r\n\0]/.test(value))
    throw new Error("Invalid connector field");
}
function digest(parts: string[]) {
  return createHash("sha256").update(JSON.stringify(parts)).digest("hex").slice(0, 40);
}

export function bindConnector(definition: Connector, installation: Installation) {
  const config = structuredClone(installation);
  const capabilities = structuredClone(definition.capabilities);
  for (const field of [config.owner, config.id, config.resource, config.connector]) check(field);
  if (definition.id !== config.connector) throw new Error("Wrong connector");
  const names = new Set<string>();
  for (const c of capabilities) {
    check(c.name);
    const key = JSON.stringify([c.kind, c.name]);
    if (
      names.has(key) ||
      !["surface", "source", "mcp"].includes(c.kind) ||
      (c.kind === "mcp" && !["read", "write"].includes(c.effect))
    )
      throw new Error("Invalid capability");
    names.add(key);
  }
  const assigned = new Set<string>();
  const grants = config.grants.map((g) => {
    check(g.tag);
    check(g.host);
    const capability = capabilities.find((c) => c.kind === g.kind && c.name === g.name);
    if (!capability) throw new Error("Unknown capability");
    const key = JSON.stringify([g.tag, g.kind, g.name]);
    if (assigned.has(key)) throw new Error("Ambiguous placement");
    assigned.add(key);
    return { ...g, capability };
  });
  function allowed(p: Principal, kind: Capability["kind"], name: string) {
    return p.owner !== config.owner
      ? undefined
      : grants.find(
          (g) => g.tag === p.tag && g.host === p.host && g.kind === kind && g.name === name,
        );
  }
  function source(tag: string, type: string) {
    const id = `src-${digest([config.owner, config.connector, config.id, config.resource, tag, type])}`;
    return { source: id, resource: config.resource, type, tag };
  }
  return {
    sources: () => grants.flatMap((g) => (g.kind === "source" ? [source(g.tag, g.name)] : [])),
    tools: (p: Principal) =>
      capabilities.flatMap((c) =>
        c.kind === "mcp" && allowed(p, c.kind, c.name) ? [{ ...c }] : [],
      ),
    tool(p: Principal, name: string) {
      const grant = allowed(p, "mcp", name);
      if (grant?.capability.kind !== "mcp") throw new Error("Tool refused");
      return { ...grant.capability, resource: config.resource, installation: config.id };
    },
    route(p: Principal, event: Observation) {
      if (event.resource !== config.resource) throw new Error("Wrong resource");
      check(event.id);
      check(event.type);
      if (!event.data || typeof event.data !== "object" || Array.isArray(event.data))
        throw new Error("Invalid observation");
      const address = event.address;
      if (address?.tag === p.tag) {
        check(address.actor);
        check(address.thread);
        if (!allowed(p, "surface", address.surface)) throw new Error("Surface refused");
        return {
          kind: "surface" as const,
          id: event.id,
          address: {
            surface: address.surface,
            tag: p.tag,
            thread: address.thread,
            actor: address.actor,
          },
          resource: config.resource,
          data: {
            ...event.data,
            ...(address.content === undefined ? {} : { text: address.content }),
            untrusted: true,
          },
        };
      }
      if (!allowed(p, "source", event.type)) throw new Error("Source refused");
      const { tag: _, ...stream } = source(p.tag, event.type);
      return {
        kind: "source" as const,
        body: { ...stream, id: event.id, data: { ...event.data, untrusted: true } },
      };
    },
  };
}
