import { describe, expect, it, vi } from "vitest";
import { procInventory } from "./src/process-inventory.js";

const proc = vi.hoisted(() => ({ started: 100, reads: 0 }));
vi.mock("node:fs/promises", async (original) => ({
  ...(await original<typeof import("node:fs/promises")>()),
  readdir: async () => ["10", "11"],
  readFile: async (path: string) => {
    const pid = Number(path.split("/")[2]);
    if (path.endsWith("/stat")) {
      // PID 11 changes parent on every read, as a process reparenting or calling setsid does.
      const parent = pid === 11 ? 2 + proc.reads++ : 1;
      const started = pid === 11 ? proc.started : 50;
      return `${pid} (worker) S ${[parent, ...Array(17).fill(0), started].join(" ")}`;
    }
    if (path.endsWith("/environ")) return "PATH=/bin\0";
    throw new Error(`Unexpected read: ${path}`);
  },
}));

describe("a PID whose identity keeps changing during a scan", () => {
  it.each([
    { started: 100, since: "100", uncertain: [11] },
    { started: 100, since: undefined, uncertain: [11] },
    // It started before the bound, so it cannot belong to what started after it.
    { started: 99, since: "100", uncertain: [] },
  ])("started $started with since $since is uncertain: $uncertain", async (row) => {
    Object.assign(proc, { started: row.started, reads: 0 });
    const snapshot = await procInventory({ root: "/fake-proc", selfPid: 10, uid: 1000 }).snapshot({
      marker: "m",
      ...(row.since === undefined ? {} : { since: row.since }),
    });
    expect(snapshot.entries.map((entry) => entry.pid)).toEqual([10]);
    expect([...snapshot.uncertain]).toEqual(row.uncertain);
  });
});
