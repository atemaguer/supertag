# Scheduling and interrupted execution

How the **Control Plane**, the service that stores the organization and schedules its work, picks a
**Worker Host** for each Run, and what happens when execution is interrupted. A **Run** is one
turn of a Tag's work; an **Attempt** is one execution of it on a Worker Host. Terms are defined
in the [glossary](glossary.md); the host's side is in the [Worker Host reference](worker.md).

## Worker Host selection

Each connected host's Worklet claims work: it asks for a Run it can run. The Control Plane offers
a queued Run only to a host that:

1. may run the Run's Tag: a local host in the same `supertag.yaml` as its Control Plane runs
   every Tag, and an enrolled host runs the Tags its Auth Key named, or every Tag with
   `--all-tags`;
2. carries every label in the Tag's `runsOn`;
3. serves the Run's harness and, when the Run names one, its model, and can enforce the limits
   the Run requires;
4. offers the Run's [credential profile](credential-profiles.md), when its Session was moved to one;
5. maps the Run's Workspace and any Workspace Volume it copies;
6. is ready, not draining, and has a free slot for that harness.

The Control Plane also checks [Resource Sets](resource-sets.md), shared limits on concurrent work,
starts, tokens or spend. A Run that cannot reserve its share stays queued. Its placement
explanation reports `resource-set` with the pool, amount in use and amount needed.

A Session stays warm for 5 minutes on the Worker Host its last Run finished on. For its first
2 seconds, a new Run of that Session is left for the warm host when that host can take it: it is
waiting to claim and may run the Run, or, seen from another Control Plane replica, it is ready
with a free slot, bound to the Tag, and serves the Run's harness. A busy, draining, or offline
warm host is not waited for. Likewise, a Run that a waiting lane which runs commands in a
sandbox (a `local-vm` lane, or Claude Code with `sandbox-commands`) can run is left to that lane
rather than one that runs them unsandboxed. Warm Sessions and waiting claims are recorded in the
database, so every replica honours them and they survive a Control Plane restart; a waiting claim
whose replica stopped lapses within 3 seconds.

`supertag placement explain RUN_ID` reports which condition keeps a Run queued, and
`supertag describe run RUN_ID` includes the same explanation as `waiting_for`. Its
`requirement` is `worklet`, `labels:NAMES`, or, when the Run's harness cannot run what the
Run accepted, `execution-limits`, `runtime-actions`, or `context` (a required Skill). It is
`checkpoint-holder` while the Run waits, up to 10 minutes, for the Worker Host that holds its
Session's checkpoint; see [Session checkpoints](control-plane.md#session-checkpoints). When the
eligible hosts have no free slot for the Run's harness, it is `capacity`, and the summary names
each host's state: busy, offline, draining, or a slot kept by an uncertain Attempt, with the
`supertag run resolve-attempt` command that frees it. It is `harness` when no eligible host runs
the Run's harness, and `credential-profile` when none offers the
[credential profile](credential-profiles.md) its Session was moved to. A Run waiting for the Session's last delivery reports `workspace-holder` with
the name of the Worker Host holding it: a local Workspace's Session continues only on that host,
and a remote Workspace's waits until that host's Worklet has pushed the Session's branch. It is
`team-halted` while a [Team](coordination.md#halts-and-the-tree) the Run's Tag belongs to, or a Team above one, is halted, and names that Team. The desktop app shows this summary under a waiting message.

## Placement by harness and model

A Tag's or Role's `execution` names a harness, its allowed models (default first), and efforts. A
Run executes on a host that serves that harness and lists the selected model. A host advertises its
models with `models` in `supertag.yaml`, or `--harness-model` and `--harness-models`.

## Waiting for capacity

A Run that no host can run waits, without holding back other Sessions' Runs. Concurrency is
limited in two places:

| Limit | Set by |
| --- | --- |
| Attempts on a host, across its harnesses | The host service's `concurrency`, 1 through 16, and `harness-limits` for one harness within it |
| Native agents and work Sessions one turn may start | `run submit --max-native-agents` |

`supertag metrics` shows queued Runs, host capacity, and how long Runs waited: before a claim,
between claim and start, and, for the last 500 started Attempts, the median and longest time from
start to a ready Workspace, an attached harness adapter, and the harness's first event, and from
the harness finishing to the Worklet reporting the result.

### Start rates

Concurrency limits how many Runs execute at once, not how many start in an hour. A **start rate**
caps how often a Tag's Attempts start, to smooth bursts such as many Schedules coming due at
09:00:

```sh
supertag tag put lead --instructions "Release engineering" --start-rate 10/1h
supertag tag put lead --instructions "Release engineering" --start-rate none
```

The rate is `STARTS/PERIOD`, from 1 to 10,000 starts in 1 minute (`1m`) to 7 days (`7d`), and a
window slides over the last period. While a Tag has started that many Attempts in the last
period, its next Run stays queued and starts when the oldest start leaves the window. Nothing is
dropped, and other Tags keep running. A person's message always starts at once and counts toward
the rate, so the Tag's own background work, such as Schedule wake-ups, Project notices, and
inbox turns, is what waits. A retried Attempt is a new start.

A waiting turn says so wherever a waiting turn's reason shows, such as "Tag lead started 10
Attempts in the last 1h, its start rate; the next can start at 2026-11-17 10:42 UTC".
`supertag placement explain RUN` reports the requirement `start-rate`, and
`supertag describe tag` shows `start_rate` with how many Attempts started in the current
window, as do the desktop app's Tag details. A Tag manifest sets it with `spec.startRate`. A new Tag has no start rate.

### Project turns

A Project's owner turns and its work Sessions draw on the Project's budget. When the budget is
used up, no further turn is admitted, and the operator inbox shows a `budget` item.

## Conversation turn order

Each turn of a conversation or work Session is a Run. A Session's next turn waits until its
earlier turn finishes, so turns never overtake each other. A turn that cannot run now waits
without holding back turns of other Sessions, of the same Tag or another.

## Attempt limits

An Attempt may run for 60 minutes; a host service's `attempt-timeout-seconds`, or
`--attempt-timeout-seconds`, changes that, up to 86400. A host whose Workspaces run in Modal or your own
provider's sandboxes accepts at most 3600 seconds. The Worklet stops an Attempt that reaches its limit.

## Leases and unknown outcomes

A host's Worklet holds a lease on each running Attempt and renews it while the Attempt
runs. Each lease is fenced by the Attempt's generation: once a lease is lost, the Worklet can no longer
record events, results, or deliveries for that Attempt.

### Losing contact with the Control Plane

A running Attempt's lease lasts 30 seconds past its last renewal, plus a partition grace of 5
minutes. A Worker Host that loses contact with the Control Plane, for example when a network drop
cuts its connection, keeps the harness running and keeps trying to renew. Once it is back in
touch, the Attempt carries on with the same lease, as if nothing happened. Until the lease
lapses, the Control Plane neither marks the Attempt uncertain nor gives the Run to another
host.

While out of touch, the harness's calls that need the Control Plane, such as sending a message or
publishing an artifact, fail as unavailable and record nothing; the harness may try them again.
An Attempt that ends while out of touch keeps its result on the Worker Host, which reports it
once it is back in touch.

The Worker Host stops the harness when its lease lapses without a renewal, or when, back in touch,
the Control Plane answers that the Attempt is no longer its own: it was settled, cancelled,
or given to another host. Set `partition-grace-seconds` on the
[control-plane service](supertag-yaml.md) to change the grace; `0` makes a lease last 30 seconds.
A Worker Host that dies keeps its Attempts from being recovered for this grace too, unless it
restarts and reclaims them.

### Interrupted Attempts

When a host or its Worklet stops or loses contact while an Attempt runs, the Control Plane cannot know
whether the work finished or changed anything outside SuperTag:

- A [Worker](glossary.md#worker), the process that runs one Attempt, dies with its Worklet. A Worklet restarted after it was killed, or one whose Worker
  died, checks the processes it recorded for the Attempt, the Worker's own included. When
  every one is gone, it reclaims the Attempt and takes new work. The Control Plane then
  either [redelivers the Run](#redelivery) or fails it. An Attempt whose harness had
  finished is not interrupted: a new Worker resumes capturing what it produced, and the Worklet
  finishes it.
- Otherwise, and always for an Attempt that used a remote sandbox, the
  Attempt is **uncertain**. It appears in the operator inbox as `run-attention`, whatever
  started it: a conversation turn, a Project's turn, or a Work Session's. It also appears in
  `supertag metrics` under recovery. A person decides, or SuperTag runs it again or records it
  as failed when it can [settle it alone](#settled-automatically).

### Redelivery

When a Worklet reclaims a lost Attempt, the Control Plane decides in the same transaction
whether the Run executes again. It redelivers the Run unless the lost Attempt:

1. left an external write in doubt: an effect receipt that started and never reported its
   outcome, or an MCP call the Control Plane brokered that was never confirmed;
2. started a delivery of the Session's changes, published an artifact, or already sent its reply;
3. ran an action that needed approval;
4. could have run a command with the network reachable outside a sandbox.

The Worker records no exact network activity for a command, so the fourth rule reads what the Run
was admitted with and how the host runs commands. A Run without `commands:execute` runs no
commands and passes. A Run with it passes only when every command runs in a sandbox without
network: Codex's own sandbox, or Claude Code with `sandbox-commands`, and only when the Run was
not also admitted with `web:fetch`, which opens that sandbox's network. Commands that run with
`allow-unsandboxed-commands` or in a remote Workspace sandbox count as
reaching the network, as do OpenCode, Cursor, and custom harness adapters.

A redelivered Run keeps its ID and gets a new Attempt. A Run gets at most three
Attempts whose harness started, so at most two redeliveries. The first redelivery waits 5 seconds
before a host can claim the Run, the second 30 seconds. The Session's later turns wait behind it.
Redelivery is on for every Tag; there is no setting.

The new Attempt starts from a fresh checkout, so the lost Attempt's partial edits are
discarded. It resumes the Session from its last durable checkpoint, or from the recap when there is
none. Its prompt says that an earlier run was interrupted and its file changes discarded. It also
quotes the messages that run already sent to the person, the 20 most recent up to 32 KiB, so the
Tag does not say them twice.

A person's message that reached the lost Attempt while it ran, or was on its way to it, is
answered by the redelivered Run: the new Attempt gets it after its prompt, with the messages
the Run took in when it was first claimed, and the message gets no turn of its own. That holds
for a message whose delivery was uncertain, so it needs no decision. A message the lost
Attempt was never given runs as its own turn after the redelivered Run.

```text
Check CI

A previous run of this request was interrupted before finishing. Any file changes it made were
discarded, so check the current state before continuing. It had already said this to the person
(oldest first):
> Looking at CI now.
Do not repeat what it already said; continue from there.
```

When a rule above applies, or the Run already had three Attempts, the Run fails. Its result
says the outcome is unknown and why SuperTag did not run it again. For a week, the operator inbox
shows one `run-attention` item that names the Run, its Tag, and the reason. Operator
notifications carry it too, with `supertag run events RUN_ID` to see what the Run did.

### Uncertain Attempts

An uncertain Attempt waits for a decision. Its `run-attention` inbox item names the Run,
the Attempt, its Tag and Session, how many of the Session's later turns wait behind it, and
what the Run execution report says: whether its Worker Host confirmed cleanup, and whether the
report is complete. The item leaves the inbox once the Attempt is resolved.

Check what it did, then record a decision:

```sh
supertag run resolve-attempt RUN_ID ATTEMPT_ID --decision failed \
  --evidence "The sandbox is gone and no commit was delivered." --confirmed-stopped \
  --gateway team
```

`--decision retry` executes the Run again. The decision and its evidence are audited.

#### From the conversation

In the desktop app and the terminal UI, a conversation turn that is uncertain says
**Interrupted: needs attention** and offers **Retry** and **Mark failed**. The terminal UI's inbox
offers the same two decisions on the item. The app records the decision with evidence naming
itself, the person, and the execution report, for example `Resolved from the desktop app by
operator:local: cleanup confirmed, complete true per execution report.` It never claims that
execution stopped: the decision is accepted only once the Worker Host confirmed it, and otherwise
the app says that an operator who checked the host must use `supertag run resolve-attempt`.

An operator may decide for any Run it sees. A [User](resource-model.md#users), from any of their
devices, may decide only for their own Run, such as their own conversation's turn, and only after the Worker
Host confirmed the Attempt stopped, so two executions of the Session cannot overlap. A client
may mark such a turn failed, and run it again only when SuperTag recorded no effect for it (see
below); otherwise only an operator may run it again.

#### Settled automatically

SuperTag settles an uncertain Attempt on its own, 60 seconds after its lease lapsed, when both
hold. An Attempt a Control Plane restart interrupted is the common case.

1. Its Worker Host confirmed that execution stopped and reported no cleanup failure. The host's
   late report that the Attempt ended counts. The Attempts of a removed
   [ephemeral host](#ephemeral-hosts) are settled when it is removed.
2. SuperTag recorded no effect for the Run that a person must judge: no reply, no message the Tag
   wrote to the person, and no post to a conversation or collaboration surface; no external write,
   MCP call, or approved action; no delivery of the Session's changes, Volume write, or published
   artifact; no message to another Tag or a Team; and no Work Session, Schedule, question, commit
   review, or note it started.

The Run then runs again as a new Attempt, keeping its ID, exactly as a
[redelivery](#redelivery) does, with its backoff and its limit of three Attempts. When a
redelivery would be refused, for example because the Attempt could run commands that reach
the network, SuperTag records it as failed instead: the Run's result says that the outcome is
unknown, why it did not run again, and that anything the Attempt changed outside SuperTag,
such as files or commands, is not undone, and the Session's next turn runs. The decision is
recorded and audited as `control-plane`. Every other uncertain Attempt, including one whose host never
confirmed it stopped, waits for a person. Until then its inbox item says why, or when SuperTag will
settle it.

#### The Session waits while execution may run

A Session whose Attempt is uncertain runs no later turn until the decision is recorded, so
two executions of one Session never overlap.

### Ephemeral hosts

A host that joined with an `--ephemeral` Auth Key is removed once it goes offline. It cannot report
again, so its running Attempts count as stopped, and SuperTag decides for each as it does for
a [redelivery](#redelivery): the Run executes again on another host when its Attempt did nothing
that running it again could do twice, and it has had fewer than three Attempts. Otherwise the
Run fails, its result says why it was not run again, and the operator inbox shows it. A host that
only lost its connection may still be running the Attempt, which is why a Run that could
write outside SuperTag, such as one whose commands reach the network outside a sandbox, is not run
a second time. The decision is recorded and audited as `control-plane`.

## Reclaiming capacity

An Attempt that ends, is cancelled, or is resolved frees its host slot. On a draining host
(`supertag host drain`), the Worklet finishes its running Attempts and claims no new ones.

## Automatic retries

SuperTag runs a Run again on its own in three cases: a [redelivery](#redelivery) after its Worklet
reclaimed a lost Attempt, an uncertain Attempt it
[settles automatically](#settled-automatically), and an Attempt of a removed
[ephemeral host](#ephemeral-hosts) that is safe to repeat. Claude Code retries retryable API errors
itself, such as overload, server, and connection errors, inside the same request before it produces
output, and SuperTag records each retry as Run progress. Rate and usage limits end the
Attempt.

A message whose delivery to a running Run is uncertain waits for
`supertag input resolve INPUT_ID retry|fail --evidence TEXT`, and an uncertain reply to a
collaboration surface for `supertag reply resolve`.
