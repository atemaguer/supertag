import { lstat, mkdir, mkdtemp, realpath, unlink, writeFile } from "node:fs/promises";
import { delimiter, dirname, isAbsolute, join, relative, sep } from "node:path";
import { ExecutionCleanupError } from "@supertag/worker-sdk";
import {
  type AdapterBootstrap,
  conflictReporter,
  FileScopeRules,
  fileScopeOf,
  fileScopeRefusal,
  genericRecorder,
  type HarnessAttempt,
  type HarnessCompleteRequest,
  harnessClient,
  masccFromEnvironment,
  masccSession,
  memoryContext,
  memoryFolder,
  type RecapSource,
  type Run,
  RunEventKind,
  RunState,
  receipt,
  redact,
  resolveOutsideDirectories,
  type SelectedSkill,
  selectSkills,
  sessionRecap,
  spawnOwnedProcess,
  workspaceCopies as stagedCopies,
  startRemoteWorkspaceHttp,
  TRACE_DIRECTORY,
  TURN_GUIDANCE,
  tagPortfolio,
  webAccessNote,
  withProjectReport,
  workerHostFailure,
} from "@supertag/worker-sdk/internal/rust-harness";
import {
  OpenCodeAuthFileError,
  type OpenCodeCopy,
  type OpenCodeMcpTool,
  OpenCodeReportedError,
  type OpenCodeRunRequest,
  type OpenCodeScope,
  type OpenCodeSkills,
  openCodeConfigurationEnvironment,
  openCodeRemoteConfigurationEnvironment,
  readProviderApiKey,
  redactCredentialShapes,
  runOpenCode,
  shortenActivity,
} from "../index.js";
import { eventSession, leaveTrace, recordEvent } from "../trace.js";
import {
  exportedCompletion,
  exportOpenCodeSession,
  MAX_RESULT_BYTES,
  NATIVE_INSPECTION_TIMEOUT_MS,
} from "./completion.js";
import { startCoordination } from "./coordination.js";
import { openCodeObserver } from "./mascc.js";
import { stageOpenCodeSkills } from "./skills.js";
import { verifyWorkspaceLinks } from "./workspace.js";

const PROVIDER_KEYS = new Map([
  ["openai", "OPENAI_API_KEY"],
  ["anthropic", "ANTHROPIC_API_KEY"],
  ["google", "GOOGLE_GENERATIVE_AI_API_KEY"],
  ["groq", "GROQ_API_KEY"],
  ["deepseek", "DEEPSEEK_API_KEY"],
  ["openrouter", "OPENROUTER_API_KEY"],
  ["azure", "AZURE_OPENAI_API_KEY"],
  ["mistral", "MISTRAL_API_KEY"],
  ["xai", "XAI_API_KEY"],
]);

export interface AdapterOptions {
  readonly executable?: string;
  readonly model?: string;
  readonly timeoutMs: number;
  readonly authFile?: string;
  readonly allowUnsandboxedCommands?: boolean;
  readonly environment?: NodeJS.ProcessEnv;
}

class SafeOpenCodeFailure extends Error {}

function activeRun(harnessAttempt: HarnessAttempt) {
  const run = harnessAttempt.run;
  if (
    !run?.runId ||
    !run.tagId ||
    run.state !== RunState.RUNNING ||
    !harnessAttempt.attemptId ||
    run.attemptId !== harnessAttempt.attemptId
  )
    throw new Error("Harness did not return the active owned Attempt");
  return run;
}

export function runModel(harnessAttempt: HarnessAttempt, configuration: AdapterOptions) {
  const run = activeRun(harnessAttempt);
  const model = run.attemptExecution ? run.attemptExecution.selection?.model : configuration.model;
  const range = run.policySnapshot?.execution?.models ?? [];
  const acceptedModel = run.executionSelection?.model;
  const invalidModel = run.attemptExecution
    ? acceptedModel !== undefined && model !== acceptedModel
    : model !== undefined && range.length > 0 && !range.includes(model);
  if (!model || !/^[^\s/]+\/[^\s]+$/u.test(model) || invalidModel)
    throw new SafeOpenCodeFailure("OpenCode Worker Host does not serve an accepted model.");
  if (!Number.isSafeInteger(configuration.timeoutMs) || configuration.timeoutMs <= 0)
    throw new SafeOpenCodeFailure("OpenCode Worker Host has an invalid execution timeout.");
  // In a remote Workspace, such as a local-vm container, commands run in the sandbox.
  const remote = harnessAttempt.remoteWorkspace;
  if (
    run.allowedActions.includes("commands:execute") &&
    !remote &&
    !configuration.allowUnsandboxedCommands
  )
    throw new SafeOpenCodeFailure(
      "OpenCode commands require the Worker Host's explicit unsandboxed opt-in. Native execution did not start.",
    );
  // Web tools would run on the Worker Host and its network; placement keeps them off remote lanes.
  if (remote && run.allowedActions.some((action) => action.startsWith("web:")))
    throw new SafeOpenCodeFailure(
      "A remote Workspace cannot carry web actions yet. Native execution did not start.",
    );
  const refusal = fileScopeRefusal(run, remote ? "opencode-remote" : "opencode");
  if (refusal) throw new SafeOpenCodeFailure(`${refusal}. Native execution did not start.`);
  const limits = run.executionLimits;
  if (
    limits?.maxReportedTokens !== undefined ||
    limits?.maxReportedCost !== undefined ||
    limits?.maxNativeAgents !== undefined
  )
    throw new SafeOpenCodeFailure(
      "OpenCode cannot enforce the accepted execution limits. Native execution did not start.",
    );
  let skills: SelectedSkill[];
  try {
    skills = selectSkills(run, harnessAttempt.resolvedSkills);
  } catch {
    throw new SafeOpenCodeFailure(
      "OpenCode could not verify a required Context Item or delivered Skill. Native execution did not start.",
    );
  }
  // In a remote Workspace OpenCode runs no built-in tool, its Skill tool among them, so it loads
  // no Skill there: it leaves out the optional ones, and refuses a Run that requires one.
  if (remote) {
    if (run.policySnapshot?.contextSets.some((set) => set.items.some((item) => item.required)))
      throw new SafeOpenCodeFailure(
        "OpenCode cannot load a required Skill in a remote Workspace. Native execution did not start.",
      );
    skills = [];
  }
  return { run, model, skills };
}

async function metadata(path: string) {
  try {
    return await lstat(path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
}

async function hasExecutableProjectConfig(workspace: string, scratch: string): Promise<boolean> {
  const entries = [
    "plugin",
    "plugins",
    "tool",
    "tools",
    "package.json",
    "opencode.json",
    "opencode.jsonc",
  ];
  for (let path = workspace; ; path = dirname(path)) {
    const config = join(path, ".opencode");
    const info = await metadata(config);
    if (info) {
      if (
        info.isSymbolicLink() ||
        (info.isDirectory() &&
          (await Promise.all(entries.map((entry) => metadata(join(config, entry))))).some(Boolean))
      )
        return true;
    }
    if (path === scratch || path === dirname(path) || (await metadata(join(path, ".git"))))
      return false;
  }
}

/** The Worker Host's provider proxy, which holds the real key, when it started one. */
const PROVIDER_PROXY_URL = "SUPERTAG_PROVIDER_BASE_URL";

function providerProxyUrl(environment: NodeJS.ProcessEnv): string | undefined {
  const base = environment[PROVIDER_PROXY_URL];
  if (!base) return undefined;
  const url = new URL(base);
  if (url.protocol !== "http:" || url.hostname !== "127.0.0.1" || url.search || url.hash)
    throw new SafeOpenCodeFailure(
      "The Worker Host's provider proxy address is invalid. Native execution did not start.",
    );
  return base;
}

/** Points OpenCode's provider at the Worker Host's proxy, which serves the provider's `/v1`. */
export function withProviderBaseUrl(
  environment: Readonly<Record<string, string>>,
  provider: string,
  proxyUrl: string | undefined,
): Readonly<Record<string, string>> {
  if (proxyUrl === undefined) return environment;
  const config = JSON.parse(environment["OPENCODE_CONFIG_CONTENT"] ?? "{}");
  config.provider = { [provider]: { options: { baseURL: `${proxyUrl}/v1` } } };
  return { ...environment, OPENCODE_CONFIG_CONTENT: JSON.stringify(config) };
}

function privateEnvironment(home: string, temporary: string) {
  return {
    PATH: [dirname(process.execPath), "/usr/bin", "/bin", "/usr/sbin", "/sbin"].join(delimiter),
    HOME: home,
    XDG_CONFIG_HOME: home,
    XDG_DATA_HOME: home,
    XDG_CACHE_HOME: home,
    XDG_STATE_HOME: home,
    TMPDIR: temporary,
    LANG: "en_US.UTF-8",
  };
}

async function revokeStagedAuth(scratch: string) {
  const home = join(scratch, "opencode-home");
  const directory = join(home, "opencode");
  const path = join(directory, "auth.json");
  if (
    !(await lstat(home)).isDirectory() ||
    !(await lstat(directory)).isDirectory() ||
    (await realpath(directory)) !== directory
  )
    throw new Error("OpenCode staged auth directory is outside private Attempt state");
  const info = await metadata(path);
  if (info === undefined) return;
  if (!info.isFile()) throw new Error("OpenCode staged auth is not a regular file");
  await unlink(path);
}

/** This exact release was verified to skip project config, local plugins, and tool discovery. */
async function canIgnoreProjectConfig(executable: string, scratch: string, signal?: AbortSignal) {
  const probe = await mkdtemp(join(scratch, "opencode-version-"));
  try {
    const process = await spawnOwnedProcess({
      spec: { command: executable, args: ["--version"], timeoutMs: NATIVE_INSPECTION_TIMEOUT_MS },
      cwd: probe,
      environment: {
        ...privateEnvironment(probe, probe),
        OPENCODE_DISABLE_PROJECT_CONFIG: "true",
        OPENCODE_DISABLE_DEFAULT_PLUGINS: "true",
        OPENCODE_DISABLE_AUTOUPDATE: "true",
      },
      ...(signal ? { signal } : {}),
      inheritProcessGroup: true,
      maximumOutput: 64,
      // The Rust guardian owns and records this process group before adapter bootstrap.
      record: async () => {},
    });
    const { exitCode, signal: termination, stdout } = await process.wait();
    return (
      exitCode === 0 && !termination && ["1.14.51", "1.14.51\n", "1.14.51\r\n"].includes(stdout)
    );
  } catch (error) {
    if (error instanceof ExecutionCleanupError) throw error;
    signal?.throwIfAborted();
    return false;
  }
}

export async function nativeRequest(
  run: Run,
  model: string,
  configuration: AdapterOptions,
  recap: RecapSource = { history: [] },
  privateSecrets: readonly string[] = [],
  signal?: AbortSignal,
  /** The turn's context (`memoryContext`, `tagPortfolio`), state rather than instructions. */
  context = "",
  /** Whether the turn has `read_session` and `read_turn` to reread the Session. */
  reread = false,
  /** A remote Workspace: the host directory is empty, and every tool is an MCP server's. */
  remote = false,
  /** The Tag's memory folder ([`openCodeMemory`]), which OpenCode may always read and edit. */
  memory?: string,
  /** The Run's delivered Skills ([`runModel`]). */
  selectedSkills: readonly SelectedSkill[] = [],
) {
  const environment = configuration.environment ?? process.env;
  const scratchPath = environment["SUPERTAG_ADAPTER_STATE_DIRECTORY"] ?? "";
  const workspacePath = environment["SUPERTAG_WORKSPACE_DIRECTORY"] ?? "";
  if (!isAbsolute(scratchPath) || !isAbsolute(workspacePath))
    throw new Error("OpenCode adapter requires Worker Host-owned execution directories");
  const info = await lstat(scratchPath);
  if (
    !info.isDirectory() ||
    (info.mode & 0o077) !== 0 ||
    (process.getuid && info.uid !== process.getuid())
  )
    throw new Error("OpenCode adapter state is not privately owned");
  const scratch = await realpath(scratchPath);
  const workspace = await realpath(workspacePath);
  if (!(await lstat(workspace)).isDirectory()) throw new Error("OpenCode Workspace is missing");
  // A remote Workspace's Volume copies live in its sandbox, beside the checkout.
  const copies = remote ? [] : await workspaceCopies(run);
  const fileScope = fileScopeOf(run);
  const rules = new FileScopeRules(fileScope);
  if (!(await verifyWorkspaceLinks(workspace, signal, rules)))
    throw new SafeOpenCodeFailure(
      "OpenCode Workspace contains an unsafe symbolic link. Native execution did not start.",
    );
  let scope: OpenCodeScope | undefined;
  if (fileScope) {
    try {
      const outside = await resolveOutsideDirectories(fileScope, workspace, [scratch]);
      const output = environment["SUPERTAG_OUTPUT_DIR"];
      const outputDirectory =
        output && isAbsolute(output) ? relative(workspace, await realpath(output)) : undefined;
      scope = {
        ...(outputDirectory && !outputDirectory.startsWith("..") && !isAbsolute(outputDirectory)
          ? { outputDirectory: outputDirectory.split(sep).join("/") }
          : {}),
        write: fileScope.write,
        readOnly: fileScope.readOnly,
        hidden: fileScope.hidden,
        outsideWrite: outside.write,
        outsideRead: outside.read,
      };
    } catch (error) {
      throw new SafeOpenCodeFailure(
        `${error instanceof Error ? error.message : "Path scope directories are invalid"}. Native execution did not start.`,
      );
    }
  }
  const executable = configuration.executable ?? "opencode";
  if (
    (await hasExecutableProjectConfig(workspace, scratch)) &&
    !(await canIgnoreProjectConfig(executable, scratch, signal))
  )
    throw new SafeOpenCodeFailure(
      "OpenCode Workspace has executable project configuration. Native execution did not start.",
    );

  const provider = model.split("/")[0] ?? "";
  const keyName = PROVIDER_KEYS.get(provider);
  const envKey = keyName === undefined ? undefined : environment[keyName];
  // On a host that runs commands unsandboxed, the Worker Host holds the real key in a loopback
  // proxy: the key variable is a placeholder, and OpenCode sends its requests to the proxy.
  const proxyUrl = providerProxyUrl(environment);
  // A provider without an entry in the auth file takes its key from the environment, or needs
  // none, as OpenCode Zen's free `opencode/...` models.
  let fileKey: string | undefined;
  if (configuration.authFile !== undefined && proxyUrl === undefined) {
    try {
      fileKey = await readProviderApiKey(configuration.authFile, provider, true);
    } catch (error) {
      if (!(error instanceof OpenCodeAuthFileError)) throw error;
      throw new SafeOpenCodeFailure(`${error.message}. Native execution did not start.`);
    }
  }
  let skills: OpenCodeSkills | undefined;
  try {
    skills = await stageOpenCodeSkills(selectedSkills, join(scratch, "opencode-skills"), signal);
  } catch (error) {
    throw new SafeOpenCodeFailure(
      `OpenCode cannot load a named Skill: ${error instanceof Error ? error.message : "its package is invalid"}. Native execution did not start.`,
    );
  }
  const home = join(scratch, "opencode-home");
  const temporary = join(scratch, "opencode-tmp");
  const environmentWithoutCredentials = privateEnvironment(home, temporary);
  await mkdir(home, { mode: 0o700 });
  await mkdir(temporary, { mode: 0o700 });
  if (fileKey !== undefined) {
    const directory = join(home, "opencode");
    await mkdir(directory, { mode: 0o700 });
    await writeFile(
      join(directory, "auth.json"),
      JSON.stringify({ [provider]: { type: "api", key: fileKey } }),
      {
        flag: "wx",
        mode: 0o600,
      },
    );
  }
  const secrets = [...privateSecrets, envKey, fileKey].filter((value): value is string =>
    Boolean(value),
  );
  const prompt = [
    redact(run.instructions, secrets),
    TURN_GUIDANCE,
    webAccessNote(run.allowedActions),
    redact(context, secrets),
    sessionRecap(recap, run.sessionId, secrets, reread),
    redact(run.prompt, secrets),
    ...(run.workspace
      ? [
          "Work in this Run's assigned Git worktree. SuperTag delivers Workspace changes after the Attempt as one new commit that replaces any commits made here, so do not quote their IDs. Do not push, rewrite history, or change other branches.",
        ]
      : []),
    ...(remote
      ? [
          "The Run workspace is in a sandbox. Use the workspace tools, with paths relative to the workspace, for every file and command.",
        ]
      : []),
  ]
    .filter(Boolean)
    .join("\n\n");
  // One export serves both the recovered completion and the turn's trace.
  const exports = new Map<string, Promise<string>>();
  const exportSession = (sessionId: string, signal: AbortSignal) => {
    signal.throwIfAborted();
    let exported = exports.get(sessionId);
    if (!exported) {
      exported = (async () => {
        // The original runner is reaped. Export needs its Session database, but no provider key.
        if (fileKey !== undefined) await revokeStagedAuth(scratch);
        return exportOpenCodeSession(
          executable,
          scratch,
          environmentWithoutCredentials,
          sessionId,
          signal,
        );
      })();
      exports.set(sessionId, exported);
    }
    return exported;
  };
  return {
    secrets,
    /** `opencode export` of a Session, once its runner has stopped. */
    exportSession,
    async recoverCompletion(sessionId: string, signal: AbortSignal) {
      return exportedCompletion(await exportSession(sessionId, signal), sessionId);
    },
    forTools(tools: readonly OpenCodeMcpTool[]): OpenCodeRunRequest {
      return {
        prompt,
        executable,
        model,
        workspace,
        timeoutMs: configuration.timeoutMs,
        environment: {
          ...environmentWithoutCredentials,
          ...(keyName && envKey ? { [keyName]: envKey } : {}),
          ...(remote
            ? openCodeRemoteConfigurationEnvironment(model, tools)
            : withProviderBaseUrl(
                openCodeConfigurationEnvironment(
                  model,
                  run.allowedActions,
                  tools,
                  true,
                  copies,
                  workspace,
                  scope,
                  memory,
                  skills,
                ),
                provider,
                proxyUrl,
              )),
        },
      };
    },
  };
}

/**
 * The Worker Host's staged Workspace Volume copies and Workspace references. Each must be a
 * canonical directory that holds no OpenCode wildcard, so its permission patterns name exactly
 * that directory.
 */
async function workspaceCopies(run: Run): Promise<OpenCodeCopy[]> {
  const copies: OpenCodeCopy[] = [];
  for (const { destination, readWrite } of stagedCopies(run.workspace)) {
    if (
      !isAbsolute(destination) ||
      /[*?\p{Cc}]/u.test(destination) ||
      (await realpath(destination)) !== destination ||
      !(await lstat(destination)).isDirectory()
    )
      throw new SafeOpenCodeFailure(
        "OpenCode cannot confine a Workspace Volume copy. Native execution did not start.",
      );
    copies.push({ destination, readWrite });
  }
  return copies;
}

/**
 * The Tag's memory folder for this turn, which the Worker Host keeps because OpenCode keeps no
 * memory of its own, or `undefined` when it granted none. A remote Workspace's turn gets none:
 * every built-in tool is off there, so OpenCode could not reach the folder on this host. A folder
 * whose access the adapter cannot confine refuses the turn.
 */
export async function openCodeMemory(environment: NodeJS.ProcessEnv, remote: boolean) {
  if (remote) return undefined;
  try {
    return await memoryFolder(environment, environment["SUPERTAG_WORKSPACE_DIRECTORY"] ?? "");
  } catch {
    throw new SafeOpenCodeFailure(
      "OpenCode cannot confine the Tag's memory folder. Native execution did not start.",
    );
  }
}

function coordinationSecrets(tools: readonly OpenCodeMcpTool[]): string[] {
  return tools.flatMap(({ headers }) =>
    Object.values(headers).flatMap((value) => {
      const bearer = /^Bearer (.+)$/iu.exec(value)?.[1];
      return bearer ? [value, bearer] : [value];
    }),
  );
}

/**
 * The result of a failed Attempt. Native and transport errors may contain credentials or output
 * from a provider, so only fixed text crosses the Harness, a failed Worker Host call's status, or
 * the reason OpenCode reported (`OpenCodeReportedError`: an expired key, a model the account may
 * not use, an unknown model). Each is redacted with this Attempt's values and anything shaped
 * like a credential.
 */
export function failureResult(
  error: unknown,
  stopped: boolean,
  started: boolean,
  secrets: readonly string[],
): string {
  if (error instanceof SafeOpenCodeFailure) return error.message;
  if (stopped) return "OpenCode execution stopped.";
  const reason = error instanceof OpenCodeReportedError ? error.reason : workerHostFailure(error);
  const detail = reason
    ? `: ${redactCredentialShapes(redact(reason.replaceAll("\0", ""), secrets)).slice(0, 600)}`
    : "";
  return started
    ? `OpenCode execution failed${detail}${detail ? "" : "."}`
    : `OpenCode adapter configuration failed${detail}. Native execution did not start.`;
}

/** The Rust Worker Host owns the Attempt lease and the enclosing native process group. */
export async function runAdapter(
  bootstrap: AdapterBootstrap,
  signal: AbortSignal,
  configuration: AdapterOptions,
) {
  const bridge = harnessClient(bootstrap.endpoint, bootstrap.token);
  const { client, options } = bridge;
  const harnessAttempt = await receipt(() => client.attach({}, options()));
  const run = activeRun(harnessAttempt);
  let outcome: Pick<HarnessCompleteRequest, "succeeded" | "result" | "waitingApprovalIds"> &
    Partial<Pick<HarnessCompleteRequest, "projectSignal">>;
  let active = true;
  let started = false;
  // Reports how the turn's calls to mascc went, once: set when its checkout is attached to one.
  let finishMascc: (() => void) | undefined;
  // Values a failure reason must not carry; filled as the run learns them.
  const secrets: string[] = [bootstrap.token];
  // Where the Worker asked for this Attempt's trace, if it keeps one, and what the trace
  // is made from once OpenCode has stopped.
  const traceDirectory = (configuration.environment ?? process.env)[TRACE_DIRECTORY] || undefined;
  const traced: {
    session?: string;
    model?: string;
    export?: (sessionId: string, signal: AbortSignal) => Promise<string>;
  } = {};
  try {
    const { model, skills } = runModel(harnessAttempt, configuration);
    traced.model = model;
    const cancellation = AbortSignal.any([signal, AbortSignal.timeout(configuration.timeoutMs)]);
    cancellation.throwIfAborted();
    const memory = await openCodeMemory(
      configuration.environment ?? process.env,
      harnessAttempt.remoteWorkspace,
    );
    // A checkout its Worklet attached to the operator's mascc: mascc hears of the turn's start,
    // whose answer joins the prompt, and of each tool call OpenCode reports as ended.
    const environment = configuration.environment ?? process.env;
    const mascc = harnessAttempt.remoteWorkspace ? undefined : masccFromEnvironment(environment);
    const recorder =
      mascc &&
      genericRecorder(
        mascc,
        "OpenCode",
        { signal: cancellation },
        undefined,
        conflictReporter(bridge.mailbox, cancellation),
      );
    finishMascc = recorder?.finish;
    // mascc keeps what it holds for the Session from one turn to the next.
    const reported = {
      session: mascc ? masccSession(mascc) : harnessAttempt.attemptId,
      cwd: environment["SUPERTAG_WORKSPACE_DIRECTORY"] ?? "",
    };
    const warnings = recorder
      ? [
          await recorder.event({ event: "start", ...reported }),
          await recorder.event({ event: "prompt", ...reported }),
        ]
      : [];
    const observer = recorder && openCodeObserver(recorder, reported);
    const native = await nativeRequest(
      run,
      model,
      configuration,
      harnessAttempt,
      [bootstrap.token],
      cancellation,
      [
        memoryContext(harnessAttempt, memory ? "opencode" : undefined),
        memory?.context,
        tagPortfolio(harnessAttempt),
        ...warnings,
      ]
        .filter(Boolean)
        .join("\n\n"),
      (harnessAttempt.coordination?.mayReadTagSessions ||
        harnessAttempt.coordination?.mayReadOwnSession) ??
        false,
      harnessAttempt.remoteWorkspace,
      memory?.directory,
      skills,
    );
    secrets.push(...native.secrets);
    traced.export = native.exportSession;
    const coordination = await startCoordination(
      bridge,
      harnessAttempt,
      {
        runId: run.runId,
        tagId: run.tagId,
        attemptId: harnessAttempt.attemptId,
        secrets,
        signal: cancellation,
        active: () => active,
      },
      recorder !== undefined,
    );
    let workspace: Awaited<ReturnType<typeof startRemoteWorkspaceHttp>> | undefined;
    try {
      secrets.push(...coordinationSecrets(coordination.tools));
      workspace = harnessAttempt.remoteWorkspace
        ? await startRemoteWorkspaceHttp(bridge, run.allowedActions, cancellation)
        : undefined;
      secrets.push(...(workspace?.secrets ?? []));
      const request = native.forTools([
        ...(workspace
          ? [
              {
                name: workspace.name,
                url: workspace.url,
                headers: workspace.headers,
                operations: workspace.toolNames,
                audience: "manager" as const,
              },
            ]
          : []),
        ...coordination.tools,
      ]);
      const runtime = {
        spawn: (spec: Parameters<typeof spawnOwnedProcess>[0]["spec"], signal?: AbortSignal) => {
          started = true;
          return spawnOwnedProcess({
            spec,
            cwd: request.workspace,
            environment: {},
            ...(signal ? { signal } : {}),
            inheritProcessGroup: true,
            maximumOutput: 1024,
            // Rust's guardian owns this group and records its process before sending bootstrap.
            record: async () => {},
          });
        },
      };
      let bytes = 0;
      let sequence = 0n;
      const parts: string[] = [];
      for await (const event of runOpenCode(
        request,
        runtime,
        cancellation,
        (sessionId, signal) => {
          active = false;
          return native.recoverCompletion(sessionId, signal);
        },
        // Each event OpenCode emits goes to the Attempt's trace as it arrives, and each tool
        // call it reports as ended to mascc.
        traceDirectory || observer
          ? (line: string) => {
              observer?.line(line);
              if (!traceDirectory) return;
              const session = eventSession(line);
              if (session) traced.session ??= session;
              recordEvent(traceDirectory, redact(line, secrets));
            }
          : undefined,
      )) {
        if (event.type === "progress.updated") {
          // A tool call ends the message before it: the Tag's answer is what it writes after
          // its last tool call, and each earlier text was already its own message.
          parts.length = 0;
          const line = shortenActivity(
            redact(event.progress.summary, secrets).replaceAll("\0", ""),
          );
          if (!line.trim()) continue;
          const current = ++sequence;
          await receipt(() =>
            client.publish(
              { sequence: current, text: line, kind: RunEventKind.ACTIVITY },
              options(),
            ),
          );
          continue;
        }
        if (event.type !== "output.message") continue;
        const safe = redact(event.text, secrets).replaceAll("\0", "");
        if (!safe) continue;
        bytes += Buffer.byteLength(safe) + (parts.length ? 1 : 0);
        if (bytes > MAX_RESULT_BYTES)
          throw new SafeOpenCodeFailure("OpenCode result exceeds its limit.");
        parts.push(safe);
        // At most 4000 Unicode code points fit within the 16 KiB Harness event limit.
        for (const [text] of safe.matchAll(/[\s\S]{1,4000}/gu)) {
          cancellation.throwIfAborted();
          const current = ++sequence;
          await receipt(() =>
            client.publish({ sequence: current, text, kind: RunEventKind.MESSAGE }, options()),
          );
        }
      }
      active = false;
      cancellation.throwIfAborted();
      // The turn ended: mascc's natural break, after everything the turn did.
      await observer?.settled();
      await recorder?.event({ event: "stop", ...reported }, { unheard: true });
      const result = parts.join("\n");
      // A quiet turn may end without final text; its note becomes the result.
      const quiet = await coordination.quietNote();
      if (!result.trim() && quiet === undefined)
        throw new SafeOpenCodeFailure("OpenCode ended without a final response.");
      outcome = withProjectReport(
        { succeeded: true, result, waitingApprovalIds: await coordination.waitingApprovalIds() },
        await coordination.projectReport(),
        quiet,
      );
    } finally {
      active = false;
      await coordination.close();
      await workspace?.close();
    }
  } catch (error) {
    if (error instanceof ExecutionCleanupError) throw error;
    const result = failureResult(error, signal.aborted, started, secrets);
    outcome = { succeeded: false, result, waitingApprovalIds: [] };
  }
  finishMascc?.();
  if (traceDirectory && started) {
    // OpenCode has stopped, whatever the outcome. A turn never fails because its trace could
    // not be left.
    let snapshot: string | undefined;
    try {
      if (traced.session && traced.export && !signal.aborted)
        snapshot = await traced.export(
          traced.session,
          AbortSignal.any([signal, AbortSignal.timeout(NATIVE_INSPECTION_TIMEOUT_MS)]),
        );
    } catch {
      // Without an export, the trace is made from the events alone.
    }
    try {
      leaveTrace(traceDirectory, snapshot, {
        attempt: {
          tagId: run.tagId,
          sessionId: run.sessionId,
          runId: run.runId,
          attemptId: harnessAttempt.attemptId,
        },
        ...(traced.model ? { model: traced.model } : {}),
        redact: (value) => redactCredentialShapes(redact(value, secrets)),
      });
    } catch {
      process.stderr.write("OpenCode adapter left no normalized trace of this turn\n");
    }
  }
  await receipt(() => client.complete(outcome, options()));
}
