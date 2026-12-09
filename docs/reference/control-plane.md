# SuperTag Control Plane

The **Control Plane** maintains the durable state of an AI
[organization](glossary.md#autonomous-organization) and decides what work it accepts and where
that work runs. [Worker Hosts](glossary.md#worker-host) form the execution side of the system,
each connected by its [Worklet](glossary.md#worklet). A [Gateway](glossary.md#gateway) is the
endpoint clients connect to, and it connects collaboration surfaces.

This page uses these SuperTag terms, each defined in the glossary: [Tag](glossary.md#tag),
[Role](glossary.md#role), [Objective](glossary.md#objective), [Team](glossary.md#team),
[Workstream](glossary.md#workstream), [Task](glossary.md#task),
[Task Attempt](glossary.md#task-attempt), [Session](glossary.md#session),
[Context Set](glossary.md#context-set), [Permission Set](glossary.md#permission-set), and
[Surface Account](glossary.md#surface-account).

## System boundary

```text
Slack / GitHub / Linear / Lark / Teams     CLI / desktop app / applications
                 |                                         |
                 └───────────────> Gateway <───────────────┘
                                        |  forwards calls as a client
                                        v
                        Control Plane: one gRPC API, supertag.runtime.v2
                        - authentication and the role table
                        - admission, policy, and budgets
                        - scheduling, leases, and recovery
                        - durable state and audit (SQLite or PostgreSQL)
                                        ^
                                        | outbound connections
                         Worker Hosts, each running a Worklet
                        - a Worker per Task Attempt: harness adapter and harness
                        - Workspace checkouts
```

The Control Plane owns:

- Tags, Roles, Objectives, Teams, Workstreams, Tasks, Sessions, and Mailboxes;
- Context Sets, Permission Sets, admission, identity, policy, and budgets;
- scheduling, leases, recovery decisions, cancellation, and reconciliation; and
- events and audit history.

It stores no files, with one exception: by default it keeps the [trace](#turn-traces) of each
turn in its database, and a setting moves traces to a Volume or to Worker Hosts instead.
Session checkpoints stay on the Worker Host whose Worklet wrote them, and the Control
Plane records only which host holds each one. Artifact and Workspace delivery bytes stay on the
Worker Host that produced them, and no file passes through the Control Plane. Other Worklets
read artifacts from that host directly or from a Volume, and read deliveries from their Session
branches in the Workspace's git remote. Several Control Plane processes can share one PostgreSQL database; a SQLite
database serves one process.

### Session checkpoints

A checkpoint is a harness's native session, saved after a successful turn so the next turn of the
Session can resume it. It is a cache: the Session's Tasks and their events are the record, and a
turn without a checkpoint starts from a recap of them (see
[Continuity and recaps](../concepts/tasks.md#continuity-and-recaps)).

The Worklet that ran the turn keeps the checkpoint in its host's artifact storage, which every
Worker of the host shares. The Control Plane records only its holder, size, and digest. Only the holder
resumes it:

- The Session's next Task waits up to 10 minutes for the holder while the holder is ready, bound
  to the Tag, and runs the Task's harness. `supertag placement explain` reports the requirement
  `checkpoint-holder`, and the conversation shows the same reason.
- When the holder is offline, draining, or no longer eligible, or the 10 minutes pass, another
  Worker Host takes the Task and starts it from the recap.
- A holder whose file is missing or whose bytes no longer match its digest also starts fresh.

A Tag that names a [Volume](resource-model.md#volumes) (`supertag tag put TAG --volume NAME`) keeps its
checkpoints on that Volume instead, at `tags/<SHA-256 of TAG>/sessions/<SHA-256 of SESSION>/checkpoint/`.
The turn's Worklet writes it there, through its own `--volume` mapping for a file Volume or a
presigned request for an S3 one, and keeps no copy. Any host that reaches the Volume resumes it,
so the next Task waits for no particular host. The reader checks the checkpoint's size and SHA-256,
and a missing or changed checkpoint starts the turn fresh. A dropped checkpoint's object is
deleted from the Volume: by the Control Plane within seconds for an S3 Volume, and within 10
minutes by the Worklet of a Worker Host that maps a file Volume.

| Rule | When |
| --- | --- |
| A Session keeps only its newest checkpoint | A successful turn's checkpoint replaces the Session's earlier ones |
| A checkpoint over 8 MiB is never kept or resumed | Half the 16 MiB limit, leaving room for one more long turn |
| An idle Session's checkpoint is dropped | 14 days after the Session's last finished turn |
| An ended Objective's checkpoints are dropped | 3 days after the Objective completes or is cancelled, before its Sessions would go idle |
| A failed or cancelled Task Attempt's checkpoint is dropped | At the next maintenance pass |

A Worklet deletes a checkpoint file when a newer one replaces it, when the Control Plane no
longer names it (checked at start and every hour), and when it has not been written for 14 days.
These periods are fixed; there is no setting.

### Turn traces

A trace is the detailed account of one Task Attempt, one run of a harness for a Task: what the
harness reasoned, each tool call with its input and output, and what it said. A Task's request,
result, and events summarize the turn. The trace holds the detail, and stays after the Session's
checkpoint is replaced or dropped. Every built-in harness's turns keep a trace.

A trace has two forms, and both are stored:

| Form | What it is |
| --- | --- |
| Raw records | The harness's own session records for that Task Attempt, as JSON lines; see [What each harness records](#what-each-harness-records). They are the source of truth |
| Normalized trace | The same turn as one [ATIF](https://github.com/harbor-framework/harbor/blob/main/rfcs/0001-trajectory-format.md) v1.8 document, Harbor's Agent Trajectory Interchange Format. It names its Tag, Session, Task, and Task Attempt in `extra.supertag`, and holds a subagent's steps as an embedded trajectory |

It reaches the store in four steps, each of which knows only the next one's input:

1. **Capture.** The Worker (the process that runs one Task Attempt) gives the harness adapter a
   trace directory. While the turn runs, the harness's records land there as append-only files
   under `raw/`. When the harness stops, the adapter writes `trace.atif.json` beside them.
2. **Ship.** About every 30 seconds, and once more when the Task Attempt ends, the Worker takes
   each raw file's new whole lines as that file's next segment. It does so whatever the outcome:
   success, failure, cancellation, a time limit, or an adapter that died. A segment holds at most
   768 KiB, and a file is its segments joined in order. The normalized trace is stored once,
   whole, when the harness stops; one over 32 MiB is not kept, and its raw records are.
3. **Redact and cut.** Before a record leaves the host, the Worker hides credentials in every
   string of it: the ones a text gives away by its shape, such as a password in a URL, and the
   values of the secrets the Worker Host knows. It then cuts every text over 256 KiB, such as a
   long tool output, which then ends with `[SuperTag truncated this text: it was N bytes]`.
   The Worker reads no harness's format to do this.
4. **Store.** The segments go to the organization's trace store.

An adapter that dies leaves no normalized trace. The raw records shipped so far are still stored,
and the trace says its normalized form is absent.

#### What each harness records

| Harness | Raw records, written while the turn runs | What the normalized trace lacks |
| --- | --- | --- |
| Claude Code | Each transcript entry, one file per transcript: the turn's own and each subagent's | Reasoning that Claude Code kept only a signature of; images, which are named, not kept |
| Codex | Each line the turn adds to a rollout, one file per thread | Encrypted reasoning; a rollout does not mark where one model response ends, so steps are inferred |
| OpenCode | `events.jsonl`: each event of `opencode run --format json`. When OpenCode stops, `export.jsonl`: `opencode export` of the turn's Session, as a line with the Session's `info` and one line per message | A subagent's own steps: only the `task` call and its result. Without an export, as after a cancelled turn, also the request and the reasoning |
| Cursor | `events.jsonl`: each event of the Cursor SDK's run stream, whole | A subagent's own steps; tokens per step, because Cursor reports them once for the turn |

Each normalized trace maps one model response to one agent step, with its reasoning, its tool
calls, and each call's output. Claude Code and Codex embed a subagent's steps as a subagent
trajectory. Records a harness writes for its own bookkeeping, such as titles, snapshots, and
status lines, are in the raw records only.

#### Where traces are kept

One setting on the Control Plane chooses the store for the whole organization: `traces` in the
`control-plane` service of [`supertag.yaml`](supertag-yaml.md), or `--traces` on
`supertag control-plane`.

| `traces` | Segments are | Who can read them back |
| --- | --- | --- |
| `database` (default) | Rows in the Control Plane's own database, SQLite or PostgreSQL. The Worker uploads each through a call the Control Plane accepts only under the Task Attempt's live lease, at most 768 KiB per call, so a larger normalized trace is several rows | Any operator; a Tag's turn on any Worker Host |
| `{volume: NAME}` | Objects on that [Volume](resource-model.md#volumes), under `tags/<SHA-256 of TAG>/sessions/<SHA-256 of SESSION>/traces/<TASK ATTEMPT>/`, as `raw/<FILE>.<SEGMENT>.jsonl` and `trace.atif.json`. The Worker writes them itself: with presigned requests for an S3 Volume, through its host's own mapping for a file Volume. The Control Plane sees no content | For an S3 Volume, any operator and a Tag's turn on any Worker Host, each with a presigned read; for a file Volume, an operator on a machine that has its directory and a Tag's turn on a Worker Host that maps it |
| `host` | Files under the same path in the artifact storage of the Worker Host that ran the turn, readable only by its owner, beside its checkpoints | An operator on that machine; a Tag's turn that runs on that Worker Host |

The database store is a deliberate exception to the rule that the Control Plane stores no
files, for traces only. It needs no setup and every host's traces are readable from anywhere.
Its cost is database growth, so move traces to a Volume when that matters. With a file Volume,
only a Worker Host that maps the Volume can store a trace; a turn on another host keeps none.

Whatever the store, the Control Plane keeps one record per Task Attempt: the store, each
object's name, size, and SHA-256, whether the normalized form exists, its format version and
step count, when the trace began and closed, and how many of its steps the
[search index](#search-traces) holds. A trace stays in the store it began in when the setting
changes.

| Rule | When |
| --- | --- |
| A trace does not depend on the checkpoint | A turn whose checkpoint is over 8 MiB, or is not kept, still stores its trace |
| Each Task Attempt has its own trace | A Task that ran again has one trace per Task Attempt; none replaces another |
| A segment is written once | The same bytes again are accepted; other bytes under the same name and number are refused |
| Only a live lease writes | A Worker whose Task Attempt finished, or whose host lost its lease, stores nothing more |
| A trace never fails a turn | When a segment cannot be stored, the turn goes on, the next pass tries again, and the Worker Host's log says why. When the turn ends, the Worker keeps trying for up to two minutes while the store does not answer. After that the trace holds what was stored, and the log says it is not whole |
| Traces are kept | Nothing deletes a trace on its own yet |
| An index entry goes with its trace | Deleting a trace deletes what the search index holds of it |

#### Read a trace

`supertag describe task TASK` lists the trace of each Task Attempt under `traces`: its store,
sizes, step count, and whether it has a normalized form. To print one:

```sh
supertag task trace TASK                 # the normalized trace of the latest Task Attempt
supertag task trace TASK --raw           # the harness's own records, as JSON lines
supertag task trace TASK --attempt ATTEMPT_ID
```

A commit a Task delivered names the Task in a `SuperTag-Task` trailer of its message, and a
merge commit names its Session and Task the same way. To go from a commit to the trace of the
turn that made it:

```sh
git log -1 --format='%(trailers:key=SuperTag-Task,valueonly)' COMMIT
```

The command reads through the store, so it is the same for every store. It reads up to eight
segments at a time, and gives each call 10 seconds plus one second for each 64 KiB it carries. For traces kept on a
Worker Host, run it on that machine; add `--host-storage DIRECTORY` when the host is not one of
this machine's local services. Elsewhere it names the host that holds the trace.

A Tag reads a trace with its `read_trace` tool; see
[Reading a turn's trace](coordination.md#reading-a-turns-trace). It reads the normalized form
only, by step range, of the turns `read_turn` lets it read. The Worker Host that runs the reading
turn fetches the trace through the same store interface. The Control Plane decides whether the
turn may read it, from the Task's Session and never from the trace, and then serves the bytes
from its database, signs one read of an S3 Volume's object, or names the Worker Host that holds
the files. It accepts the call only under the reading Task Attempt's live lease. No tool reads a
trace for a person who is not an operator yet.

#### Search traces

The Control Plane keeps a full-text index of the steps of every normalized trace, in its own
database, whichever store holds the traces. A search answers "which turn did this, and where?":
it returns pointers to steps, each with a short snippet, and `supertag task trace` or
`read_trace` then reads the step itself.

```sh
supertag task search "lease renewal"                  # every word, anywhere in a step
supertag task search '"renewal races the sweep"'      # these words side by side
supertag task search src/leases.rs --tag reviewer --since 2026-12-01
```

The Control Plane never reads a trace to index it. When a turn ends, its Worker derives the
entries from the normalized trace it just stored, after redaction, and sends them in the same
last pass, under the Task Attempt's live lease. So the index holds nothing redaction removed,
and it works the same for traces on a Volume or on Worker Hosts. Only the normalized form is
indexed: a trace with raw records alone has no entries.

| The index keeps | Bound |
| --- | --- |
| A step's message, reasoning, and tool call names and arguments | 4 KiB a step, together |
| A step's tool output | Its first 512 bytes |
| Steps of one trace, its subagents' after its own | The first 2,000 |
| Index text of one trace | 1 MiB |

A trace past the last two bounds is indexed in part: `describe task` shows its `indexed_steps`
and `index_partial`. For a turn of 60 steps, the index text is about a fifth of the normalized
trace's size. The Worker sends at most 128 steps a call, and a call repeated after a failure
changes nothing.

A query is plain text of up to 200 characters, and no character in it is an operator:

| Query | Finds steps that hold |
| --- | --- |
| `lease renewal` | Both words, anywhere in the step |
| `"lease renewal"` | The two words side by side, in that order |
| `read_trace`, `src/leases.rs` | The words that punctuation joins, side by side |
| `LEASE`, `lease*`, `lease AND renewal` | The word `lease`; the word `lease`; the words `lease`, `and`, and `renewal` |

Words match whole, in any case, and accents count. A word is a run of letters and digits.
SQLite matches with FTS5, and PostgreSQL with a `simple` text search index, which has no
stemming and no stop words.

`--tag`, `--session`, `--harness`, `--since`, and `--until` narrow a search; the two times are
RFC 3339 times or UTC dates, compared with when the step was indexed, which is the end of its
turn. Hits come most recently indexed first, a turn's later steps before its earlier ones,
20 a page and at most 50 with `--limit`. Each hit names its Tag, Session, Task, Task Attempt,
step, source, harness, and time, with a snippet of at most 240 bytes around the first matching
word. When older hits remain, the output's `next_before` is the value to pass as `--before`.

```json
{
  "hits": [
    {
      "tag_id": "reviewer",
      "session_id": "conversation/earlier",
      "task_id": "7d0c…",
      "attempt_id": "0f6c…",
      "trajectory_id": null,
      "step": 7,
      "source": "agent",
      "harness": "codex",
      "at_ms": 1796083260000,
      "snippet": "Checking the lease renewal shell {\"command\":\"cargo test lease\"} running 1 test"
    }
  ],
  "next_before": null
}
```

Operators search every trace. A Tag searches with its `search_traces` tool, and finds only the
steps `read_trace` would let that turn read; see
[Searching traces](coordination.md#searching-traces). No tool searches traces for a person who
is not an operator yet.

Only turns that end after a Control Plane has the index are searchable: traces stored before it
are not indexed afterwards. A Worker Host from an earlier release sends no entries, so its
traces are stored and readable but not found by a search.

Traces need protocol 8.7 on the Worker Host and the Control Plane. The times of Tasks, Task
Attempts, events, and Objectives need protocol 8.8 on the Control Plane. The search index needs
protocol 0.1.2 on both, and a Control Plane that has it reports the `trace-search`
[capability](control-plane-api.md#server-information). Workspace references need protocol 0.1.3 on both: a Control
Plane that has them reports the `workspace-references` capability, and a Worker Host from an
earlier release never claims a Task that has them.

The Gateway forwards client calls to the Control Plane, and a running Task Attempt's data calls
under its Task Attempt credential when the Control Plane names it as the data endpoint
(`SUPERTAG_DATA_ENDPOINT`; the local Gateway under `supertag up`). It never forwards a Worker
Host's registration, claim, or lease calls. It terminates collaboration surface
connections, turns their events into Tasks through the `Connector` service, and delivers replies
and operator notifications. It does not decide policy, create work on its own, or schedule Worker
Hosts. Worker Hosts do not become part of the Control Plane; each host's Worklet claims work and
reports its execution. See the
[Worker Host reference](worker.md).

## Connections

Worklets and Gateways reach the Control Plane at one URL: `https://`, whether it serves native
gRPC or the WebSocket tunnel behind a platform that forwards only HTTP, or `http://` on
loopback. Clients reach it through a Gateway, which takes the same kinds of URL. Every
connection first negotiates a protocol version. See [Control Plane API](control-plane-api.md).

`supertag connect URL --name NAME` saves a Gateway, `--gateway NAME` uses it or one the
desktop app saved, and `supertag disconnect NAME` forgets it. `--state-directory` reaches the local
services that `supertag up` runs.

Every client finds the local Gateway the same way. The state directory
(`SUPERTAG_STATE_DIR`, else `~/.supertag`) must be private to the user, the `supertag up`
supervisor must hold its lock, and the endpoint must be a loopback address. The client then reads
the admin operator token from `credentials.json`. The desktop app shows this
Gateway as **Local**, read its token at each connect, and never save it.

## Callers and roles

Every caller of the Control Plane authenticates with its own bearer credential. One
default-deny table maps every RPC to the roles allowed to call it; an RPC
missing from the table is refused.

| Principal | Credential | Obtained with |
| --- | --- | --- |
| `operator:local` (admin), `operator:token:NAME` | The admin operator token, or an Operator Token (`stop_…`) | Deployment configuration; `supertag operator-token create` |
| `host:NAME` | Enrolled credential (`stcr_…`) | `supertag host enroll NAME` with a host Auth Key |
| `gateway:NAME` | Enrolled credential (`stcr_…`) | `supertag gateway enroll NAME` with a gateway Auth Key |
| `client:NAME` | Enrolled credential (`stcr_…`) | `supertag connect URL` with a User's invite key, or the desktop app. The device acts for its User, `user:NAME` |
| One running Task Attempt | Task Attempt credential (`stat_…`) | Returned by `StartTask` to the Worklet that holds the Task Attempt's lease |

An Auth Key (`stak_…`) admits one role, chosen when an operator creates it with
`supertag auth-key create NAME --role host|gateway`. A User's invite key, from
`supertag user invite NAME`, enrolls that User's client devices and Worker Hosts. Either is
accepted only to enroll. The
enrollee generates its credential, and the Control Plane stores only its digest. An enrollee
rotates its own credential, an operator rotates or revokes anyone's, and a revoked or replaced
credential is refused on the next call and ends open streams within about a second.

| Role | May call |
| --- | --- |
| Admin operator | Everything an operator may, plus Operator Tokens |
| Operator | Configuration, fleet, recovery, audit, Auth Keys and enrollments, and all work |
| Client | The Tags its User may talk to, Teams made only of those Tags, its User's own conversations, Objectives, Sessions, and their Inbox items |
| Worker Host | Registration, claims, leases, finishing, checkpoints, and transfers of the work its Worklet claims, for its current generation |
| Task Attempt | The data calls of the one Task Attempt its credential names, while its lease lives: events, text, questions, usage, milestones, its network log, history and Context Item pins, and the `Attempt…` services. Never a lease operation |
| Gateway | Connector and reply progress calls for the Surface Accounts that name it. With `--all-tags` on its key, also accounts no Surface Account names and the admin operator's notifications |

A client is a device, and it acts for its User. The User sees only the work they started, on any
of their devices, never work without an owner, and never Worker Host status. Their Inbox lists the
questions and limits of their own Objectives, never execution recovery or MCP logins, which are
Worker Host work. They start work through conversations, Objectives, and `SubmitTask` in a
Session of their own: a new Session, or one whose first Task they submitted. Never a Session
someone else started or one a Tag keeps for itself, such as its inbox, an Objective's, or a Work
Session. They change only their own personal Tag's instructions, harness, model settings, Workspace, and display name. The
Workspace may be one their own hosts map; pointing the Tag at a cataloged remote Workspace, or
changing the Volumes it copies in, is an operator's grant. A Worker Host a User owns receives only
short-lived minted git credentials, never a Workspace's stored token or key. They
decide an approval only when a Permission Set names them as `user:NAME`. The audit log records every
caller by its full principal, and an enrollment by the Auth Key that admitted it,
`auth-key:NAME`. Client certificates are an optional network filter in front of all of this.

## Resources

Manifests describe Control Plane resources with `apiVersion`, `kind`, `metadata.name`, and
`spec`; see [Resource envelope](resource-model.md#resource-envelope).

- Persistent resources such as Tags have stable IDs, names, timestamps, and revisions.
- Desired configuration belongs in `spec`, which `supertag apply` writes.
- The Control Plane owns observed state, such as phases and revisions, and `supertag get`
  reports it.

The resource contract is versioned with the API's protocol, independently of database schemas
and CLI syntax, so the CLI, the desktop app, and applications share it.

## Background work

Besides answering calls, the Control Plane keeps three kinds of work moving:

| Work | Desired input | Responsibility |
| --- | --- | --- |
| Connector leases | Surface Accounts and locations | Which Gateway delivers each account's replies, one at a time |
| Task dispatch | Durable admitted Tasks | Offering Tasks to eligible Worker Hosts, Task Attempts, retries, and results |
| Reply delivery | Durable outbound presentations | Gateway delivery, retry, and completion |

Once a Task ends, the Control Plane keeps only its latest progress update, removed within about a
minute. Its messages and other events stay.

Security admission stays synchronous: none of this work can later broaden a Tag's Context Sets or
Permission Sets beyond what the Control Plane admitted.

For how dispatch picks a Worker Host and handles interrupted execution, see
[Scheduling and interrupted execution](scheduling-and-recovery.md).
