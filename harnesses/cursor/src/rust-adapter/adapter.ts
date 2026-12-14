import { randomUUID } from "node:crypto";
import { mkdir } from "node:fs/promises";
import type { ExecutionUsage } from "@supertag/worker-sdk";
import { ExecutionCleanupError } from "@supertag/worker-sdk";
import {
  type AdapterBootstrap,
  COORDINATION_SERVER,
  conflictReporter,
  createRemoteWorkspaceExecutor,
  fileScopeRefusal,
  genericRecorder,
  harnessClient,
  masccFromEnvironment,
  masccSession,
  memoryContext,
  memoryFolder,
  observedExecutor,
  type ProjectSignal,
  RunEventKind,
  RunState,
  receipt,
  redact,
  sessionRecap,
  startCoordinationHttp,
  startRunMcpHttp,
  TRACE_DIRECTORY,
  TURN_GUIDANCE,
  tagPortfolio,
  withProjectReport,
  workerHostFailure,
  workspaceCopies,
} from "@supertag/worker-sdk/internal/rust-harness";
import {
  CURSOR_WORKER_POLICY,
  CursorProtocolError,
  cursorApiKey,
  cursorToolsForSplit,
  runCursor,
} from "../index.js";
import {
  capturePortableCursorSessionState,
  restorePortableCursorSessionState,
} from "../portable-session-state.js";
import { leaveTrace } from "../trace.js";
import { createCheckpoint, restoreCheckpoint } from "./checkpoint.js";
import { createWorkspace, validateActions } from "./workspace.js";

export interface CursorAdapterOptions {
  readonly model?: string;
  readonly timeoutMs: number;
  readonly allowUnsandboxedCommands?: boolean;
  /** Test fixtures inject a process at the same private NDJSON boundary as the SDK runner. */
  readonly runnerEntrypoint?: string;
}

type CursorOutcome = {
  succeeded: boolean;
  result: string;
  checkpoint?: ReturnType<typeof createCheckpoint>;
  waitingApprovalIds?: string[];
  projectSignal?: ProjectSignal;
};

/** How long Cursor's text may pause before the message so far is published. */
const MESSAGE_PAUSE_MS = 400;

function safeText(text: string, secrets: readonly string[]) {
  return redact(text.replaceAll("\0", ""), secrets);
}

function usageEvidence(
  usage: ExecutionUsage,
  observedModel: string | undefined,
  secrets: readonly string[],
) {
  // Cursor counts uncached input, cache hits, and cache writes separately.
  // The Rust ledger's input counter includes its cached subset.
  const input = usage.inputTokens + usage.cachedInputTokens + (usage.cacheWriteTokens ?? 0);
  return {
    nativeUsage: {
      inputTokens: BigInt(input),
      cachedInputTokens: BigInt(usage.cachedInputTokens),
      outputTokens: BigInt(usage.outputTokens),
      totalTokens: BigInt(usage.totalTokens),
      ...(observedModel &&
      /^[\w.:/-]{1,200}$/u.test(observedModel) &&
      safeText(observedModel, secrets) === observedModel
        ? { observedModel }
        : {}),
    },
    ...(usage.reportedCost
      ? {
          amountMinor: BigInt(usage.reportedCost.amountMinor),
          currency: usage.reportedCost.currency,
          estimated: usage.reportedCost.estimated ?? false,
        }
      : {}),
  };
}

export async function runAdapter(
  bootstrap: AdapterBootstrap,
  signal: AbortSignal,
  configuration: CursorAdapterOptions,
) {
  // Take the key out of its file before anything else can run.
  cursorApiKey();
  const bridge = harnessClient(bootstrap.endpoint, bootstrap.token);
  const { client, options } = bridge;
  const harnessAttempt = await receipt(() => client.attach({}, options()));
  const run = harnessAttempt.run;
  if (
    !run ||
    run.state !== RunState.RUNNING ||
    !harnessAttempt.attemptId ||
    run.attemptId !== harnessAttempt.attemptId
  )
    throw new Error("Harness did not return the active owned Attempt");

  const cancellation = AbortSignal.any([signal, AbortSignal.timeout(configuration.timeoutMs)]);
  let active = true;
  let phase = "configuration";
  let outcome: CursorOutcome;
  // Every credential this Attempt holds, so a failure detail can be reported without them.
  const secrets = [bootstrap.token];
  // Where the Worker asked for this Attempt's trace, if it keeps one.
  const traceDirectory = process.env[TRACE_DIRECTORY] || undefined;
  try {
    cancellation.throwIfAborted();
    if ((run.attemptExecution?.remoteFileWorkspace ?? false) !== harnessAttempt.remoteWorkspace)
      throw new Error("Cursor Workspace placement differs from the accepted Attempt");
    validateActions(
      run.allowedActions,
      harnessAttempt.remoteWorkspace || (configuration.allowUnsandboxedCommands ?? false),
    );
    // Remote tools apply the path scope where they run. Cursor's local tools cannot.
    const scopeRefusal = fileScopeRefusal(
      run,
      harnessAttempt.remoteWorkspace ? "cursor-remote" : "cursor-local",
    );
    if (scopeRefusal)
      throw new CursorProtocolError(`${scopeRefusal}. Native execution did not start.`);
    const limits = run.executionLimits;
    if (
      harnessAttempt.resolvedSkills.length ||
      limits?.maxNativeAgents !== undefined ||
      limits?.maxReportedCost !== undefined ||
      limits?.maxReportedTokens !== undefined
    )
      throw new Error("Cursor does not support the accepted Skills or execution limits");
    const apiKey = cursorApiKey();
    if (!apiKey || apiKey.length < 8 || apiKey.length > 4096)
      throw new Error("Cursor requires a valid provider credential");
    const admittedModels = run.policySnapshot?.execution?.models ?? [];
    const model = run.attemptExecution
      ? (run.attemptExecution.selection?.model ?? "auto")
      : (configuration.model ?? admittedModels[0] ?? "auto");
    const acceptedModel = run.executionSelection?.model;
    const invalidModel = run.attemptExecution
      ? acceptedModel !== undefined && model !== acceptedModel
      : admittedModels.length > 0 && !admittedModels.includes(model);
    if (invalidModel) throw new Error("Cursor model is outside the accepted policy");

    secrets.push(apiKey);
    // Cursor keeps no memory of its own; the Worker Host keeps a folder for it, which only the
    // local file tools reach. A folder they cannot confine refuses the turn.
    const memory = harnessAttempt.remoteWorkspace
      ? undefined
      : await memoryFolder(process.env, process.env["SUPERTAG_WORKSPACE_DIRECTORY"] ?? "").catch(
          () => {
            throw new CursorProtocolError(
              "Cursor cannot confine the Tag's memory folder. Native execution did not start.",
            );
          },
        );
    const context = await createWorkspace(
      run.allowedActions,
      configuration.timeoutMs,
      configuration.runnerEntrypoint,
      harnessAttempt.remoteWorkspace
        ? createRemoteWorkspaceExecutor(run.allowedActions, bridge)
        : undefined,
      // A remote Workspace's copies are in its sandbox, reached through the remote tools; a local
      // Run's references are read-only copies beside its checkout.
      harnessAttempt.remoteWorkspace ? [] : workspaceCopies(run.workspace),
      memory?.directory,
    );
    const { executor, home, nativeWorkspace, runtime, storeDirectory, workspace } = context;
    const workspaceMode = harnessAttempt.remoteWorkspace ? "remote" : "local";
    // A checkout its Worklet attached to the operator's mascc: mascc hears of the turn's start
    // and of each file and command tool call, before and after it runs, since every one of them
    // runs here. What it answers joins the prompt or the tool's result; it decides no call.
    const mascc = harnessAttempt.remoteWorkspace ? undefined : masccFromEnvironment(process.env);
    const recorder =
      mascc &&
      genericRecorder(
        mascc,
        "Cursor",
        { signal: cancellation },
        undefined,
        conflictReporter(bridge.mailbox, cancellation),
      );
    // mascc keeps what it holds for the Session from one turn to the next.
    const reported = {
      session: mascc ? masccSession(mascc) : harnessAttempt.attemptId,
      cwd: workspace,
    };
    try {
      phase = "checkpoint restoration";
      const restored = restoreCheckpoint(harnessAttempt.checkpoint, run, workspaceMode);
      if (restored)
        await restorePortableCursorSessionState(restored, storeDirectory, nativeWorkspace);
      else await mkdir(storeDirectory, { mode: 0o700 });

      phase = "coordination setup";
      const coordination = await startCoordinationHttp(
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
        "cursor",
        recorder !== undefined,
      );
      let runMcp: Awaited<ReturnType<typeof startRunMcpHttp>> | undefined;
      try {
        secrets.push(...coordination.secrets);
        phase = "MCP setup";
        runMcp = await startRunMcpHttp(bridge, run, {
          secrets,
          signal: cancellation,
          active: () => active,
        });
        secrets.push(...runMcp.secrets);
        // What mascc holds for this Session reaches the model with the prompt.
        const warnings = recorder
          ? [
              await recorder.event({ event: "start", ...reported }),
              await recorder.event({ event: "prompt", ...reported }),
            ]
          : [];
        const prompt = [
          CURSOR_WORKER_POLICY,
          safeText(run.instructions, secrets),
          TURN_GUIDANCE,
          memoryContext(harnessAttempt, memory ? "cursor" : undefined),
          memory ? safeText(memory.context, secrets) : "",
          safeText(tagPortfolio(harnessAttempt), secrets),
          harnessAttempt.remoteWorkspace
            ? "Use paths relative to the Run workspace in the admitted file and command tools."
            : `The Run workspace is ${workspace}. Use the admitted workspace tools for files and commands.`,
          ...(run.workspace
            ? [
                "SuperTag delivers changes after the Attempt as one new commit that replaces any commits made here, so do not quote their IDs. Do not push or change other branches.",
              ]
            : []),
          restored
            ? ""
            : sessionRecap(
                harnessAttempt,
                run.sessionId,
                secrets,
                (harnessAttempt.coordination?.mayReadTagSessions ||
                  harnessAttempt.coordination?.mayReadOwnSession) ??
                  false,
              ),
          ...warnings.map((warning) => (warning ? safeText(warning, secrets) : "")),
          safeText(run.prompt, secrets),
        ]
          .filter(Boolean)
          .join("\n\n");

        phase = "execution";
        let eventSequence = 0n;
        let usageSequence = 0n;
        // Every event goes through one queue, so sequence numbers follow the order of events.
        let queue: Promise<void> = Promise.resolve();
        let queueFailure: unknown;
        const publish = (kind: RunEventKind, output: string) => {
          queue = queue.then(async () => {
            if (queueFailure !== undefined) return;
            try {
              for (const [chunk] of output.matchAll(/[\s\S]{1,4000}/gu)) {
                cancellation.throwIfAborted();
                const sequence = ++eventSequence;
                await receipt(() => client.publish({ sequence, text: chunk, kind }, options()));
              }
            } catch (error) {
              queueFailure = error;
            }
          });
          return queue;
        };
        // Cursor streams a message's text in parts, and a secret can be split across two parts.
        // Collect the parts and publish the message whole, redacted at once, when Cursor turns to
        // something else or pauses, so each message, such as the sentence saying what it is about
        // to do, is one conversation message that shows while Cursor keeps working.
        let message = "";
        let pause: ReturnType<typeof setTimeout> | undefined;
        const flush = () => {
          clearTimeout(pause);
          pause = undefined;
          const text = safeText(message, secrets);
          message = "";
          return text.trim() ? publish(RunEventKind.MESSAGE, text) : queue;
        };
        const settled = async () => {
          await flush();
          if (queueFailure !== undefined) throw queueFailure;
        };
        const freshAgentId = `agent-${randomUUID()}`;
        const expectedAgentId = restored?.agentId ?? freshAgentId;
        const splitTools = cursorToolsForSplit();
        const toolPolicy = run.allowedActions.includes("web:search")
          ? {
              tools: [...splitTools.tools, "webSearch"],
              disallowedTools: splitTools.disallowedTools.filter((name) => name !== "webSearch"),
              allowNativeWebSearch: true as const,
            }
          : splitTools;
        let agentId: string | undefined;
        let result: string | undefined;
        for await (const event of runCursor(
          {
            prompt,
            workspace: nativeWorkspace,
            timeoutMs: configuration.timeoutMs,
            home,
            storeDirectory,
            agentId: freshAgentId,
            ...(restored ? { resumeAgentId: restored.agentId } : {}),
            model,
            mcpServers: {
              ...runMcp.servers,
              ...(coordination.server ? { [COORDINATION_SERVER]: coordination.server } : {}),
            },
            ...toolPolicy,
            toolInputs: [],
            splitTools: executor.tools,
            ...(traceDirectory ? { traceDirectory } : {}),
          },
          runtime,
          cancellation,
          recorder ? observedExecutor(executor, recorder, reported) : executor,
        )) {
          cancellation.throwIfAborted();
          if (event.type === "cursor.session") {
            if (agentId || event.agentId !== expectedAgentId)
              throw new Error("Cursor reported an unexpected Session identity");
            agentId = event.agentId;
          } else if (event.type === "output.message") {
            if (event.final) result = safeText(event.text, secrets);
            else {
              message += event.text;
              clearTimeout(pause);
              pause = setTimeout(() => void flush(), MESSAGE_PAUSE_MS);
            }
          } else if (event.type === "progress.updated") {
            await settled();
            // A status line, such as Cursor running a tool, is one activity line. A plan with
            // items is progress. Both are cosmetic: an oversized one is skipped.
            const summary = safeText(event.progress.summary, secrets);
            if (!event.progress.items?.length) {
              if (summary.trim() && summary.length <= 4000)
                await publish(RunEventKind.ACTIVITY, summary);
            } else {
              const progress = JSON.stringify({
                type: "progress.updated",
                progress: {
                  summary,
                  items: event.progress.items.map((item) => ({
                    ...item,
                    text: safeText(item.text, secrets),
                  })),
                },
              });
              if (progress.length <= 4000) await publish(RunEventKind.PROGRESS, progress);
            }
          } else if (event.type === "command.updated") {
            await settled();
            // Cursor's stream hides command lines, which can hold credentials.
            if (event.command.status === "running")
              await publish(RunEventKind.ACTIVITY, "Running a shell command");
          } else if (event.type === "usage.updated") {
            const usage = {
              sequence: ++usageSequence,
              ...usageEvidence(event.usage, event.observedModel, secrets),
            };
            await receipt(() => client.reportUsage(usage, options()));
          }
        }
        await settled();
        active = false;
        cancellation.throwIfAborted();
        // The turn ended: mascc's natural break. Nothing it answers now can reach the model.
        await recorder?.event({ event: "stop", ...reported });
        // A quiet turn may end without final text; its note becomes the result.
        const quiet = await coordination.quietNote();
        if (!agentId || (!result?.trim() && quiet === undefined))
          throw new Error("Cursor omitted a successful result");

        // The legacy runner has closed the SDK and confirmed descendants before capture.
        phase = "checkpoint capture";
        let checkpoint: ReturnType<typeof createCheckpoint> | undefined;
        try {
          const sensitive = secrets.flatMap((value) => [value, JSON.stringify(value).slice(1, -1)]);
          const portable = await capturePortableCursorSessionState(
            storeDirectory,
            agentId,
            sensitive,
          );
          checkpoint = createCheckpoint(run, portable, workspaceMode);
        } catch {
          await publish(
            RunEventKind.ACTIVITY,
            "Cursor Session archive unavailable. The next Attempt can replay recorded history.",
          );
        }
        outcome = withProjectReport(
          {
            succeeded: true,
            result: result ?? "",
            ...(checkpoint ? { checkpoint } : {}),
            waitingApprovalIds: [
              ...(await coordination.waitingApprovalIds()),
              ...(await runMcp.waitingApprovalIds()),
            ].sort(),
          },
          await coordination.projectReport(),
          quiet,
        );
      } finally {
        active = false;
        await runMcp?.close();
        await coordination.close();
      }
    } finally {
      recorder?.finish();
      await executor.dispose();
    }
  } catch (error) {
    if (error instanceof ExecutionCleanupError) throw error;
    // A CursorProtocolError carries the runner's or provider's reason, already stripped of
    // terminal controls, redacted and bounded, and a failed Worker Host call carries that
    // host's status. Both are redacted again with this Attempt's own credentials. Any other
    // failure may contain credentials, provider output, or private paths.
    const reason = error instanceof CursorProtocolError ? error.message : workerHostFailure(error);
    const detail = reason ? safeText(reason, secrets).slice(0, 600) : "";
    outcome = {
      succeeded: false,
      result: cancellation.aborted
        ? "Cursor execution stopped."
        : detail
          ? `Cursor ${phase} failed: ${detail}`
          : `Cursor ${phase} failed.`,
    };
  }
  if (traceDirectory) {
    // The runner has stopped, whatever the outcome, and left each SDK event it received. A
    // turn never fails because its trace could not be left.
    try {
      leaveTrace(traceDirectory, {
        attempt: {
          tagId: run.tagId,
          sessionId: run.sessionId,
          runId: run.runId,
          attemptId: harnessAttempt.attemptId,
        },
        redact: (value) => safeText(value, secrets),
      });
    } catch {
      process.stderr.write("Cursor adapter left no normalized trace of this turn\n");
    }
  }
  if (outcome.succeeded) cancellation.throwIfAborted();
  await receipt(() => client.complete(outcome, options()));
}
