import {
  HOOK_EVENTS,
  type HookCallback,
  type HookCallbackMatcher,
  type HookEvent,
  type HookInput,
  type HookJSONOutput,
} from "@anthropic-ai/claude-agent-sdk";

// What every Node adapter shares of reporting to mascc lives in the Worker SDK; this module adds
// Claude Code's own hooks to it.
export {
  type ConflictReports,
  conflictReporter,
  conflictSentence,
  MASCC_TIMEOUT_MS,
  MASCC_VARIABLES,
  MAX_CONTEXT_BYTES,
  type Mascc,
  type MasccAnswer,
  type MasccCall,
  type MasccConflict,
  type MasccExit,
  type MasccPassed,
  type MasccRecorder,
  type MasccResult,
  masccCallLine,
  masccFromEnvironment,
  masccHook,
  masccRecorder,
  masccSummaryLine,
  type RecordedConflict,
  type ReportConflict,
  readAnswer,
} from "@supertag/worker-sdk/internal/rust-harness";

/**
 * Asks mascc about one hook input; resolves to the message that may reach the model, or nothing.
 * It is text for the model's context and nothing else: {@link readAnswer} has dropped the rest.
 */
export type MasccAsk = (input: HookInput) => Promise<string | undefined>;

/**
 * What Claude Code gets when the permission hook allowed a tool call and mascc was asked: the
 * permission hook's own decision, with mascc's message as `additionalContext`. Only that message
 * comes from mascc. The decision, its reason, and anything else stay the permission hook's, so
 * mascc can neither allow nor deny a tool call, nor stop the turn.
 */
function withContext(decision: HookJSONOutput, context: string | undefined): HookJSONOutput {
  const output = "hookSpecificOutput" in decision ? decision.hookSpecificOutput : undefined;
  if (!context || output?.hookEventName !== "PreToolUse") return decision;
  const own = output.additionalContext;
  return {
    ...decision,
    hookSpecificOutput: {
      ...output,
      additionalContext: own ? `${own}\n\n${context}` : context,
    },
  };
}

function allows(decision: HookJSONOutput): boolean {
  const output = "hookSpecificOutput" in decision ? decision.hookSpecificOutput : undefined;
  return (
    output?.hookEventName === "PreToolUse" &&
    "permissionDecision" in output &&
    output.permissionDecision === "allow"
  );
}

/**
 * The one PreToolUse callback of an attached Attempt: the permission hook decides, and mascc
 * hears only of the calls it allowed. A call the permission hook did not allow never reaches
 * mascc. mascc's message, when it has one, joins the allowed call as context.
 */
export function observedPermissionHook(permission: HookCallback, ask: MasccAsk): HookCallback {
  return async (input, ...rest) => {
    const decision = await permission(input, ...rest);
    if (!allows(decision)) return decision;
    let context: string | undefined;
    try {
      context = await ask(input);
    } catch {
      context = undefined;
    }
    return withContext(decision, context);
  };
}

/** The events mascc hears besides PreToolUse, where the Agent SDK in use has them: PostToolBatch
 * is newer than the others. Each takes `additionalContext` in its answer. Claude Code is killed after the final result, so Stop and SessionEnd
 * would not arrive reliably and are left out; capture does not depend on them. */
export const MASCC_OBSERVED_EVENTS: readonly string[] = [
  "PostToolUse",
  "PostToolUseFailure",
  "PostToolBatch",
  "SessionStart",
  "UserPromptSubmit",
];

/**
 * Callbacks that tell mascc of each observed event. Each gives Claude Code mascc's message as
 * the event's `additionalContext`, which every observed event takes, and nothing else.
 */
export function masccObservers(
  ask: MasccAsk,
  known: readonly string[] = HOOK_EVENTS,
): Partial<Record<HookEvent, HookCallbackMatcher[]>> {
  const observe: HookCallback = async (input) => {
    let context: string | undefined;
    try {
      context = await ask(input);
    } catch {
      context = undefined;
    }
    const event = input.hook_event_name;
    if (!context || !MASCC_OBSERVED_EVENTS.includes(event)) return {};
    return {
      hookSpecificOutput: { hookEventName: event, additionalContext: context },
    } as HookJSONOutput;
  };
  return Object.fromEntries(
    MASCC_OBSERVED_EVENTS.filter((event) => known.includes(event)).map((event) => [
      event,
      [{ hooks: [observe] }],
    ]),
  );
}

/**
 * The Attempt's hooks: the permission hook alone, or, when the checkout is attached to mascc
 * (`ask`), the permission hook with mascc behind it and the observers around it. mascc adds
 * context to what the model sees and decides nothing.
 */
export function attemptHooks(
  permission: HookCallback,
  ask: MasccAsk | undefined,
): Partial<Record<HookEvent, HookCallbackMatcher[]>> {
  if (!ask) return { PreToolUse: [{ hooks: [permission] }] };
  return {
    ...masccObservers(ask),
    PreToolUse: [{ hooks: [observedPermissionHook(permission, ask)] }],
  };
}
