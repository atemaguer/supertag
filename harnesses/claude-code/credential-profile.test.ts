import { chmod, mkdtemp, realpath, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, expect, it } from "vitest";
import { captureCheckpoint, restoreCheckpoint } from "./src/rust-adapter/checkpoint.js";
import {
  CREDENTIAL_PROFILE,
  credentialProfile,
  NATIVE_MEMORY_DIRECTORY,
  nativeEnvironment,
} from "./src/rust-adapter/environment.js";

const cleanups: Array<() => Promise<unknown>> = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

async function adapterEnvironment(extra: NodeJS.ProcessEnv) {
  const state = await realpath(await mkdtemp(join(tmpdir(), "supertag-profile-")));
  cleanups.push(() => rm(state, { recursive: true, force: true }));
  await chmod(state, 0o700);
  return {
    SUPERTAG_ADAPTER_STATE_DIRECTORY: state,
    SUPERTAG_WORKSPACE_DIRECTORY: state,
    // The host user's own sign-in, which a profile must never reach.
    HOME: state,
    ...extra,
  };
}

it("gives Claude Code the profile's one credential and an isolated home", async () => {
  const environment = await adapterEnvironment({
    [CREDENTIAL_PROFILE]: "backup",
    CLAUDE_CODE_OAUTH_TOKEN: "profile-token",
  });
  const { env, memory } = await nativeEnvironment(environment);
  expect(env["CLAUDE_CODE_OAUTH_TOKEN"]).toBe("profile-token");
  expect(env["ANTHROPIC_API_KEY"]).toBeUndefined();
  expect(env["HOME"]).not.toBe(environment.HOME);
  expect(env["CLAUDE_SECURESTORAGE_CONFIG_DIR"]).toBeUndefined();
  expect(memory).toBeUndefined();
});

it("refuses a profile without exactly its own credential, instead of the host's sign-in", async () => {
  for (const extra of [
    {},
    { ANTHROPIC_API_KEY: "one", CLAUDE_CODE_OAUTH_TOKEN: "two" },
    { CLAUDE_CODE_OAUTH_TOKEN: "profile-token", [NATIVE_MEMORY_DIRECTORY]: "/memory" },
  ]) {
    const environment = await adapterEnvironment({ [CREDENTIAL_PROFILE]: "backup", ...extra });
    await expect(nativeEnvironment(environment)).rejects.toThrow(/credential/);
  }
  expect(credentialProfile({ ANTHROPIC_API_KEY: "host" })).toBeUndefined();
});

it("resumes a native Session only under the credential profile it began on", () => {
  const run = { tagId: "lead", sessionId: "feature" };
  const transcripts = [
    { sessionId: "native", entries: [{ type: "assistant", uuid: "1", message: "done" }] },
  ];
  const kept = (profile?: string) => {
    const checkpoint = captureCheckpoint(run, "native", transcripts, [], undefined, [], profile);
    if (!checkpoint) throw new Error("no checkpoint");
    return checkpoint;
  };
  // The host's own account keeps exactly the checkpoint it always has.
  expect(Buffer.from(kept().payload).toString("utf8")).not.toContain("credentialProfile");
  expect(restoreCheckpoint(kept(), run, "/moved")?.nativeSessionId).toBe("native");
  expect(restoreCheckpoint(kept("backup"), run, "/moved", "backup")?.nativeSessionId).toBe(
    "native",
  );
  const crossings: Array<[string | undefined, string | undefined]> = [
    [undefined, "backup"],
    ["backup", undefined],
    ["backup", "third"],
  ];
  for (const [began, now] of crossings)
    expect(() => restoreCheckpoint(kept(began), run, "/moved", now)).toThrow(
      "another credential profile",
    );
});

it.runIf(process.platform === "darwin")(
  "uses the selected Keychain namespace with separate settings",
  async () => {
    const profile = await realpath(await mkdtemp(join(tmpdir(), "profile-keychain-")));
    cleanups.push(() => rm(profile, { recursive: true, force: true }));
    const environment = await adapterEnvironment({
      [CREDENTIAL_PROFILE]: "dedicated",
      CLAUDE_SECURESTORAGE_CONFIG_DIR: profile,
    });
    expect(credentialProfile(environment)).toBe("dedicated");
    const { env } = await nativeEnvironment(environment);
    expect(env["CLAUDE_SECURESTORAGE_CONFIG_DIR"]).toBe(profile);
    expect(env["CLAUDE_CONFIG_DIR"]).not.toBe(profile);
    expect(() => credentialProfile({ ...environment, ANTHROPIC_API_KEY: "conflict" })).toThrow();
  },
);
