# Troubleshoot the first reply

Trace a request from where someone asked a **Tag**, a persistent, proactive, multiplayer AI actor with its own
identity, responsibilities, permissions, and work history, to the **Worker Host** where it runs and back. Work through the
steps in order; each checks one layer. Terms are defined in the [glossary](../reference/glossary.md).

Commands talk to a **Gateway**, which forwards them to the **Control Plane**, the service that
stores your organization. Without `--gateway NAME`, they use this machine's local services, as
shown.

If you asked in the desktop app or with `supertag message`, skip steps 2 and 3:
they cover Slack, GitHub and other surfaces. Start with step 1, then find the Task with `supertag watch task` while you send the
message again, and continue at step 5.

## 1. Check the services

```sh
supertag ps
supertag status
```

`ps` should show `control-plane`, `gateway`, and each host as `running`. The CLI, the terminal
UI, and the desktop app all connect through the Gateway. If `ps` says SuperTag isn't set up on
this machine yet, run `supertag init` in your git repository. If a service stopped, run `supertag up` and read its log with
`supertag logs control-plane`, `supertag logs gateway`, or `supertag logs HOST`. For a shared
deployment, run `supertag verify deployment URL --env-file operator.env`.

`supertag up` runs every local service under one supervisor. When any of them exits on its own,
the supervisor stops the rest and exits too, so `ps` shows them all stopped and
`supertag logs supervisor` names the service that exited first. Read that service's log, then
run `supertag up` to start them all again. The desktop app shows **Not connected** meanwhile and
reconnects on its own, and messages you sent in the meantime are sent once SuperTag runs again.
To have SuperTag started again after a failure without you, set `restart: unless-stopped`; see
[Run as a service](../operations/cli.md#run-as-a-service). With it, a host whose Worklet exits
starts again after 1 second, then after waits that double up to a minute while it keeps exiting.

One state directory runs one supervisor. A second one, such as an older desktop app's service
unit, exits with `SuperTag already runs in DIR (process PID)`; leave the running one, or stop it
with `supertag down` and start the one you want. A supervisor that crashed leaves its services
stopping on their own; the next one logs that it waits for them and starts when they have exited.

A host that `ps` shows as `failing` has a Worklet that did not become ready within 90 seconds,
such as one that can't reach its Control Plane. The other hosts keep running their Task Attempts,
and the supervisor starts the failing one again after 1 second, then after waits that double up
to a minute. When `supertag up` started the services, it prints `Not ready` with the reason under
that host and exits with an error naming its Worklet; the other services keep running.
`supertag ps` repeats the reason under the host's row, and `supertag logs NAME` has each retry.

A host that `ps` shows as `fenced` stopped because another process registered it with the same
credential, or it was revoked. The other services keep running. Stop that process, then run
`supertag up`. When SuperTag stops, a service that has not stopped 12 seconds after it was asked
to is killed, and the supervisor's log says so.

If a command says `no local Gateway is running`, start the local services with
`supertag up`, or pass `--gateway URL` or the `--gateway NAME` of a saved
Gateway. If it says SuperTag isn't set up on this machine yet, there is no `supertag.yaml` in the
state directory: run `supertag init` in your git repository first.

If `supertag up` says another program is using an address, such as `127.0.0.1:3434`, stop that
program, or choose another port under `services.control-plane.ports` in `supertag.yaml` before
the first `supertag up`.

## 2. Check the Surface Account

```sh
supertag get surface-account
supertag logs gateway
```

The account must exist, be enabled, and name the Gateway that serves it. If it is missing, run
`supertag setup surface PROVIDER` against the same Control Plane. Then check that events arrive:

- Lark, and Slack in Socket Mode, keep a long connection; the Gateway log shows it connecting.
- GitHub, Linear, Microsoft Teams, and Slack without Socket Mode send webhooks. The public HTTPS URL must forward to
  the Gateway's loopback listener and path, and the provider's delivery log should show success.
  A failed signature check is refused before anything is stored.

Invite the app or bot to the channel; enrolling an account does not add it.

## 3. Check the Tag locations

```sh
supertag get surface-location
```

A mention starts work only at an enabled location for the exact channel, repository, chat, or
team ID, and only from an allowed user when the location restricts them. Add a location with
`supertag tag update TAG --add-location PROVIDER ...`. Messages in unrelated threads, and replies
in threads that no mention started, are ignored by design.

## 4. Find the Task

Mention the Tag again while watching:

```sh
supertag watch task
supertag describe task TASK_ID
```

No Task means steps 2 and 3 failed. A refused request's reason is in the Gateway log, and a
refused Task's description names the missing permission.

## 5. Check placement

```sh
supertag placement explain TASK_ID
supertag get host
```

A queued Task waits until a ready Worker Host may run its Tag, carries the Tag's `runsOn` labels,
and serves its harness and model. `placement explain` names which is missing:

| Reason | Fix |
| --- | --- |
| No Worker Host may run the Tag | Start a host, or enroll one with an Auth Key that names the Tag |
| Hosts lack the required labels | `supertag placement runs-on TAG LABEL...`, or add the label to a host |
| No host serves the harness | Add the harness to a host's `harnesses` |
| `model`: no host lists the model the Task names | Add the model to a host's `models`, or choose a model a host lists |
| Hosts are busy or draining | Wait, raise `concurrency`, or `supertag host resume HOST` |
| An uncertain Task Attempt keeps a host's slot | Confirm it stopped, then run the `supertag task resolve-attempt` command it names |
| `unsandboxed-commands`: no host lets the harness run commands | For Claude Code, add `sandbox-commands: [claude-code]` to a host; or set `environment: local-vm` on a host, add the harness to a host's `allow-unsandboxed-commands`, or remove `commands:execute` |
| `file-scope`: the harness cannot enforce the Task's path scope | Run the Tag on a harness that can, or change the scope; see [Path scopes](../reference/iam.md#path-scopes) |
| `workspace-holder`: a Task waits for the Worker Host holding its Session's last delivery: a local Workspace continues only there, and a remote Workspace waits for that host to push the Session's branch | Start the host it names, or cancel the Task. To continue Sessions on any host, use a remote Workspace |
| `checkpoint-holder`: a queued Task waits up to 10 minutes for the Worker Host holding its Session's checkpoint | Nothing: the holder resumes it, or after the wait another host starts it from the recap |
| `network-scope`: the harness or host cannot enforce the Task's network scope, or no host offers its credential | Run the Tag on Codex, or on a Claude Code host that can run its sandbox (on Linux, install bubblewrap and socat); add the credential to a host's `network-credentials`; or change the scope; see [Network scopes](../reference/iam.md#network-scopes) |

Each entry under `hosts` also gives that Worker Host's own `requirement` and `reason` when none
of its Workers for the Task's harness could run the Task: `harness` when it runs no such
harness, or `model`, `unsandboxed-commands`, or `file-scope` as above. Use them to find the host to change.

## 6. Check the harness

A **Worklet**, the program that connects a Worker Host and runs its work, stops with the reason in
its log when it cannot sign in to its harness. Check sign-in the way the Worklet does:

```sh
supertag sign-in codex
supertag sign-in claude-code
```

If it reports not signed in, follow the sign-in instructions it prints, as the same user that
runs the Worklet, and run `supertag up`. Keys belong in `~/.supertag/.env`: a service unit does not
inherit your shell. Claude Code, Cursor, and OpenCode Tasks that may run commands also need
`sandbox-commands` (Claude Code only), `environment: local-vm`, or `allow-unsandboxed-commands` on
the host. A host with `sandbox-commands` whose Worklet stops because Claude Code is too old needs
`claude update`; see
[Run Worker Hosts](workers.md#harnesses-without-a-sandbox). A local-vm host whose Tasks fail to
start needs Docker running for the host's user. local-vm refuses Podman for now; switch the
host to Docker.
A Codex Tag on a code-mode-only model needs `web:fetch` as well as `commands:execute` to run
commands; one with only `files:read` reads without them; see [Codex commands and models](../operations/requirements.md#codex-commands-and-models).
A Tag that says it has no web access lacks `web:fetch`. Add
`{ target: runtime, action: web:fetch }` to one of its Permission Sets to let it read web pages
and its commands reach the network; see [Current action vocabulary](../reference/iam.md#current-action-vocabulary).

A Task that fails with `Task MCP tools could not be resolved safely` needed an MCP server that
was not running. The Worklet's log says `MCP server NAME did not start` when a catalog server
fails. Run `supertag mcp list --mcp-catalog PATH` to see a missing variable or credential file,
and run the server's command yourself to see its own error. The Worklet keeps trying, so the next
Task works once the server starts; see
[Servers run for the whole host](../surfaces/worker-tools.md#servers-run-for-the-whole-host).

## 7. Check the run and the reply

```sh
supertag task events TASK_ID
supertag get reply
```

`task events` shows the run's progress and result: each line has a `kind`, `message` for what
the Tag wrote, `activity` for what it did, or `progress` for its plan, and `recorded_at_ms`, when
the Control Plane recorded it. `supertag describe task TASK_ID` shows when the Task was accepted,
claimed, started, and finished, and each Task Attempt's times and reported cost (`unknown` when
its harness reported none). `get reply` shows whether
the Gateway delivered the reply. When a Task failed, `supertag logs HOST_NAME` shows why: the
Worklet logs the failure with the last lines its harness adapter wrote to standard error,
secrets hidden. When the Worklet itself failed the Task, for example because it could not
capture the output, the result is a fixed message, with a short cause when a checkout could not
be prepared or captured, and `supertag describe task TASK_ID` shows the
reason under the execution report's `failure_detail`: at most eight lines, secrets hidden, shown
to operators only and never in a reply, conversation, or client's view of the Task. An OpenCode
Task that a provider refused fails with the provider's reason, keys and tokens hidden: `This API
key has expired...` needs a new key (`opencode auth login`, or the key variable in
`~/.supertag/.env`); `...hosted outside Europe and the United States. Select Global...` needs that
setting in the provider's console; `Model not found: PROVIDER/MODEL.` needs a model ID as OpenCode
writes it. See [OpenCode sign-in](../reference/supertag-yaml.md#opencode-sign-in). A reply whose delivery is uncertain waits for
`supertag reply resolve REPLY_ID --decision ... --evidence ...` after you check the thread.

## A Task was interrupted and not run again

When a Worker dies mid-turn and its host proves the Task Attempt's processes stopped, SuperTag
usually runs the Task again from a fresh checkout. It does not when the lost run may have done
something that repeating would do twice, or when the Task already had three Task Attempts. The
Task then fails with an unknown outcome, and the inbox shows a `task-attention` item naming the
Task, its Tag, and the reason. See what the Task did before you ask again:

```sh
supertag get inbox-items --kind task-attention
supertag task events TASK_ID
```

See [Redelivery](../reference/scheduling-and-recovery.md#redelivery) for the rules.

## A Task Attempt is uncertain

A Worklet that was killed or lost its execution lease while running a **Task Attempt**, one
execution of a Task, may not know whether the work finished. It shows in the inbox as
`task-attention`, in `supertag metrics` under recovery, and in `supertag ps`. The Worklet's log
names it, and one of the host's slots stays taken until you decide. The Task's Session runs no
later turn until then, so a person's next messages to that Tag wait. In the desktop app and the
terminal UI the turn says **Interrupted: needs attention** with **Retry** and **Mark failed**,
which work once the host confirmed the turn stopped. When it also recorded no reply, message, or
other effect, SuperTag runs it again on its own a minute after its lease lapsed, so a Control
Plane restart loses no work; it marks it failed instead when running it again could repeat
something, such as a command that could reach the network. Otherwise check
what the Task Attempt did, then record a decision:

```sh
supertag task resolve-attempt TASK_ID ATTEMPT_ID --decision failed \
  --evidence "The process is gone and no commit was delivered." --confirmed-stopped
```

`--decision retry` runs the Task again. See
[Scheduling and interrupted execution](../reference/scheduling-and-recovery.md).

## A Worker cannot reach the Gateway

A **Worker**, the process that runs one Task Attempt, sends its events, streamed text, and other
reports to the data endpoint the Control Plane names: the local Gateway under `supertag up`, or
the URL in the Control Plane's `SUPERTAG_DATA_ENDPOINT`. It never falls back to the Control
Plane. When it cannot connect, the Task stays running with no new events, and
`supertag logs HOST` shows:

```text
a data call will be retried: the data endpoint https://gateway.example:3434 is unreachable: Connection refused
```

`connection timed out after 5s` in place of `Connection refused` means nothing answered at that
address, for example a firewall dropping the connection. The Worker keeps retrying while the Task Attempt's lease lasts. Locally, check that `supertag ps`
shows `gateway` running, and run `supertag up` if it stopped. For a shared deployment, make the
Gateway's listener reachable from every Worker Host at that exact URL, with a certificate the
hosts trust, or correct `SUPERTAG_DATA_ENDPOINT` and restart the Control Plane. Worklets
read the new URL when they register their hosts again; restart them so later Workers use it.

`the data endpoint URL is not usable: REASON` means the Worker could not even dial the URL, for
example a cleartext `http://` URL outside loopback. Use `https://`. See
[Data endpoint](../reference/worker.md#data-endpoint).

## Replies show up late or all at once

This applies to a shared deployment with several Control Plane processes, called replicas, on one
PostgreSQL database. Two symptoms are expected there:

- A reply appears whole, without its text streaming in first. Streamed text reaches only the
  clients of the replica the Worker's report reached; clients of other replicas see the recorded
  message.
- A change appears up to a second late, but never later. Each replica reads the database every
  second, whether or not a notification arrived.

Changes that arrive about a second late every time mean the replicas' notifications don't arrive.
Each replica serving a stream holds one listening connection named `supertag-hints`. Check for it:

```sql
SELECT client_addr, state FROM pg_stat_activity WHERE application_name = 'supertag-hints';
```

No row while a client is open means the replica cannot open that connection, for example because
the database is at its connection limit, or that the URL goes through a pooler. Connect the replicas directly or through a
session-mode pooler, and allow each 9 connections. A transaction-mode pooler, such as PgBouncer
with `pool_mode = transaction`, accepts the connection but delivers no notifications. See
[Replicas](../operations/control-plane.md#replicas).

<a id="a-tags-message-is-refused-or-waits"></a>

## A Tag's message is refused or waits

A Tag messages another through its **Mailbox**, its inbox for messages from other Tags, and posts
to its Team's **Workstream**. Find the message first:

```sh
supertag get message --mailbox RECIPIENT
```

- **The send was refused as not permitted.** The two Tags share no Team and the recipient has no
  grant for the sender. Add one with `supertag mailbox-grant allow SENDER RECIPIENT`, or put both
  Tags in one Team.
- **The send was refused for too many messages or hops.** A turn sends at most 3 messages, and a
  chain of messages stops after 4 inbox turns. The Tag must answer in its reply instead.
- **The message is stored but its recipient did not wake.** The sender's result carried
  `wake_deferred`, and `supertag get inbox-item --kind wake-limit` shows the limit that held it.
  A note waits for the recipient's next turn. A question or blocker arrives when the hour ends.
  When two Tags kept waking each other, it arrives when the originating Task ends, or an hour
  later at most. Nothing is dropped. If the Tags loop,
  give the work to one of them; if the traffic is expected, raise the Team's `spec.wakeLimits`.
  See [Wake limits](tag-messaging.md#wake-limits).
- **The message stays `TAG_MESSAGE_STATE_PENDING` with no wake limit.** A note waits about 3
  seconds before it wakes its recipient. Longer means the recipient has no connected Worker Host
  to take its inbox turn. Check `supertag describe tag RECIPIENT` and `supertag ps`.

## A Task's workspace could not be prepared

Before a Task runs in a Workspace (a Git repository a Worker Host works in), its Worker Host
copies the commit the Task starts from, with that commit's history, out of the repository and
writes a checkout of it. When that fails, the Task fails with `Task workspace could not be
prepared safely`, followed by the cause. `supertag logs` on the Worker Host shows the full
detail, including what Git printed.

SuperTag refuses some repositories, and the cause says which and what to do:

| The repository | What to do |
| --- | --- |
| is a partial clone, made with `git clone --filter` | Use a full clone, or run `git fetch --refetch --no-filter` in it. |
| borrows objects from another repository, as `git clone --shared` makes | Run `git repack -a -d` in it, then delete `.git/objects/info/alternates`. |
| tracks a symbolic link that points outside the repository | Remove the link or point it inside the repository. |
| tracks a file whose name is not UTF-8, has a backslash, or has `.git` as a part | Rename the file. |
| tracks two paths that differ only by letter case, on a disk that cannot hold both | Keep SuperTag's state directory on a case-sensitive volume, or rename one path. |
| has history with objects that fail Git's strict checks | `git fsck --strict` lists them. Malformed dates, names, emails and zero-padded file modes in old history are accepted. |

A checkout holds each file exactly as Git stores it. SuperTag does not apply the repository's
line-ending, encoding, or filter attributes, so a file kept with Git LFS is its pointer file.

A shallow clone and a repository with submodules both prepare. A submodule is an empty directory
in the checkout; see
[Shallow clones and submodules](workspaces.md#shallow-clones-and-submodules). A remote Workspace
whose git server is itself a shallow clone is still refused: run `git fetch --unshallow` in the
repository the server serves.

A failed delivery says `Workspace output could not be captured safely` and its cause the same
way.

## A Task failed because the repository changed

A Task Attempt fails when the repository's Git configuration, hooks, or attributes changed while
it ran, because SuperTag's own Git commands must not run anything a Task wrote. Restore the
repository's configuration and send the work again.

## Next

- [Run Worker Hosts](workers.md)
- [Connect a collaboration surface](../surfaces/README.md)
