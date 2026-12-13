import {
  COORDINATION_SERVER,
  type CoordinationScope,
  type HarnessRun,
  type harnessClient,
  startCoordinationHttp,
} from "@supertag/worker-sdk/internal/rust-harness";

export async function startCoordination(
  bridge: ReturnType<typeof harnessClient>,
  run: HarnessRun,
  scope: CoordinationScope,
  /** mascc's conflict warnings reach this turn, so it has `message_session` from its start. */
  conflictWarnings = false,
) {
  const { server, waitingApprovalIds, projectReport, quietNote, close } =
    await startCoordinationHttp(bridge, run, scope, "opencode", conflictWarnings);
  return {
    tools: server
      ? [
          {
            name: COORDINATION_SERVER,
            url: server.url,
            headers: server.headers,
            operations: server.toolNames,
            audience: "manager" as const,
          },
        ]
      : [],
    waitingApprovalIds,
    projectReport,
    quietNote,
    close,
  };
}
