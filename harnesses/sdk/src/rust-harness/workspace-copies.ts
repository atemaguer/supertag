import type { WorkspaceSpec } from "./gen/supertag/runtime/v2/runtime_pb.js";

/** A directory beside the checkout that the harness may read, and write when `readWrite`. */
export interface WorkspaceCopy {
  readonly destination: string;
  readonly readWrite: boolean;
}

/**
 * The directories beside a local Task's checkout: the Workspace Volume copies the Worker Host
 * staged, and its Workspace references, which are always read-only. A reference the Worker Host
 * did not check out has no destination and is left out.
 */
export function workspaceCopies(workspace: WorkspaceSpec | undefined): WorkspaceCopy[] {
  return [
    ...(workspace?.mounts ?? []).map(({ destination, readWrite }) => ({ destination, readWrite })),
    ...(workspace?.references ?? [])
      .filter((reference) => reference.destination !== "")
      .map((reference) => ({ destination: reference.destination, readWrite: false })),
  ];
}
