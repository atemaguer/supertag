import { createHash } from "node:crypto";
import { create } from "@bufbuild/protobuf";
import {
  type Run,
  redact,
  type SessionCheckpoint,
  SessionCheckpointSchema,
} from "@supertag/worker-sdk/internal/rust-harness";
import { type ClaudeTranscript, readClaudeTranscripts } from "../session-store.js";

const FORMAT = "claude-agent-sdk-v2";
/** Matches the Rust `MAX_RESUMED_CHECKPOINT_BYTES`: a larger checkpoint is never resumed. */
const MAX_BYTES = 8 * 1024 * 1024;
type Binding = Pick<Run, "tagId" | "sessionId">;
interface Archive {
  version: 1;
  tagId: string;
  sessionId: string;
  nativeSessionId: string;
  transcripts: ClaudeTranscript[];
  totalCostUsd?: number;
  /** The built-in tools the native Session was offered, sorted. Claude Code keeps a resumed
   * Session's original tools, so a turn offered other tools starts fresh from the recap. */
  tools?: string[];
  /** The credential profile the native Session began under; absent for the host's own sign-in. */
  credentialProfile?: string;
}

function digest(payload: Uint8Array): string {
  return createHash("sha256").update(payload).digest("hex");
}

function archive(value: unknown, binding: Binding): Archive {
  if (!value || typeof value !== "object") throw new Error("Invalid Claude checkpoint");
  const item = value as Partial<Archive>;
  if (
    item.version !== 1 ||
    item.tagId !== binding.tagId ||
    item.sessionId !== binding.sessionId ||
    typeof item.nativeSessionId !== "string" ||
    !/^[a-zA-Z0-9-]{1,100}$/.test(item.nativeSessionId) ||
    (item.totalCostUsd !== undefined && !validUsd(item.totalCostUsd)) ||
    (item.tools !== undefined &&
      (!Array.isArray(item.tools) ||
        item.tools.length > 64 ||
        !item.tools.every((tool) => typeof tool === "string" && /^[A-Za-z0-9_]{1,64}$/.test(tool)))) ||
    (item.credentialProfile !== undefined &&
      (typeof item.credentialProfile !== "string" ||
        !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(item.credentialProfile)))
  )
    throw new Error("Claude checkpoint belongs to another Session or format");
  const transcripts = readClaudeTranscripts(item.transcripts);
  if (
    !transcripts?.some(
      (entry) =>
        entry.sessionId === item.nativeSessionId &&
        entry.subpath === undefined &&
        entry.entries.some((record) => record.type === "assistant"),
    )
  )
    throw new Error("Claude checkpoint has no complete native transcript");
  return {
    version: 1,
    tagId: binding.tagId,
    sessionId: binding.sessionId,
    nativeSessionId: item.nativeSessionId,
    transcripts,
    ...(item.totalCostUsd !== undefined ? { totalCostUsd: item.totalCostUsd } : {}),
    ...(item.tools !== undefined ? { tools: [...item.tools] } : {}),
    ...(item.credentialProfile !== undefined ? { credentialProfile: item.credentialProfile } : {}),
  };
}

/** The built-in tools a turn offers, in the order a checkpoint records them. */
export function toolSet(tools: readonly string[]): string[] {
  return [...new Set(tools)].sort();
}

/** Whether a turn offered `tools` may resume `checkpoint`'s native Session: only when it offers
 * the same built-in tools as the checkpoint records, since a resumed Claude Code Session keeps the
 * tools it started with. */
export function resumable(checkpoint: Archive | undefined, tools: readonly string[]): boolean {
  // A checkpoint that records no tools predates this rule, so its tools are unknown.
  if (!checkpoint || checkpoint.tools === undefined) return false;
  const offered = toolSet(tools);
  return (
    checkpoint.tools.length === offered.length &&
    checkpoint.tools.every((tool, index) => tool === offered[index])
  );
}

export function validUsd(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isFinite(value) &&
    value >= 0 &&
    Number.isSafeInteger(Math.round(value * 100))
  );
}

export function resumedCostUsd(checkpoint: Archive | undefined) {
  // Claude restores the most recent native cost-state for this Session. Its
  // result totals reset when the transcript carries no such record.
  const root = checkpoint?.transcripts.find(
    (entry) => entry.sessionId === checkpoint.nativeSessionId && entry.subpath === undefined,
  );
  const saved = root?.entries.findLast(
    (entry) => entry.type === "cost-state" && entry["sessionId"] === checkpoint?.nativeSessionId,
  );
  if (!saved) return 0;
  const baseline = saved["totalCostUSD"];
  if (
    !validUsd(baseline) ||
    (checkpoint?.totalCostUsd !== undefined && baseline > checkpoint.totalCostUsd)
  )
    throw new Error("Claude checkpoint has unverifiable native cost state");
  return baseline;
}

export function restoreCheckpoint(
  checkpoint: SessionCheckpoint | undefined,
  run: Binding,
  cwd: string,
  credentialProfile?: string,
) {
  if (!checkpoint) return undefined;
  if (
    checkpoint.harness !== "claude-code" ||
    checkpoint.format !== FORMAT ||
    checkpoint.payload.length > MAX_BYTES ||
    digest(checkpoint.payload) !== checkpoint.sha256
  )
    throw new Error("Incompatible or damaged Claude checkpoint; refusing a fresh-session fallback");
  const restored = archive(JSON.parse(Buffer.from(checkpoint.payload).toString("utf8")), run);
  // The provider refuses a native Session of another account, and its transcript is not this
  // account's to see.
  if (restored.credentialProfile !== credentialProfile)
    throw new Error("Claude checkpoint belongs to another credential profile");
  // Only SDK-owned top-level cwd metadata moves. Conversation/tool contents remain verbatim.
  for (const transcript of restored.transcripts)
    for (const entry of transcript.entries)
      if (typeof entry["cwd"] === "string") entry["cwd"] = cwd;
  return restored;
}

export function captureCheckpoint(
  run: Binding,
  nativeSessionId: string,
  transcripts: readonly ClaudeTranscript[],
  secrets: readonly string[],
  totalCostUsd?: number,
  tools?: readonly string[],
  credentialProfile?: string,
) {
  const data = archive(
    {
      version: 1,
      tagId: run.tagId,
      sessionId: run.sessionId,
      nativeSessionId,
      transcripts,
      totalCostUsd,
      ...(tools ? { tools: toolSet(tools) } : {}),
      ...(credentialProfile ? { credentialProfile } : {}),
    },
    run,
  );
  // Redact string values through JSON traversal, so quotes in a secret cannot corrupt the archive.
  const encoded = JSON.stringify(data, (_key, value: unknown) =>
    typeof value === "string" ? redact(value, secrets) : value,
  );
  const payload = Buffer.from(encoded);
  // Too big to resume: the turn keeps no checkpoint, and the next starts from the recap.
  if (payload.length > MAX_BYTES) return undefined;
  return create(SessionCheckpointSchema, {
    harness: "claude-code",
    format: FORMAT,
    payload,
    sha256: digest(payload),
  });
}
