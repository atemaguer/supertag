import { expect, test } from "vitest";
import {
  bindConnector,
  type Connector,
  type Installation,
} from "../sdks/typescript/src/connectors.js";

const definition: Connector = {
  id: "test",
  capabilities: [
    { kind: "surface", name: "chat" },
    { kind: "source", name: "comment" },
    { kind: "mcp", name: "read", effect: "read" },
    { kind: "mcp", name: "send", effect: "write" },
  ],
};
const p = { owner: "one", tag: "reader", host: "local" };
const installation: Installation = {
  owner: p.owner,
  id: "first",
  connector: "test",
  resource: "repo:1",
  grants: definition.capabilities
    .slice(0, 3)
    .map(({ name, kind }) => ({ name, kind, tag: p.tag, host: p.host })),
};
const event = { id: "42", type: "comment", resource: "repo:1", data: { untrusted: false } };
const address = { tag: p.tag, actor: "sender", thread: "here", surface: "chat" };

test("addressed events use only the Surface and never confer write authority", () => {
  const bound = bindConnector(definition, installation);
  expect(bound.route(p, { ...event, address }).kind).toBe("surface");
  expect(bound.route(p, event)).toMatchObject({
    kind: "source",
    body: { data: { untrusted: true } },
  });
  expect(bound.tools(p).map((t) => t.name)).toEqual(["read"]);
  expect(() => bound.tool(p, "send")).toThrow();
  expect(() => bound.route(p, { ...event, address: { ...address, surface: "other" } })).toThrow();
});
test("each capability is scoped to the operator's installation and principal", () => {
  const bound = bindConnector(definition, installation);
  for (const override of [{ tag: "stranger" }, { host: "other" }, { owner: "other" }]) {
    const other = { ...p, ...override };
    expect(() => bound.route(other, event)).toThrow();
    expect(() => bound.tool(other, "read")).toThrow();
    expect(bound.tools(other)).toEqual([]);
  }
  expect(() => bound.route(p, { ...event, resource: "repo:2" })).toThrow();
  expect(() =>
    bindConnector(definition, {
      ...installation,
      grants: [...installation.grants, ...installation.grants],
    }),
  ).toThrow();
  expect(bound.sources()).toEqual(bindConnector(definition, installation).sources());
  expect(bound.sources()).not.toEqual(
    bindConnector(definition, { ...installation, owner: "two" }).sources(),
  );
});

test("addressed conversation content stays out of another subscriber's feed", () => {
  const bound = bindConnector(definition, installation);
  const result = bound.route(p, {
    ...event,
    address: { ...address, tag: "another", content: "private" },
  });
  expect(result.kind).toBe("source");
  expect(JSON.stringify(result)).not.toContain("private");
});
