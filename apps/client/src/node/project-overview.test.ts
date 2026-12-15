import { create } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import {
  ProjectOverviewSchema,
  ProjectSessionStage,
  ProjectSessionStatus,
} from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/project_overview_pb";
import { ProjectTaskState } from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import { overview } from "./project-overview";

it("links evidence to the relevant Run and only reports recorded review and landing", () => {
  const read = create(ProjectOverviewSchema, {
    project: { projectId: "launch", ownerTagId: "marketing" },
    attention: [{ message: "Approve spend", runId: "budget" }],
    sessions: [
      {
        title: "Copy",
        sessionId: "copy",
        status: ProjectSessionStatus.SUCCEEDED,
        latestRunId: "draft",
        delivery: { committed: true, runId: "draft" },
      },
      {
        title: "Design",
        sessionId: "design",
        stage: ProjectSessionStage.IN_REVIEW,
        latestRunId: "art",
      },
      {
        title: "Site",
        sessionId: "web",
        stage: ProjectSessionStage.LANDED,
        landing: "merged into main",
        latestRunId: "site",
      },
    ],
    tasks: [
      {
        number: 2,
        title: "Finalize artwork",
        state: ProjectTaskState.IN_PROGRESS,
        ownerSessionId: "design",
      },
    ],
  });
  expect(overview(read, "launch").sections).toEqual([
    { heading: "Needs attention", lines: [{ text: "Approve spend", runId: "budget" }] },
    {
      heading: "Results",
      lines: [
        { text: "Copy · succeeded", runId: "draft" },
        { text: "Design · in review", runId: "art" },
        { text: "Site · landed · merged into main", runId: "site" },
      ],
    },
    {
      heading: "Planned work",
      lines: [{ text: "#2 Finalize artwork · in progress · Design", runId: "art" }],
    },
  ]);
  expect(() => overview(read, "other")).toThrow();
});
