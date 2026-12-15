import {
  type ProjectOverview as Overview,
  ProjectAttentionKind,
  ProjectSessionStage,
  ProjectSessionStatus,
} from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/project_overview_pb";
import { ProjectTaskState } from "../../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb";
import type { ProjectLine, ProjectOverview } from "../model/project-overview";
import { enumName } from "./convert";
import { project } from "./coordination";
import { rpc } from "./errors";
import type { GatewayClient } from "./sdk";
import { CALL } from "./session";

function line(text: string, runId?: string): ProjectLine {
  return runId ? { text, runId } : { text };
}

export function overview(read: Overview, projectId: string): ProjectOverview {
  if (!read.project || read.project.projectId !== projectId)
    throw "The Gateway returned a different Project.";
  const record = project(read.project);
  const attention = read.attention.map((item) => line(item.message, item.runId));
  const results: ProjectLine[] = [];
  if (record.completionSummary) results.push(line(record.completionSummary));
  const work = new Map(read.sessions.map((session) => [session.sessionId, session]));
  for (const session of read.sessions) {
    const name = session.owner ? record.ownerTagId : session.title || session.sessionId;
    if (session.stage === ProjectSessionStage.WAITING_ON_PERSON) {
      const reason = [!session.owner && session.question, session.approval]
        .filter(Boolean)
        .join(" · ");
      if (reason)
        attention.push(
          line([name, reason, session.waitingOn].filter(Boolean).join(" · "), session.latestRunId),
        );
    }
    // A finished Run or a commit alone does not establish review or landing.
    const stage =
      session.stage === ProjectSessionStage.IN_REVIEW
        ? "in review"
        : session.stage === ProjectSessionStage.LANDED
          ? "landed"
          : enumName(ProjectSessionStatus, session.status).replaceAll("_", " ");
    const progress = [name, stage, session.landing, session.failure?.message || session.summary]
      .filter(Boolean)
      .join(" · ");
    results.push(line(progress, session.latestRunId));
    if (session.delivery?.runId && session.delivery.runId !== session.latestRunId) {
      results.push(
        line(`${name} · delivery to ${session.delivery.workspaceId}`, session.delivery.runId),
      );
    }
  }
  if (read.totalSessions > read.sessions.length)
    results.push(line(`Showing ${read.sessions.length} of ${read.totalSessions} Sessions`));
  const planned = read.tasks.map((task) => {
    const state = enumName(ProjectTaskState, task.state).replaceAll("_", " ");
    const owner = work.get(task.ownerSessionId);
    return line(
      [`#${task.number} ${task.title}`, state, owner?.title || task.ownerSessionId, task.note]
        .filter(Boolean)
        .join(" · "),
      owner?.latestRunId,
    );
  });
  if (read.doneTasks) planned.push(line(`${read.doneTasks} done`));
  return {
    project: record,
    canApprove:
      record.status === "ready_for_review" &&
      read.attention.some((item) => item.kind === ProjectAttentionKind.REVIEW),
    sections: [
      { heading: "Needs attention", lines: attention },
      { heading: "Results", lines: results },
      { heading: "Planned work", lines: planned },
    ].filter((section) => section.lines.length),
  };
}

export async function getProjectOverview(client: GatewayClient, projectId: string) {
  return overview(
    await rpc(() => client.projectOverviews.getProjectOverview({ projectId, limit: 1 }, CALL)),
    projectId,
  );
}
