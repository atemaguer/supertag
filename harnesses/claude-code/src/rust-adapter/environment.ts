import { constants } from "node:fs";
import { lstat, mkdir, open, realpath } from "node:fs/promises";
import { userInfo } from "node:os";
import { dirname, isAbsolute, join, relative } from "node:path";

export const CREDENTIAL_KEYS = [
  "ANTHROPIC_API_KEY",
  "ANTHROPIC_AUTH_TOKEN",
  "CLAUDE_CODE_OAUTH_TOKEN",
] as const;

/** Names the credential profile the Attempt runs under, when its Session is bound to one. */
export const CREDENTIAL_PROFILE = "SUPERTAG_CREDENTIAL_PROFILE";

/**
 * The Attempt's credential profile, if any. The Worker gives such an Attempt the profile's one
 * credential and none of the host's; without it, Claude Code would find the host user's own sign-in
 * (the Keychain, or `~/.claude`), so the Attempt is refused instead.
 */
export function credentialProfile(environment: NodeJS.ProcessEnv): string | undefined {
  const profile = environment[CREDENTIAL_PROFILE];
  if (!profile) return undefined;
  const keychain =
    process.platform === "darwin" && !!environment["CLAUDE_SECURESTORAGE_CONFIG_DIR"];
  if (CREDENTIAL_KEYS.filter((key) => environment[key]).length + Number(keychain) !== 1)
    throw new Error("The Attempt's credential profile came without its one credential");
  // The Tag's native memory is another account's native state.
  if (environment[NATIVE_MEMORY_DIRECTORY])
    throw new Error("An Attempt under a credential profile uses no native memory");
  return profile;
}

async function ownedDirectory(path: string): Promise<string> {
  if (!isAbsolute(path)) throw new Error("Adapter directories must be absolute");
  const stat = await lstat(path);
  if (
    !stat.isDirectory() ||
    stat.isSymbolicLink() ||
    (stat.mode & 0o022) !== 0 ||
    (process.getuid && stat.uid !== process.getuid())
  )
    throw new Error("Adapter directory is not privately owned");
  return realpath(path);
}

/** The Worker Host's provider proxy, which holds the real credential; Claude Code gets it as
 * `ANTHROPIC_BASE_URL`. An `ANTHROPIC_BASE_URL` of the adapter's own is never passed on. */
export const PROVIDER_PROXY_URL = "SUPERTAG_PROVIDER_BASE_URL";

/** The Worker Host's copy of the Tag's native memory for this Attempt. */
export const NATIVE_MEMORY_DIRECTORY = "SUPERTAG_NATIVE_MEMORY_DIRECTORY";

/** Copy only provider credentials, never user settings, plugins, hooks, or service credentials. */
export async function nativeEnvironment(environment: NodeJS.ProcessEnv, declaredOutput?: string) {
  credentialProfile(environment);
  const state = await ownedDirectory(environment["SUPERTAG_ADAPTER_STATE_DIRECTORY"] ?? "");
  const cwd = await realpath(environment["SUPERTAG_WORKSPACE_DIRECTORY"] ?? "");
  if (!(await lstat(cwd)).isDirectory()) throw new Error("Workspace directory is missing");
  const config = join(state, "claude-config");
  const home = join(state, "home");
  const temporary = join(state, "claude-tmp");
  for (const directory of [config, home, temporary]) {
    await mkdir(directory, { mode: 0o700 });
  }
  const env: NodeJS.ProcessEnv = {
    PATH: `${dirname(process.execPath)}:/usr/bin:/bin:/usr/sbin:/sbin`,
    HOME: home,
    TMPDIR: temporary,
    LANG: "en_US.UTF-8",
    CLAUDE_CONFIG_DIR: config,
    CLAUDE_AGENT_SDK_CLIENT_APP: "supertag/rust-claude-adapter",
    CLAUDE_CODE_ENTRYPOINT: "sdk-ts",
  };
  if (environment["SUPERTAG_OUTPUT_DIR"]) {
    const directory = await ownedDirectory(environment["SUPERTAG_OUTPUT_DIR"]);
    const mapped = relative(cwd, directory);
    if (
      declaredOutput === undefined
        ? !/^outputs\/[a-f0-9]{64}$/u.test(mapped)
        : mapped !== declaredOutput
    )
      throw new Error("Run output directory is outside the current workspace");
    env["SUPERTAG_OUTPUT_DIR"] = directory;
  }
  // The Tag's native memory, which the Worker Host keeps across Runs: Claude Code's auto-memory
  // directory. With our custom system prompt, Claude Code describes the directory to the model
  // only when this variable names it; the `autoMemoryDirectory` setting alone moves it silently.
  let memory: string | undefined;
  if (environment[NATIVE_MEMORY_DIRECTORY]) {
    memory = await ownedDirectory(environment[NATIVE_MEMORY_DIRECTORY]);
    env["CLAUDE_COWORK_MEMORY_PATH_OVERRIDE"] = memory;
  }
  for (const key of CREDENTIAL_KEYS) if (environment[key]) env[key] = environment[key];
  // On a host that runs commands unsandboxed, the Worker Host holds the real credential in a
  // loopback proxy and the variables above are placeholders; Claude Code sends its requests there.
  const base = environment[PROVIDER_PROXY_URL];
  if (base) {
    const url = new URL(base);
    if (url.protocol !== "http:" || url.hostname !== "127.0.0.1" || url.search || url.hash)
      throw new Error("Provider proxy URL must be a loopback HTTP URL");
    env["ANTHROPIC_BASE_URL"] = base;
  }
  // Claude Code removes its credentials from the environment of the commands it runs.
  env["CLAUDE_CODE_SUBPROCESS_ENV_SCRUB"] = "1";
  if (!CREDENTIAL_KEYS.some((key) => env[key])) {
    const sourceHome = await ownedDirectory(environment["HOME"] ?? "");
    const explicit = environment["CLAUDE_SECURESTORAGE_CONFIG_DIR"];
    const source = explicit ? await ownedDirectory(explicit) : join(sourceHome, ".claude");
    if (process.platform === "darwin") {
      // The native SDK reads the current user's Keychain. The empty default keeps its standard
      // service name; a custom source is validated but its settings never enter the new config.
      env["CLAUDE_SECURESTORAGE_CONFIG_DIR"] = explicit ? source : "";
      // Native Keychain account lookup requires the actual validated home. Settings and
      // transcripts remain isolated in CLAUDE_CONFIG_DIR and settingSources stays empty.
      env["HOME"] = sourceHome;
      env["USER"] = userInfo().username;
      env["LOGNAME"] = env["USER"];
    } else {
      await ownedDirectory(source);
      const file = await open(
        join(source, ".credentials.json"),
        constants.O_RDONLY | constants.O_NOFOLLOW,
      );
      try {
        const stat = await file.stat();
        if (
          !stat.isFile() ||
          stat.size > 65536 ||
          (stat.mode & 0o077) !== 0 ||
          (process.getuid && stat.uid !== process.getuid())
        )
          throw new Error("Unsafe Claude credential file");
        const contents = await file.readFile();
        JSON.parse(contents.toString("utf8"));
        const output = await open(join(config, ".credentials.json"), "wx", 0o600);
        try {
          await output.writeFile(contents);
        } finally {
          await output.close();
        }
      } finally {
        await file.close();
      }
    }
  }
  return { env, cwd, memory };
}
