# Glossary

This page is a quick reminder of SuperTag's public vocabulary. If these terms are new, start with
[core concepts](../concepts/README.md). Concept pages provide the full explanations.

<a id="autonomous-organization"></a><a id="autonomous-engineering-team"></a>An **autonomous
organization** is your [Teams](#team) of [Tags](#tag), taken together. Teams may pursue different
[Projects](#project), but they share one [Control Plane](#control-plane), one set of rules, and
one record of the work. People define each outcome: the result, how success is verified, the
constraints, budget, and deadline, and which decisions need a person. The Tags plan, divide, and
review the work within that authority. Docs shorten it to "organization". The term describes the
whole system rather than another first-class resource.

## Organization

- <a id="tag"></a>**Tag** — a persistent, proactive, multiplayer AI actor that holds Roles, owns
  Projects, and performs work under delegated authority. Its identity, work history, and memory
  outlive the models and machines that run its work. See [Tags](../concepts/tags.md).
- <a id="lead-tag"></a>**lead Tag** — the Control Plane's default Tag, the one `supertag init` creates,
  which the desktop app shows first. At most one Tag is the lead. It is the default Tag that
  clients open first, and has nothing to do with a Team's [lead](#lead). See
  [the Tag fields](resource-model.md).
- <a id="role"></a>**Role** — a reusable job description a Tag holds. It can include a purpose,
  responsibilities, instructions (how the Tag works), what success looks like, reusable knowledge,
  and allowed actions. Each Tag that holds it owns an ongoing Project for each of its standing
  responsibilities. A Tag can hold several Roles. See [Roles](../concepts/roles.md).
- <a id="project"></a>**Project** — an outcome a Tag owns, with a budget, a deadline and a
  status. It talks in the thread it was created in, and the work happens in Sessions started
  beneath it. It can carry instructions of its own and name the Workspace its work happens in. Its Sessions share a [context](coordination.md#project-context), a folder of plain files that outlasts a change of harness. Ongoing responsibilities can be declared in a [manifest](#manifest). See
  [the coordination reference](coordination.md#projects).
- <a id="task"></a>**Task** — one item of a [Project](#project)'s list, with a title, a state
  (open, in progress, blocked, or done), the work Session that claimed it, and a short note.
  The Project's conversation writes the list, and its work Sessions claim Tasks from it. Not to
  be confused with a [Run](#run). See [Task lists](coordination.md#task-lists).
- <a id="run"></a>**Run** — one turn of a Session: the request or assignment SuperTag accepted for a
  Tag under a recorded policy, which one harness invocation answers. A retry is another
  [Attempt](#attempt) of the same Run. See [Runs and Sessions](../concepts/runs.md).
- <a id="memory"></a>**Memory** — what a Tag keeps of what it cannot look up again, such as a
  person's preferences and pointers to where things live: its harness's own memory, such as
  Claude Code's auto-memory, kept on the Worker Host. It is shared or private to one person, and
  a daily review keeps it current. See [Memory](coordination.md#memory).
- <a id="schedule"></a>**Schedule** — a durable wake-up for one Tag in one Session, once or on a
  recurrence. When it is due, the Tag gets a new turn and its reply appears as an ordinary
  message. See [Schedules](coordination.md#schedules).
- <a id="trigger"></a>**Trigger** — lets another system, such as CI or monitoring, wake a Tag by
  posting a signed JSON event to the Gateway. The Tag gets an ordinary turn with the Trigger's
  prompt and the event, marked as untrusted data. A Trigger that names a Project delivers the
  turn to that Project's conversation. See
  [Wake a Tag from another system](../guides/triggers.md).
- <a id="session"></a>**Session** — a group of Runs from the same conversation, with its own harness
  session. A Session is shared, such as a channel thread, or private to one person, such as a
  conversation in the desktop app. A work Session is a Session a
  conversation started for longer work; its parent is that conversation, it sees only its own
  work, and its result returns there through the Tag. See
  [across Sessions](../concepts/multiplayer.md#across-sessions-one-tag-many-conversations) and
  [Session](../concepts/runs.md#session).
- <a id="team"></a>**Team** — a unit of the organization: member Tags, member Users, an optional
  lead, and an optional parent Team. Member Tags message each other and share the Team's
  Workstream from their inbox and their conversations with people. See
  [Teams](coordination.md#teams).
- <a id="lead"></a>**lead** — the User or member Tag a Team names as its point of coordination.
  A User who leads is the Sponsor of the Team's Tags that name no other; a Tag that leads holds
  no authority and never decides an approval. Not the same as the Control Plane's one **lead
  Tag**. See [The lead](coordination.md#the-lead).
- <a id="home-team"></a>**home Team** — the one Team a Tag belongs to first: its only Team, or
  the one an operator names among several. The Tag posts to that Team's Workstream, and that
  Team's lead answers for it. See [The home Team](coordination.md#the-home-team).
- <a id="workstream"></a>**Workstream** — a Team's shared record of posts. Every member reads it. See
  [Workstream](coordination.md#workstream).
- <a id="post"></a>**post** — one append-only entry in a Team's Workstream. It is plain text with
  no type, carries no authority, and wakes nobody. Every member sees it in the digest that opens
  its next inbox turn, and the Tags it addresses see it first. See
  [Share progress in a Workstream](../guides/workstreams.md).
- <a id="mailbox"></a>**Mailbox** — a Tag's inbox for plain-text messages from other Tags. A
  message wakes its recipient, within the wake limits. Everything waiting when a turn starts is handled together
  in that turn, and a message counts as seen once a turn takes it. See
  [Mailbox](coordination.md#mailbox).
- <a id="wake-limit"></a>**wake limit** — a cap on how often Tags wake one another: by default 3
  wakes between two Tags per originating Run, 20 wakes of one Tag per hour, and 60 per
  Project per hour. Messages from people never count. Over a limit a message waits and is never
  dropped. A Team overrides the limits in its manifest. See
  [Wake limits](coordination.md#wake-limits).

## Security and knowledge

- <a id="workspace-credential"></a>**Workspace Credential** — an SSH key, HTTPS token, git credential helper, or GitHub App that
  git delivery uses to read and push a remote Workspace. Its secret stays in the Control Plane machine's
  credential vault. See [Workspace Credentials](resource-model.md#workspace-credentials).
- <a id="skill"></a>**Skill** — a reusable package of instructions and supporting files: a directory with a `SKILL.md`. A Worker Host offers its user's, the Run repository's, and any configured catalog's; Context Sets select which a Run loads. See [Skills](context-resolution.md#skills).
- <a id="resource-set"></a>**Resource Set** — shared limits on concurrent work, starts, tokens or spend.
  See [Resource Sets](resource-sets.md).
- <a id="context-set"></a>**Context Set** — reusable knowledge, Skills, or captured [artifact](#artifact) selections that may be added to a Run. See
  [Context and permissions](../concepts/context-and-permissions.md).
- <a id="permission-set"></a>**Permission Set** — actions that a Run is allowed to perform through external tools or its
  execution system. A Tag gets a Context Set or Permission Set through a Role it holds, by holding
  the set directly, or at a surface location that activates it.
- <a id="network-scope"></a>**network scope** — the `hosts`, `methods`, `paths`, and `credential` on a
  Permission Set's `web:fetch` grant: which origins and methods a Run may reach, and which Worker
  Host credential its requests carry. See [Network scopes](iam.md#network-scopes).
- <a id="path-scope"></a>**path scope** — the `paths`, `exclude`, and `additionalDirectories`
  on a Permission Set's `files:write` or `files:read` grant: which Workspace files a Run may
  write, which it may not read, and which outside directories it may use. See
  [Path scopes](iam.md#path-scopes).
- <a id="approval-request"></a>**approval request** — a recorded ask for a person or named approver
  to allow an action marked `approvalRequired: true`, or a planned list of them. See
  [Approval requests](coordination.md#approval-requests).
- <a id="context-item"></a>**Context Item** — one named, versioned declaration inside a Context Set.
- <a id="context-plan"></a>**Context Plan** — the versioned Context Items, Skills, and artifact selections that SuperTag
  captures when it accepts a Run. See [Stored Run inputs](context-resolution.md#stored-run-inputs).
- <a id="manifest"></a>A **manifest** is a YAML file of resources in the common resource envelope, which
  `supertag apply -f` creates or updates. See [Resource envelope](resource-model.md#resource-envelope).
- <a id="resource-id"></a>A **resource ID** names one resource of a kind, such as a Tag or Role:
  1–63 lowercase letters, digits, and hyphens, starting and ending with a letter or digit. A
  manifest's `metadata.name` is the ID, and a **display name** is the separate name clients show.
  See [Resource IDs](resource-model.md#resource-ids).
- <a id="field-manager"></a>A **field manager** is the writer that last set one field of an applied resource, such as
  `apply`, an apply set, or `cli`. <a id="apply-set"></a>An **apply set** is a named group of resources that one input
  declares and `--prune` keeps in step. See
  [Field managers and apply sets](resource-model.md#field-managers-and-apply-sets).
- <a id="retired"></a>A **retired** Tag or Role was deleted but keeps its record, so history still names it. A retired
  Tag receives no work, and a new Tag may reuse its name. See [Deletion](resource-model.md#deletion).
- <a id="artifact"></a>An **artifact** is captured reusable work whose catalog entry identifies the producing Run and
  [Attempt](#attempt) and whose bytes stay on Worker Hosts or mapped Volumes. See [artifacts](artifacts.md).

## Runtime

- <a id="control-plane"></a>**Control Plane** — the SuperTag service that stores the organization, accepts and
  schedules work, applies policy, recovers interrupted work, and preserves audit history. Worklets and
  Gateways connect to its API, and clients reach it through a Gateway. See
  [Control Plane API](control-plane-api.md).
- <a id="collaboration-surface"></a>**collaboration surface** — how SuperTag meets people in an external work tool such as Slack, GitHub, Linear,
  Lark, or Teams. It receives events at a Tag's locations and replies there.
- <a id="location"></a>**location** — a place on a collaboration surface, such as a channel or repository, where a Tag
  receives events and replies.
- <a id="surface-account"></a>**Surface Account** — one connected external workspace or account and the Gateway that serves
  it. Its credentials stay with that Gateway, in a credential vault.
- <a id="gateway"></a>**Gateway** — the service clients connect to: the CLI, the desktop app, and SDK
  applications. It forwards their calls to the Control Plane, carries running Attempts' data calls under their Attempt credentials when the Control Plane names it as the data endpoint, and carries collaboration surface
  traffic and operator notifications as a client with its own credential, `gateway:NAME`.
- <a id="worker-host"></a>**Worker Host** — a machine, container, VM, or sandbox that provides execution capacity,
  enrolled under a name, `host:NAME`. Its Worklet connects it outbound to the Control Plane. See
  [Run Worker Hosts](../guides/workers.md).
- <a id="worklet"></a>**Worklet** — the program that runs on a Worker Host and connects it to the Control Plane:
  `supertag worklet`, or a host service under `supertag up`. It reports the host's capacity,
  claims Runs, holds their leases, starts a Worker process for each Attempt, and reports
  the results. It keeps one execution journal for all of them. See [Worker Hosts, Worklets, Workers, and harnesses](../concepts/workers.md).
- <a id="worker"></a>**Worker** — the process that runs one [Attempt](#attempt). The Worklet starts it once
  the Attempt has started, and it runs a harness adapter and the harness it drives in their
  own process group, with a scratch directory and a token that last only for that Attempt.
  A Worker never holds its Worker Host's credential: its calls carry a
  [Attempt credential](#attempt-credential) and go to the data endpoint the Control
  Plane names, usually a Gateway, and its Worklet takes every lease action for it. It dies with its Worklet.
- <a id="attempt-credential"></a>**Attempt credential** — the secret (`stat_…`) the Control Plane returns when an
  Attempt starts. It authorizes only that Attempt's data calls, such as its events, questions,
  and Mailbox messages, and only while its Worklet holds the lease. It never claims, starts, renews,
  or finishes work. See [Enrollment and credentials](worker.md#enrollment-and-credentials).
- <a id="host-service"></a>**host service** — a `host` entry in `supertag.yaml` that connects its machine as a
  Worker Host. See [host service](supertag-yaml.md#host-service).
- <a id="auth-key"></a>**Auth Key** — an operator-issued secret that enrolls principals of one role: a
  Worker Host (`host`) or a Gateway (`gateway`). A User's invite key is an Auth Key too. A
  one-time key lasts at most an hour, and a reusable key at most 90 days. See
  [Identities and access](../operations/control-plane.md#identities-and-access).
- <a id="user"></a>**User** — a person admitted to the Control Plane, never a machine. One invite key
  joins all their devices and the Worker Hosts that belong to them, and every device acts for them
  as `user:NAME`. See [Users](resource-model.md#users).
- <a id="sponsor"></a>**Sponsor** — the person accountable for a Tag: a User who may decide the
  Tag's approval requests and who receives the questions it asks. A personal Tag's owner is its
  Sponsor, an operator may name one for any other Tag, and otherwise it is the nearest User who
  leads the Tag's home Team or a Team above it. See [Sponsors](resource-model.md#sponsors).
- <a id="client"></a>**client** — a device running the CLI or the desktop app, enrolled with its
  User's invite key as `client:NAME`.
- <a id="admin-token"></a>**admin token** — the admin Operator Token: the Control Plane's full operator credential, which
  alone manages Operator Tokens. `supertag setup deployment` generates it; a local Control Plane
  also accepts this machine's local operator credential.
- <a id="operator-token"></a>**Operator Token** — a named credential the admin issues to one teammate or automation. SuperTag
  records its changes as `token:NAME`. See [Operator Tokens](resource-model.md#operator-tokens).
- <a id="label"></a>**label** — a short placement hint on a Worker Host, such as `gpu`. A Tag's `runsOn` labels keep
  its Runs on hosts that carry all of them. Labels choose among hosts; they never grant access.
  See [Worker Host labels](resource-model.md#worker-host-labels).
- <a id="volume"></a>**Volume** — a named storage location: a directory (`file://`) or an S3 bucket prefix
  (`s3://`). It never holds a secret. See [Volumes](resource-model.md#volumes).
- <a id="workspace"></a>**Workspace** — a named repository that a Tag's Runs work in. Each Attempt gets its own
  pinned checkout on a Worker Host, and its commits come back as a `supertag/session/...` branch.
  A remote Workspace keeps the repository on any git server. See
  [Work in a repository with Workspaces](../guides/workspaces.md).
- <a id="workspace-reference"></a>**Workspace reference** — another Workspace a Tag's Runs read beside their own.
  Each Attempt gets a read-only copy of its files outside the checkout, and never delivers it.
  See [Read other repositories](../guides/workspaces.md#read-other-repositories).
- <a id="harness"></a>**harness** — the agent system a Run executes on, such as Codex, Claude Code, Cursor, OpenCode, or
  OpenAI Agents. See [Worker Hosts, Worklets, Workers, and harnesses](../concepts/workers.md).
- <a id="harness-adapter"></a>**harness adapter** — the process a Worker starts for its Attempt to drive a
  harness through the harness protocol. See [Write a harness adapter](../guides/harness-adapters.md).
- <a id="harness-capability"></a>**harness capability** — a named thing a harness supports, such as
  `network-scope` or `live-input`. A Tag reports the ones its harness lacks for its settings as
  gaps. See [Harness capabilities](harnesses.md).
- <a id="execution-environment"></a>**execution environment** — where a Run's files and commands live: a local checkout, a
  local-vm container, or a Modal or your own provider's sandbox.
- <a id="local-vm"></a>**local-vm** — a Worker Host `environment` that keeps each Attempt's Workspace in a
  container on the host's own Docker, with no network. See
  [local-vm containers](supertag-yaml.md#local-vm-containers).
- <a id="unsandboxed-harness"></a>**unsandboxed harness** — a harness that runs a Run's commands as the Worker Host's user,
  without an operating-system sandbox: Claude Code, Cursor, or OpenCode on a local host. A host runs their Runs
  that may run commands only after `allow-unsandboxed-commands` opts in; a local-vm host runs
  their commands in containers instead, and a host with `sandbox-commands` runs Claude Code's in
  Claude Code's own sandbox. See
  [Unsandboxed harnesses](supertag-yaml.md#unsandboxed-harnesses).
- <a id="attempt"></a>**Attempt** — one execution of a Run on a Worker Host; a retry is another Attempt.
  See [Scheduling and interrupted execution](scheduling-and-recovery.md).

## Execution and recovery terms

- <a id="connection-generation"></a>**Attempt generation** — an increasing number that fences an Attempt's lease.
  SuperTag rejects reports from a Worklet that lost the lease. See
  [Leases and unknown outcomes](scheduling-and-recovery.md#leases-and-unknown-outcomes).
- <a id="redelivery"></a>**redelivery** — running a Run again as a new Attempt after its host reclaimed a lost one,
  when repeating it is safe; at most three Attempts per Run. See
  [Redelivery](scheduling-and-recovery.md#redelivery).
- <a id="trace"></a>**trace** — the detailed account of one Attempt: the harness's reasoning and each tool call with
  its input and output, stored outside the harness as its own records and as one ATIF document.
  The organization keeps traces in the Control Plane's database, on a Volume, or on Worker Hosts.
  Operators print one with `supertag run trace`, and a Tag reads one with `read_trace`. The
  Control Plane indexes each trace's steps, so `supertag run search` and a Tag's `search_traces`
  find a step by its words. See [Turn traces](control-plane.md#turn-traces).
- <a id="git-delivery"></a>**git delivery** — the part of the Control Plane that talks to remote Workspaces' git servers: it
  reads each Session's source and opens review pull requests. Worklets push the changes. See
  [Landing](resource-model.md#landing).
- <a id="landing"></a>**Landing** — where a Worklet put one Session's changes: its `supertag/session/...` branch, or a
  merge into the Workspace's target branch. See [Landing](resource-model.md#landing).
