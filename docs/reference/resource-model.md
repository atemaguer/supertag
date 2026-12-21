# Resource model

For a plain-language introduction, start with [core concepts](../concepts/README.md). Then
read [Tags](../concepts/tags.md), [Runs and Sessions](../concepts/runs.md), or
[Worker Hosts, Worklets, Workers, and harnesses](../concepts/workers.md) when you need more detail.

SuperTag capitalizes the names of resources and contracts users create, configure, inspect, or
implement. General terms such as **collaboration surface** and **harness** stay lowercase.
Write **Attempt** for one execution or retry of a [Run](#operational-resources). Code identifiers keep their spelling.

SuperTag exposes a deliberately small resource model. It gives operators stable objects to
configure without turning every database row into a public abstraction. These resources describe
the [organization](glossary.md#organization) and its work; the
[Control Plane and Worker Hosts](#runtime-components) are the top-level runtime components that
manage and execute them.

CLI resource commands name a kind in lowercase and singular, such as `tag`, `permission-set`,
`context-set`, `resource-set`, `role`, `surface-account`, `host`, `run`, `session`, `volume`, `workspace`,
`auth-key`, `operator-token`, and `project`; `supertag get` also accepts the plural. For
example, `supertag get permission-set` lists [Permission Sets](#configuration-resources). The
[CLI reference](cli.md#supertag-get) lists every kind. Manifest kinds retain
PascalCase names such as `PermissionSet`.

## Runtime components

The **Control Plane** and **Worker Hosts** are SuperTag's two top-level runtime components. The
Control Plane stores the organization and schedules its work, and a Worker Host is a machine,
container, VM, or sandbox that provides the capacity to run it. On each Worker Host a **Worklet**,
the `supertag worklet` program, connects the host to the Control Plane, claims Runs, and
starts a **Worker** for each Attempt: a process of its own that runs a harness adapter and
the harness it drives. The Worklet and the Worker are roles of running programs, not resources
you create or apply. The Worklet holds the host's credential and every lease; a Worker never
receives that credential, and its calls carry an Attempt credential that names its one
Attempt and ends with its lease. A separate **Gateway** is the service clients connect to: it forwards their calls to the Control
Plane, carries running Attempts' data calls under their Attempt credentials when the Control Plane names it as the data endpoint, and carries **collaboration surface** traffic as a client of the Control Plane. A collaboration surface is how SuperTag meets people in an external work tool, such as
Slack, GitHub, Lark/Feishu, Linear, or Microsoft Teams: it receives events at a [Tag](#configuration-resources)'s locations and
replies there. A location is a place on a collaboration surface, such as a channel or repository. The Control
Plane serves one API to Worklets and Gateways, and through Gateways to clients. Worker Hosts
supply execution capacity through [harness adapters](glossary.md#harness-adapter), [harnesses](glossary.md#harness),
and [execution environments](glossary.md#execution-environment).

## Configuration resources

- **Tag** — a persistent, proactive, multiplayer AI actor with its own identity,
  responsibilities, permissions, and work history. It holds [Roles](glossary.md#role), a [Mailbox](glossary.md#mailbox), and bindings
  to eligible Worker Hosts, and may hold Permission Sets, Context Sets and [Resource Sets](resource-sets.md) directly. You assign work to a Tag by name. Its configuration, open
  assignments, and results persist across model and harness sessions.
- **Permission Set** — reusable authority to perform surface-backed actions, use harness/runtime tools, or call tools of MCP servers.
  A permission can carry `approvalRequired: true`, and `spec.approvers` lists the operators
  (`operator:<id>`) and [Users](#users) (`user:<name>`) that may decide. See [IAM approval](iam.md#approval).
- **[Resource Set](resource-sets.md)** — shared limits on starts, concurrent work, tokens or spend.
- **Context Set** — reusable knowledge and [Skills](glossary.md#skill) that may enter a Run.
- **Role** — reusable settings for a Tag, including a purpose, ordered responsibilities, instructions (how
  the Tag works), what success looks like, Context Sets, Permission Sets and Resource Sets. A Tag can hold
  several. See [Role responsibilities](#role-responsibilities).
- **Volume** — a named storage location, a directory or an S3 bucket prefix: a Workspace Volume
  whose data Runs receive as copies, or an artifact Volume that holds artifact copies; see
  [Volumes](#volumes).
- **Workspace** — a named repository that a Tag's Runs work in. A Worker Host maps a local
  repository to it by name, or a remote Workspace names a repository on any git server; see
  [Workspaces](#workspaces).
- **Workspace Credential** — what git delivery presents to a remote Workspace's git server: an
  SSH key, an HTTPS token, a git credential helper, or a GitHub App. The Control Plane stores its
  name, kind, and a non-secret identifier; the secret stays in the credential vault of the
  machine that runs the Control Plane. See [Workspace Credentials](#workspace-credentials).
- **Surface Account** — an enrolled external workspace or account; credentials remain in the
  credential vault. `supertag setup surface` enrolls one interactively, and a SurfaceAccount
  manifest declares one; see [Declared Surface Accounts](#declared-surface-accounts).

Roles, Permission Sets, Context Sets and Resource Sets are shared resources. A Tag lists the Roles it holds.
A Permission Set or Context Set
can be activated directly at one of a Tag's locations when it is situational, referenced by a Role
when it should apply to the work of every Tag in that job, or held by one Tag directly
(`spec.permissionSets` and `spec.contextSets` on the Tag) when it should apply to all of that Tag's
work. A Tag's work gets its own allowed actions, the sets it holds, the sets of its active Roles,
and the sets its location activates. A set that a Tag holds or a Role references cannot be
deleted.

A Resource Set limits work across the whole organization or through `spec.resourceSets` on
a Role, Tag or Team. Each distinct pool applies once, including pools from all parent Teams.
The scheduler checks these limits when it offers work, even for Runs already in the queue.
See [Resource Sets](resource-sets.md) for an example and how to inspect usage.

Team membership places the Tag in the organization. The Run gives it current direction. A Tag's Worker Host bindings define where its Runs may run; the
scheduler then chooses a compatible harness and model on one of those hosts. None of these resources becomes a separate actor.

## Operational resources

- **User** — a person admitted to the Control Plane, never a machine. Each of their client devices
  enrolls as its own `client:NAME` but acts for them as `user:NAME`, so their conversations and
  work follow them across devices. A Worker Host enrolled with their invite key belongs to them.
  See [Users](#users).
- **Sponsor** — the person accountable for a Tag: a User who may decide the Tag's approval
  requests and who receives the questions it asks. A personal Tag's owner is its Sponsor; an
  operator names one for any other Tag, and a Tag with neither answers to the nearest User who
  leads its home Team or a Team above it. A Tag with no Sponsor answers to the operators. See
  [Sponsors](#sponsors).
- **Project** — an outcome a Tag owns, with a budget, a deadline, a status and an explicit
  completion assessment. It is a conversation with a goal: it talks in the thread it was created
  in, and the work happens in Sessions started beneath it. Set `ongoing: true` for a continuing
  responsibility that only an operator can end. It may carry instructions of its own and name
  the Workspace its work happens in. Its context, a folder of plain files on its Worker Host,
  is what its Sessions share on any harness; see
  [Project context](coordination.md#project-context). A Project names no Team: its conversation
  reaches other Tags only by asking its own Tag's inbox. See
  [Project coordination](coordination.md#projects).
- **Task** — one item of a Project's list: a title, a state (`open`, `in_progress`, `blocked`,
  or `done`), the work Session that claimed it, a short note, and a place in the list. The
  Project's conversation and operators create, edit, order, and remove Tasks; a work Session of
  the Project claims one and updates its state and note. A Project holds at most 200 Tasks that
  are not done. See [Task lists](coordination.md#task-lists).
- **Team** is a unit of the organization: member Tags, member Users, an optional lead, and an
  optional parent Team, in a tree at most three levels deep. Member Tags may message one another
  and share the Team's Workstream, from their inbox and their conversations with people. A Tag
  in several Teams has one as its home Team. An operator may halt a Team, which stops the
  work of its member Tags and of the Tags in the Teams under it, and pauses their open Projects,
  until it resumes. See [Teams](coordination.md#teams).
- **Workstream** is a Team's shared record of posts. Every member reads it. A post has no type and
  wakes nobody; every inbox turn of a member opens with the posts it has not seen, the ones that
  address it first. See [Workstream](coordination.md#workstream).
- **Mailbox** is a Tag's inbox for plain-text messages from other Tags. Every message waiting
  when a turn starts is handled together in that turn, and a message counts as seen once a turn takes it. A Team's
  `spec.wakeLimits` overrides the [wake limits](coordination.md#wake-limits). See
  [Mailbox](coordination.md#mailbox).
- **Session** preserves automatic continuity for one Tag conversation. The `audience` field is
  `shared` or `private`. A direct chat or a conversation in the desktop app is private to one
  person. One Session does not read another's transcript. See
  [across Sessions](../concepts/multiplayer.md#across-sessions-one-tag-many-conversations). A [work Session](../concepts/runs.md#session)
  reports its conversation as `parent_session_id`. In `supertag get session`, `latest_run_state`
  is the state of a work Session's latest Run, `tag_id` its Tag, and `title` its title.
- **Run** records one turn of a Session.
- **Schedule** wakes one Tag later in one Session, once (`at`) or on a recurrence (`every`, a cron
  expression in a time zone). When it is due, the Control Plane queues an ordinary Run; it never
  starts a run. A Tag creates one with its `schedule` tool; an operator or client creates one in
  its own conversation with `supertag schedule create`, and an operator may name a Project's
  conversation instead. See [Schedules](coordination.md#schedules).
- **Trigger** lets another system wake one Tag: it posts a signed JSON event to the Gateway's
  `/triggers/ID` endpoint, and the Control Plane queues an ordinary Run with the Trigger's prompt
  and the event, marked as untrusted data. It may name a Project in place of the Tag: the Run
  is then the next turn of that Project's conversation. A Trigger grants nothing. See
  [Declared Triggers](#declared-triggers).
- **Memory** is what a Tag keeps of what it cannot look up again: its harness's own memory, such
  as Claude Code's auto-memory, which the Worker Host keeps, shared or private to one person's
  conversations. People list and delete memories on that host's machine; they never write them.
  See [Memory](coordination.md#memory).
- **Attempt** records one execution or retry of a Run on a Worker Host.
- **Landing** records where git delivery put one Session's changes; see [Landing](#landing).
- An **approval request** records one ask for a decision on a gated action, with its scope and
  decider. It is operational state listed with `supertag get approval`, not an applied resource.
  See [Approval requests](coordination.md#approval-requests).
- **Worker Host** is the durable enrolled identity and latest observed capacity, capability,
  health, and scheduling state of one execution location.
- **Auth Key** is an operator-issued join secret. Redeeming it enrolls a new Worker Host bound to
  the key's Tags, a Gateway, or a client device, by the key's role. See [Auth Keys](#auth-keys).
- **Operator Token** is a named management credential that the [admin token](glossary.md#admin-token)'s holder issues to one
  teammate or machine. SuperTag records the changes it makes under its name. See
  [Operator Tokens](#operator-tokens).

Each Worker Host's Worklet reports that state to the Control Plane over its own connection. A per-host
credential binds the connection to that Worker Host. Rotation and
revocation block older connections without exposing credentials through ordinary resource reads.
A **connection generation** is the increasing number that identifies the current connection.

Most of these records are inspectable but not declaratively applied. A Project may also be
declared in a manifest; see [Declared Projects](#declared-projects). So
may a recurring Schedule; see [Declared Schedules](#declared-schedules). A Trigger is only
declared; see [Declared Triggers](#declared-triggers).
Otherwise a Project comes from `supertag project create` or a person's `/project` message,
a Team from `supertag team create`, a Schedule from a Tag's `schedule` tool or
`supertag schedule create`, and a Tag's Memory from its harness. A Team's Workstream exists with the Team. Status is never
declared: owners and operators record it explicitly. The execution records report what the service
did.

## Resource envelope

Control Plane resources use a common envelope:

```yaml
apiVersion: supertag/v1
kind: PermissionSet
metadata:
  name: engineering-read
spec:
  permissions:
    - target: runtime
      action: commands:execute
```

A manifest has exactly `apiVersion`, `kind`, `metadata.name`, and `spec`; any other field, such
as `status`, is refused. The Control Plane owns everything else it reports, such as revisions and
phases, and `supertag get KIND ID` prints it as JSON.

The relationship between Tags and Roles follows that same boundary: `Tag.spec.roles` is desired
configuration; `supertag get role-assignment` lists the resulting assignments. A Tag's Worker Host
bindings are not a manifest field: a host that joins with an Auth Key is bound to each of the key's
Tags, and a host in the same `supertag.yaml` as its Control Plane may run every Tag. An operator
changes an enrolled host's bindings with `supertag host bind` and `supertag host unbind`. A Tag with no
bound host waits for one. Storage records used to
preserve policy across admission and recovery are internal implementation details rather than
additional resources.

More Tag fields declare where its Runs execute, where the Tag works, and who may message it:

| Field | Entry | Meaning |
| --- | --- | --- |
| `spec.displayName` | text | The name clients show. Omitted keeps the current value; a new Tag shows its ID. See [Resource IDs](#resource-ids). |
| `spec.runsOn` | label | Labels a bound Worker Host must carry to run the Tag's Runs. See [Worker Host labels](#worker-host-labels). |
| `spec.workspace` | `id`, `baseCommit` or `ref`, `mcp`, `references` | The Workspace the Tag's Runs work in, the commit new Sessions start from or the local branch whose current commit they start from, the `.mcp.json` servers they may use, and the other Workspaces they read. See [Workspaces](#workspaces). |
| `spec.acceptsMessagesFrom` | Tag name | Mailbox grants where this Tag is the recipient |
| `spec.lead` | `true` or `false` | Whether this is the Control Plane's **lead Tag**. Omitted keeps the current value. |
| `spec.maxWorkSessions` | 1 to 1,024 | How many work Sessions the Tag may have open at once, 8 by default. Omitted keeps the current value. See [Open work Sessions](coordination.md#open-work-sessions). |
| `spec.workSessionHarness` | empty or `any` | Empty runs unnamed work Sessions on the Tag harness. `any` lets the claiming Worker Host select the harness for the work Session. Explicit start harnesses take precedence. |
| `spec.memory` | `true` or `false` | Whether the Tag keeps [Memory](coordination.md#memory): its harness's own memory and a daily review. Omitted keeps the current value; a new Tag keeps memory. |
| `spec.volume` | A Volume ID, or `""` | Keeps the Tag's work beyond any one Worker Host: the capturing host's Worklet writes a copy of every capture there, and a capture fails when its copy cannot be written. Its Sessions' checkpoints live there too, so any host that reaches the Volume resumes them; see [Session checkpoints](control-plane.md#session-checkpoints). A file Volume places the Tag only on hosts that map it. Omitted keeps the current value. See [Keep every capture on a Volume](artifacts.md#keep-every-capture-on-a-volume). |
| `spec.sponsor` | A User's name, or `""` | The Tag's named [Sponsor](#sponsors), the person accountable for it. `""` removes it. Omitted keeps the current value; a new Tag has none. Refused on a personal Tag. |
| `spec.resourceSets` | List of Resource Set IDs | Direct limits in addition to those from Roles, Teams and the organization. Omit to keep them or use `[]` to detach them. See [Resource Sets](resource-sets.md). |
| `spec.startRate` | `starts` (1 to 10,000) and `per` (`1m` to `7d`) | At most how many of the Tag's Attempts start per period; `starts: 0` removes it. Omitted keeps the current value; a new Tag has none. See [Start rates](scheduling-and-recovery.md#start-rates). |

Where a Tag answers is a separate `SurfaceLocation` resource, a Tag **location**. It names the
Tag, a channel, repository, chat, or team of a Surface Account, and the Permission Sets and Context Sets
it activates there. `supertag tag update TAG --add-location PROVIDER` creates one for a local
Gateway. See [Manage resources](../operations/resources.md).

The lead Tag is the Control Plane's default Tag: `supertag init` makes the Tag it creates the lead,
and the desktop app shows it first. At most one active Tag is the lead; making
a second one the lead is refused with the name of the current one, so clear that one first with
`lead: false` or `supertag tag put TAG --lead false`. Retiring the lead Tag leaves no lead.
The flag only marks the default Tag that clients open first; it is unrelated to a Team's lead.

Each `acceptsMessagesFrom` entry names one sender Tag this Tag accepts messages from. Tags that
share a Team need no entry. See [Mailbox](coordination.md#mailbox).

Apply merges each of these lists entry by entry, and records who set each entry. See
[Field managers and apply sets](#field-managers-and-apply-sets).

## Resource IDs

Every resource you name has an ID, and every ID follows one rule. An ID is a DNS-1123 label, as in
Kubernetes: 1–63 lowercase ASCII letters, digits, and `-`, starting and ending with a letter or
digit. `10x`, `security-reviewer`, and a generated UUID are IDs. `Security Reviewer`,
`release_manager`, and `app.v2` are not.

The rule covers Tags, Roles, Permission Sets, Context Sets, Resource Sets, Teams, Projects, Schedules, Triggers,
Workspaces, Workspace Credentials, Volumes, Surface Accounts, Tag locations, Worker Hosts, Auth
Keys, and Operator Tokens. A manifest's `metadata.name` is the resource's ID. The Control Plane
checks the rule whenever a resource is created or replaced, and whenever one names another, such
as a Tag naming its Roles. The CLI, the desktop app, and the SDKs all meet the same check. Reads,
deletions, and retirements still accept an ID stored before the rule, so you can remove such a
resource and create it again under a new ID.

IDs that SuperTag or a provider assigns follow their own formats: Session IDs such as
`inbox:<tag>`, Run, Schedule, and operation IDs SuperTag generates, Slack and other provider IDs,
and Gateway and client names.

A display name is separate from the ID. Tags, Roles, Permission Sets, Context Sets and Resource Sets take an
optional `spec.displayName`, and Teams take `spec.name`. A display name is up to 256 bytes of any
text without control characters or surrounding whitespace. Omitted, it keeps its current value,
and a new resource shows its ID. Clients show the display name. `supertag get` reads a Role,
Permission Set, Context Set or Resource Set by its ID or its display name.

```yaml
apiVersion: supertag/v1
kind: Role
metadata:
  name: security-reviewer
spec:
  displayName: Security Reviewer
  purpose: Review changes that affect customer data.
```

## Auth Keys

An Auth Key lets a principal join a Control Plane without copying a credential file. An operator
creates it for one role, and the enrollee redeems it from its own side, choosing its own name:

| Role | Enrolls | Redeemed with |
| --- | --- | --- |
| `host` | A Worker Host | `supertag host enroll HOST_ID`, or a host service's `auth-key` in `supertag.yaml` |
| `gateway` | A Gateway | `supertag gateway enroll` |

```sh
supertag auth-key create ci --role host --tag builder --label linux-ci --reusable --ephemeral
```

The secret starts with `stak_` and is printed once. `supertag get auth-key ci` then shows the key
without it:

| Field | Meaning |
| --- | --- |
| `role` | `host` or `gateway`, or `client` for a User's invite key. It never changes. |
| `allowed_tag_ids`, `all_tags` | Host keys: the Tags every joining host may run. An invite key: the shared Tags its User may talk to; `supertag user set-tags` changes them, and an invite key never has `all_tags`, which a User carries instead. `--all-tags` names every Tag. |
| `user` | An invite key: the User whose devices and Worker Hosts it enrolls. |
| `labels` | Host keys: labels granted to every host that joins. See [Worker Host labels](#worker-host-labels). |
| `reusable` | `false` (default): the key enrolls one principal. `true`: it enrolls any number. |
| `ephemeral` | Host keys: hosts that join are removed after they disconnect. See [Ephemeral Worker Hosts](#ephemeral-worker-hosts). |
| `phase` | `active`, `used` (a one-time key after its first enrollment), `expired`, or `revoked`. |
| `expires_at_ms` | At most one hour for a one-time key and 90 days for a reusable key; `--expires-in-seconds` shortens it. |

The rules:

- The Control Plane stores only a digest of the secret, and `get` never shows it.
- Only operators create, read, and revoke Auth Keys. Tags cannot.
- Keys have no update. To change one, revoke it with `supertag auth-key revoke NAME` and create
  one under a new name. Names are never reused.
- Revoking a key blocks new enrollments. Principals that already joined stay enrolled.
- An enrolling host chooses its Worker Host ID. With a reusable key, an ID already taken enrolls
  as `ID-2`, `ID-3`, and so on. IDs are never reused.
- Enrollment is atomic. Under concurrent use, a one-time key still enrolls exactly one principal.
- Auth Keys are imperative only. They do not appear in manifests, and `supertag apply` rejects
  them.

### Ephemeral Worker Hosts

An ephemeral Worker Host suits a CI job or a short-lived container. Its `ephemeral` field is
`true`. After it stays disconnected for 30 seconds, the Control Plane removes it: the host is
revoked and unbound from its Tags, and `supertag get host ID` shows when it was removed in
`removed_at_ms`. A host that joined but never connected is removed after ten minutes.

Persistent hosts keep the stricter recovery rule: an Attempt whose outcome is unknown keeps its
capacity until the host's Worklet reports evidence. An ephemeral host cannot come back after removal, so its
interrupted Attempts count as stopped. A Run whose Attempt did nothing that running it
again could do twice runs again on another host, within the usual retry limits; any other Run
fails and says why. See [Ephemeral hosts](scheduling-and-recovery.md#ephemeral-hosts).

#### Storage durability

A Worker Host's storage is ephemeral or persistent, and its `ephemeral` field decides it. An
ephemeral host's Run files and artifact copies go with it when it is removed. Every other host
is persistent: [host services](glossary.md#host-service) that `supertag up` starts on your
machine, and hosts that enrolled without an ephemeral key. A remote sandbox, such as on Modal,
is always ephemeral: its Run files are lost when the sandbox stops, whatever host started
it.

The Control Plane stores no artifact bytes, so an ephemeral host's artifacts are lost with it
unless they were copied to a Volume. See [Artifacts](artifacts.md#where-artifact-bytes-live).

## Users

A User is a person admitted to the Control Plane. `supertag user invite` creates one and prints an
invite key, which joins all their devices:

```sh
supertag user invite alice --display-name "Alice Ng" --tag release-bot
supertag get user alice
```

| Field | Meaning |
| --- | --- |
| `name` | The User's ID, such as `alice`: 1-50 lowercase letters, digits, and hyphens. Never reused. |
| `display_name` | The person's name as people read it. |
| `role` | The Role their personal Tag takes; empty means the Control Plane's `personal` Role. |
| `allowed_tag_ids` | Shared Tags their devices may talk to, beside their personal Tags and the Tags they are the named Sponsor of. |
| `all_tags` | Their devices may talk to every shared Tag, including Tags created later, instead of `allowed_tag_ids`. Another User's personal Tag stays theirs alone. |

The invite key is a reusable Auth Key, valid for 7 days unless `--expires-in-seconds` says
otherwise (at most 90 days). `supertag connect` with it enrolls each of the User's devices as
`client:NAME`; `supertag host enroll` with it enrolls a Worker Host that belongs to them. Every
device acts for the User as `user:NAME`: an approver entry, a conversation, a Project a device
created, and its Runs belong to the User, while the audit log records the device that acted.
Inviting an existing User with only their name issues another key; revoke a key with
`supertag auth-key revoke NAME-invite-N`, and one device with `supertag client revoke NAME`.

`supertag user invite NAME --all-tags` lets the User talk to every shared Tag, such as an
administrator who tests any Tag as themselves. Change a User's shared Tags later with
`supertag user set-tags`, which replaces them:

```sh
supertag user set-tags alice --tag release-bot --tag design
supertag user set-tags alice --all-tags
```

A User's device can also start a Run itself, in a Session named for the User, `user/NAME/ID`:
a new one, or one whose first Run the User submitted. The Run is the User's, so any of their devices reads it,
and no other User sees it.

When someone leaves, remove them:

```sh
supertag user remove bob --transfer-to casey
```

It revokes every device, Worker Host, and invite key of Bob's at once, and moves his personal
Tags and unfinished Projects to Casey, whose Worker Hosts then run those Tags. Running work
settles under the new owner. Without `--transfer-to`, it is refused while Bob owns anything, and
says what; retire his Tag first if no one should take it over. Bob stays in `supertag get users`
with `removed_at_ms`, and his name is never reused.

Casey also becomes the [Sponsor](#sponsors) of every Tag Bob sponsored and the lead of every
Team Bob led, and receives the questions those Tags still wait on. Sponsoring a Tag or leading a
Team does not block a removal: without `--transfer-to`, those Tags have no named Sponsor
afterward and those Teams have no lead, so each Tag answers to the next person its Teams give
it, or to the operators. The command prints the Tags Bob was named on as `sponsored_tag_ids`
and the Teams he led as `led_team_ids`.
Bob is a member of no Team afterward.

### Personal Tags

Inviting a new User also creates their **personal Tag**: a Tag with the User's name, owned by them
(`owner: alice` in `supertag get tag alice`). It takes the Role the invitation names, or the
Control Plane's `personal` Role if you defined one; that Role decides what every personal Tag may
do. Without either, the Tag may converse and coordinate but not act. A Tag ID is never reused, so
a User's name must not be taken by a Tag already.

| Who | May |
| --- | --- |
| The owner, from any device | Talk to it; decide its approval requests and answer its questions, as its [Sponsor](#sponsors); set its instructions, harness, model settings, Workspace, and display name with `supertag tag put` |
| Another User | Nothing: their devices don't see it |
| An operator | Everything, including its Roles, Permission Sets, placement, and retiring it |

Until the owner picks a harness, each of the Tag's Runs runs on a host lane whose harness can run
it under the Tag's permissions: Codex, for one, runs only a Tag that may read files. The owner picks
the harness once, even after the Tag has run; after that the Tag keeps it, like every Tag. A personal Tag runs on the owner's own Worker Hosts, the ones enrolled with their invite
key, or on a shared Worker Host an operator binds to it by name: `supertag host bind HOST --tag alice`
for an enrolled host, or `supertag auth-key create NAME --role host --tag alice` for a new one. A host enrolled with `--all-tags` runs shared Tags only, and a
User's own host runs only their Tags.

### Sponsors

A **Sponsor** is the person accountable for a Tag. Every Tag can have one. The first rule that
names a User decides:

| Order | Rule | `get org` shows |
| --- | --- | --- |
| 1 | A personal Tag's owner, always | `owner` |
| 2 | The User an operator names on the Tag | `named` |
| 3 | The User who leads the Tag's home Team | `lead of TEAM` |
| 4 | The User who leads the nearest Team above the home Team | `lead of TEAM` |
| 5 | No one: the operators answer for the Tag | `no Sponsor` |

Rules 3 and 4 walk up the [Team](coordination.md#teams) tree from the Tag's home Team. A Team
that a Tag leads, or that has no lead, is passed over, so no Tag ever answers for another. A Tag
in several Teams with no home Team named gets no Sponsor from its Teams.

An operator names a Sponsor with `--sponsor`, or with `spec.sponsor` in a Tag manifest, and
`--sponsor none` removes it:

```sh
supertag tag put release-bot --instructions "Release engineering" --sponsor alice
supertag get tag release-bot
```

A named Sponsor must be a User who was not removed. A personal Tag refuses `--sponsor`, because
its owner is already its Sponsor. `supertag get tag` prints `sponsor` for a named Sponsor,
`owner` for a personal Tag, and `home_team` for the Team whose lead answers for it otherwise.

Authority follows the Sponsor:

| For the Tag | The Sponsor |
| --- | --- |
| Approval requests | Sees them in their inbox and may decide them, beside the named approvers and the operators. See [Approvers](iam.md#approvers) |
| Questions it asks with `ask` from its inbox Session or a conversation with someone else | Receives and answers them. See [the inbox](coordination.md#operator-inbox) |

Authority follows the Sponsor as it is now. A new Sponsor decides the Tag's pending requests
and receives the questions it still waits on, at once. That holds however the Sponsor changed:
an operator named another User, a Team got a new lead, a Team moved in the tree, or the Tag's
home Team changed. When a change leaves the Tag with no Sponsor, a question already asked stays
with the person the Tag asked, and with the operators, until the Tag has a Sponsor again.

Being a Sponsor grants nothing else. It does not let the Sponsor start a conversation with the
Tag, change it, or see other people's conversations with it. A Tag with no Sponsor works as
before: operators decide its approval requests, and it cannot ask a person outside a Project.

`supertag get org` prints who answers for each Tag:

```sh
supertag get org
```

```text
Operators
  alice (Alice Ng)
    alice: personal Tag; Roles personal
    planner: sponsored as lead of engineering; Roles engineer
    release-bot: sponsored; Roles release-engineer
  bob (Bob Ito)
    bob: personal Tag; Roles personal
    builder: sponsored as lead of platform; Roles engineer
  lead: no Sponsor; lead Tag; Roles engineer

Teams
  Engineering (engineering): lead alice; Users alice, bob
    planner: Sponsor alice (lead of engineering); Roles engineer
    Platform (platform): lead bob
      builder: Sponsor bob (lead of platform); Roles engineer
      release-bot: Sponsor alice (named); Roles release-engineer
    Triage (triage): lead Tag planner
      lead: no Sponsor; lead Tag; Roles engineer
      planner: Sponsor alice (lead of engineering); leads the Team; home Team engineering; Roles engineer
```

Operators stand at the top. Each User holds their personal Tag and the Tags they sponsor, and a
Tag with no Sponsor stands directly under the operators. The Teams follow as a tree: each Team
with its lead and member Users on its line, then its member Tags, then the Teams under it. A
member Tag's line says who its Sponsor is and which rule named them, whether it leads the Team,
and its home Team when that is another Team. A [halted Team](coordination.md#halts-and-the-tree)'s
line ends with `halted`, and each Team under it says which Team stops its Tags. Here are the
Team lines alone:

```text
Teams
  Engineering (engineering): lead alice; Users alice, bob; halted
    Platform (platform): lead bob; stopped by engineering
```

`--output json` prints the same tree as one object:

| Key | Holds |
| --- | --- |
| `operators.tags` | The Tags with no Sponsor |
| `users` | Each User, with `personal_tags` and `sponsored_tags`. `personal_tags` holds more than one Tag for a User who took over a removed User's personal Tag |
| `teams` | The Teams at the top. Each has `team_id`, `name`, `parent`, `lead` (`user:NAME`, `tag:ID`, or null), `member_users`, `halted_at_ms` (when an operator halted it, or null), `stopped_by` (the ID of the nearest halted Team above it, or null), `members` (its Tags), and `teams` (the Teams under it, in the same shape) |
| `truncated` | Whether the organization is larger than one read |

Every Tag in it has `tag_id`, `name`, `roles`, `personal`, `sponsor`, `sponsor_source`
(`owner`, `named`, `team_lead`, or null), `sponsor_team` (the Team whose lead the Sponsor is, or
null), `home_team`, and `lead`.

An operator sees the whole organization. A User sees themself, the Tags they may talk to or
sponsor, the Teams made only of Tags they may talk to, and a Team with no member Tags that
names them as its lead or a member. A Team whose parent the User does not see stands at the
top of their tree. Roles are shown to operators only.
One read returns at most 5,000 Users, Tags, and Teams each, and sets `truncated` beyond that.

## Operator Tokens

An Operator Token lets one teammate or machine manage a shared Control Plane without the admin
token. Each token has a name, and SuperTag records what it does as `token:NAME`. When a teammate
leaves or a laptop is lost, revoking that one token is enough; nobody else's access changes.

```sh
supertag operator-token create laptop-2
supertag get operator-token laptop-2
```

`get operator-token` shows a token without its secret:

| Field | Meaning |
| --- | --- |
| `phase` | `active`, `expired`, or `revoked`. |
| `operator_id` | The operator ID recorded for the token's changes, such as `operator:token:laptop-2`. |
| `expires_at_ms` | 90 days after the token was created or last rotated. |
| `last_used_at_ms` | The last request the token authenticated, updated at most once a minute. |
| `rotated_at_ms`, `secret_revision` | The last `supertag operator-token rotate` and how many secrets the token has had. |
| `revoked_at_ms` | When the token was revoked. |

The admin token and Operator Tokens differ in one way:

| Credential | Can |
| --- | --- |
| Admin token | Everything, including creating, listing, rotating, and revoking Operator Tokens. Changes are recorded under the Control Plane's configured operator ID, such as `local`. |
| Operator Token | Everything else the admin token can: apply and delete resources, create Auth Keys, create and direct Projects, decide approvals, message, cancel, and read. Changes are recorded as `token:NAME`. |

The rules:

- The secret starts with `stop_`. It is shown once, when the token is created. The Control Plane
  stores only its SHA-256 digest and compares digests in constant time. `list` and `get` never show
  the secret.
- Tokens have no update; `rotate` replaces the secret and keeps the name. Names are never reused, so `token:NAME` always means one token.
- Revoking a token refuses it on the next request. An expired token is refused the same way.
- Approval policies can name a token as an approver: `operator:token:laptop-2`.
- Operator Tokens are imperative only. They do not appear in manifests.

## Worker Host labels

A label is a short placement hint on a Worker Host, such as `macos`, `gpu`, or `workspace:app`.
Bindings and labels answer different questions:

- A Tag's bound Worker Hosts are the hosts that may run its Runs: those whose Auth Key named the
  Tag, and a local host service, which may run every Tag.
- A Tag's `spec.runsOn` labels choose among those hosts. A host is eligible only when it is bound
  to the Tag and carries every label in `runsOn`. An empty list means any bound host.

For example, a Tag with `runsOn: [macos, gpu]` and three bound hosts runs only on a bound host
labeled both `macos` and `gpu`. An unbound host never runs its Runs, whatever its labels.

```yaml
apiVersion: supertag/v1
kind: Tag
metadata:
  name: ios-builder
spec:
  runsOn: [macos, arm64]
```

A label is 1-63 lowercase letters, digits, dots, colons, hyphens, or underscores, starting with a
letter or digit. SuperTag lowercases labels and matches them exactly. There is no selector
language. A host carries three kinds of label:

| Kind | Labels | Set by |
| --- | --- | --- |
| Automatic | `linux`, `macos`, or `windows`; `x64` or `arm64`; `harness:NAME` for each harness; `workspace:NAME` for each declared checkout; `mcp:NAME` for each [MCP server in the host's catalog](../surfaces/worker-tools.md) | The Worker Host |
| Declared | Any label, such as `gpu` | A [host service's `labels`](supertag-yaml.md#host-labels) in supertag.yaml, or `supertag worklet --label LABEL` |
| Granted | The Auth Key's `spec.labels` | The Auth Key the host joined with |

`labels` in `supertag get host ID` lists all of a Worker Host's labels. `granted_labels` lists those its
Auth Key granted. Automatic and declared labels come from the host's latest connection and are
self-reported: a host can claim any label. Labels therefore decide placement only. They never grant
access, and a Tag's bindings stay the only way to let a host run its Runs.

A Run in a named Workspace runs only on a bound host that serves it and so carries
`workspace:NAME`: a host that maps the local Workspace, or, for a remote Workspace, a host that serves it
(`--remote-workspace NAME`, or `remote: true` in `supertag.yaml`). The host must also carry the Tag's `runsOn` labels. When no
bound host carries the required labels, the Run waits. Its
scheduling record names the requirement, such as `labels:macos,gpu`, and `supertag describe run`
prints `No bound Worker Host has labels: macos, gpu`. The list names the labels no bound host
carries; when each label exists on some host but none carries them all, it names every required
label. For an `mcp:NAME` label, it also names the missing MCP server, such as `No bound Worker Host
provides MCP server sentry`.

A Run granted `commands:execute` also skips an **unsandboxed harness**: one that runs commands
as the host's user, without an operating-system sandbox: Claude Code, Cursor, or OpenCode on a
local host (any of them on a local-vm host, or with a Workspace in a Modal or your own provider's sandbox, runs
commands in its container or sandbox instead, and so does Claude Code on a host with
`sandbox-commands`). It
runs on one only when the host service lists it in `allow-unsandboxed-commands`. Otherwise it runs
on another Worker Host, such as one serving Codex, or waits. See
[Unsandboxed harnesses](supertag-yaml.md#unsandboxed-harnesses).

`runsOn` is set in a Tag manifest or with `supertag placement runs-on TAG LABEL...`. Each label is its own
entry under the [field manager rules](#field-managers-and-apply-sets), so a label that one apply
set adds survives another set's apply. Per-Project and per-Run labels are not supported yet.

## Role responsibilities

A Role's `spec.responsibilities` lists its ongoing duties in order, and `spec.success` says what
success looks like. The Tag reads both on every Run, with the purpose and with `spec.instructions`
under "How you work". An entry is plain text, or an object with these fields:

| Field | Value | Meaning |
| --- | --- | --- |
| `text` | Up to 1,000 characters | The duty. Required, and unique within the Role. |
| `standing` | `true` or `false` (default) | A Schedule or Trigger can route an event to one active holder. |
| `id` | A [resource ID](#resource-ids) | The responsibility's key within the Role. Unique. |
| `paused` | Boolean, default `false` | Stop accepting events for this duty. |
| `taskLimit` | Positive integer | Maximum accepted turns across all holders of this duty, including work Sessions and reports. |
| `budgetLimitMinor` | Positive integer | Maximum reported spend in US cents. Requires a harness that reports cost. |
| `budgetCurrency` | `USD` | Required with `budgetLimitMinor`. |
| `runtimeActions` | List of action names | Narrow the holder's allowed actions. Omit to inherit them. An empty list permits none. |

```yaml
apiVersion: supertag/v1
kind: Role
metadata:
  name: maintainer
spec:
  purpose: Keep the repository healthy.
  responsibilities:
    - Answer new issues within a day.
    - id: main-green
      text: Keep main green.
      standing: true
      taskLimit: 100
  instructions: Read the CI logs before changing code.
  success: Main stays green and no issue waits a day for an answer.
```

A Role takes at most 64 responsibilities, and `success` at most 8 KiB.

A standing duty needs a turn limit or a spending limit to receive events. The Control Plane
counts usage by Role ID and responsibility ID across edits and reassignments. Removing an
established limit blocks the duty. Changing the Role revision cancels outstanding duty Runs.
A monetary limit requires a harness that enforces the remaining allowance. Concurrent Runs
can spend past that limit before they report costs. An unpriced finished attempt blocks
further spending. A standing duty without an `id` gets the first 12 hex digits
of the SHA-256 of its text. Give it an explicit ID to keep its event sources and usage history
connected when you reword it. Check the ID with `supertag get role`.

A spending limit uses the cost each active Run has reported so far. Concurrent Runs can
spend before their next cost reports arrive. An accepted delegated Project reserves its
budget against the duty. If a finished or stopped Attempt has unknown cost, the Control
Plane blocks further spending from this duty.

The active holder with the lexicographically smallest Tag ID takes the next event. A retired
Tag is ineligible. When there is no eligible holder, the duty cannot dispatch work.
Assigning a Role alone starts no Run and creates no Project.

On upgrade, SuperTag moves unambiguous Schedules and Triggers from automatic Projects to
their duties and waits for previously accepted Runs to finish. Set a limit and resume
the migrated Schedules after the old Project closes. A one-time Schedule retains its due time.
Check Control Plane startup output for Projects that need review.
For example, two automatic Projects for the same duty may have overlapping Schedules.
SuperTag pauses active Schedules and disables Triggers on those Projects. Review their
settings, choose the event sources and limits to keep, and close the old Projects before
routing events to the duty. Explicitly created ongoing Projects are unchanged.

## Execution settings

Execution settings choose the harness, model, and reasoning effort a Tag's Runs use. For
example, a Reviewer Role can run on Codex with one model at medium or high effort:

```yaml
apiVersion: supertag/v1
kind: Role
metadata:
  name: reviewer
spec:
  displayName: Reviewer
  purpose: Review changes before they merge.
  execution:
    harness: codex
    models: [gpt-6-sol]        # allowed models; the first is the default
    efforts: [medium, high]    # allowed efforts; the first is the default
```

`spec.execution` takes the same fields on a Role and on a Tag:

| Field | Value | Meaning |
| --- | --- | --- |
| `harness` | One harness name, such as `codex` or `claude-code` | Runs execute only on that harness. |
| `models` | A list of model IDs | Each is allowed, and the first is the default. |
| `efforts` | A list of `low`, `medium`, and `high` | Same rule as `models`. |

A `harness` or `models` left out allows anything the Worker Host offers and uses the host's
default. Effort is different: when neither the Tag nor its Roles set `efforts`, Runs start at
`low`, and `medium` and `high` stay allowed. An `efforts` list keeps its own first value as the
default. Starting low keeps routine work cheap; the actors raise effort when work needs it. A Role sets
the default and allowed range for its Tags. A Tag's own `spec.execution` overrides its Roles' field
by field, so the Tag wins. Roles that set a field to the same value agree. When two of a Tag's
Roles set a field to different values and the Tag does not set it, the Roles conflict, and no
ordering rule picks one. SuperTag refuses every change that would make a conflict: assigning the
Role, putting or applying the Tag or the Role, and `supertag diff`. The error names the Tag, the
field, and the Roles; set the field on the Tag, or give the Roles the same value. A Tag that
already holds conflicting Roles accepts no Run until you resolve it, and `supertag describe tag`
shows the conflict under `execution`. A Role's models apply only to its own harness: a Tag on
another harness does not inherit them, so they meet no other harness's models.
A Tag keeps the harness it was created with; changing `harness` on an existing Tag is refused, so
create a new Tag for another harness. A Tag created without a harness may choose its first one
later. A work Session may name another harness with
`start_session`; see [work Sessions](../concepts/runs.md#other-sessions).
`supertag describe tag` prints the resulting range under `execution`.

What the harness supports differs: Claude Code checks each native tool call, Codex enforces a token
limit, OpenCode ignores effort. A Tag read with `supertag describe tag`, or written with
`supertag tag put` or `supertag apply`, carries the read-only `harness_support`: the capabilities
the Tag's bound Worker Hosts report for its harness, and a gap for each of its settings the harness
cannot honor. A write that would add a Permission Set or approval rule no host of the harness can
enforce is refused. See [Harness capabilities](harnesses.md).

Each harness maps effort to its own option. Codex receives it as `model_reasoning_effort`, and
Claude Code receives it as its effort option. OpenCode has no effort option, so it ignores effort
and the Attempt records that it did.

When SuperTag accepts a Run, it records one harness, model, and effort for it, from the acting
Tag's own range. See
[Scheduling and recovery](scheduling-and-recovery.md#placement-by-harness-and-model).

`execution` is one field under the [field manager rules](#field-managers-and-apply-sets): one
manager owns all its settings together. `supertag get role ID` and `supertag get tag ID`
print it as JSON. Tags and Roles without `execution` run on
whatever harness and model their Worker Hosts offer, starting at low effort.

## Workspaces

A **Workspace** is a named repository that a Tag's Runs work in. Each Attempt gets its own
checkout of the Workspace at an exact commit, and its changes come back as a branch or a patch,
or land on a git server. A Workspace has one of two sources:

- **A local Git repository** that a Worker Host maps by name: a host service's `workspaces` in
  `supertag.yaml`, or `--workspace-id ID --workspace-source PATH` on `supertag worklet`.
  Several hosts may map the same name to their own clones. The Control Plane stores no record of
  it.
- **A remote Workspace**: a repository on any git server, declared as a `Workspace` resource.
  Hosts that serve it (`--remote-workspace NAME`) read each Session's source from the
  server themselves, with the read Workspace Credential the Control Plane grants for that one
  read, so they need no clone and store no credential.

```yaml
apiVersion: supertag/v1
kind: Workspace
metadata:
  name: handbook       # 1-80 letters, digits, '.', '-', or '_', starting with a letter or digit
spec:
  remote: ssh://git@git.acme.internal/handbook.git   # https://, ssh://, user@host:path, or file://
  ref: main                     # optional: the branch new Sessions start from; default branch if omitted
  credential: handbook-rw       # or credentials: { read: NAME, push: NAME }; omit for none
  land: { merge: drafts }       # optional: { merge: TARGET } or { review: { base: BRANCH } }
  forge: github                 # optional: a self-hosted GitHub; github.com needs no forge
  mascc: { content: full }      # optional: coordinate Sessions across Worker Hosts through mascc
```

| Field | Rules |
| --- | --- |
| `remote` | `https://` or `ssh://` URL, scp-style `user@host:path`, `file:///absolute/path` for a bare repository on the Control Plane's machine (readable only by hosts that share its filesystem), or `http://` to a loopback address. Never a password, token, or `ext::` helper |
| `ref` | A branch name. Each new Session pins the commit it names once; every Run of the Session starts there |
| `credential`, `credentials` | Names of [Workspace Credentials](#workspace-credentials) that must exist. `read` reads the source; `push` lands changes |
| `land` | Every delivered Run updates the Session's branch `supertag/session/HASH`, with or without `land`. `{merge: TARGET}` also merges a finished Session into `TARGET`, a branch outside `supertag/`. `{review: {base: BRANCH}}` also opens or updates the Session's draft pull request against `BRANCH`; it needs a GitHub forge and a GitHub App or HTTPS token push credential. |
| `forge` | `github` for GitHub Enterprise Server, whose API is `/api/v3/` on the remote's host. A github.com remote is GitHub without it; any other remote is a plain git server, which has no review |
| `mascc` | `{}` or `{content: full}` (the default), or `{content: metadata}`. Worker Hosts that map the Workspace with mascc share what each Session reads and writes through `refs/mascc/*` on the remote, so a Session is warned about work on other hosts. `full` puts prompts, commands, tool output, and uncommitted changes on the remote; `metadata` puts no content there. See [mascc across Worker Hosts](supertag-yaml.md#mascc-across-worker-hosts) |

A Tag names its Workspace in `spec.workspace`:

```yaml
apiVersion: supertag/v1
kind: Tag
metadata: { name: builder }
spec:
  roles: [builder]
  workspace: { id: app, baseCommit: 4f2c0d1e9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d, mcp: [docs-search] }
```

A local Workspace needs a full `baseCommit` or a `ref`, never both. New Sessions start from the
base commit, and later Runs of a Session continue on the Session's branch,
`supertag/session/HASH`. `ref` names a local branch, such as `main`, instead: the Worklet
that starts a Session's first Run records the commit the branch names in its host's checkout, and the
Session works from that commit once it has delivered one of its own; until then each Run looks the
branch up again. See
[Follow a branch instead of a commit](../guides/workspaces.md#follow-a-branch-instead-of-a-commit).
A remote Workspace omits both. `mcp` selects servers from the `.mcp.json` at the base commit. The Tag's Runs execute only on
hosts that serve the Workspace. A Project works in its owner Tag's Workspace unless it names
[a Workspace of its own](coordination.md#a-projects-workspace).

`references` lists up to eight other Workspaces the Tag's Runs read, each as
`{workspace, path, ref}`. Each Attempt gets a read-only copy of each one, without `.git`,
outside its checkout, in a directory named after `path` or the Workspace ID; it is never
delivered. A local reference reads the commit its `ref` names on the Worker Host, or the branch
its repository has checked out. A remote one omits `ref`: each Session pins its commit when it
begins. A Run executes only on hosts that map every local reference and read remote Workspaces.
Only an operator changes references, and a remote Workspace that a Tag or an open Project
references cannot be deleted.
See [Read other repositories](../guides/workspaces.md#read-other-repositories).

A local Workspace's `land` lives in its host service's `workspaces` entry in `supertag.yaml`; see
[supertag.yaml](supertag-yaml.md).

### Workspace Credentials

A Workspace Credential is created on the machine that runs the Control Plane with
`supertag workspace credential add NAME`, and one of:

| Kind | Flag | Identifier the Control Plane stores |
| --- | --- | --- |
| SSH key | `--ssh-key PATH`, optionally `--known-hosts PATH` | The key's SHA256 fingerprint |
| HTTPS token | `--https-token` (from `SUPERTAG_WORKSPACE_TOKEN` or a hidden prompt), `--username` | The user name |
| Credential helper | `--credential-helper HELPER` | The helper's program name |
| GitHub App | `--github-app --app-id ID --installation-id ID --private-key PATH` | `app:ID/installation:ID` |

A GitHub App credential reaches only `https://` GitHub remotes. For each operation git delivery
mints a token for the one repository with only what that operation needs: `contents: read` to read,
`contents: write` to push, and `pull_requests: write` to open or update a review's pull request.
Tokens are never stored. The key is a separate copy from any the GitHub surface keeps.

The secret goes to the credential vault the Control Plane reads (`SUPERTAG_CREDENTIAL_VAULT`,
in `SUPERTAG_STATE_DIR` by default) under `workspace-credential/NAME`, never to the database or a
harness. A hosted Control Plane can read it from its environment instead; see
[Environment credential vault](credential-storage.md#environment-credential-vault). A Worklet that reads the Workspace gets it, or a minted GitHub App token, for that one
read and keeps it only in memory; a credential helper is never handed to a host, so hosts can't
read with one. An SSH key without `--known-hosts` trusts the server's first host key and
remembers it, on the Control Plane and in each Worklet separately. `supertag workspace credential remove NAME` refuses while a Workspace names it.

### Landing

The Worklet that ran a Run lands its verified commits on a remote Workspace's server, from
its own copy of them, right after the Run finished: the harness never pushes. Every delivered
Run updates the Session's branch; `land` adds a merge or a review. The Worklet pushes only
`supertag/session/...` branches and the Workspace's merge target, fast-forward only, whatever the
credential could do. A review's pull request is opened by the Control Plane's git delivery once the
branch is pushed. Git delivery then reads each Session's latest landed branch back with
`ls-remote`; a branch that no longer names the delivered commit was changed outside SuperTag, and
the landing's `reason` says so. That detects such a change but cannot prevent it: protect
`supertag/**` and your target branches on the server. A Landing's state:

| State | Meaning |
| --- | --- |
| `queued` | Waiting for the Worklet that holds the delivery, or, for a pushed review branch, for git delivery to open its pull request |
| `claimed` | A Worklet is pushing, or git delivery is opening the pull request |
| `landed` | The branch or target names `landed_commit`; in review mode, `pull_request` is open from the branch |
| `conflict` | The Session's changes conflict with the target in `conflicts`; nothing was merged, and `follow_up_run_id` merges `target_commit` into the Session |
| `held` | Refused until someone acts, such as a branch changed outside SuperTag, a missing credential, or Git LFS |
| `superseded` | A newer delivery of the same Session replaced it before it landed |

`merge` lands a Work Session when its Tag or an operator closes it or its Project closes, and
again when a merge follow-up Run succeeds. `review` pushes every delivered Run's branch, then
opens the Session's draft pull request or updates its title and description; it never merges,
closes, reopens, or marks it ready, and holds the landing when the pull request was closed or the
branch has another one. The pull request's merge, reported by the GitHub surface's webhook, closes
the Work Session with the reason `merged`. Merge commits are authored by the Tag's name with a
SuperTag no-reply address, with the requester as a `Co-authored-by` trailer. For a remote
Workspace, content checks are the server's job: SuperTag runs no tests or hooks before landing. A
local Workspace that merges can name a `check` that must pass first; see
[Check a merge before it lands](../guides/workspaces.md#check-a-merge-before-it-lands).

Volumes attach copies of data outside the checkout with `supertag tag put --workspace-mounts`. See
[Work in a repository with Workspaces](../guides/workspaces.md) and
[Workspace staging](worker.md#workspaces).

### Workspace Volume copies

A Tag declares the Volume copies its Runs receive with `supertag tag put TAG --workspace-mounts
FILE`. The file is a JSON array; each entry places one Workspace Volume at an absolute path
outside the checkout:

```json
[{ "volumeId": "datasets", "destination": "/srv/supertag-mounts/datasets",
   "maxBytes": 1073741824, "access": "read-only" }]
```

| Field | Default | Meaning |
| --- | --- | --- |
| `volumeId` | required | A Workspace Volume registered with `supertag workspace-volume put` |
| `destination` | required | Normalized absolute path directly inside a `destinationRoot` that serving Worker Hosts map. Not a dot name, not overlapping another copy or a protected system path. |
| `maxBytes` | 1 GiB | The most bytes the copy holds and its write-back may change: 1 to 20 GiB |
| `access` | `read-only` | `read-write` writes changed and created files back after a successful Attempt, and requires `files:write` |

A Tag has at most eight copies. Its Runs must allow `files:read`, may not allow
`commands:execute` or `web:fetch`, and run on Codex, Claude Code, Cursor, or OpenCode. The Control
Plane freezes each Volume's source, credential name, and revision when it accepts a Run. Only a
Worklet whose `--workspace-mount-mappings` maps that exact Volume, credential name, and
destination root claims the Run; a retargeted Volume leaves queued Runs unplaceable.

The Worklet stages each copy for one Attempt and removes it when the Attempt ends.
A copy holds at most 10,000 files and visits at most 40,000 entries, and one Attempt copies
at most 20 GiB across its copies. Links, hard-linked files, files on another filesystem, and the
names `.git` and `.supertag-*` are refused. A remote Modal Workspace receives the staged
files at `volumes/<digest>/<name>` inside its checkout; the returned tree never includes them.
Read-only provider-native Modal Volume mounts are on the backlog.

### Read-write copy contract

After a successful Attempt, the Worklet writes each changed and created regular file of a
read-write copy directly to its Volume: to a `file://` directory without following links, or to
`s3://` with a streamed, signed `PUT`. It never writes deletions or links, and a failed or
cancelled Attempt writes nothing. Before the first write it refuses more than 1,000 changed
files, any file over 5 GiB or the copy's `maxBytes`, a changed total above `maxBytes`, and names
the Volume cannot hold. A refusal writes nothing. Writing in key order stops at the first failure.

Each copy's summary records `volume_id`, `destination`, `status` (`complete`, `partial`, or
`refused`), written `files` with `key`, `size`, and `sha256`, `skipped`, an `error` with `key` and
`reason` when present, and `not_attempted`. `supertag describe run ID` shows it as the Run's
mount writes. A `partial` or `refused` write-back fails the Run.

## Volumes

A Volume names a place where data lives outside git, such as a dataset in a bucket or a directory
on the Worker Host. Volumes are Experimental. There are two kinds, registered separately:

- A **Workspace Volume** holds data Runs receive as copies; see
  [Workspace Volume copies](#workspace-volume-copies).
- An **artifact Volume** keeps a Tag's work beyond any one Worker Host, such as a copy of every
  capture, when a Tag names it as its `volume`; see
  [Keep every capture on a Volume](artifacts.md#keep-every-capture-on-a-volume).

```sh
supertag workspace-volume put datasets --source s3://acme-data/datasets/v3 --credential acme-data
supertag workspace-volume put notes --source file:///srv/data/notes
```

| Setting | Meaning |
| --- | --- |
| `--source` | A canonical `file:///ABSOLUTE/PATH` on the Worker Host, or `s3://BUCKET/PREFIX` with a non-empty prefix and no trailing slash. Query settings, `r2://`, `gs://`, and `modal-volume://` are refused. |
| `--credential` | Required for `s3://` and refused for `file://`: a label of 1-63 lowercase letters, digits, hyphens, or underscores that each serving Worker Host maps to its own keys. The Control Plane stores only the label. |
| `--expected-revision` | The revision you last read, or 0 to create. A stale revision is refused. |

A source carries no connection settings. Each Worker Host owner pins them in the host's
`--workspace-mount-mappings` file: `endpoint` (an HTTPS origin), `region`, and
`credentialEnvPrefix`, the prefix of the environment variables holding the keys
(`PREFIX_ACCESS_KEY_ID`, `PREFIX_SECRET_ACCESS_KEY`, optional `PREFIX_SESSION_TOKEN`). Requests are
path-style. So whoever registers a Volume cannot send a host's signed requests, or a read-write
copy's Run output, to an endpoint the host did not choose. A `file://` mapping takes none of
these; the mapping itself is the host owner's consent.

`supertag get workspace-volume NAME` shows a Workspace Volume's source, credential label, and
revision. Changing a source is a new revision.

An artifact Volume is registered with `supertag volume put NAME --source SOURCE --operation-id ID`
or a manifest,
whose only field is `spec.source`:

```yaml
apiVersion: supertag/v1
kind: Volume
metadata: { name: archive }
spec:
  source: s3://acme-artifacts/archive
```

`supertag get volume` lists artifact Volumes. The Control Plane maps none of them and carries no
Volume byte: Worklets write and read them, a file Volume through each host's own `--volume`
mapping, an S3 Volume through URLs the Control Plane presigns with the credential `supertag volume
credential set` stores in its vault. For what a Volume keeps when a sandbox or host dies, see
[Persistence](../concepts/persistence.md).

### Volume security

An artifact Volume stores captured Run files governed by artifact grants. Workspace Volume copies
cannot expose an artifact Volume, a parent location, or any location beneath it. Placement checks
registered artifact Volumes; dispatch checks them again. Every host that maps a file Volume, and
anyone holding an S3 Volume's credential, can read every Tag's data on it: use one Volume per
trust domain.

SuperTag compares locations, not source URL strings. File paths compare by component, and on
macOS also case- and Unicode-insensitively, so `/srv/Data` and `/srv/data` are one location.
Because no source carries an endpoint, an `s3://` Workspace Volume compares with an S3 artifact
Volume by bucket name and nested prefix on any endpoint, and SuperTag refuses an overlap in either
direction. So an endpoint alias, such as a virtual-hosted or path-style spelling of the same store,
cannot expose artifact storage to a Run. Distinct prefixes such as `artifacts` and
`artifacts-other` remain separate.

The Worklet checks its mappings again against its own state, its Workspaces, home
configuration, and the artifact paths the Control Plane discloses for each Attempt. It
compares real paths and directory identities, so a bind mount or link that reaches protected
storage under another spelling is refused.

## Field managers and apply sets

A manifest from version control, an operator running `supertag tag put`, and a second team's
manifest may all change one Tag. SuperTag records which writer last set each field, so one writer
does not silently undo another.

A **field manager** is the name recorded for that writer:

| Field manager | Writes |
| --- | --- |
| `apply` | `apply -f` without `--set` |
| The set name | `apply -f` with `--set NAME` |
| `provision` | Resources a `control-plane` service's `provision` creates on `supertag up` |
| `cli` | Imperative commands such as `tag put`, `placement runs-on`, and `mailbox-grant allow`, Worker Hosts joining with an Auth Key, and any other change made outside apply |

A field is either one value or one entry of a list. Each entry of a Tag's `spec.roles`,
`spec.runsOn`, and `spec.acceptsMessagesFrom` has its own manager. Every other field, such as a
Role's `spec.purpose`, a Permission Set's `spec.permissions`, or a Team's `spec.members`, is a
single value. Messages name fields by path, such as `spec.purpose` or `spec.roles[builder]`.

Apply follows four rules for each field:

1. **Omitted and yours: removed.** A field this manager set that the manifest now omits is removed.
   A single value returns to its default.
2. **Omitted and someone else's: kept.** A field set with `supertag tag put` survives.
3. **Changed and someone else's: conflict.** Apply refuses and names the field and its manager.
   `--force-conflicts` applies the change and moves the field to the applying manager.
4. **Same value: no conflict.** Setting the value another manager already set moves the field to
   the applying manager. Each field has one manager.

Imperative commands keep their own rule: they change only what they name. SuperTag stores a digest
of each field's value when apply writes it. A field whose value later differs changed outside
apply, so it belongs to `cli`. A resource with no record belongs entirely to `cli`, so its first
apply conflicts rather than deletes.

An **apply set** is a named group of resources that one input declares. `--set NAME` records every
resource in the input as a member of that set, and writes as field manager `NAME`.
A resource belongs to at most one apply set; applying it under another set moves it. `--prune`
removes the set's members that the input no longer lists, as [Deletion](#deletion) describes,
and keeps, and reports, a member that is still in use. A kept member stays in the set for the next prune. See
[Manage an organization as a set](../operations/resources.md#manage-an-organization-as-a-set).

`supertag.yaml` is not a source of resources. It lists the services `supertag up` runs, and
`apply` refuses it. See
[supertag.yaml and local state](supertag-yaml.md).

## Declared Projects

A Project manifest declares standing work, such as an ongoing responsibility, beside the Tags
that do it.

```yaml
apiVersion: supertag/v1
kind: Project
metadata:
  name: dependency-upkeep
spec:
  ownerTagId: maintainer
  outcome: Keep dependencies current and the build green. Open a pull request for each upgrade.
  ongoing: true
  budgetLimitMinor: 50000
  budgetCurrency: USD
  deadline: "2027-01-01T00:00:00Z"
  runtimeActions: [files:write]
  instructions: Upgrade one dependency per pull request, and never skip the changelog.
  workspace: { id: app, ref: main, references: [{ workspace: protos }] }
```

| Field | Meaning |
| --- | --- |
| `metadata.name` | The Project ID. |
| `spec.ownerTagId` | Required. The owner Tag. |
| `spec.outcome` | Required. One natural-language statement of the outcome. |
| `spec.ongoing` | `true` for a responsibility that only an operator ends. Default `false`. |
| `spec.budgetLimitMinor`, `spec.budgetCurrency` | The budget, in minor units of an uppercase currency. |
| `spec.deadline` or `spec.deadlineMs` | An RFC 3339 time with a time zone, or milliseconds since the epoch. |
| `spec.runtimeActions` | Runtime actions its turns may receive. Omitted: what the owner's Permission Sets allow when it is created. |
| `spec.instructions` | How to work on the Project, up to 16,000 characters. Its conversation's turns and each new work Session receive them. See [Project instructions](coordination.md#project-instructions). |
| `spec.workspace` | `id`, `baseCommit` or `ref`, and `references`, as in a Tag's `spec.workspace`: the Workspace the Project's work happens in. Omitted: the owner Tag's. See [A Project's Workspace](coordination.md#a-projects-workspace). |

Applying a Project that does not exist creates it and queues its owner's first turn, as
`supertag project create` does. Applying it again changes its deadline, raises its budget, and
replaces its instructions when the manifest's differ; omitted `instructions` keep the current
ones, and an empty string removes them. The outcome, the owner and the Workspace are fixed: a
manifest that changes one is refused. Change a running Project's other settings with
`project set-runtime-actions`, `pause`, `resume`, `cancel`, or `complete`.
`supertag get project ID` returns the full Project record as JSON.

## Declared Schedules

A Schedule manifest declares a recurring wake-up, such as a weekly summary, beside the Tag that
does it. Operators only.

```yaml
apiVersion: supertag/v1
kind: Schedule
metadata:
  name: weekly-summary
spec:
  tag: lead
  every: "0 9 * * MON"
  timeZone: Europe/Berlin
  note: Summarize open work and what is blocked.
```

| Field | Meaning |
| --- | --- |
| `metadata.name` | The Schedule ID: 1 to 63 lowercase letters, digits, and hyphens. |
| `spec.tag` | The Tag's ID. Choose one fixed target for the Schedule, either a Tag, a Project or a Role duty. |
| `spec.role` and `spec.responsibility` | Role ID and standing responsibility ID. Each occurrence starts a fresh Session for one active holder. |
| `spec.project` | The ID of an open Project. The Schedule wakes the Project's owner Tag in the Project's conversation. |
| `spec.every` | Required. A cron expression. Occurrences are at least an hour apart. |
| `spec.timeZone` | An IANA name. Omitted: the Control Plane's time zone. |
| `spec.note` | Required. What the Tag should do when woken, up to 4,000 characters. |

A Schedule that names a Tag fires in the applying operator's conversation with the Tag. One that
names a Project fires in the Project's conversation: its turns count against the Project's
budget, a paused or limited Project keeps them queued, and closing the Project cancels the
Schedule, as for a Schedule the Project's own turn creates. Applying it again with a
changed `every`, `timeZone`, or `note` updates it in place, keeps its history, and moves its next
time to the next occurrence. A paused Schedule stays paused; a deleted one becomes active again.
A one-off Schedule cannot be declared; use `supertag schedule create --at`. Each field has a
[field manager](#field-managers-and-apply-sets), and `apply --set NAME --prune` deletes a Schedule
the set no longer declares.

## Declared Triggers

A Trigger manifest lets another system, such as CI or monitoring, wake a Tag by posting a signed
JSON event to `<gateway>/triggers/<name>`. Operators only. The guide
[Wake a Tag from another system](../guides/triggers.md) walks through one.

```yaml
apiVersion: supertag/v1
kind: Trigger
metadata:
  name: ci-failures
spec:
  tag: release-captain
  secret: {file: ./ci-trigger.secret}
  dedupe: "$.id"
  filter: '$.conclusion == "failure"'
  prompt: |
    CI reported a failure. Find the cause and report it in #eng: {{event}}
```

| Field | Meaning |
| --- | --- |
| `metadata.name` | The Trigger ID: 1 to 63 lowercase letters, digits, and hyphens. |
| `spec.tag` | The ID of the Tag it wakes. Choose one target, either a Tag, a Project or a Role duty. |
| `spec.role` and `spec.responsibility` | Role ID and standing responsibility ID. Requires `spec.dedupe`. Each event starts a fresh Session for one active holder. See the [CRM example](../guides/triggers.md#route-crm-events-and-scheduled-checks-to-one-duty). |
| `spec.project` | The ID of an open Project. Every event is a turn of the Project's conversation, for its owner Tag; see [Triggers that name a Project](#triggers-that-name-a-project). |
| `spec.session` | With `spec.tag`: the Session ID every event continues. Omitted: each event starts a new Session. |
| `spec.secret` | Required. Where the Gateway reads the shared secret, at least 16 bytes, for each event: exactly one of `{file: PATH}` or `{credential: NAME}`. The Control Plane stores where the secret is, never the secret. |
| `spec.secret.file` | A file on the Gateway's machine. A relative path is read from the manifest's directory. |
| `spec.secret.credential` | A credential in the Gateway's credential store, such as `trigger/ci-failures`, whose `secret` field holds the secret. Store it with `supertag gateway credential store NAME`; a hosted deployment reads it after `supertag deploy secret push` and a deploy. |
| `spec.dedupe` | A JSON path to the source's event ID, such as `$.id`. An event whose ID an accepted event carried in the last 7 days is a duplicate. Omitted: no deduplication. |
| `spec.filter` | `$.path == VALUE`, `$.path != VALUE`, or `$.path` (the field exists). VALUE is a JSON string, number, `true`, `false`, or `null`; a missing field differs from every value. Omitted: every event matches. |
| `spec.prompt` | Required. What the Tag is asked, up to 4,000 characters. `{{event}}`, at most once, becomes the event's JSON, marked as untrusted data. |
| `spec.enabled` | Whether it accepts events. Omitted: `true`. |

A JSON path starts with `$` and names fields with `.name` and array items with `[N]`.

The endpoint takes a `POST` whose body is a JSON value of at most 64 KB. Its
`X-SuperTag-Signature` header holds `sha256=` and the hex HMAC-SHA256 of the exact body under the
secret. The Gateway compares it in constant time and records each event as one delivery:

| Outcome | Answer | What happened |
| --- | --- | --- |
| `accepted` | `202` | It queued a turn in the Tag's Session input queue. |
| `filtered` | `202` | It did not match the filter. |
| `duplicate` | `202` | Its dedupe ID was accepted in the last 7 days. |
| `bad_signature` | `401` | The signature did not match the secret. |
| `refused` | `409` | Its Project takes no new turn. The delivery and the answer's `reason` say why, such as `Project launch is completed`. |

The Gateway answers `400` for a body that is not JSON, `404` for an unknown or disabled Trigger,
`413` for a body over 64 KB, and `503` when it cannot read the secret file; none of these is
recorded. `supertag trigger deliveries NAME` lists the deliveries of the last 7 days; at most the
newest 100 that queued no turn are kept. Each field has a
[field manager](#field-managers-and-apply-sets), and `apply --set NAME --prune` deletes a Trigger
the set no longer declares.

### Triggers that name a Project

```yaml
apiVersion: supertag/v1
kind: Trigger
metadata:
  name: release-failures
spec:
  project: ship-2-1
  secret: {file: ./ci-trigger.secret}
  dedupe: "$.id"
  prompt: |
    A release check failed. Decide what the Project does next: {{event}}
```

With `spec.project`, an accepted event is the next turn of that Project's conversation, with
the Project's instructions, context, and coordination tools. The signature check, the filter,
deduplication, and the size limit are the same. Whoever may declare a Trigger for the Project's
owner Tag may declare this one: an operator. It grants the turn nothing.

| The Project is | An event |
| --- | --- |
| Open | Queues the turn. It counts against the Project's budget and resets its [idle rule](coordination.md#the-idle-rule), as a Schedule's wake-up does |
| Paused | Queues the turn, which waits until the Project resumes |
| Limited, out of budget, or past its deadline | Is `refused`, with the reason |
| Completed or cancelled | Is `refused`, with the reason |

The Project must be open when the Trigger is applied. Closing the Project keeps the Trigger:
`supertag get trigger NAME` shows `project_closed: true`, and every event is refused until the
Trigger names an open Project or is deleted. `supertag get triggers --project ID` lists a
Project's Triggers. A Trigger whose `spec.session` is a Project's conversation follows the same
table.

A turn that an event posted to a Trigger started reads the
[Project context](coordination.md#project-context) without changing it, because the event may
hold text someone outside wrote. Its [memory](coordination.md#memory) is unchanged: a Trigger's
turn uses the Tag's memory as it does outside a Project.

## Declared Surface Accounts

A SurfaceAccount manifest records a connected account's identity and the Gateway that serves it.
It holds no secret: credentials reach that Gateway's vault through `supertag setup surface` or
`supertag gateway credential store`, on the Gateway's machine. A SurfaceLocation manifest binds
one place of that account to a Tag and its policy:

```yaml
apiVersion: supertag/v1
kind: SurfaceAccount
metadata: { name: acme-slack }
spec:
  identity: { provider: slack, teamId: T0123456789 }
  enabled: true
  gateway: local
---
apiVersion: supertag/v1
kind: SurfaceLocation
metadata: { name: eng-channel }
spec:
  accountId: acme-slack
  connectorAccountId: T0123456789
  tagId: lead
  scope: { provider: slack, channelId: C0123456789 }
  enabled: true
  permissionSets: [local-tools]
  contextSets: []
```

| Field | Meaning |
| --- | --- |
| `spec.identity` | The provider and the account's provider ID, such as a Slack `teamId`. |
| `spec.enabled` | Whether the account admits work. |
| `spec.gateway` | The enrolled Gateway that serves it, by the `NAME` of `gateway:NAME`. |

The [collaboration surface guides](../surfaces/README.md) list each provider's identity and scope
fields. `supertag get surface-account NAME` returns the account as JSON.

## Deletion

`supertag delete` removes a Team, Permission Set, Context Set, Resource Set, Volume, Workspace, Trigger, or
surface location. Tags and Roles are retired instead, and Projects and Schedules cancelled; none is
erased. Deletion
never erases history, and it refuses a resource that is still in use:

| Resource | Refused while |
| --- | --- |
| Resource Set | It applies organization-wide or a live Role, Tag or Team lists it |
| Permission Set, Context Set | A Role lists it, a Tag that is not retired holds it, or a surface location activates it |
| Volume | Reserved or verified artifact copies depend on it, or a Tag names it as its `volume` |
| Workspace | Given an out-of-date `--expected-revision` |
| A surface location | Given an out-of-date `--expected-revision` |

`supertag tag retire TAG` retires a Tag, and putting a Role with `status: retired` retires the
Role. A **retired** Tag keeps its row, so Runs, Sessions, approval requests, Projects, and
artifacts keep pointing at it. It receives no work, cannot be messaged, and Auth Keys that name it
can no longer join. `get tag` without an ID omits retired Tags; `get tag ID` still returns one. A
new Tag may reuse a retired Tag's name; it gets a new ID.

Deleting a set or Workspace does not change history, because each Run keeps the policy and
Workspace recorded when SuperTag accepted it. `apply --set NAME --prune` deletes the set's members
that the input no longer declares, by the same rules.

## Internal coordination

Each Tag has one Mailbox: plain-text messages from other Tags, handled together in one turn of
the Tag's inbox. Mailboxes are not separately configured. Only a Tag's inbox and its
conversations with people send messages; a Project's conversation asks its own Tag's inbox
with `ask_tag`. Tags in one Team message each other without a grant; across Teams, a grant records that a recipient accepts messages from a sender.
Delivery grants no execution authority. See [Mailbox](coordination.md#mailbox) and
[Send messages between Tags](../guides/tag-messaging.md).

A message from the CLI or a reply in the Project's home thread delivers its next
turn. The owner uses `ask` to put a question to a person. A message grants no authority and
changes no budget. See
[Operator messages](coordination.md#operator-messages).

A harness exposes these tools only to its root harness actor. Native subagents acquire no Tag
identity and no Mailbox; they coordinate through the harness's local primitives. See
[Coordination tools](coordination.md#coordination-tools).

Each Team has one [Workstream](../guides/workstreams.md), its shared record of posts. Every
member reads it. A post has no type and wakes nobody. Every inbox turn of a member opens with a
digest of the posts it has not seen, the ones that address it first. Posts carry information only. See [Workstream](coordination.md#workstream).

For saved Run output, producer provenance, and artifact acquisition, see [artifacts](artifacts.md).
