# Control Plane API

The Control Plane, the service that stores a SuperTag organization and schedules its work,
serves one gRPC API. Clients, such as the CLI, the desktop app, and your own
applications, call it through a **Gateway**, the service that forwards their calls and connects
collaboration surfaces. The **Worklets** of **Worker Hosts**, the machines that run work, call it
directly. A running **Attempt**'s Worker sends its data calls to the data endpoint the Control
Plane names, usually a Gateway. This page is the contract for calling it. See the
[glossary](glossary.md) for terms.

The API is the protobuf package `supertag.runtime.v2`, defined in
[`proto/supertag/runtime/v2/`](../../proto/supertag/runtime/v2/runtime.proto). Its
comments are the field-level reference.

## Connect

| URL | Transport |
| --- | --- |
| `https://HOST[:PORT][/PATH]` | gRPC over HTTP/2 with TLS, directly or inside a WebSocket tunnel |
| `http://127.0.0.1:PORT` | Cleartext gRPC, loopback only |

Behind a platform edge that forwards only HTTP/1.1, the Control Plane carries gRPC inside a
WebSocket, the tunnel. A client finds out which by asking: each connection first sends one
HTTP/1.1 WebSocket upgrade to the URL, with `Sec-WebSocket-Protocol: supertag.tls, supertag.plain`
and no `Origin` header.

| Answer | What follows |
| --- | --- |
| `101` with `supertag.tls` | The Control Plane's own TLS, with any client certificate, runs end to end inside the tunnel, so the edge sees only ciphertext |
| `101` with `supertag.plain` | gRPC runs directly inside the tunnel, protected by the edge's public TLS. A Control Plane in `SUPERTAG_TLS_MODE=platform` answers this |
| Anything else | The URL serves gRPC itself: open a native gRPC connection to its origin |

A client configured with a CA file refuses `supertag.plain`, so a proxy cannot downgrade it, and
no client accepts it over cleartext outside loopback. The tunnel listener refuses an upgrade that
offers neither subprotocol.

Trust a private certificate authority as the CLI does with `SUPERTAG_SERVER_CA_FILE`. A Control
Plane may also require a TLS client certificate; that is a network filter, and every call still
authenticates with its own credential.

### Negotiate a protocol version

Every connection starts with `ProtocolNegotiation.Negotiate`, which carries no credential. A
protocol version is `MAJOR.MINOR.PATCH`, such as `0.1.0`. Compatibility follows the protocol
version, never the release; see [API stability](api-stability.md#cli-and-control-plane-versions)
for which versions connect.

Send your role, `SERVICE_ROLE_CLIENT` for an application, and your version in `protocol`. Also
send the legacy fields that releases before protocol versions read: the legacy major in
`protocol_versions` and the legacy minor in `protocol_minor`. The answer carries:

| Field | Meaning |
| --- | --- |
| `protocol` | The Control Plane's own version. Use the lower of the two. Empty for a release before protocol versions. |
| `protocol_version` | The selected legacy major. |
| `protocol_minor` | The Control Plane's legacy minor. A peer that omits it speaks legacy minor 0. |
| `status` | What the Control Plane says about your version: current, or deprecated. An older release omits it, which reads as current. |
| `sunset_at_ms` | When a deprecated version stops working, in milliseconds since the Unix epoch. |
| `minimum_version` | The lowest version the Control Plane accepts from your role. Empty when it sets none. |
| `upgrade_to` | The release to install, in free text. May be empty. |

A version in another unit, or below `minimum_version`, is refused with `FAILED_PRECONDITION`
before any other call. Then send the selected legacy major in the `x-supertag-protocol` metadata
header on every other call. A call without it, or with a major the Control Plane does not speak,
fails with `FAILED_PRECONDITION`. Only negotiation and the standard gRPC health service are
exempt.

A Control Plane answers with role `SERVICE_ROLE_CONTROL_PLANE`. An application that needs a
Gateway and gets this role reached the Control Plane's address. Clients connect to the
deployment's Gateway, typically the same URL plus `/gateway`.

SuperTag 0.3.0 speaks protocol 2, 0.3.1 speaks protocol 5, 0.3.2 speaks protocol 6, and 0.3.3
through 0.3.16 speak protocol 7. SuperTag 0.3.17 speaks protocol 8.0, and 0.3.18 speaks
8.1. From 0.3.18 on, releases with the same major connect to each other.
Before 1.0, each release speaks only its own major, so a client and a Control Plane from releases
with different majors cannot connect. When you offer no major the Control Plane speaks,
`Negotiate` fails with `FAILED_PRECONDITION` and a message of this form:

```text
incompatible SuperTag protocol: this Control Plane (SuperTag 0.3.0) speaks protocol versions [2],
but the connecting operator client (SuperTag BUILD) offered [5]; run the same SuperTag release on
both services
```

The part `(SuperTag BUILD) speaks protocol versions [V, ...]` names the Control Plane's release and
majors, and every release keeps that form. The CLI, desktop app, and Worklets
read it to show which release to upgrade, for example: `This app speaks SuperTag protocol 8.1, but
the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.3.0 (protocol 2). Upgrade the Control
Plane.`

### Authenticate

Send `authorization: Bearer SECRET` on every call. The Control Plane checks each call against one
table of roles:

| Caller | Secret | May call |
| --- | --- | --- |
| The admin operator | The admin Operator Token | Every operator service, including `OperatorAccess` |
| A named operator, `token:NAME` | An Operator Token | Every operator service except Operator Token management in `OperatorAccess` |
| A User's device, `client:NAME` | The credential `supertag connect` saved from the User's invite key | Operator services, limited to the Tags the [User](resource-model.md#users) may talk to, acting for the User as `user:NAME`. `SubmitRun` works only in Sessions named `user/NAME/ID`, new or started by the User, and the Run is the User's |
| A Worker Host's Worklet, `host:NAME` | Its host credential | `WorkerHost` registration, claims, leases, finishing, and checkpoints, and `HostLandings`, `VolumeObjects`, `Transfers`, `WorkspaceGitAccess`, and `ArtifactSources` |
| A running Attempt's Worker | The Attempt credential `WorkerHost.StartRun` returned (`stat_…`) | That Attempt's data calls on `WorkerHost`, such as its events, text, questions, usage, network log, history, and Context Item pins, and the `Attempt…` services |
| A Gateway, `gateway:NAME` | Its Gateway credential | `Connector`, `ReplyProgress`, and `OperatorNotifications` |

An Attempt credential names its Attempt, so data requests carry no Attempt or lease
fields. It works only while the Worklet holds the Attempt's lease, and it never claims,
starts, renews, or finishes an Attempt. After a cancellation, `ReportAttemptUsage`,
`ReportAttemptMilestone`, and `ReportNetworkLog` still accept it until the Worklet's
`FinishRun` confirms execution stopped.

A Gateway forwards these calls to the Control Plane as their caller:

| Forwarded | Not forwarded |
| --- | --- |
| Negotiation, health, and every method an operator, a client device, or an Auth Key may call | `WorkerHost` registration, claims, leases, finishing, and checkpoints |
| An Attempt's data calls on `WorkerHost` and the `Attempt…` services, under its Attempt credential | `HostLandings`, `VolumeObjects`, `Transfers`, `WorkspaceGitAccess`, and `ArtifactSources` |
| | `Connector`, `ReplyProgress`, `OperatorNotifications`, and other Gateway methods |

The Gateway passes the caller's own credential through unchanged and adds no authority. A host
credential therefore reaches no method through a Gateway, and the Gateway drops the host
generation header. A caller that sends Attempt data calls through a Gateway negotiates as
`SERVICE_ROLE_WORKER_HOST`.

When the Control Plane sets `SUPERTAG_DATA_ENDPOINT` to a Gateway URL, `RegisterHost` returns it
in `HostRecord.data_endpoint`. Empty means the Control Plane itself, at the URL the Worklet
dials. The field grants nothing. The Worklet passes it to each Worker it starts, and the Worker
sends all of its Attempt's data calls there, with no fallback to the Control Plane. A host
that registers again applies the new value to the Workers it starts afterwards.

An application usually runs with an Operator Token of its own, so its changes appear under its
name in `supertag audit`.

## Operator services

| Service | For |
| --- | --- |
| `Operator` | Tags, Runs, Worker Hosts, Auth Keys, Run events and usage, reply deliveries, recovery decisions, the organization directory, and server information |
| `Conversations` | Your conversation with each Tag: its messages, sending one, following it as it changes, and how far you have read |
| `OperatorEvents` | `Watch`: change notices with a resume token |
| `Projects` | Manage Projects and Tasks, decide on delegation requests, and [measure results](../guides/projects.md#measure-a-result) |
| `ProjectOverviews` | The readable progress overview that `describe project` prints |
| `Inbox` | Inbox items, questions and their answers, and approval decisions |
| `WorkSessions` | Work Sessions started from a parent Session, how many their Tag has open, and closing one |
| `SessionRoutes` | Move a Session to a [credential profile](credential-profiles.md) of a Worker Host, and find out what a move did |
| `Schedules` | [Schedules](coordination.md#schedules) for a conversation, Project or Role duty. Create, read, list, pause, resume and delete |
| `Triggers` | [Triggers](resource-model.md#declared-triggers) that let another system wake a Tag: put, read, list, delete, and their recent deliveries. Gateways read them and deliver events. Operators also use `ConfigureSource` and `GetSource` for [self-service subscriptions](../guides/triggers.md#let-tags-choose-their-own-events). A Gateway uses `GetSource` and `Publish` for signed source events |
| `Memories` | Operators can manage [Tag Context](../guides/triggers.md#carry-an-onboarding-procedure-to-another-worker-host) or reset a Tag's native [memory](coordination.md#memory) on every Worker Host |
| `Teams` | Teams and their Workstream posts |
| `Mailbox` | Messages between Tags and Mailbox grants |
| `LiveInputs` | Messages to a running Run, and resolving an uncertain delivery |
| `PolicyCatalog`, `SurfacePolicyCatalog` | Roles, Permission Sets, Context Sets, [Resource Sets and usage](resource-sets.md#operator-api), Role assignments, Surface Accounts, and surface locations |
| `ManifestRelationships` | Server-side apply of manifests and apply sets |
| `Placement` | A Tag's required labels, and why a Run waits |
| `AuthKeys`, `Enrollments` | Auth Keys, enrollment, and credential rotation |
| `OperatorAccess` | Operator Tokens (admin only) and the audit log |
| `ArtifactCatalog`, `ArtifactVolumes` | Artifacts and Volumes |
| `HostLandings` | Worklets claim and record the landings of the Workspace deliveries they hold |
| `Workspaces`, `WorkspaceCredentials`, `WorkspaceLandings` | Remote Workspaces, their Workspace Credentials and checks, and where Session changes landed |
| `WorkspaceVolumes` | Workspace data Volumes |
| `RunFiles` | `Locate`: where a Run's files can be read, as locations only, never file content. A running Run's local checkout is returned only to a caller whose `machine_id` matches its Worker Host's (both read `supertag/machine-id` in the per-user configuration directory); others get "Files on Worker Host NAME are unreachable from here" |
| `Spend`, `Metrics` | Spend reports and an operational snapshot |

The other services in the package serve Worklets, Gateways, and harness adapters.

## Server information

`Operator.GetServerInfo` says what a Control Plane is, to any caller: its `release`, the
`protocol` it speaks, its database `schema_version` and `database` (`sqlite` or `postgresql`),
and its named `capabilities`. A client checks for a capability before it offers what needs it,
rather than guessing from a deployment's address or release. `supertag get server` prints it.

| Capability | The Control Plane serves |
| --- | --- |
| `credential-profiles` | `SessionRoutes`, which moves a Session to another provider account. See [Credential profiles](credential-profiles.md) |
| `event-subscriptions` | [Event sources](../guides/triggers.md#let-tags-choose-their-own-events), historical example import, subscription inspection and compound filters |
| `harness-capabilities` | Each Worker Host lane's `capabilities`, and `Tag.harness_support` from `GetTag` and `PutTag`; see [Harness capabilities](harnesses.md) |
| `host-tag-bindings` | `Operator.BindHostTags` and `UnbindHostTags`, and each Worker Host's bindings in `GetHost` and `ListHosts` |
| `organization-directory` | `Operator.GetOrganization` |
| `report-turn-close` | A report turn closing the Work Session it reports |
| `resource-sets` | Operator-managed shared limits, Tag, Role and Team bindings, and `GetResourceUsage` |
| `role-responsibilities` | A Role's `responsibilities` and `success`, including standing duties that can receive scheduled checks and events |
| `tag-context` | Shared notes and Skills for event sources, including proposals from authorized Work Sessions |
| `tag-policy-sets` | Permission Sets and Context Sets a Tag holds itself: `PutTagRequest.permission_sets` and `context_sets`, and `Tag.permission_set_ids` and `context_set_ids` |
| `tag-sponsors` | A Sponsor on shared Tags |
| `trace-search` | A full-text index of turn traces: `ArtifactVolumes.SearchTraces` and a Tag's `search_traces` tool |
| `triggers` | Direct Triggers and the Gateway’s `POST /triggers/ID` endpoint |
| `user-all-tags` | A User who may talk to every shared Tag: `InviteUserRequest.all_tags`, `User.all_tags`, and `Users.SetUserTags`, which replaces a User's shared Tags |
| `user-submit-run` | `Operator.SubmitRun` from a User's device, in a Session named `user/NAME/ID` |
| `work-session-discard` | Closing a Work Session without landing it |
| `workspace-references` | Workspace references: `WorkspaceSpec.references`, claimed only by a host that sets `ClaimRunRequest.workspace_references`, and read with `reference` in `DownloadWorkspaceSourceRequest` and `MintWorkspaceGitAccessRequest` |

## Call it from your application

Generated bindings for TypeScript and Python are checked in;
[`sdks/`](../../sdks/README.md) says where. TypeScript exports protobuf-es messages and service descriptors, and Python
exposes messages and gRPC stubs.

```text
1. Negotiate(role: SERVICE_ROLE_CLIENT, protocol: "0.2.1", protocol_versions: [9], protocol_minor: 8)
     → protocol: <the Control Plane's version>, protocol_version: 9, status: PROTOCOL_STATUS_CURRENT
2. Operator.SubmitRun(tag_id: "lead", session_id: "triage", operation_id: "...", prompt: "...")
     metadata: authorization: Bearer stop_..., x-supertag-protocol: 9
3. OperatorEvents.Watch(...)  → change notices until the Run finishes
```

## Writes, retries, and conflicts

- Many writes take an `operation_id`. A retry with the same ID returns the first result instead
  of acting twice. Generate a new one per intended change.
- Many updates take an `expected_revision`. The Control Plane refuses the change when the
  resource changed since you read that revision.
- A refused call returns a gRPC status with a plain message. Messages never echo secrets.

### When a Tag reaches its Work Session limit

If a Project owner calls `start_session` while the Tag is full, the call still fails.
The Control Plane remembers the Project's place in line across restarts. Once the
owner's Run ends, the Project waits for capacity instead of receiving an automatic
progress or failure retry.

When space opens, the next Project sweep queues a turn in the same owner Session
for each available slot, oldest eligible Project first. A queued or running recovery
turn counts against this allowance. Pauses, reviews, and other pending decisions
still apply. Only a Run that encountered the limit can report a block that this
recovery clears.

The owner can retry `start_session` on that turn. The call checks the current limit
again, so another Session may have taken the slot. The Control Plane never closes
work to make room.

### Submit measurements

An operator can configure one success criterion for `project:ID` or
`duty:ROLE:RESPONSIBILITY` through the `Projects` service.

1. Call `SetSuccessCriterion` with revision zero to create the definition. To replace it,
   pass the revision you last read. After an uncertain write, use `GetOutcome` to check
   the current definition before retrying.
2. Call `RecordObservation` with the returned revision, the same source label, a unique
   event ID and a timestamp in Unix milliseconds. The label identifies a collector.
   Authentication comes from the Operator Token. Omit the optional value to mark a gap.
3. Call `GetOutcome` for the current revision and its latest 50 readings. The status can
   become `unknown` as readings age. Repeating a reading returns the current result without
   recording it again. Reusing an event ID with changed data is a conflict.

## Read a conversation

An operator or client has one conversation with each Tag. `Conversations.ListMessages` returns a
page of it, newest first. Each message carries its Run, its `order` in the conversation, when it
was sent and finished, and the events its turn shows: every message the Tag wrote while it
worked, and its latest activity or plan. One call renders a page; a client needs no read per
message. When a turn's messages exceed the page's share, the oldest are left out and
`events_truncated` is set.

Each conversation numbers its own messages: the first is `order` 1, and each later message,
whether yours, a Schedule's turn, or a Work Session's report, takes the next number. A Schedule's
post held for pacing takes its number when it reaches the conversation, after the messages you
already saw. The `conversation_id` is the conversation's own and does not name a Session.

A client that keeps a copy reads only what changed: it passes the `conversation_id` the copy came
from, the latest `order` it holds as `after`, and its unfinished turns as `refresh_run_ids`. The
response then sets `incremental` and holds the newer messages and those turns. When the
conversation was replaced, or more than a page arrived since, the response is the newest page
instead, which replaces the copy. Upgrading the Control Plane to this numbering gave every
conversation a new `conversation_id`, so each client reads its conversations again once.

A conversation leaves out turns that finished quietly ([quiet results](coordination.md#quiet-results)).
A refreshed turn that ended that way comes back with `Run.quiet` set, so a client that held it
running drops it.

`Conversations.ListConversations` lists your conversations, one per Tag, the most recently active
first.
Each has a preview of its latest message, when it was active, how many finished replies you have
not read, whether one of its Runs is queued or running, and `asking` when its latest message is
the Tag's question still waiting for an answer. Quiet turns count in none of these, and a
Schedule's turn counts only once it finishes or a person's message joins it. While it runs,
`ListMessages` returns it with its `schedule_id`, so a client can refresh it; the apps show it
once it finishes, or at once when a message's `live_input` names it as the turn the message
joins. Clients use
the list for notifications and badges. `MarkConversationRead` records the
latest finished turn you have read. You have one read mark per conversation, shared by all of your
clients: reading on one device clears the badge on the others, and the mark never moves back.
Unread counts only the turns after your mark, so the list costs the same however long the
conversation is.

## Follow a conversation

`Conversations.FollowConversation` streams a conversation as it changes, so a client shows each
message the Tag writes, each change of state, and the result as soon as the Control Plane records
them, without polling. Send it what `ListMessages` takes to read changes: the `conversation_id`
and latest `order` of the copy you keep, and its unfinished turns. The first response holds what
changed since that copy, exactly as `ListMessages` would return it; a client without a copy sends
none and gets the newest page. Each later response holds only the messages that changed since the
one before. A response with nothing set is a heartbeat, sent at least every 15 seconds.

While a turn runs, a response can also carry `texts`: the text of the message its Tag is writing
now, all of it so far, as the harness streams it. The Worklet redacts it before it leaves, and
the Control Plane keeps it in memory only. Show it in the message's place; once the message is
recorded as one of the turn's events, the same response clears the text, and the turn's result
replaces it too. Harnesses that do not stream send no text.

For an operator, a response also says why a queued turn still waits for a Worker Host, such as an
uncertain Attempt that holds a host's only slot, once the turn has waited about two seconds.
An empty reason says the earlier one no longer holds.

After a dropped stream, follow again from the copy you kept (see
[How streams deliver](#how-streams-deliver)). A copy cannot be replayed when the conversation was
replaced or more than a page of messages arrived since. `ListMessages` with `after` reads the same
changes in one call.

A message carries its turn's messages and only its latest activity or plan. `Operator.ListEvents`
returns every event of a turn, including the activity a conversation page leaves out.

## Watch for changes

`OperatorEvents.Watch` streams change notices for Tags, Runs, conversation messages and read
marks, Projects, Teams, Workstream posts, Schedules, and Mailbox messages. Each notice carries a resume token; reconnect with the last one to
continue without a gap. A notice says what changed, not its new contents: read the resource.
A Watch request may name the kinds it follows. A kind the Control Plane does not know, such as one a
newer client asks for, is ignored rather than refused.

## How streams deliver

`FollowConversation` and `Watch` share these rules:

- **Pushed after commit.** A stream sends a change only once the write that made it has
  committed, so it never shows what the database could still lose. It sends nothing it has not
  read back from the database.
- **Any replica.** A stream may run on any Control Plane replica sharing the database. A change
  made through another replica reaches it at once on PostgreSQL, by a notification without
  content, and at the latest about a second later when a notification is lost. See
  [Replicas](../operations/control-plane.md#replicas).
- **Resume, don't restart.** Reconnect with what you hold: a conversation's `conversation_id`,
  latest `order`, and unfinished turns, or a Watch's last resume token. The stream replays what
  changed after it, then pushes. When it cannot, the first response says so: a
  `FollowConversation` page with `incremental` unset, or a `WatchResync`. Read again what you
  show and carry on from there. A Watch that falls behind the notices the Control Plane keeps
  while it is open also gets `WatchResync`.
- **Subscribe, then read.** A stream registers for changes before it reads what you missed, so
  a change that commits in between is neither lost nor sent twice.
- **Heartbeats.** An idle stream sends a heartbeat at least every 15 seconds.
- **Streamed text is ephemeral.** A follow's `texts` are best-effort. They come only from the
  replica that received them, are never stored, and are never replayed on resume. The recorded
  message replaces them.

## Stability

The API is versioned by protocol negotiation and the package name. See
[API stability](api-stability.md).

### Run provenance and replay

Operators can read a single Run with `supertag get run ID` or Operator.GetRun.
Run.provenance.attempt_hosts maps each known Attempt ID to its executing Host.
Use the final successful Attempt, never the trace holder, for execution attribution.
An absent entry means unknown. Account identity still requires the operator's host
configuration. The caller's own direct conversation input has an own_direct_input_id.
The CLI includes own_prompt in that case. Never infer authorship from the Tag,
response, session name or message contents. Shared operator credentials identify
one principal. Give each approver a distinct credential. Authorize a specific
action and revision separately, and persist the consumed ID before acting.

Use `supertag watch run conversation-message` for wakeups. Take a fresh paginated
snapshot on startup, after reconnect or resync and periodically. The Python
clients expose iter_runs (async or sync). Recheck pending Runs and deduplicate
by Run ID. List responses omit provenance. Treat older servers as lacking proof.

For local Git delivery an operator may supply a private git-authors.json under
the Control Plane state directory, mapping exact Workspace IDs to Tag IDs to
verified author addresses, e.g. `{"example":{"writer":"writer@example.org"}}`.
A missing mapping retains the usual no-reply identity. This controls Git metadata
only. Check repository visibility and address ownership before enabling it.

Workers can opt into shared Markdown by setting SUPERTAG_PORTABLE_MEMORY_ROOT
to the same private directory on trusted hosts in one deployment. The filesystem
must provide locking and atomic replacement. Native harness memory stays separate.
