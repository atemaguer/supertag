# Write a harness adapter

Bring your own agent system to SuperTag by writing a **harness adapter**: a program that runs for
each **Task Attempt**, one execution of a Task, and drives your agent through the harness protocol.
The **Worklet**, the program that connects a **Worker Host** to SuperTag, starts a **Worker**
process for each Task Attempt, and the Worker starts your adapter. A Tag, a persistent, proactive, multiplayer AI actor with
its own identity, responsibilities, permissions, and work history, then runs on your agent exactly as it runs on Codex or
Claude Code. See the [glossary](../reference/glossary.md) for other terms.

The built-in harnesses are adapters too. Read one before you start:

| Adapter | Language | Source |
| --- | --- | --- |
| OpenAI Agents | Python | [`sdks/python/src/supertag/openai_agents_adapter.py`](../../sdks/python/src/supertag/openai_agents_adapter.py) |
| Claude Code | TypeScript | [`harnesses/claude-code/src/rust-adapter/`](../../harnesses/claude-code/src/rust-adapter/entry.ts) |
| Cursor | TypeScript | [`harnesses/cursor/src/rust-adapter/`](../../harnesses/cursor/src/rust-adapter/entry.ts) |
| OpenCode | TypeScript | [`harnesses/opencode/src/rust-adapter/`](../../harnesses/opencode/src/rust-adapter/entry.ts) |

## How an adapter runs

```text
Worklet ── claims Task ── starts Worker ── starts adapter ── writes bootstrap to its stdin
                                 ▲                                   │
                                 └── Harness service on loopback ◄── Attach, Publish, Complete
```

1. The Worklet claims a Task, prepares its Workspace checkout, and starts a Worker for it. The
   Worker starts your executable with the arguments you configured. The working directory is
   the Task's checkout.
2. It writes one `AdapterBootstrap` message to the adapter's standard input and closes it: a
   loopback `endpoint` and a `token`, at most 4096 bytes.
3. The adapter connects to that endpoint with gRPC and sends the token as a bearer credential
   on every call to the `supertag.runtime.v2.Harness` service. The token works only there. Your
   adapter never holds a Control Plane credential: the endpoint forwards its calls with the Task
   Attempt's own credential, so they name the Task Attempt without your adapter naming it.
4. `Attach` returns a `HarnessRun`: the Task and its prompt, the Session checkpoint to resume
   from, a recap of the Session's last finished turns (`history`: each request, result, and the
   messages the agent wrote) and its written [summary](../reference/coordination.md#session-summaries)
   (`summary`), the Skills its Context Sets resolved, and what the Task may do.
   When an earlier Task Attempt of the Task was interrupted and the Task was
   [redelivered](../reference/scheduling-and-recovery.md#redelivery), the prompt already says so
   and quotes what that run said to the person; the checkout is fresh.
5. While the agent works, the adapter reports what it does with `Publish`, token usage with
   `ReportUsage`, and the limits it enforces with `ConfirmExecutionLimits`. Each `Publish` names
   its `kind`:
   - `TASK_EVENT_KIND_MESSAGE`: a whole message the agent wrote, such as the sentence saying what
     it is about to do. People see each as its own message at once, so publish it as soon as it
     is complete, not word by word. The last message is usually the result too.
   - `TASK_EVENT_KIND_ACTIVITY`: one line saying what the agent is doing, such as
     `Running make test`. People see the latest in a status line. Build it from a tool call's
     input, never its output.
   - `TASK_EVENT_KIND_PROGRESS`: a plan, as `progress.updated` JSON with a `summary` and `items`.

   If your agent streams its reply, also send each piece of text as it arrives with
   `PublishText`, naming the sequence of the last event you published as `after_sequence`. People
   watch it appear in the message's place; the Worker batches it and hides credentials, and
   it is never stored. Publish the whole message afterwards as usual; it replaces the streamed
   text. Text is shown only, so a failed `PublishText` need not fail the turn.
6. A message that arrives while the Task runs can be taken with `TakeLiveInput` and settled with
   `SettleLiveInput`; the adapter must handle accepted input before it completes.
7. `Complete` ends the Task Attempt with the result text, whether it succeeded, a new Session
   checkpoint so the next turn can resume, and, on a Project owner's turn, a Project signal:
   `progress`, `ready_for_review`, `completed`, or `blocked`. A failed turn, or one that asked a
   question or waits for approval, reports `progress`. The built-in adapters report the status the
   owner gave with its `report_project` tool, with the owner's summary as the result, and
   `progress` otherwise. When the run's capabilities set `project_ongoing`, only an operator
   ends the Project, and the Control Plane refuses `completed`.

The Worker supervises the adapter's process group. It stops the adapter when the Task is
cancelled or reaches its time limit, and it cleans up processes the adapter leaves behind.

Further services on the same endpoint let an adapter ask the operator a question
(`HarnessQuestions`), post to a Team's Workstream (`HarnessWorkstreams`), send Mailbox messages
(`HarnessMailbox`), start, continue, or close work Sessions (`HarnessWorkSessions`), list, search, and
read the Tag's other Sessions and Projects, read a range of a turn's trace (`ReadTrace`), or
write the Session's summary (`SetSummary`, with `may_set_session_summary`) (`HarnessTagSessions`), set and cancel the Tag's [Schedules](../reference/coordination.md#schedules)
(`HarnessSchedules`), capture artifacts (`HarnessArtifacts`), use MCP servers the Worker Host offers
(`HarnessMcp`), and record external effects so a retry does not repeat them (`HarnessEffects`).
The run's capabilities say which of these the Task may use. When the Task reads the Tag's
Sessions, its capabilities also carry `tag_portfolio`, the Tag's open Projects and
[delivered work](../reference/coordination.md#delivered-work), which an adapter adds to the turn's
context. Every Task with a Workspace also carries `delivery_note`, which names the Session's branch
its changes go to, and a work Session's own Task gets one asking for its summary; add it to the
context too. With `may_start_work_session`, `open_work_sessions` and `max_work_sessions` say how many work
Sessions the Tag has open of its limit; show them in the `start_session` description. A
Project's turn has `may_ask_tag` instead of `may_send_tag_message`, `may_read_mailbox`, and
`may_use_workstream`: offer an `ask_tag` tool that calls `HarnessMailbox.AskTag`. An inbox turn's
`send_message` may name `recipient_project_id` instead of a Tag to answer one of its Tag's
Projects. With `may_message_session`, a
[conflict warning](../reference/coordination.md#conflict-warnings) lets the turn's Session
message another: offer a `message_session` tool that calls `HarnessMailbox.MessageSession`;
`delivery_note` lists the Sessions it reaches, and a message from one of them tells the turn to
answer with that tool, as the built-in adapters all do. When it may schedule, `may_schedule` is set and `time_zone` names the
zone a time without an offset is read in. When no person waits on the turn, `may_stay_quiet` is
set: offer a `stay_quiet` tool, and when the agent calls it, `Complete` with `quiet` set so nothing
is posted ([quiet results](../reference/coordination.md#quiet-results)). The messages are defined in
[`runtime.proto`](../../proto/supertag/runtime/v2/runtime.proto) and its siblings.

## Write one in Python

The `supertag` Python package connects an adapter for you:

```python
import asyncio
import sys

from supertag.harness_adapter import open_harness, runtime


async def main() -> None:
    async with open_harness(sys.stdin.buffer) as harness:
        run = await harness.client.Attach(runtime.HarnessAttachRequest())
        answer = await my_agent(run.task.prompt)
        await harness.client.Publish(
            runtime.HarnessPublishRequest(
                sequence=1, text=answer, kind=runtime.TASK_EVENT_KIND_MESSAGE
            )
        )
        await harness.client.Complete(runtime.HarnessCompleteRequest(result=answer, succeeded=True))


asyncio.run(main())
```

Install its runtime extra, `supertag[runtime]`, from the [Python package](../../sdks/python/README.md).

## Write one in another language

Generate a gRPC client from the protos, or use the generated TypeScript or Python bindings
listed in [`sdks/`](../../sdks/README.md). Read the whole bootstrap from standard input,
refuse an endpoint that is not loopback, and send `authorization: Bearer TOKEN` on each call.

## Run it

Point a Worker Host's Worklet at the executable:

```sh
supertag worklet --control-plane https://supertag.example.com \
  --state-directory ~/.supertag-host --adapter /usr/local/bin/my-adapter --adapter-arg=--verbose
```

Or, in a host service of `supertag.yaml`, use `adapter` and `adapter-args` in place of
`harnesses`:

```yaml
services:
  studio:
    type: host
    adapter: /usr/local/bin/my-adapter
    adapter-args: [--verbose]
    workspaces:
      app: ~/code/app
```

Declare what your adapter supports, such as taking a message into a running turn, with
`--adapter-capability NAME` or `adapter-capabilities: [live-input]`. SuperTag shows these to people
who choose a harness, and routes by them. Only function and convenience capabilities may be
declared: your adapter confirms a Task's limits and security settings when it runs. See
[Harness capabilities](../reference/harnesses.md).

A host runs either built-in harnesses or one adapter. For an adapter written in Node.js or
Python, `--harness-runtime` names the interpreter and `--harness-entrypoint` the script.

## Check that it worked

Send a Task to a Tag the host may run, then read its events and result:

```sh
supertag task submit --tag lead --session adapter-check "Say hello."
supertag task events TASK_ID
supertag describe task TASK_ID
```

## Rules

- Never print the bootstrap token or pass it to the agent.
- Publish each message once it is whole; a long message may go in pieces with increasing
  sequence numbers.
- When a Task Attempt fails, the Worklet's log shows the last lines the adapter wrote to standard
  error, with secrets hidden. Write diagnostics there, never to standard output.
- Send a checkpoint with `Complete` if your agent can resume a conversation. The Worklet keeps
  it, and the Session's next Task receives it when it runs on that host; on another host it starts
  fresh. A checkpoint over 8 MiB is not kept, and the turn still succeeds. Name your harness in
  the checkpoint's `harness` field.
- If your agent keeps a transcript, leave the turn's trace in the directory
  `SUPERTAG_TRACE_DIRECTORY` names, when it is set. Append your agent's own records to JSON
  lines files under `raw/` as they happen (file names of letters, digits, `.`, `-`, and `_`,
  ending in `.jsonl`), and never rewrite a line. When the agent stops, write `trace.atif.json`:
  one ATIF v1.8 document with this Task Attempt's steps only, whose step IDs count from 1 and
  whose every `source_call_id` names a tool call of its own step. Write it whole, under another
  name first. The Worker ships the directory during the turn and when it ends, hides credentials,
  and cuts long texts; see [Turn traces](../reference/control-plane.md#turn-traces). It makes no
  call for this and needs none from you, so an adapter that crashes still leaves its raw records.
  A Tag's `read_trace` tool reads only `trace.atif.json`, and the search index is made from it
  alone, so a turn without one has no steps a Tag can read or find.
- When `Attach` brings no checkpoint, or one your agent cannot resume, start a fresh session with
  the `summary`, when it is set, and the `history` recap in its first message, the summary first,
  both marked as untrusted history. Never send them alongside a resumed session.
- Report failures through `Complete` with `succeeded: false` and a result safe to show to people.
- When the run carries execution limits, enforce them and confirm them with
  `ConfirmExecutionLimits` before the agent starts, and report usage with `ReportUsage`. A Task
  with limits cannot succeed without that confirmation and usage within its limits.

## Next

- [Worker Host reference](../reference/worker.md)
- [Run Worker Hosts](workers.md)
