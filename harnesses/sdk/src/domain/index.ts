export * from "./approval.js";
export * from "./artifact-catalog.js";
export * from "./cursor-pricing.js";
export * from "./mcp-grant.js";

/** A collaboration surface that a SurfaceAccount connects. */
export type ConnectedSurfaceProvider = "github" | "lark" | "linear" | "slack" | "teams";

/**
 * Where a conversation happens: a connected surface, or `cli` for a private operator
 * conversation that the Control Plane answers without an external delivery.
 */
export type SurfaceProvider = "cli" | ConnectedSurfaceProvider;

export type JsonRecord = Readonly<Record<string, unknown>>;

export type TaskReferenceRelationship =
  | "changed"
  | "inspected"
  | "mentioned"
  | "originated-in"
  | "produced";

/** Stable, provider-aware identity used for deterministic matching of related work. */
export interface TaskReference {
  readonly provider: SurfaceProvider;
  readonly surfaceAccountId?: string;
  readonly resourceType:
    | "artifact"
    | "channel"
    | "file"
    | "issue"
    | "project"
    | "pull-request"
    | "repository"
    | "thread";
  readonly resourceId?: string;
  readonly reference: string;
  readonly relationship: TaskReferenceRelationship;
}

export interface TaskResult {
  readonly summary: string;
  readonly decisions: readonly {
    readonly text: string;
    readonly status?: "accepted" | "proposed";
  }[];
  readonly changes: readonly {
    readonly summary: string;
    readonly reference?: string;
  }[];
  readonly unresolved: readonly string[];
  readonly references: readonly TaskReference[];
  readonly artifacts: readonly import("./artifact-catalog.js").ArtifactSelection[];
}
