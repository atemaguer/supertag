import { createHash } from "node:crypto";
import { create } from "@bufbuild/protobuf";
import {
  RunSchema,
  SessionCheckpointSchema,
  WorkspaceSpecSchema,
} from "@supertag/worker-sdk/internal/rust-harness";
import { describe, expect, it } from "vitest";
import type { PortableCursorSessionState } from "./src/portable-session-state.js";
import { createCheckpoint, restoreCheckpoint } from "./src/rust-adapter/checkpoint.js";

const run = create(RunSchema, {
  tagId: "tag",
  sessionId: "session",
  workspace: { workspaceId: "checkout", baseCommit: "initial" },
});
const portable: PortableCursorSessionState = {
  version: 1,
  agentId: "agent-example",
  files: [
    {
      name: "agents.ndjson",
      text: '{"agentId":"agent-example","cwd":"/previous/checkout"}\n',
    },
    { name: "runs.ndjson", text: "" },
    { name: "run_events.ndjson", text: "" },
    { name: "checkpoints.ndjson", text: "" },
  ],
};
const checkpoint = create(SessionCheckpointSchema, createCheckpoint(run, portable));

describe("Cursor checkpoints in the Rust runtime", () => {
  it("resumes the authorized Workspace across checkouts and uses replay when the Workspace changes", () => {
    expect(
      restoreCheckpoint(checkpoint, {
        ...run,
        workspace: create(WorkspaceSpecSchema, { workspaceId: "checkout", baseCommit: "later" }),
      }),
    ).toEqual(portable);
    expect(
      restoreCheckpoint(checkpoint, {
        ...run,
        workspace: create(WorkspaceSpecSchema, { workspaceId: "another" }),
      }),
    ).toBeUndefined();
    expect(restoreCheckpoint({ ...checkpoint, harness: "claude-code" }, run)).toBeUndefined();
  });

  it("refuses corruption, a foreign Tag or Session, and mismatched execution mode", () => {
    expect(() => restoreCheckpoint({ ...checkpoint, sha256: "bad" }, run)).toThrow(
      "Incompatible or damaged Cursor checkpoint",
    );
    for (const scope of [{ tagId: "another" }, { sessionId: "another" }])
      expect(() => restoreCheckpoint(checkpoint, { ...run, ...scope })).toThrow(
        "Cursor checkpoint belongs to another",
      );
    const payload = Buffer.from(
      JSON.stringify({ tagId: run.tagId, sessionId: run.sessionId, mode: "remote", portable }),
    );
    const forged = {
      ...checkpoint,
      payload,
      sha256: createHash("sha256").update(payload).digest("hex"),
    };
    expect(() => restoreCheckpoint(forged, run)).toThrow("Cursor checkpoint belongs to another");
  });
});
