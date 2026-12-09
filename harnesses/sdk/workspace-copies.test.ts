import { create } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import {
  WorkspaceCopyMountSchema,
  WorkspaceReferenceSchema,
  WorkspaceSpecSchema,
} from "./src/rust-harness/gen/supertag/runtime/v2/runtime_pb.js";
import { workspaceCopies } from "./src/rust-harness/workspace-copies.js";

it("reads Volume copies as staged and every checked-out reference as read-only", () => {
  const workspace = create(WorkspaceSpecSchema, {
    workspaceId: "web",
    mounts: [
      create(WorkspaceCopyMountSchema, { destination: "/data/fixtures", readWrite: true }),
      create(WorkspaceCopyMountSchema, { destination: "/data/reference" }),
    ],
    references: [
      create(WorkspaceReferenceSchema, { workspaceId: "api", destination: "/state/api" }),
      // The Worker Host did not check this one out, so the harness gets no path for it.
      create(WorkspaceReferenceSchema, { workspaceId: "protos" }),
    ],
  });
  expect(workspaceCopies(workspace)).toEqual([
    { destination: "/data/fixtures", readWrite: true },
    { destination: "/data/reference", readWrite: false },
    { destination: "/state/api", readWrite: false },
  ]);
  expect(workspaceCopies(undefined)).toEqual([]);
});
