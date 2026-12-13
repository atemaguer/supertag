import { chmod, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  genericRecorder,
  MASCC_VARIABLES,
  masccFromEnvironment,
  masccSession,
  observedExecutor,
} from "@supertag/worker-sdk/internal/rust-harness";
import { afterEach, expect, it, vi } from "vitest";

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  vi.unstubAllEnvs();
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

it("runs mascc with the Worker Host's home, though the Worker starts Cursor's adapter with none", async () => {
  const directory = await realpath(await mkdtemp(join(tmpdir(), "supertag-cursor-mascc-")));
  cleanups.push(() => rm(directory, { recursive: true, force: true }));
  const [executable, log, home] = ["mascc", "log", "operator-home"].map((name) =>
    join(directory, name),
  ) as [string, string, string];
  // Like mascc, the stand-in keeps its state under the operator's home: run with any other
  // home, or none, it knows no repository and refuses.
  await writeFile(
    executable,
    `#!/bin/sh
[ "$HOME" = '${home}' ] || { echo "MASCC_REPO=$MASCC_REPO is not a repository where mascc is set up" >&2; exit 1; }
printf '%s\\n' "$(cat)" >> '${log}'
printf '%s' '{"warnings": [], "context": "[mascc] held for this Session"}'
`,
  );
  await chmod(executable, 0o755);
  // What the Worker starts Cursor's adapter with: `PATH`, `TMPDIR` and `LANG` of its own, no
  // home, and what names the attachment, with its host's own home and `PATH` for mascc.
  vi.stubEnv("HOME", undefined);
  for (const [name, value] of Object.entries({
    [MASCC_VARIABLES.executable]: executable,
    [MASCC_VARIABLES.repository]: directory,
    [MASCC_VARIABLES.workspace]: "ws-0123456789abcdef",
    [MASCC_VARIABLES.agent]: "builder",
    [MASCC_VARIABLES.task]: "builder/work/abc",
    [MASCC_VARIABLES.home]: home,
    [MASCC_VARIABLES.path]: process.env["PATH"] ?? "/usr/bin:/bin",
  }))
    vi.stubEnv(name, value);
  expect(process.env["HOME"]).toBeUndefined();

  // As the adapter reports a turn: its start, then each workspace tool call around its run.
  const mascc = masccFromEnvironment(process.env);
  if (!mascc) throw new Error("the checkout is attached");
  const lines: string[] = [];
  const recorder = genericRecorder(mascc, "Cursor", {}, (line) => void lines.push(line));
  const reported = { session: masccSession(mascc), cwd: directory };
  expect(await recorder.event({ event: "start", ...reported })).toBe(
    "[mascc] held for this Session",
  );
  const observed = observedExecutor(
    { call: async () => ({ text: "read it", isError: false }) },
    recorder,
    reported,
  );
  await observed.call("read", { file_path: "src/a.rs" }, AbortSignal.timeout(10_000));
  recorder.finish();
  // Every call reached mascc and none failed.
  expect(lines).toHaveLength(1);
  expect(lines[0]).toMatch(/^mascc hooks: calls=3 failed=0 /);
  expect(
    (await readFile(log, "utf8"))
      .trim()
      .split("\n")
      .map((line) => (JSON.parse(line) as { event: string }).event),
  ).toEqual(["start", "pre", "post"]);
});
