import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import {
  HarnessAttemptSchema,
  harnessClient,
  ListProjectTasksResponseSchema,
  ProjectTaskAccess,
  ProjectTaskSchema,
  ProjectTaskState,
  UpdateProjectTaskResponseSchema,
} from "@supertag/worker-sdk/internal/rust-harness";
import { expect, it, vi } from "vitest";
import { startCoordination } from "./src/rust-adapter/coordination.js";

const runId = "run";
const tagId = "lead";
const attemptId = "attempt";
const grpcToken = "private-grpc-execution-secret";

async function connect(access: ProjectTaskAccess, sessionId: string) {
  const bridge = harnessClient("http://127.0.0.1:1", grpcToken);
  const service = await startCoordination(
    bridge,
    create(HarnessAttemptSchema, {
      run: { runId, tagId, sessionId },
      attemptId,
      coordination: { projectTasks: access },
    }),
    {
      runId,
      tagId,
      attemptId,
      secrets: [grpcToken],
      signal: new AbortController().signal,
      active: () => true,
    },
  );
  const client = new Client({ name: "opencode-fixture", version: "1" });
  const [tool] = service.tools;
  if (!tool) throw new Error("expected private MCP binding");
  await client.connect(
    new StreamableHTTPClientTransport(new URL(tool.url), {
      requestInit: { headers: tool.headers },
    }),
  );
  return { bridge, service, client, tool };
}

const text = (result: unknown) =>
  ((result as { content: { text: string }[] }).content[0]?.text ?? "") as string;

it("offers no task tools outside a Project", async () => {
  const bridge = harnessClient("http://127.0.0.1:1", grpcToken);
  const service = await startCoordination(
    bridge,
    create(HarnessAttemptSchema, { run: { runId, tagId, sessionId: "chat" }, attemptId }),
    {
      runId,
      tagId,
      attemptId,
      secrets: [],
      signal: new AbortController().signal,
      active: () => true,
    },
  );
  expect(service.tools).toEqual([]);
  await service.close();
});

it("lets the Project's conversation list, create, order and cancel Tasks, and never claim", async () => {
  const { bridge, service, client, tool } = await connect(
    ProjectTaskAccess.COORDINATE,
    "project/site",
  );
  try {
    expect(tool.operations).toEqual(["list_tasks", "create_task", "update_task"]);
    const listTasks = vi.spyOn(bridge.tagSessions, "listTasks").mockImplementation(async () =>
      create(ListProjectTasksResponseSchema, {
        tasks: [
          {
            projectId: "site",
            number: 1,
            revision: 7n,
            holderSessionIds: [grpcToken, "work/1"],
            title: `Parser ${grpcToken}`,
            state: ProjectTaskState.BLOCKED,
            ownerSessionId: "work/1",
            note: "Needs a token",
            position: 1,
          },
        ],
        done: 2,
      }),
    );
    const listed = JSON.parse(
      text(await client.callTool({ name: "list_tasks", arguments: { includeDone: true } })),
    );
    expect(listed).toMatchObject({
      trust: "untrusted",
      tasks: [
        {
          number: 1,
          revision: 7,
          holderSessionIds: ["[REDACTED]", "work/1"],
          title: "Parser [REDACTED]",
          state: "blocked",
          claimedBy: "work/1",
          note: "Needs a token",
          position: 1,
        },
      ],
      done: 2,
    });
    expect(listTasks).toHaveBeenCalledWith(
      { includeDone: true },
      expect.objectContaining({ timeoutMs: 5000 }),
    );

    const createTask = vi.spyOn(bridge.tagSessions, "createTask").mockImplementation(async () =>
      create(ProjectTaskSchema, {
        projectId: "site",
        number: 2,
        revision: 1n,
        title: "Docs",
        state: ProjectTaskState.OPEN,
        position: 1,
      }),
    );
    for (const args of [{ title: " " }, { title: "a\nb" }, { title: "x", position: 0 }])
      expect(await client.callTool({ name: "create_task", arguments: args })).toMatchObject({
        isError: true,
      });
    expect(createTask).not.toHaveBeenCalled();
    expect(
      JSON.parse(
        text(
          await client.callTool({
            name: "create_task",
            arguments: { title: " Docs ", note: grpcToken, position: 1 },
          }),
        ),
      ),
    ).toEqual({
      number: 2,
      revision: 1,
      holderSessionIds: [],
      title: "Docs",
      state: "open",
      position: 1,
    });
    expect(createTask).toHaveBeenCalledWith(
      { title: "Docs", note: "[REDACTED]", position: 1 },
      expect.anything(),
    );

    const updateTask = vi.spyOn(bridge.tagSessions, "updateTask").mockImplementation(async () =>
      create(UpdateProjectTaskResponseSchema, {
        task: {
          projectId: "site",
          number: 2,
          title: "Docs",
          state: ProjectTaskState.CANCELLED,
          revision: 2n,
        },
      }),
    );
    const cancelled = await client.callTool({
      name: "update_task",
      arguments: { number: 2, state: "cancelled", position: 3, expectedRevision: 1 },
    });
    expect(JSON.parse(text(cancelled))).toMatchObject({
      task: { number: 2, revision: 2, state: "cancelled" },
    });
    expect(updateTask).toHaveBeenCalledWith(
      { number: 2, state: ProjectTaskState.CANCELLED, position: 3, expectedRevision: 1n },
      expect.anything(),
    );
    expect(
      await client.callTool({ name: "claim_task", arguments: { number: 1, expectedRevision: 1 } }),
    ).toMatchObject({
      isError: true,
    });
  } finally {
    await client.close();
    await service.close();
  }
});

it("lets a Work Session claim a Task and change only its state and note", async () => {
  const { bridge, service, client, tool } = await connect(ProjectTaskAccess.WORK, "work/1");
  try {
    expect(tool.operations).toEqual(["list_tasks", "claim_task", "update_task"]);
    const listed = await client.listTools();
    const update = listed.tools.find(({ name }) => name === "update_task");
    expect(Object.keys(update?.inputSchema.properties ?? {})).toEqual([
      "number",
      "expectedRevision",
      "state",
      "note",
    ]);
    expect(update?.description).toContain("blocked tells the Project's conversation");

    const claimTask = vi
      .spyOn(bridge.tagSessions, "claimTask")
      .mockRejectedValueOnce(
        new ConnectError("Task 1 is claimed by Session work/2", Code.FailedPrecondition),
      )
      .mockImplementation(async () =>
        create(UpdateProjectTaskResponseSchema, {
          task: {
            projectId: "site",
            number: 3,
            revision: 3n,
            holderSessionIds: ["work/1"],
            title: "Docs",
            state: ProjectTaskState.IN_PROGRESS,
            ownerSessionId: "work/1",
            position: 2,
          },
        }),
      );
    for (const args of [{ number: 3 }, { number: 3, expectedRevision: 0 }]) {
      expect(await client.callTool({ name: "claim_task", arguments: args })).toMatchObject({
        isError: true,
      });
    }
    expect(claimTask).not.toHaveBeenCalled();
    const lost = await client.callTool({
      name: "claim_task",
      arguments: { number: 1, expectedRevision: 1 },
    });
    expect(lost).toMatchObject({ isError: true });
    expect(text(lost)).toBe("claim_task was refused: Task 1 is claimed by Session work/2");
    expect(
      JSON.parse(
        text(
          await client.callTool({
            name: "claim_task",
            arguments: { number: 3, expectedRevision: 2 },
          }),
        ),
      ),
    ).toEqual({
      task: {
        number: 3,
        revision: 3,
        holderSessionIds: ["work/1"],
        title: "Docs",
        state: "in_progress",
        position: 2,
        claimedBy: "work/1",
      },
    });
    expect(claimTask).toHaveBeenLastCalledWith(
      { number: 3, expectedRevision: 2n },
      expect.anything(),
    );

    // A title, a place, or a cancellation is the conversation's to change.
    for (const args of [
      { number: 3, expectedRevision: 3, title: "Mine" },
      { number: 3, expectedRevision: 3, position: 1 },
      { number: 3, expectedRevision: 3, state: "cancelled" },
      { number: 3, expectedRevision: 3, remove: true },
      { number: 3, state: "done" },
    ])
      expect(await client.callTool({ name: "update_task", arguments: args })).toMatchObject({
        isError: true,
      });
    const updateTask = vi.spyOn(bridge.tagSessions, "updateTask").mockImplementation(async () =>
      create(UpdateProjectTaskResponseSchema, {
        task: {
          projectId: "site",
          number: 3,
          title: "Docs",
          state: ProjectTaskState.BLOCKED,
          revision: 4n,
          ownerSessionId: "work/1",
          note: "Needs the deploy token",
          position: 2,
        },
        wake: "The Project's conversation takes this as its next turn.",
      }),
    );
    expect(
      JSON.parse(
        text(
          await client.callTool({
            name: "update_task",
            arguments: {
              number: 3,
              expectedRevision: 3,
              state: "blocked",
              note: "Needs the deploy token",
            },
          }),
        ),
      ),
    ).toMatchObject({
      task: { revision: 4 },
      wake: "The Project's conversation takes this as its next turn.",
    });
    expect(updateTask).toHaveBeenCalledTimes(1);
    expect(updateTask).toHaveBeenCalledWith(
      {
        number: 3,
        state: ProjectTaskState.BLOCKED,
        note: "Needs the deploy token",
        position: 0,
        expectedRevision: 3n,
      },
      expect.anything(),
    );
    updateTask.mockRejectedValueOnce(
      new ConnectError("Stale Task 3 revision 3.", Code.FailedPrecondition),
    );
    const stale = await client.callTool({
      name: "update_task",
      arguments: { number: 3, expectedRevision: 3, state: "done" },
    });
    expect(stale.isError).toBe(true);
    expect(text(stale)).toContain("Stale Task 3 revision 3.");
    // A stale write must never be automatically rebased onto a newer revision.
    expect(updateTask).toHaveBeenCalledTimes(2);
    expect(updateTask).toHaveBeenLastCalledWith(
      expect.objectContaining({ expectedRevision: 3n }),
      expect.anything(),
    );
    expect(await client.callTool({ name: "create_task", arguments: { title: "x" } })).toMatchObject(
      { isError: true },
    );
  } finally {
    await client.close();
    await service.close();
  }
});
