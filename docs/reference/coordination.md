# Project coordination reference

This page is the exact contract behind SuperTag's [Project](glossary.md#project),
[Team](glossary.md#team), [Mailbox](glossary.md#mailbox) and
[Workstream](glossary.md#workstream) guides.

A **Project** is an outcome a [Tag](glossary.md#tag) owns, with a budget, a deadline and a
status. A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. A
**Session** is one thread of that Tag's work, and a **Run** is one turn of a Session. A **Team**
is a group of member Tags and people. A Tag's **Mailbox** is its inbox for messages from other Tags, and
a Team's **Workstream** is its shared record of posts.

For procedures, start with [Define and complete a Project](../guides/projects.md),
[Organize Tags into Teams](../guides/teams.md), [Share progress in a
Workstream](../guides/workstreams.md), [Send messages between
Tags](../guides/tag-messaging.md), [Maintain an ongoing
responsibility](../guides/ongoing-responsibilities.md), [Check a Project's
progress](../guides/project-overview.md), and [Respond to budget and operator
requests](../guides/project-decisions.md).

Other terms used here are defined in the glossary: [Role](glossary.md#role),
[Attempt](glossary.md#attempt), [Permission Set](glossary.md#permission-set),
[Control Plane](glossary.md#control-plane), [Gateway](glossary.md#gateway),
[Surface Account](glossary.md#surface-account), [Worker Host](glossary.md#worker-host),
[harness adapter](glossary.md#harness-adapter), and [Workspace](glossary.md#workspace).

## How coordination works

Three rules cover every exchange in SuperTag.

1. **Delivery is a Run.** A person's message, a work Session's result, a Mailbox message, an
   answer and an approval decision all arrive the same way: as the next Run of one Session of
   the recipient Tag, carrying who it is from. A Workstream post starts no Run; members see it
   at the start of their next inbox turn.
2. **One wait state.** A Run ends done or waiting. `ask` waits on an answer; a gated action waits
   on an approval. The reply arrives as that Session's next Run.
3. **One address rule.** A work Session may address only the Session that started it. A
   Project's conversation may address the work Sessions it started and its own Tag's inbox,
   with `ask_tag`. Only a Tag's inbox and conversations with people send ordinary messages to other Tags:
   they address the work Sessions they started, Tags in their Team, and the Workstream. To get
   another Tag's work, a Project asks its own Tag, and the inbox turn messages the other Tag.
   The rule has one exception: a Session whose changes conflict with another Session's, as a
   [conflict warning](#conflict-warnings) said, may address that one Session.

A Project is a conversation with a goal. A person directs it from the CLI or the
thread where it was created. Its owner Tag asks the person when it needs a decision. The work
happens in work Sessions of the owner Tag started beneath it.

### A worked example

Maya runs `@SuperTag /project Ship SSO for the admin app` in a Slack channel where the Tag
`planner` listens. SuperTag creates the Project `ship-sso-for-7f3a9c2e`, says so in the thread,
and starts its conversation there.

```text
#admin-app thread
  Maya      @SuperTag /project Ship SSO for the admin app
  SuperTag  Started Project ship-sso-for-7f3a9c2e: Ship SSO for the admin app
  planner   Starting. I'll build the provider and get it reviewed.
            ├─ work Session "SAML provider"                       → reports back
            └─ ask_tag "Please get commit 3f9c… reviewed"         → inbox answers
  planner   Do we need SCIM provisioning in this release?        (ask)
  Maya      No, next quarter.
  planner   Done. SSO ships behind the sso flag, and the security review passed.
```

`planner` owns the Project. Its work Session runs on `planner` and reports back to the
Project's conversation as a turn. For the review, the Project asks `planner`'s inbox with
`ask_tag`; the inbox turn asks the Tag `reviewer` for a review, and its answer returns as the
Project's next turn. `planner`'s `ask` reaches Maya in the thread and in
`supertag get inbox-item`; her reply is the conversation's next turn. Every turn of the
Project, in every Session, draws on the Project's one budget pool.

## Projects

### Creating a Project

- Creation requires an outcome statement: the result, how success is verified, what must not
  change, and when to ask a person. The outcome may be up to 8,000 characters, and is fixed
  afterwards. Changing it takes a new Project.
- The ID is caller-chosen and required: `supertag project create PROJECT_ID OUTCOME --owner TAG`.
- The owner Tag must be active.
- `--deadline` takes an RFC 3339 time with a time zone. See [Deadlines](#deadlines).
- `--budget-minor` and `--currency` set the [budget pool](#the-budget-pool).
- `--runtime-action` narrows the Project's [runtime actions](#project-runtime-actions);
  `--no-runtime-actions` grants none.
- `--ongoing` makes the Project a continuing responsibility that only an operator ends.
- `--instructions TEXT` or `--instructions-file PATH` sets the
  [Project's instructions](#project-instructions), which can change later.
- The Project's work runs in the owner Tag's Workspace unless `--workspace` names
  [a Workspace of its own](#a-projects-workspace).
- Creating a Project starts it: the Control Plane queues the first turn of its conversation in
  the same step. Every refusal is an error, and nothing is stored. A turn that no Worker Host can
  take waits; `supertag placement explain RUN_ID` says why. See [Waiting turns](#waiting-turns).
- `--operation-id` makes a retry return the first result instead of creating twice.
- Retrying the same definition returns the existing record with its current status. A different
  definition with the same ID is refused.

A person creates a Project from any conversation with `/project <outcome>`. The command must
start the person's own message; in a Slack or Microsoft Teams channel, it follows the mention of
the app: `@SuperTag /project <outcome>`. The Control Plane accepts commands only in the
person’s current message. Quotes, code, and model output cannot issue commands. The Control Plane creates
the Project itself, answers with its ID, and starts its first turn at once:

- The conversation's Tag owns it. Its ID is the outcome's first words and a random suffix, such
  as `ship-sso-for-7f3a9c2e`.
- From a Slack or Microsoft Teams thread, that thread is its home: later messages there steer it,
  its turns answer there, and the runtime actions are what that location grants the Tag.
- From a conversation in the desktop app or the API, the person who wrote
  `/project` creates it with their own authority, and the conversation is its home. The Project has
  the conversation's audience: only that person's turns see it. The Control Plane alone records
  which conversation created a Project; no command or API call can set it.
- A bare `/project` proposes a statement from a recent human request in the same conversation
  or thread. Without a suitable request, it asks for an outcome. The person who requested the
  draft can send `/project --confirm TOKEN` there within 30 minutes, optionally appending a
  replacement statement. A new draft for the same request replaces that person's previous token.
  Retrying a confirmation cannot create a second Project.
- Confirmation links the source [Run](../concepts/runs.md#run) in place. The Project receives
  the confirmed statement. The original history keeps its audience. If the effective permissions
  or context changed, SuperTag refuses the handoff.
- Use `supertag project create` to set a deadline or a budget.

### Project runtime actions

Runtime actions, such as `files:write` and `commands:execute`, let a turn edit files or run
commands. `runtimeActions` is the Project's ceiling for them.

- Omitted, it defaults to the actions the owner Tag's Permission Sets allow: the union across the
  sets it holds itself and its active Roles, resolved once at creation and stored. Later Permission Set changes do not rewrite
  it.
- A Project created from a thread gets the invoking Run's runtime actions, and its turns keep
  that Run's approval requirements.
- An operator's explicit list only narrows. SuperTag drops an action the owner's Permission Sets
  do not allow and returns a warning naming it.
- Every turn of the Project, in the owner's conversation and in each work Session, runs with
  that Tag's Roles narrowed to this list. The Permission Sets of the home thread's location do not
  apply: the Project is not a conversation there.
- An inherited action keeps its approval requirement. Each call of it waits for approval when the
  turn's own Permission Sets, or the owner's, mark the action `approvalRequired: true`.
- Only operators change the list afterwards, with
  `supertag project set-runtime-actions ID --runtime-action ACTION ...`. The new list replaces the old one,
  stays within the owner's Permission Sets at that moment, and applies to turns admitted
  afterwards.

### Project instructions

A Project's instructions say how to work on it: conventions to follow, people to consult, places
to look. They are optional and hold up to 16,000 characters. The outcome says what must be true
at the end and stays fixed; the instructions may change while the Project is open.

```sh
supertag project create handbook --owner writer --instructions-file handbook-rules.md \
  "Publish the handbook. Done when every chapter builds without warnings."
supertag project set-instructions handbook --instructions "Use British spelling."
supertag project set-instructions handbook --clear
```

- Every turn of the Project's conversation receives the current instructions with the owner
  Tag's own, under a heading that names the Project.
- Each work Session started beneath the Project receives them in its first turn, after its own
  instruction.
- A change reaches the conversation's next turn and work Sessions started afterwards. A work
  Session that already started keeps what its first turn received.
- `--instructions-file -` reads standard input. `--clear` removes the instructions.
- Whoever creates the Project may set them. Afterwards only an operator changes them, and not
  on a completed or cancelled Project. A Project created with `/project` starts with none.
- A change adds one to the Project's revision and is recorded in the audit log.
- A Run that is already at SuperTag's size limit for one turn cannot carry them. That turn is
  told the Project's instructions were left out, and to say so in its reply.

Instructions are what an operator tells the Project. What the Project learns as it works goes in
its [context](#project-context), a folder of files its Sessions read.

### A Project's Workspace

A [Workspace](resource-model.md#workspaces) is a named repository that Runs work in. A Project
works in its owner Tag's Workspace unless it names one of its own:

```sh
supertag project create handbook --owner writer --workspace docs --workspace-ref main \
  --workspace-reference api "Publish the handbook."
```

| Flag | Meaning |
| --- | --- |
| `--workspace WORKSPACE` | The Workspace the Project's conversation and its work Sessions work in |
| `--workspace-ref BRANCH` | For a local Workspace: the branch each new Session starts from |
| `--workspace-base COMMIT` | For a local Workspace: the full commit every Session starts from, in place of a branch |
| `--workspace-reference WORKSPACE` | Another Workspace the Project's Runs read, checked out read-only; may be repeated |

- The fields and their rules are the ones a Tag's `spec.workspace` has, without `mcp` and
  Workspace Volume copies: those stay on the Tag.
- Every turn of the conversation and every work Session beneath the Project is checked out,
  delivered and landed in the Project's Workspace. Only a Worker Host that serves it, and maps or
  reads every reference, takes those Runs. The owner Tag's other Sessions keep the Tag's
  Workspace.
- Permissions do not change: the Project's turns run with the owner Tag's Permission Sets,
  narrowed by the Project's [runtime actions](#project-runtime-actions).
- Only an operator names a Workspace, because it widens what the Tag's Runs can touch. A
  Project created with `/project` or by a client always uses the Tag's.
- Creation is refused when no Worker Host bound to the owner Tag serves the Workspace and
  everything it references. The refusal names the Workspace.
- The Workspace is fixed once the Project exists, as a Session keeps its Workspace. Work in
  another Workspace takes another Project. Later changes to the owner Tag's Workspace do not move
  the Project.
- A remote Workspace cannot be deleted while an open Project works in it or reads it.

### Recover a cancelled Project

An operator can replace a Project that cannot continue with a new one, its successor. Cancel the
source first, with a reason that names the successor, then create the successor from it:

```sh
supertag project cancel handbook --reason "Recovering to handbook-2"
supertag project create handbook-2 --recover-from handbook --owner writer \
  --operation-id recover-handbook --workspace docs \
  --workspace-base 1111111111111111111111111111111111111111 "Publish the handbook."
```

- `--recover-from` never cancels anything. It is refused unless the source is cancelled with
  exactly the reason `Recovering to` and the successor's ID.
- The successor keeps the source's owner Tag and deadline. Pass the same `--deadline`, or none
  when the source has none.
- The successor names the source's Workspace and pins a full commit, so recovery needs a local
  Workspace. It cannot gain a runtime action or a Workspace reference the source lacked. When
  the owner Tag's grants have grown, narrow the successor with `--runtime-action`.
- `--operation-id` is required. Repeating the same command returns the same successor. A changed
  request, or another source, with that ID is refused.
- Everything else, such as the budget and instructions, comes from the command, not the source.
- The audit log records the call as `project.recover`, with the successor as its target.

Worker Hosts may map the same local repository under a different Workspace ID each, so that the ID
decides which host runs the work. To let a successor move between those IDs, name them all in
`SUPERTAG_RECOVERY_WORKSPACE_ALIASES` in the Control Plane's environment:

```sh
export SUPERTAG_RECOVERY_WORKSPACE_ALIASES='["docs-host-a","docs-host-b"]'
supertag up
```

- The value is one JSON array of at least two distinct, nonempty Workspace IDs. SuperTag trusts it
  and does not check that the repositories match. It never infers aliases from similar names.
- `supertag up` passes the variable from its own environment to the Control Plane only, not from
  `env_file`. Restart SuperTag to change it. A Control Plane you run yourself reads it directly.
- It applies only when the source and the successor both use local Workspaces with a pinned commit,
  not a branch, and both IDs are in the array. Every other recovery check still applies.
- It does not apply to references: the successor can only read Workspace IDs the source referenced.
- With a malformed value, a recovery that changes the Workspace ID is refused. When the variable is
  unset or empty, the successor must use the source's Workspace ID.

### The home thread

The Project's **home thread** is where its conversation runs and replies. The Control Plane
picks it in this order:

1. the verified surface Run an operator set as the Project's notification Run;
2. the surface Run that created the Project;
3. the Control Plane's default operator notification Run.

Without any of these, the Project has no home thread; direct it from the CLI.

Every turn of the conversation is delivered into that thread's location, and the owner's final
reply is posted there exactly as written. While a Project is open, a plain reply in its home
thread goes to the Project, not to the thread's own conversation with the Tag.

### What delivers a turn

| Trigger | What arrives |
| --- | --- |
| Start | SuperTag's note that the Project has started |
| A work Session's result | That Session's report |
| An operator message | The person's text, as written |
| An answer to `ask` | The person's answer |
| An approval decision | SuperTag's record of the decision |
| A budget, deadline or overlap notice | SuperTag's text |
| A [Schedule](#schedules) of the Project | SuperTag's wake-up, with the Schedule's note |
| An event posted to a Trigger that names the Project | The Trigger's prompt, with the event as untrusted data; see [Declared Triggers](resource-model.md#declared-triggers) |
| An idle turn | SuperTag's wake, once; see [The idle rule](#the-idle-rule) |

Every turn of the conversation gets the same coordination tools, whatever delivered it: a
person's message, a report, a notice, a resume, a wake, or an answer. The trigger only says what
arrived and for whom.

Each delivery is one Run. The Control Plane allows one due turn per Session, so a Project's
conversation is a serial actor: a second trigger during a running turn waits and is delivered
next. Each trigger delivers once: a repeated decision, answer, or notice, or a restart, queues no
second turn. A turn that isn't a message acts for the person whose conversation it is, else for
the person who created the Project.

### Operator messages

A message delivers the next turn of the conversation, attributed to the operator. Send it as a
turn to the owner in the Project's Session with `supertag run submit`; see
[Control Plane API](control-plane-api.md#operator-services).

In a Slack home thread, a plain reply also delivers the next turn. `@SuperTag approve`
acts as `supertag project review ID approve`, and `@SuperTag pause` and `@SuperTag resume` act as the
pause and resume commands. The operator ID is the provider and the user, such as `slack:U123`.
Anyone who may create Projects in that channel may do this.

- A message never changes a budget, permissions or any other resource. Apply the resource change
  with its own command first; replying "approved" alone changes no allocation.
- A `blocked` Project returns to `working` on a message. A `limited`, paused, `completed`, or
  `cancelled` Project takes no messages; a message to one is refused until an operator raises
  the limit or resumes it, and for good once it is closed.
- The same `idempotencyKey` with the same text returns the original delivery; the CLI generates a
  new key for each command.
- The owner's answer to the message is its next reply in the home thread.

`supertag project review ID approve` completes a `ready_for_review` Project. The owner's
assessment, recorded with `ready_for_review`, becomes the completion summary.
`supertag project review ID request-changes --feedback TEXT` returns it to `working` with that
feedback as the owner's next turn. `supertag project complete ID --summary-file FILE` completes
an open Project with a supplied assessment, subject to the [completion checks](#completing-a-project).

### Asking a person

A Project's turn calls `ask {text}` with one concise question, then ends its turn. The
Run ends waiting. The question reaches the person in the home thread and as a `question` item
in the operator inbox. An answer from `supertag question answer` or from the home
thread becomes the conversation's next turn. The same tool in a work Session asks the Session that started it.

In the Session handling a [standing responsibility](../guides/triggers.md#read-a-routine-result-or-answer-an-exception),
`ask` sends an exception to the operator inbox. An operator's answer consumes a turn
under the same duty and requires the same Tag to remain eligible.

### Work Sessions

A Project's turn starts work with `start_session {title, instruction, harness?, environment?}`:

- The instruction must be self-contained. A work Session sees only its own work, never the
  Project's conversation or the Tag's other Sessions.
- The work Session always runs on the owner Tag, with the Project's conversation as its parent
  Session. Another Tag's work is that Tag's to take: [ask the Tag](#asking-the-tag), and its
  inbox turn messages the other Tag.
- By default it runs on an eligible general Worker Host bound to the Tag, including hosts enrolled with a host Auth Key's
  `--work-sessions-of TAG`, which run the Tag's work Sessions and nothing else of it.
- Optional `environment` selects a host enrolled with `--work-sessions-of TAG` and
  granted the label `environment:NAME`. The name starts with a lowercase ASCII letter and
  can contain lowercase letters, digits and hyphens up to 48 characters. A missing or
  ambiguous grant rejects the start. A selected Session stays bound to the original host
  across continuations. A disconnected host leaves work queued. A host dedicated to an
  environment cannot claim ordinary work. Each `environment-mcp:SERVER` grant additionally
  requires the corresponding live `mcp:SERVER` capability.
- The work Session works in the Workspace of the Run that started it. Edits go to that
  Session's one branch, and each later Run of the Session commits on top of them.
- `harness` names a built-in harness for the work Session: `codex`, `claude-code`,
  `openai-agents`, `opencode`, or `cursor`. Without it, the work Session runs its Tag's harness.
  The work Session keeps that harness for its whole life, including when it is continued, and
  talks to the Session that started it only through messages. The start is refused when the name
  is unknown, when no Worker Host bound to the Tag runs that harness, or when that harness can't
  enforce the work Session's permissions or limits. A work Session on another harness uses that
  host's default model.
- Worker Host capacity controls how many work Sessions run at once per Session.

A work Session's result returns to the Project's conversation as a turn. The owner reads it,
then either accepts it in its reply or sends fixes with `continue_session {sessionId, message}`.
In a local Workspace, the checkout of every turn but a work Session's can read with git what it
integrates: `origin/BRANCH` is the branch the Workspace follows, as the source repository names it
when the turn starts. In a Project's conversation, `origin/supertag/session/HASH` is also each
of its work Sessions' latest delivery that the Worker Host holds, so
`git diff HEAD origin/supertag/session/HASH` shows one. The checkout's own commit, files, and
changes stay as they were.
The continuation runs under the continuing turn's current permissions, as `start_session` does;
only the work Session's harness and Workspace stay fixed.

The report turn names the work Session's state and its result, up to 16,000 characters, with
`[truncated: N more characters]` when it is cut. A failed work Session's report adds why its
Worker Host failed it, such as `the Worklet is shutting down`. A delivery adds its commit, its
branch `supertag/session/ID`, and how many files changed, so the owner can `git diff` it. A work
Session closed to land adds how its landing stands. A report counts as delivered only when a turn
that carried it succeeds. When the report turn fails, such as at a provider's usage limit, the
next turn of the same Session carries the report after its own input, and so does each later one
until one succeeds. Landing notices to a Project are carried the same way.
In a conversation, a work Session's result returns the same way, and the Tag reports it to the
person. When the work Session asked a question, the report turn may answer it with
`continue_session` if what the person already said in that Session answers it; otherwise the Tag
asks the person. Every report turn may also close the work Session it reports with
`close_session`, so work that is done lands where its Workspace merges finished work Sessions.
The Tag's inbox also lists its running work Sessions with each title, Project, branch, and
reported changed paths. An inbox turn can relay relevant messages with `continue_session`.
The relay identifies its source and grants no authority. A withdrawn offer runs as the queued
follow-up Run. Cursor and OpenCode queue the follow-up because they do not accept live input.
An operator can offer input to a running Run with `supertag run input RUN_ID TEXT` or press
`s` on a running work Session in the terminal UI. The input receipt shows its delivery state.
When using `LiveInputs.QueueInput`, target `running_run_id` even if `latest_run_id` points to
a queued follow-up. Retry with the same operation ID, Run ID and text to recover the receipt.
New guidance is refused once the work Session closes, even if the Run is still finishing.

Cancelling the Run leaves the work Session open. Closing the work Session cancels queued turns
and can start landing its changes. Discarding also stops the current Run and withdraws pending
landing. `WorkSessions.Get` returns up to 20 recent interventions in `interventions`, newest
first. Each records the actor, action, affected Run and time. Readers see only actions on Runs
they can read. Guidance text stays on the Run.

A work Session that another Tag started for a Project before the upgrade that removed
cross-Tag work Sessions keeps running and still reports to the Project's conversation. Nothing
new can start one.

### Asking the Tag

A Project's conversation knows its own Tag and controls only its own work Sessions. It has no
`send_message`, `read_mailbox`, `post`, or `read_workstream`, and its instructions name no other
Tag. When it needs something from another Tag, it asks its own Tag's inbox Session:

- `ask_tag {text}` sends a message to the inbox Session of the Tag that owns the Project. It
  names no recipient. Asking does not end the turn.
- The message waits in the inbox Session's input queue as a question. The 3-second debounce and
  the per-Tag and per-Project [wake limits](#wake-limits) apply as they do to Tag messages.
- The inbox turn sees the message as a `<project-message project="ID">` entry. It may
  message other Tags first, then answers with `send_message {project, replyTo, text}`.
  Set `replyTo` to the ID of the question in `<project-message>`. It can be omitted only when
  exactly one question is open. A Project answer takes no `to` or `review`.
- Each answer becomes a Project turn that names the question it answers. Other questions
  stay open, so two answers can arrive in either order.
- Only the inbox Session sends to a Project, and only to one of its own Tag's Projects that
  has an unanswered question.
- A turn that asked and has nothing else running ends waiting: the
  [idle rule](#the-idle-rule) does not fire while an answer is due. An answer stays due until the
  inbox Session answers.

### Task lists

A Project keeps a list of **Tasks**, the steps of its plan, so its conversation and its work
Sessions agree on who does what. A Task has a number, a title (up to 200 characters), a state
(`open`, `in_progress`, `blocked`, `done`, or `cancelled`), the work Session that claimed it,
a note (up to 500 characters), and a place in the list. The Control Plane stores the list
and enforces who can change it.

- The Project's conversation, on every turn, and an operator create, edit, order, and cancel
  Tasks with `create_task` and `update_task`, or `supertag project task create` and
  `supertag project task update`.
- A work Session of the Project claims a Task with `claim_task` and changes only the state and
  note of a Task it claimed. It cannot add, rename, move, or cancel Tasks.
- When two work Sessions claim one Task, only the first succeeds. A work Session can claim
  only an `open` Task and holds one at a time. The claim sets `in_progress`. Blocking the
  Task keeps its claim.
- Moving a Task to `open` releases it. Marking it `done` records the holder and frees the Session
  for another Task. Only an operator or the Project's conversation can reopen completed work.
- When a work Session closes, the Control Plane releases unfinished Tasks on its next sweep
  after Runs, cleanup, pending landings and approvals settle. It waits while the Project is
  paused. A Task in progress returns to `open`. A blocked Task stays blocked. Both keep their notes.
- Cancellation is final. The Task keeps its number, note and claim history. It no longer
  counts toward the limit of 200 active Tasks or the number completed. Active Tasks are open,
  in progress or blocked. Creating a Task with an active Task's title returns that Task.
- A closed Project's list no longer changes.

Each Task has a revision that starts at 1. When calling `claim_task` or `update_task`,
pass the revision you read as `expectedRevision`. Use the returned revision for your next
change, even within the same turn. The CLI takes `--expected-revision`. If a change fails
because the revision is stale, or you lose the reply, check the current Task before trying
again. Someone may have claimed it, edited it or changed its position.

The Project's conversation and its work Sessions start each turn with a compact list of up
to 50 active Tasks, prioritizing the reader's claim and blocked Tasks. The list includes
each Task's revision, state and holder, notes for blocked or previously claimed work, and
the number completed. Use `list_tasks`, `read_project`, `supertag describe project` or
`supertag project task list` to inspect active Tasks and their claim history. To include
completed and cancelled Tasks, set `includeDone` on `list_tasks` or pass `--all` to
`supertag project task list`.

When a work Session or operator moves a Task to `blocked`, the Project's conversation
receives its note. If a queued work Session report will already show the blocker, the
Control Plane uses that report. Otherwise it requests a turn under the usual
[wake limits](#wake-limits). If a limit prevents the turn, the Task stays blocked for the
conversation to see next time. `update_task` says which happened.

### Open work Sessions

A Tag may have at most `maxWorkSessions` work Sessions **open** at once, 8 by default. The count
covers every work Session the Tag started, across all its conversations and Projects. A work
Session stays open after it reports, so the Tag can send fixes with `continue_session`. It closes
when:

- the Tag calls `close_session` because the work is done. Closing lands the work Session's changes
  where its Workspace merges finished work Sessions, and the close stands: when a merge conflicts
  or fails the Workspace's check, the follow-up Run's fix merges again by itself, with no report
  turn and no second close. A Project's owner hears once, when the work Session lands or waits
  for a person. `discard: true` closes it without landing them, for work the Tag reviewed and
  rejected. A discard also takes back an earlier close to land: it cancels any follow-up Run,
  queued or running, and records when it was discarded;
- an operator runs `supertag session close ID`, or `supertag session close ID --discard` to close
  it without landing;
- the pull request its Workspace's review landing opened is merged, which the Gateway's GitHub
  connector reports (`closed: pull request merged`). A pull request closed without merging leaves the work
  Session open, so it can still send a revision;
- its Project completes or is cancelled.

A work Session that has had no turn, continuation, or delivery change for 14 days also closes, as
`closed after 14 days without activity`, so the limit cannot fill up with abandoned work.
Closing a work Session cancels a turn it already queued, with no report. An explicit close is final: the work
Session cannot be continued. An idle close is not: `continue_session` reopens the work Session
when the Tag is under its limit, and at the limit is refused with the same list as
`start_session`. `supertag get session ID` shows `closed_at_ms` and `close_reason`, and the
desktop app marks a closed work Session, such as `closed: idle`.

At the limit, `start_session` starts nothing and the turn goes on. The tool returns an error
that lists the open work Sessions, each with its ID, title, and state, and asks the Tag to
continue one or close one. A work Session in a conversation the turn may not see is listed without
its title. The `start_session` description says how many are open, such as "3 of 8", and so do
`supertag get session`, `supertag get tag`, and the desktop app's conversation. An operator lists
the Tag's open work Sessions across all its Sessions, the same ones the count covers, by naming
the parent Tag and no parent Session.

A Tag can let its work Sessions use any harness offered by a bound Worker Host. Set
`spec.workSessionHarness: any` in its manifest, or pass `--work-session-harness any` when
configuring the Tag with `supertag tag put`. An unnamed work
Session starts without a harness and takes the claiming host's harness on its first Attempt.
Later turns keep that harness. A harness named when starting a work Session takes precedence.
The empty setting runs unnamed work Sessions on the Tag's own harness.

Set the limit, from 1 to 1,024, with `supertag tag put TAG --max-work-sessions N`, the
`maxWorkSessions` field of a Tag manifest, or the New Tag form of the desktop app or the terminal
UI.

### The idle rule

A Project's turn should end with work running, a question asked, or the Project finished.
When a turn ends with none of those, and the Project is still `working` and not paused:

1. The Control Plane wakes the conversation once, saying that nothing is running and nothing was
   asked, and asking the owner to continue or to call `report_project`.
2. When that woken turn also ends idle, nothing more happens: the Project stays `working` with
   `idle_since_ms` set. `describe project` says "Idle since
   …", and the owner Tag's **Activity** in the desktop app lists it. A message
   or new work clears it, and so does any status change.

Only the owner's `report_project` changes a Project's status from a turn (`blocked`,
`ready_for_review`, or `completed`); operators change it with their own commands.

A Project is idle only when all of these hold: its latest conversation turn completed or
failed, it asked no question, waits on no answer from its Tag, waits on no approval, no turn is pending or running in any of its
Sessions, no work Session result is unreported, and no active [Schedule](#schedules) will wake it. Ongoing Projects are exempt: they may rest
until their next message.

### Statuses

Statuses are `working`, `blocked`, `limited`, `ready_for_review`, `completed` and `cancelled`.

- A harness adapter reports a Project signal with each owner turn's result: `progress`,
  `ready_for_review`, `completed`, or `blocked`. With the built-in adapters, the owner calls
  [`report_project`](#the-tools); a turn that does not call it reports `progress`. An operator
  records a status with the commands below.
- An operator completes with `supertag project complete ID`, and approves or sends back a
  `ready_for_review` assessment with `supertag project review ID`. Neither can set `cancelled`;
  see [Cancelling a Project](#cancelling-a-project).
- The CLI commands `project set-limits`, `project set-runtime-actions`,
  `project set-instructions`, `project complete` and `team update` take `--expected-revision` as optional. Given, the change is refused when the
  resource changed since that revision. Without it, `team update` reads the current revision, and
  after a conflict caused by another writer it rereads and retries once, only when the other
  change left the fields it is changing untouched.
- `blocked` records that the Project cannot go on without a person. It is not an execution
  pause.
- `limited` records a spent budget or a passed deadline. Only an operator raising the budget or
  moving the deadline leaves it, and that returns the Project to `working`.

### Completing a Project

- A completion records an assessment of the outcome, citing its evidence. The owner supplies
  the turn's result. Direct completion takes an assessment from `--summary-file`.
- Before the owner completes a Project or a reviewer accepts it, SuperTag checks for unfinished
  Tasks, outstanding Runs and reports, unanswered questions, pending approvals, commit reviews,
  delegations and required deliveries. A configured success criterion needs current evidence
  meeting its target. Projects with no Tasks can complete.
- When a check fails, the owner's Run still finishes. SuperTag records the unresolved items.
  If nothing else will resume the work and limits allow it, the owner gets one follow-up turn.
  Failed review leaves the Project ready for review. Resolve the items or request changes.
- Direct completion can cancel outstanding owner Runs. Only an operator can bypass unresolved
  work with `--override-reason TEXT`. The reason must be nonblank and becomes part of the
  recorded assessment. An owner completion, accepted review or override sends a bounded report
  to the home thread when available. It includes the assessment, completed Task count if nonzero,
  and any criterion reading. Direct completion without an override skips the report.
- An owner stops at `ready_for_review` instead when the statement asks for a person's review, and
  an operator approves it or sends changes with `project review`.
- A Project created with `--ongoing` is a continuing responsibility. Only an operator ends it.
- Completion admits no new turns. The exact Attempt that completed the Project may finish
  its reply and clean up.
- Pending approval requests of the Project expire.
- Queued and waiting Runs in the Project's Sessions are cancelled, each with a recorded reason.

The Control Plane settles these leftovers right after completion or cancellation, and again on its
regular sweep.

### Pausing a Project

- Only an operator pauses or resumes, with `supertag project pause ID` and
  `supertag project resume ID`, the `Projects` service's `PauseProject` and
  `ResumeProject`, or
  `@SuperTag pause` and `@SuperTag resume` in the home thread. No coordination tool
  pauses, so no Tag can.
- A pause records `pausedAt` and leaves `status` unchanged. While it is set, no turn of any of the
  Project's Sessions starts: deliveries stay pending rather than failing. Running Attempts
  keep their authority and settle normally.
- [Halting a Team](#teams) pauses the open Projects of its member Tags and of the member Tags
  of the Teams under it, and resuming it unpauses them.
- Resuming clears `pausedAt` and delivers a turn summarizing what changed while the Project was
  paused. Completed and cancelled Projects cannot be paused. Both calls are idempotent and
  report `changed`.

### Cancelling a Project

- Only an operator cancels, with `supertag project cancel ID [--reason TEXT]` or
  `Projects.CancelProject`. No Project signal can set `cancelled`.
- `cancelled` is terminal. Later status, deadline and budget updates fail, and no new turn, wake
  or limit warning follows.
- The Project records its cancellation time and optional reason. The revision increments once.
- Every queued, claimed, running, or uncertain Run in the Project's Sessions is cancelled, and
  running Attempts stop.
- Its [Schedules](#schedules) are cancelled. A Trigger that names the Project stays, shows
  `project_closed`, and refuses each event with the reason; see
  [Triggers that name a Project](resource-model.md#triggers-that-name-a-project). The same holds
  when a Project completes.
- Cancellation needs no revision. Cancelling a cancelled Project succeeds and cancels any Run
  still open. Cancelling a completed Project fails with
  `failed_precondition`.

## Budgets and allocation

### Units and currency

- `budgetLimitMinor` (CLI `--budget-minor`) is the Project's limit in minor units chosen by the
  operator: `200000` is $2,000 in US cents.
- `budgetCurrency` (CLI `--currency`) denominates those units. It must be an uppercase
  three-letter code, such as `USD`, and is valid only with a limit.
- A budget without a currency stays an internal allocation. It cannot be compared with
  provider-reported money.

### The budget pool

A Project with a budget in a currency has one pool, and every turn beneath it draws on the
same pool: the conversation's turns and every work Session's Runs, however deep.

- Each turn is admitted with `maxReportedCost` capped at the limit less the Project's reported
  spend. A turn that asked for less keeps its own smaller ceiling.
- Turns still running hold nothing back, so turns running at once can overspend the pool by what
  they spend in flight.
- When what remains falls below 5% of the limit, no new turn is admitted. `start_session` and
  `continue_session` are refused, and so is an operator's message; the refusal names the command
  that raises the limit.
- A finished work Session's report turn is still admitted below 5%, capped at what remains, so
  the owner hears the result. With nothing left, it stops on its first model call.
- Reported spend is the sum of the latest provider-reported cost of each Attempt in the
  Project's Sessions, in the Project's currency. The Control Plane recomputes it from
  persisted usage evidence on its regular sweep, so it survives restarts.
- Codex costs are estimates from token usage and model prices, so the total can differ from
  provider billing.

A conversation outside a Project has a pool of the same shape for each turn: that turn's
reported token and cost limits, shared with the work Sessions it starts or continues. See
[how work Sessions share a budget](../concepts/runs.md#how-work-sessions-share-a-budget).

### Monetary budgets

A budget with a currency caps provider-reported cost across the whole Project. A turn whose
harness enforces a reported cost limit, Claude Code in USD, runs with what is left as its limit.
Other turns run without one: their cost still counts once reported, and no new turn starts once
the pool is spent, but a running turn can spend past what was left. Codex and Cursor report
estimated USD cost; OpenCode reports none, so its turns count as unknown and never move the
total. See [execution limits](worker.md#execution-limits).

| Reported spend | Effect |
| --- | --- |
| Reaches 80% of the limit | One `project_budget_threshold` warning, delivered to the conversation and the operator inbox |
| Reaches the limit | New turns are refused; running Attempts finish, then the Project becomes `limited` |

Running Attempts keep their authority when the pool runs out, and their eventual cost counts
toward reported spend even above the limit. `supertag describe project ID` shows the overrun.
The Project becomes `limited` once they have all settled, and only a raised budget or a moved
deadline leaves that status.

An Attempt that finished without reporting cost counts as unknown, not zero. The overview's
`pool` counts those Attempts in `unknown_cost_attempts`: actual spend may be higher than the
reported total.

For example, a Project has `budgetLimitMinor` 300000 and `budgetCurrency` `USD`, a $3,000 cap.
At $2,400 reported the operator receives one warning. At $3,000 new turns stop while running
Attempts finish. If they finish at $3,080, the Project shows an $80 overrun and status
`limited`. Raising the limit to 400000 returns it to `working`.

### Increasing the limit

- Only an operator raises a finite limit, with
  `supertag project set-limits ID --budget-minor N [--expected-revision N]`, or
  `Projects.SetLimits`. Tags cannot.
- The new limit must exceed the old one and keep the currency. A stale revision is rejected;
  refresh the inbox before deciding.
- Admission resumes once the new limit exceeds reported spend, and warnings are raised again
  against it. The increase is audited in the Project's change history.

The API rules are in
[`SetLimits`](control-plane-api.md#operator-services). For the
procedure, see [Respond to budget and operator requests](../guides/project-decisions.md).

## Deadlines

A deadline is fixed behavior, not a setting. Its *window* runs from when an operator last set the
deadline, or from the Project's creation, to the deadline itself.

| When | Effect |
| --- | --- |
| 24 hours before | One `project_deadline_approaching` warning |
| A quarter of the window left | One `project_deadline_approaching` warning |
| 1 hour before | One `project_deadline_approaching` warning |
| At the deadline | New turns are refused; one `deadline_passed` notice |
| After the grace period | Running Attempts lose authority and stop |

A warning whose time had already passed when the deadline was set is skipped, and warnings at the
same offset count once. Each warning states the time left in readable units, such as "about 15
minutes left".

| Window | Warnings | Grace |
| --- | --- | --- |
| 2 days | 24 hours, 12 hours and 1 hour left | 15 minutes |
| 12 hours | 3 hours and 1 hour left | 15 minutes |
| 60 minutes | 15 minutes left | 15 minutes |
| 20 minutes | 5 minutes left | 5 minutes |

The grace period is 15 minutes, capped at a quarter of the window and never less than 1 minute. A
deadline that had already passed when it was set keeps the full 15 minutes. During the grace
period running Attempts keep their authority and may finish, and the owner may still complete
the Project with evidence.

Each warning and the deadline passing reach the conversation as a notice and the operator inbox as
a `project_limit` item.

Only an operator moves a deadline, with `supertag project set-limits ID --deadline ISO`. The new
deadline may replace one that passed; normal delivery resumes, the owner receives one notice with
the old and new deadline, and warnings are raised again against a window that starts at the move.

When the deadline's grace period ends, or the Project is completed or cancelled, the Control
Plane cancels the Project's open Runs, and their running Attempts stop.

## Coordination tools

### Who receives which tools

Only the root harness actor receives SuperTag coordination tools. Harness-native subagents are
local to one execution and are not Tags. Codex native subagents are disabled, because Codex cannot
yet give them a tool set distinct from the root actor's. The Codex adapter and the Claude Code,
Cursor, and OpenCode adapters offer the same tools; a custom harness adapter calls the matching
services its Worklet serves.

Which tools a Run gets depends on the kind of turn it is. SuperTag refuses a direct call to a
tool the turn does not get; it does not only leave it out of the list.

| Turn | Tools |
| --- | --- |
| Every turn of a Project's conversation, a report or notice too | `start_session`, `continue_session`, `close_session`, `ask`, `ask_tag`, `report_project`, `list_tasks`, `create_task`, `update_task`, `schedule` and `cancel_schedule` (with `schedule:create`), and the [Session reads](#recalling-other-sessions) |
| A conversation with a person, or a surface thread | `start_session`, `continue_session`, `send_message`, `read_mailbox`, `post`, `read_workstream`, `read_review_patch`, `schedule` and `cancel_schedule` (with `schedule:create`), and the Session reads |
| A Tag's inbox | `start_session`, `continue_session`, `send_message` (also to its own Tag's Projects), `read_mailbox`, `post`, `read_workstream`, `read_review_patch`, the Session reads, and `stay_quiet` |
| A Tag's [memory review](#memory) | The Session reads and `stay_quiet` |
| A work Session's report turn in a conversation | The Session reads, `close_session` for the reported work Session, and `continue_session` for it when it asked a question |
| A work Session's turn | `ask`, `set_session_summary`, and `read_session`, `read_turn`, `read_trace`, and `search_traces` of its own Session; in a Project, also `list_tasks`, `claim_task`, and `update_task` |

An eligible Project, duty or inbox turn can also request [sustained work from another Tag](../guides/tag-messaging.md#delegate-sustained-work)
with `delegate_project`. Its receipt distinguishes a proposal from an accepted Project.

A turn of any kind also gets `message_session` while a [conflict warning](#conflict-warnings)
lets its Session message another.

Every turn above except a memory review also gets `set_session_summary`, which replaces its own
Session's [summary](#session-summaries).

A turn no person is waiting on also gets `stay_quiet`: a Schedule's wake-up, a Project's
notice or idle wake, a memory review, an inbox turn, and a turn that another Tag's
[reply](#replies) started. See [Quiet results](#quiet-results).

A refused call returns the Control Plane's reason, such as `start_session was refused: ...`, and
the turn goes on. A call that gets no answer within about 12 seconds, such as while the Control
Plane restarts, says its outcome is unknown. `start_session`, `continue_session`, `ask`,
`ask_tag`, `send_message`, `message_session`, `post`, `schedule`, `close_session`, and the
task tools are safe to call again with the same arguments in the same turn: the same request is the same operation, so it returns the first
call's result, such as the work Session the first call started, instead of repeating it. Calling
`start_session` twice with the same title and instruction in one turn therefore starts one work
Session.

In a conversation, a person directs the work, so only a person's turn starts new work. A report
turn's context there names the tools it lacks, `start_session` and, when it also cannot continue
the work Session, `continue_session`, and says why.

For a short request to another Tag, a Project asks its own Tag's inbox to send a
message. See [Asking the Tag](#asking-the-tag). For work that needs a separate owner and
budget, an authorized Project or duty can [request a new Project](../guides/tag-messaging.md#delegate-sustained-work).

A work Session sees only its own work: it cannot message another Tag, start more work, or read
the Tag's other Sessions or Projects. It may reread its own earlier turns with `read_session`,
`read_turn`, and `read_trace`, and search them with `search_traces`. Its final reply returns to
the Session that started it.
A gated action needs no tool of its own: SuperTag requests approval
when the Tag makes the call; see [Approval requests](#approval-requests). The [artifact tools](artifacts.md#agent-tools) are separate.

### The tools

| Tool | Input | Effect |
| --- | --- | --- |
| `start_session` | `title` (up to 120 characters), `instruction` (up to 8,000), optional `harness` | Starts a work Session of the Tag; see [Work Sessions](#work-sessions) |
| `continue_session` | `sessionId`, `message` (up to 8,000 characters) | Offers the message to a running Codex or Claude Code Run (`steered`); otherwise queues the next Run (`queued`) |
| `close_session` | `sessionId`, optional `discard` | Closes one of the Tag's work Sessions, which lands its changes where its Workspace merges finished work Sessions, unless `discard` is true, and stops it counting toward the [limit](#open-work-sessions). In a conversation, a report turn closes only the work Session it reports |
| `ask` | `text` (up to 16,000 characters; 2,000 in a work Session) | Ends the Run waiting on a person's answer |
| `report_project` | `status` (`ready_for_review`, `completed`, or `blocked`; not `completed` for an ongoing Project), `summary` (up to 16,000 characters) | When the turn ends, sets the Project's status; the summary becomes the turn's result, and the Project records it with the Session's delivered commit and branch |
| `list_tasks` | optional `includeDone` | Reads the Project's [task list](#task-lists) in order; done Tasks only with `includeDone` |
| `create_task` | `title` (up to 200 characters), optional `note` (up to 500), `position` (from 1; last by default) | Adds a Task to the Project's list. The Project's conversation only |
| `update_task` | `number`, optional `title`, `state`, `note`, `position`, `remove`; a work Session passes only `state` and `note` | Changes a Task. Moving it to `open` releases its claim; a work Session's move to `blocked` wakes the Project's conversation |
| `claim_task` | `number` | Claims a Task for this work Session; the first claim wins. Work Sessions of a Project only |
| `delegate_project` | `project` (omit for the current duty), `to` (Tag ID), `statement` (up to 8,000 bytes), `budgetMinor` (positive integer) | Requests a Project with its own owner and a share of the requester's budget |
| `ask_tag` | `text` (up to 8,000 characters) | Asks the Project's own Tag; the inbox answer is the Project's next turn. See [Asking the Tag](#asking-the-tag) |
| `send_message` | `to`, `text` (up to 8,000 characters), optional `replyTo` (the ID of the message it answers) or commit review; or, in an inbox turn, `project`, `replyTo` and `text` | Delivers a message to another Tag's Mailbox, or answers one of the Tag's Projects |
| `message_session` | `session` (`TAG_ID/SESSION_ID`, as the warning or the turn's instructions give it), `text` (up to 8,000 characters) | Messages the one Session whose changes conflict with this Session's. See [Conflict warnings](#conflict-warnings) |
| `read_mailbox` | optional `limit` (1–16), `cursor` | Reads the Tag's Mailbox |
| `post` | `text` (up to 16,384 characters), optional `to` (up to 20 Tags) | Posts to the Team's Workstream |
| `read_workstream` | `afterSequence` or `cursor`, `limit` (1–16, default 16) | Reads the Team's Workstream |
| `read_review_patch` | a commit review | Reads the patch a [commit review](#commit-reviews) asks about |
| `list_sessions` | optional `kind`, `state`, `startedHere`, `all`, `limit` (1–20, default 20), `offset` | Lists the Tag's other visible Sessions, most recent first: what each is, where it stands, whether this turn may continue or close it, what it delivered, and its summary. In a Project's conversation it lists that Project's work Sessions unless `all` is set. See [Listing Sessions](#listing-sessions) |
| `search_sessions` | `query` (1–200 characters), `limit` (1–20) | Finds completed turns of visible Sessions whose request or result contains the query |
| `read_session` | `sessionId`, `limit` (1–20), `before` | Reads one page of a visible Session's finished turns, oldest first; the first page also carries the Session's [summary](#session-summaries) |
| `set_session_summary` | `text` (1–4,000 characters) | Replaces the turn's own Session's [summary](#session-summaries) |
| `read_turn` | `runId`, `limit` (1–100, default 50), `after` | Reads one page of what happened during a visible finished turn: the Tag's messages, its activity, and its progress, in order. Says whether the turn has a trace |
| `read_trace` | `runId`, `limit` (1–50, default 20), `after`, optional `attemptId`, `trajectoryId` | Reads a range of the steps of a visible finished turn's [trace](control-plane.md#turn-traces): the reasoning, each tool call with its input and output, and what the harness said. See [Reading a turn's trace](#reading-a-turns-trace) |
| `search_traces` | `query` (1–200 characters), optional `sessionId`, `harness`, `since`, `until`, `limit` (1–50, default 20), `before` | Finds steps in the traces `read_trace` reads that hold every word of the query, most recent first. See [Searching traces](#searching-traces) |
| `list_projects` | `limit` (1–20), `offset` | Lists the Tag's open Projects it may see |
| `read_project` | optional `projectId` | Reads a Project's status, limits, budget pool, Sessions (where each stands, its landing, its summary, and its delivered commit and branch), and the Tasks of its list that are not done. One call answers "where are we?" |
| `schedule` | `note` (up to 4,000 characters), and `at` or `every`, optional `timeZone` | When the turn succeeds, creates a [Schedule](#schedules) that wakes the Tag later in this Session |
| `cancel_schedule` | `scheduleId` | Cancels one of the Tag's Schedules in this Session |
| `stay_quiet` | `note` (up to 500 characters) | Ends the turn without posting anything; see [Quiet results](#quiet-results) |

Reads return history, never instructions, and grant no authority.

`report_project` is offered on every turn of the owner's Session of an open Project. Its
status applies when the turn succeeds. A turn that fails, asks a question, or waits for approval
reports progress instead, so `ask` and `report_project` exclude each other. When it is called
more than once, the last call wins. Only an operator ends an `--ongoing` Project, so on its
turns the tool offers `ready_for_review` and `blocked` only. A `completed` report is refused and
the turn goes on.

A Project's question stays open until it is answered, until the owner's next `ask` replaces
it, until a `report_project` call supersedes it, or until the Project completes or is
cancelled. Nothing else closes it: a later message, a work Session's report, a notice, or pausing
and resuming the Project leaves it waiting in the inbox. Each later turn's context repeats the
open question and when it was asked, so the owner knows it still waits. An open approval request
of the owner's conversation waits the same way, until it is decided or the Project closes.
While either waits, a turn that ends with nothing running gets no idle wake.

No tool creates a Project. A person's `/project` creates one; see
[Creating a Project](#creating-a-project).

### Reading a turn's trace

`read_turn` returns the short record of a turn. `read_trace` returns the turn's
[trace](control-plane.md#turn-traces): each step the harness took, with its reasoning, its tool
calls and their inputs, and each call's output. The steps are in one format, ATIF, whichever
harness ran the turn, so a Tag on Claude Code reads a Codex turn the same way.

- It reads the turns `read_turn` reads and no others: finished turns of the Tag's own Sessions
  that this turn may see, the turn's own Session included, and of work Sessions under them.
  Another Tag's trace is never readable.
- A range is the steps after step `after`, at most `limit` of them (1–50, default 20). When later
  steps remain, the response carries `nextAfter`; pass it as `after`.
- It reads the trace of the turn's latest Attempt that stored one. `attemptId` names another.
- The response carries `stepCount`, the `steps` as ATIF step objects, and the `harness` and
  `format` of the trace. `subagents` lists the subagent trajectories the trace embeds; pass one's
  `trajectoryId` to read its steps in place of the turn's own.
- A response stops at about 256 KiB. Any one text in a step is cut at 8,000 characters, and a
  tool's output at 2,000, each ending with `[truncated: N of M characters]`. `cuts` says which
  steps were cut. A step read alone, with `limit` 1, keeps up to 64,000 characters of each text.
- When nothing can be read, `unreadable` says why and `steps` is empty: the trace has no
  normalized form, because its adapter died or it is a custom adapter's that wrote none; or the
  organization keeps traces on Worker Hosts and another Worker Host holds this one. The harness's
  own records are never parsed for a Tag.

```json
{
  "trust": "untrusted",
  "sessionId": "conversation/earlier",
  "attemptId": "0f6c…",
  "harness": "codex",
  "format": "ATIF-v1.8",
  "stepCount": 9,
  "steps": [
    {
      "step_id": 7,
      "source": "agent",
      "message": "Checking the release",
      "tool_calls": [
        { "tool_call_id": "call-7", "function_name": "shell", "arguments": { "command": "ls" } }
      ],
      "observation": { "results": [{ "source_call_id": "call-7", "content": "notes.md" }] }
    }
  ],
  "nextAfter": 7
}
```

### Searching traces

`search_traces` finds where something happened when the Tag does not know which turn to read:
a command it ran, a file it touched, an error it saw. It searches the Control Plane's
[index of traces](control-plane.md#search-traces) and returns pointers, never whole steps.

- It finds only steps `read_trace` would read for this turn: finished turns of the Tag's own
  Sessions that this turn may see, the turn's own Session included, and of work Sessions under
  them. A work Session's own turn searches that work Session alone. Another Tag's traces, and
  another person's private Sessions, are never searched, so a page is never short because of
  them and nothing counts them.
- `query` is plain text. Every word must be in the step; words joined by punctuation, such as
  `src/leases.rs`, or inside double quotes must be side by side. Words match whole, in any case.
  No character is an operator.
- `sessionId` and `harness` narrow the search. `since` and `until` are RFC 3339 times, compared
  with when the step was indexed: the end of its turn.
- A step is indexed by its message, its reasoning, its tool calls' names and arguments, and the
  first 512 bytes of its tool output, after credentials were hidden. A match deep inside a long
  output is not found.
- Each hit carries its `sessionId`, `runId`, `attemptId`, `step`, `source`, `harness`, when it
  was indexed (`at`), and a `snippet` of at most 240 bytes. A hit inside a subagent carries its
  `trajectoryId`.
- To read a hit, call `read_trace` with its `runId` and `attemptId`, the number before its
  `step` as `after`, `limit` 1, and its `trajectoryId` when it has one.
- Hits come most recent first, 20 a page and at most 50. When older hits remain, the response
  carries `nextBefore`; pass it as `before`.
- Only turns that ended since the Control Plane began indexing are found.

```json
{
  "trust": "untrusted",
  "hits": [
    {
      "sessionId": "conversation/earlier",
      "runId": "7d0c…",
      "attemptId": "0f6c…",
      "step": 7,
      "source": "agent",
      "harness": "codex",
      "at": "2026-12-01T00:01:00.000Z",
      "snippet": "Checking the lease renewal shell {\"command\":\"cargo test lease\"} running 1 test"
    }
  ]
}
```

### Recalling other Sessions

A Tag is one actor across many conversations. Each turn of a conversation, a Project's
conversation, or the Tag's inbox starts with the Tag's portfolio: its open Projects that the turn
may see, most recently updated first, and a reminder that it can recall its other Sessions. The
portfolio is state, not instructions. Its Projects are bounded to about 3,800 characters; the
[delivered work](#delivered-work) that follows them has its own bound.

- A turn sees a Session of its own Tag that is shared, or private to the same person. See
  [Shared and private Sessions](../concepts/multiplayer.md#shared-and-private-sessions).
  Sessions of other Tags are never visible.
- `list_sessions` and `search_sessions` leave out the turn's own Session. `read_session` reads the
  turn's own Session too.
- `list_sessions` describes each Session; see [Listing Sessions](#listing-sessions).
- `search_sessions` matches completed turns, newest first, and returns up to 240 characters around
  the first match in the request and the result.
- A work Session's own turns get only `read_session`, `read_turn`, `read_trace`, and
  `search_traces`, for the work Session itself, so a continued work Session that starts without
  its native session can page back past its recap.
- `read_session` returns finished turns of the Tag, each with its request (up to 2,000 characters)
  and result (up to 4,000). Pass a page's `nextBefore` as `before` for the page before it. The
  first page, without `before`, also returns the Session's `summary`; see
  [Session summaries](#session-summaries).
- `read_turn` returns one finished turn's events, each with its sequence, its kind (`message`,
  `activity`, `progress`, or `tool_decision`), and its text (up to 4,000 characters). It reads turns of the same
  Sessions `read_session` does, the turn's own Session included. Pass a page's `nextAfter` as
  `after` for the next page. Take a `runId` from `read_session`, `search_sessions`, or the
  Session's recap. When the turn stored a trace, the page also carries `trace`: the Attempt
  it belongs to, whether `read_trace` can read it (`readable`), and its `stepCount`.
- `read_project` without `projectId` reads the Project this turn works for. A Project's
  own turn reads only its own Project; another turn reads a Project the Tag owns whose
  Session it may see. It returns no turn prompts or failure text. Each Session carries its
  `stage`, as [the overview](#overview-fields) groups it (`waiting_on_person` with `waitingOn`
  and the `question` or `approval`, `working`, `in_review`, or `landed`), its `landing`, its
  `summary` of up to 600 characters, and its latest delivery: the Workspace, the delivered
  commit, its branch, and how many files it changed. A Tag asked where a Project is answers
  from this one call.
- Each read looks past Sessions it may not see until it has a full page, so older visible
  Sessions and turns are never left out, and `list_projects` counts every open Project.

#### Listing Sessions

`list_sessions` tells the Tag what each of its other Sessions is, where it stands, and what it
produced, so it can decide which to read, continue, or close. Each entry carries:

| Field | Meaning |
| --- | --- |
| `sessionId`, `audience`, `provider`, `scope` | The Session, who sees it, and the collaboration surface it came from, such as `slack` and `channel:C123` |
| `kind` | `conversation` (one person's: a desktop, CLI, or direct chat), `thread` (a channel, thread, issue, or pull request), `project` (a Project's own Session), `work` (a work Session), or `inbox` |
| `title` | A work Session's title, a Project's outcome, or else the first request, up to 200 characters |
| `parentSessionId`, `projectId` | The Session that started a work Session, and the Project a Session works for |
| `state` | `running` (a turn is at work or queued), `waiting`, `open` (idle; takes more turns), or `closed` |
| `waitingOn`, `waitingFor` | For a waiting Session: `person` (its question), `approval` (an approval its turn asked for), or `tag` (a work Session's question to the Session that started it), and the question or approval, up to 500 characters |
| `closedReason` | Why a work Session closed, or `completed` or `cancelled` for a Project |
| `mayContinue`, `mayClose` | For a work Session: whether this turn may call `continue_session` and `close_session` on it now. The calls still check spend and the per-turn limit |
| `harness` | The harness of its latest Run, such as `codex` |
| `deliveries` | Its latest delivered commit: the Workspace, the branch, the commit, when, and its `landing`, such as `merged into main` |
| `lastInteractionAt` | Its last activity |
| `summary` | Its [summary](#session-summaries), up to 600 characters; `read_session` returns all of it |

A queued turn of a paused Project, or of one at a limit, waits, so that Session reads as `open`.

Filters narrow the list. `kind` and `state` take one or more values; `startedHere: true` keeps the
work Sessions this Session started and the Projects its `/project` created. Memory review Sessions
are not listed.

In a turn of a Project's conversation, `list_sessions` lists that Project's work Sessions, open
and closed, so the list stays short however much else the Tag does. `all: true` lists every
Session of the Tag the turn may see, as a turn outside a Project gets. The scope only narrows:
a Session the turn may not see appears in neither list. Outside a Project `all` changes
nothing, and each Session that belongs to a Project names it in `projectId`.

```json
{
  "trust": "untrusted",
  "sessions": [
    {
      "sessionId": "work/1ed2c531-904a-419e-b7af-332f10537ba2",
      "kind": "work",
      "title": "Compare notes",
      "state": "waiting",
      "waitingOn": "tag",
      "waitingFor": "Compare against v1.2 or v1.3?",
      "parentSessionId": "conversation/7c0e…",
      "audience": "private",
      "lastInteractionAt": "2026-12-09T10:02:00.000Z",
      "mayContinue": true,
      "mayClose": true,
      "harness": "claude-code",
      "summary": { "text": "Goal: compare the v1 and v2 notes…", "reason": "report" }
    }
  ]
}
```

### Session summaries

Each Session has one summary: a Markdown note of up to 4,000 characters on what the Session is
for, what is done, decisions, open issues, and next steps. It is untrusted history, like the
recap, and has its Session's audience.

- A turn writes its own Session's summary with `set_session_summary`. Each call replaces the last
  summary, so the Tag writes the whole summary each time, when the Session reaches a point worth
  recording rather than after every turn.
- A work Session's own turn is asked to write one before it finishes. Its report turn carries that
  summary ahead of the work Session's result, marked when an earlier turn of the work Session
  wrote it.
- When a Project's turn reports a status with `report_project`, its summary, with the
  delivered commit and branch, becomes the Session's summary.
- A turn that starts a fresh native session reads the summary first, ahead of the recap, with the
  turn and harness that wrote it and when. Only a summary that a turn of the same audience wrote
  is carried.
- `read_session` returns the summary on its first page as `summary`: its `text`; its `reason`
  (`tool`, `report`, `project`, or `built`); and the `runId` and `writtenAt` of the turn that
  wrote it. When no turn wrote one, the reason is `built`: SuperTag builds the text from the
  Session's record when it is read: the work Session's title or the Project's outcome and
  status, how many turns finished and whether one is in progress, a question it waits on, the
  latest request (up to 300 characters) and result (up to 800), and the latest delivered commit
  and branch. A written summary older than the latest finished turn ends with one line,
  `Since then: REQUEST -> RESULT`, bounded the same way.

### Delivered work

When a Run with a Workspace ends, the Worklet delivers what changed in its checkout as one new
commit on the Session's branch, `supertag/session/HASH`. Commits the harness made in its checkout
are not delivered, so their IDs never exist in the repository. The Tag is told so, and reads its
delivered work from what SuperTag recorded:

- Each turn with a Workspace, a work Session's included, learns its Session's branch, with the
  instruction to name that branch, not a commit ID or branch from its checkout.
- The portfolio of every conversation, Project, and inbox turn lists the Tag's latest delivered
  work in Sessions the turn may see, newest first and up to five: the Project or Session, its
  branch, the delivered commit, when it was delivered, and what became of it (the Project's
  status, a [landing](../guides/workspaces.md#use-a-repository-on-a-git-server) such as a pull request
  or a merge, and the latest [commit review](#commit-reviews)).
- `read_project` names each Session's delivered commit and branch. When the reporting Session
  has delivered work, a Project's report records the summary followed by
  `Delivered by SuperTag as commit COMMIT on branch BRANCH.`

Only a Session's own later turns start from its delivered commit. A new Session, such as a later
conversation, starts from the Workspace's ref, so it sees earlier work through these records, not
in its checkout.

### Schedules

A **Schedule** wakes a Tag later in one Session: once, as a follow-up, or on a recurrence. When a
person says "check PR 412 again in two hours", the Tag calls `schedule` and replies with the time.
Two hours later the Tag gets a new turn with its note, and its reply appears in the same
conversation or thread as an ordinary message.

```text
schedule(note: "Check PR 412: CI status and new review comments", at: "2h")
schedule(note: "Summarize open work", every: "0 9 * * MON", timeZone: "Europe/Berlin")
```

- `at` is a duration ahead, such as `90m`, `2h`, or `3d`, or a time such as `2026-11-17T09:00`.
  It is from 1 minute to 366 days ahead. Words such as "next Tuesday" are refused.
- `every` is a five-field cron expression, or `@hourly`, `@daily`, or `@weekly`. Its occurrences
  are at least an hour apart. It is read in its time zone, across daylight saving changes.
- A time without an offset, and every recurrence, is read in `timeZone`, an IANA name. Without it,
  SuperTag uses the Control Plane's time zone: the `time-zone` in `supertag.yaml` or
  `SUPERTAG_TIME_ZONE`, else the machine's, else UTC.
  The tool's description names it and the time the turn started.
- A Schedule the tool creates takes effect when its turn succeeds. A turn that fails, is cancelled,
  or loses its lease creates none, so a retried turn never schedules twice.
- The tool's result names the Schedule and lists the Tag's other Schedules in the Session, and the
  turn's portfolio lists them too. Call `cancel_schedule` to drop a duplicate.
- A Schedule in a conversation fires in the conversation's latest Session, where the next message
  would go. That Session may lack the earlier context, so the note should say what to do and why.
- A Schedule in a surface thread replies in that thread.

When a Schedule is due, the Control Plane queues an ordinary Run for the Tag. It never starts a
run itself: the Session runs one turn at a time, in order, and the Tag's current Permission Sets
apply. The turn's prompt says why the Tag was woken; the conversation shows only the Tag's reply,
with a "Scheduled" caption, and nothing while the turn runs: no message, no typing indicator, and
no work in the conversation list. A turn woken in your conversation answers you, so a message you
send while it runs joins it, and from then on it shows as it works. Messages already waiting before
the wake-up are answered ahead of it, in a turn of their own. When the check finds nothing that
needs attention, the Tag calls `stay_quiet` and nothing is posted; see
[Quiet results](#quiet-results). The prompt also says how the Schedule's last ten fires landed,
such as "Of this Schedule's last 4 fires: 2 posted (2 read, 1 answered); 2 stayed quiet.", so the
Tag can calibrate when to speak.

| Situation | What happens |
| --- | --- |
| The Control Plane was down past a one-off | It fires once, late, and says when it was due |
| A recurrence missed several occurrences | It fires once, counts the rest as missed, and continues at the next future occurrence |
| The previous wake-up is still queued | The occurrence counts as missed; no second turn queues |
| The Schedule is in a Project's Session | Its turns count against the Project's budget. A paused or limited Project keeps them queued |
| The Project closes, or the Tag is retired | Its Schedules are cancelled |

An active Schedule is a wait: a Project whose owner scheduled a check is not idle. A woken turn
resets the [idle rule](#the-idle-rule), as a person's message does.

Limits: a Tag holds at most 25 Schedules that have not finished, and one turn creates at most 3.
A turn gets the tools only when its Tag holds the `schedule:create` runtime action; see
[the IAM reference](iam.md#current-action-vocabulary).

Operators manage Schedules with `supertag schedule create`, `pause`, `resume`, and `backfill`,
and `get`, `describe`, and `delete schedule`, or declare recurring ones in
[manifests](resource-model.md#declared-schedules); see
[Ask a Tag to follow up](../guides/talk-to-a-tag.md#ask-a-tag-to-follow-up). An operator's
Schedule fires in the operator's conversation with the Tag, or, with `--project ID` or a
manifest's `spec.project`, in an open Project's conversation, as one the Project's own turn
creates does. A client sees and
changes the Schedules of its own conversations. `backfill ID --from TIME` queues one turn for
each occurrence since `TIME` that queued none, at most 24; a replayed occurrence is never
replayed again. The Watch reports each Schedule change as `WATCH_KIND_SCHEDULE`.

### Memory

A Tag's memory is what it keeps of what it cannot look up again: a person's preferences,
corrections, decisions and their reasons, and pointers to where things live. It is the memory its
harness, the coding agent that runs its turns, keeps itself. Claude Code's auto-memory, for example, is a folder
of Markdown files with a `MEMORY.md` index, which Claude Code reads at the start of each turn and
updates with its file tools. OpenCode and Cursor keep no memory of their own, so the Worker Host
keeps a folder in the same format for them. The Tag's Sessions stay the record; memory is a
convenience on top of them. The Tag's own instructions still rule.

Every turn, a Work Session's own turns included, on every harness, starts with one short paragraph
on how its memory works: where it is, who sees it, whether this turn's changes are the Tag's own,
and the daily review. It states facts and grants nothing. A turn whose harness keeps no memory
hears that it keeps none.

- **Who sees it.** A Tag keeps one store for its shared turns and one for each person's
  conversations, so one person's conversation never feeds another's. A turn in a surface thread,
  an operator's Project, the inbox, or the shared store's review uses the shared store; a
  person's conversation, a Session they started, and their store's review use theirs. This is the
  rule that decides which [Sessions a turn sees](#recalling-other-sessions).
- **Whose changes count.** What a root turn or the daily review keeps in its memory is the Tag's
  own. A Work Session's own turn reads the Tag's memory as it was and can't change it: what it
  writes or changes there is kept beside the store as a proposal, with the turn that wrote it, for
  that store's review to merge or drop. A turn a GitHub or Linear event started gets no memory at all: an
  issue or pull request may hold text someone outside wrote. Otherwise, asking the Tag for work
  and teaching it are the same trust. Anyone on a surface location's `allowed-users` may do both;
  the Gateway drops everyone else's messages before the Control Plane sees them.
- **Which harnesses.** Claude Code and Codex keep their own memory under SuperTag, and OpenCode
  and Cursor keep the folder the Worker Host keeps for them; OpenAI Agents and custom adapters keep
  none yet. Only the Tag's turns on the same harness share it: a Work Session on another harness
  doesn't see it, and a Tag that changes harness starts with that harness's memory, not the
  old one's. What a Project's Sessions share on any harness is its
  [context](#project-context).

### The daily review

Each of a Tag's memory stores is reviewed on its own: the shared store from the Tag's shared work,
and each person's store from that person's own Sessions. Once a day, after at least ten finished
turns of a store since its last review (turns whose changes are the Tag's own; a Work Session's own
turns don't count), the Tag gets a review turn for that store in a reserved Session: `memory:TAG`
for the shared store, and `memory:TAG:SCOPE` for a person's, where `SCOPE` is the name the Worker
Host gives that person's store. A person's review Session is that person's, like their
conversation: only they see it, and no other turn reads it. A store never reviewed waits a day
from its first counted turn. A review of a store is never queued while another review of the same
store is still queued or running.

The review turn lists the Sessions of its store with work since its last review: the shared review
lists only shared Sessions, and a person's review only that person's own, never another person's
or the shared ones, and it can read no others. The Tag rereads them with `read_session` and
`read_turn`. Its prompt tells it to read a turn's trace with `read_trace`, or search the traces
with `search_traces`, where a turn went wrong, was corrected, or took many steps, since a turn's
result often leaves out how the Tag got there. It keeps that store current with its harness's tools: it corrects what the Sessions
contradict, merges duplicates, rewrites time-relative facts with their dates, and drops what the
repository or the Sessions already record. Its Worker Host adds the proposals waiting in that store
to the review's request, oldest first, up to 32 KiB of them, as state rather than instructions;
the review writes what is right into its memory in its own words, and the proposals it was shown go
once it finishes. A proposal no review takes goes after 14 days. For a Codex Tag, each store's
review is also where Codex folds that store's notes into the summary its later turns load (see
[Memory on each harness](#memory-on-each-harness)), so a person's notes load at the start of
their turns once their store has been reviewed.

The review has only the Session reads and `stay_quiet`: it cannot message anyone, start work, or
schedule. It runs read-only in the Tag's Workspace: of the Tag's actions it keeps only
`files:read`, so it cannot change files or run commands, whatever the Tag may do in other turns;
its harness's memory folder stays writable. It ends with `stay_quiet`, so it posts nothing and
raises nothing unread. `supertag describe tag` shows when the Tag last queued a review of any of
its stores (`memory_reviewed_at_ms`).

A Tag with `memory: false` (`supertag tag put TAG --memory false`, or `spec.memory` in a Tag
manifest) keeps no memory and never reviews.

### Portable Tag memory

To carry Markdown notes between Codex and Claude Code, start each participating Worklet
with `SUPERTAG_PORTABLE_MEMORY_ROOT` set to the same shared directory. For two local
Worker Hosts running as the same user, set this in both launch environments:

```sh
export SUPERTAG_PORTABLE_MEMORY_ROOT="$HOME/.local/share/supertag-team/portable"
mkdir -p -m 700 "$SUPERTAG_PORTABLE_MEMORY_ROOT"
```

Use a dedicated directory per Control Plane, outside all checkouts and native memory
directories. It must be absolute, owned by the Worker user and private to that user.
Only share it among mutually trusted hosts. The filesystem must support shared file
locks and atomic renames. Separate local disks with the same path do not share data.

A turn with a memory grant, a local Workspace, Workspace copy support and `files:read`
gets a private copy. Its instructions point to `MEMORY.md`. Ask the Tag to save durable
decisions there. A successful harness turn can publish changes only with `files:write`
and a trusted memory grant. Work Sessions can read the notes. Their edits are discarded.
Concurrent updates use the native store's file merge rules. Keep the folder to 64 UTF-8
Markdown files and 128 KiB total. Avoid secrets. The notes grant no permissions.

The key is the Tag and its audience. When a Role supplies the harness, change that
Role and start a fresh Session with the same Tag and audience to use the notes on
another harness. Directly pinned Tags and existing Sessions retain their harness.
No native files are imported, exported or rewritten by this feature. Native memory
inspection lists only the harness's own stores. After a memory reset, each portable
scope clears on its next access with the new generation. A missing or inaccessible
root leaves native memory available. Without the environment variable the feature is off.

### Where memory lives

- **On the Worker Host.** On the Worker Host that ran the turn, in its artifact storage
  (`--artifact-directory`, by default `artifacts` in its state directory), which every
  [Worker](glossary.md#worker) of the host shares, at
  `tags/<SHA-256 of TAG>/native-memory/HARNESS/SCOPE/current`, beside the Tag's Session
  checkpoints. Proposals wait beside it in `proposals.json`. The Control Plane never holds the
  files, only a record of what each host holds: the revision, file count, size, and a digest.
- **Parallel turns.** Each turn works on its own copy. When the harness stops, the host merges the
  copy back file by file: a file only one turn changed takes that change; a file two turns changed
  keeps the later one and saves the earlier as `NAME.conflict-ATTEMPT.md` beside it; the
  `MEMORY.md` index keeps both turns' lines.
- **Limits.** A store holds at most 1,000 files and 4 MiB, and a file at most 256 KiB. A turn's
  changes that would pass a limit, or that add a link or special file, are not kept. A store keeps
  at most 100 proposals, newest first.
- **Another host.** Each Worker Host's Worklet keeps its own copy. A Tag whose next turn runs on
  another host starts from that host's copy, or from none, and a host that is removed takes its
  copy with it.
- **On a Volume.** A Tag that names a Volume (`supertag tag put TAG --volume NAME`) keeps its
  memory there instead, so every Worker Host that maps the Volume uses the same memory. The Volume
  holds the files and a manifest of them as objects that never change, at
  `tags/<SHA-256 of TAG>/native-memory/HARNESS/SCOPE/objects/`; the Control Plane keeps only which
  manifest is current. When two turns end at once, the second merges onto what the first kept, as
  on one host. Objects the store no longer names, and all of them after
  `supertag delete memory --tag`, are deleted from the Volume like other Volume garbage; so are
  objects a turn wrote but never kept, once that turn has ended and an hour has passed since it
  wrote them. A Work Session's changes to memory on a Volume are kept as the Tag's own for now.

### Memory on each harness

Each harness keeps its [memory](#memory) this way:

- **Claude Code** keeps its auto-memory folder. A read-only turn may still write to its memory
  folder, and nowhere else. The folder belongs to the store, not to the checkout, so a turn in
  another checkout path, or on another host, finds the same memory. In a remote Workspace (a local-vm
  container, or a Modal or your own provider's sandbox) the folder stays on the Worker Host, where Claude Code runs:
  Claude Code keeps its memories there with its own file tools, confined to the folder, while
  every tool that touches the Workspace runs in the sandbox, which never reaches the folder.
- **Codex** keeps its memory folder: notes it saves with its memory tools, and the summary it
  reads at the start of each turn. Each turn is told to search its memory before answering
  anything that may depend on earlier work, and to add a note when it learns something lasting,
  whatever Codex's own rule to add to memory only when someone asks. Codex's own consolidation,
  which folds the notes into that summary with extra model calls, runs only in the daily review
  turn of the notes' store, shared or one person's. It consolidates what changed since its last consolidation, so the store keeps the
  folder as Codex last consolidated it (`.supertag-consolidated`), and the review starts Codex
  from that baseline; Codex's git repository inside the folder is not kept. Codex starts its
  consolidation agent at every turn, so in other turns SuperTag names a model that doesn't exist
  for it: the agent fails at its first request and spends nothing. The review turn waits up to 3
  minutes after it finishes for Codex to complete it, so later turns read the notes in the
  summary without searching. Codex doesn't report the consolidation's tokens, so a Codex review
  turn is reported unpriced, with only its own tokens counted. Codex doesn't run in remote
  Workspaces.
- **OpenCode and Cursor** keep no memory of their own, so the Worker Host keeps a folder for each
  in Claude Code's format: a `MEMORY.md` index and one Markdown file per memory, whose frontmatter
  gives its `name`, `description`, and `type` (`user`, `feedback`, `project`, or `reference`).
  Each turn is told where the folder is, with the first 200 lines or 25 KB of `MEMORY.md` as the
  turn started; it reads any other file there when it needs it, and keeps the folder with its file
  tools. Those tools may always read and write the folder, even in a read-only turn such as the
  daily review, and reach nothing more than the Run's actions allow: OpenCode's permissions add
  only the folder (as an outside directory it may read and edit), and Cursor's file tools,
  SuperTag's own, add it as one more root. A folder whose access the adapter can't confine, such as
  one that isn't private to the Worker Host's user, overlaps the Workspace, or has a wildcard
  character in its path, stops the turn before the harness starts. The folder merges back,
  conflicts and all, as Claude Code's does. A turn in a remote Workspace gets no memory folder:
  OpenCode's and Cursor's file tools run in the sandbox there, which never reaches it.

`supertag describe tag` lists the copies Worker Hosts hold (`native_memory`), and
`supertag delete memory --tag TAG` drops all of them: the Worker Hosts on this machine delete
theirs at once, and every other host deletes its copies before it next runs one of the Tag's
Runs.

### Reading and deleting memory

A Tag's [memory](#memory) is read on the machine whose Worker Host keeps it. The Worker Host keeps
one record for each memory beside each store, read from the harness's own files with no model
call, and rebuilds the records from the files whenever they are missing or older. In Claude Code's
folder, and the folder OpenCode and Cursor keep, each Markdown file but `MEMORY.md` is a memory,
with the title, description, and type its frontmatter names, and so is each line of `MEMORY.md`
that links no file. In Codex's folder, each
note it saved (`extensions/ad_hoc/notes/`) is a memory, and so is each bullet or paragraph of its
summary (`memory_summary.md`). Codex's task groups (`MEMORY.md`), rollout summaries, and skills
are its own working files and are not listed. Each proposal is listed beside the store's own
memories. Each record has:

| Field | What it says |
| --- | --- |
| `memory_id` | `hmem_` and 24 hex digits, from its Tag, audience, harness, and place in the files. |
| `text`, `title`, `hook` | Up to 2 KB of the memory (`truncated` when its file holds more), its title, and its one-line description, when it has one. |
| `kind` | `preference`, `feedback`, `fact`, `reference`, or `procedure`, from Claude Code's memory type or the heading in Codex's summary. |
| `shared`, `audience`, `scope` | Its store's audience: shared, or one person's conversations. |
| `trust` | `trusted` when the turn that last changed it may change the Tag's memory; `proposed-only` when that turn could only propose, such as a Work Session's own turn; unset when no recorded turn did. |
| `status` | `owned`: the Tag's own memory. `proposed`: a change waiting for its store's daily review. |
| `source` | The Worker Host, the file, the memory's place in it (`native_id`), and the store's revision. |
| `source_run_id`, `source_session_id` | The turn that last changed it, when known. |
| `content_hash` | The SHA-256 of its whole text. |

The memory never passes through the Control Plane. Each Worker Host that `supertag up` runs
serves its records to programs of the same user on the same machine, over a socket readable only
by that user: `memory.sock` in its state directory, or, when that path is too long for a socket
address (104 bytes on macOS), a short name hashed from the state directory in `/tmp/supertag-UID`,
a directory only that user may use. The Worker Host records which, or why its socket could not
listen, in `memory-endpoint.json` in its state directory. `supertag get memories` lists them, and
`--tag TAG` one Tag's. `supertag describe memory ID` and `supertag get memory ID` read one, and
`supertag delete memory ID` deletes it: the host removes it from the harness's files (a file, and
its line in `MEMORY.md`, or one bullet of Codex's summary) as the store's next
revision, so a turn that started earlier keeps it only if that turn changed it. Deleting a
proposal drops it before any review sees it. The desktop app shows a Tag's memory in the Tag's
details panel, opened from the Tag's name above the conversation, and the terminal app in its
Memory panel, both with delete. They read it through the CLI too, so only the local Gateway's
connection shows it. With no Worker Host running on this machine, or a command that reaches a
shared Gateway, nothing is listed and the output says why (`unavailable`); so it does when a
Worker Host runs here but its memory socket could not listen, naming the reason, which
`supertag status` shows under Worker Hosts too; when the Control Plane
records part of the Tag's memory on a Worker Host elsewhere, `kept_on` names it. Memory on a
Volume isn't listed yet. People never write memory directly: they tell the Tag ("remember that I
prefer squash merges", "forget that").

### Seeing how memory is used

Each Worker Host counts how each store is used, beside the store (`stats.json`), as numbers only:
the counters never hold memory text. `supertag metrics` adds them for every Tag on the Worker Hosts
on this machine (`memory` in `--output json`), and `supertag describe tag TAG` adds the Tag's own
(`memory_use`). For each store, by Tag, harness, and audience, they say:

| Counter | What it counts |
| --- | --- |
| `memories`, `proposals_waiting` | What the store holds now, and the proposals waiting beside it. |
| `loaded` | How much of its index the harness would load into the next turn: the first 200 lines or 25 KB of `MEMORY.md`, or for Codex `memory_summary.md`, cut to about 10 KB (2,500 tokens); `truncated` when the index goes past that. |
| `turns`, `review_turns`, `proposing_turns` | Turns granted the store, the daily reviews among them, and the turns that could only propose, such as a Work Session's own. |
| `turns_loaded`, `loaded_bytes`, `loaded_lines`, `truncated_turns` | Turns that started with memory to load, how much they loaded in all, and those whose index was cut short. |
| `recalls`, `memory_edits` | The turn's activity lines that read or edit a file in the memory folder, as the harness reports its tool calls. Codex reads its memory in its own home, so its lines that name a `memories` folder count. |
| `written`, `updated`, `deleted` | Memories other turns added, changed, and removed, by what the harness's reader finds before and after the turn. |
| `review_written`, `review_updated`, `review_deleted` | The same for the daily reviews. |
| `proposals_created`, `proposals_reviewed`, `proposals_merged`, `proposals_dropped`, `proposals_expired`, `proposals_deleted` | Proposals kept; shown to a turn that finished merging them; of those, the ones the store then holds in the same file or with the same text, and the rest; those that waited past 14 days; and those a person deleted. |
| `seeds_delivered` | Notes the Tag kept before its harness's memory, written into the store. |
| `deleted_by_people`, `resets`, `conflicts` | Memories deleted with `supertag delete memory`, resets of the store, and conflict files merge-backs kept. |
| `oldest_updated_at` | When the least recently changed memory last changed. |

### Project context

A Project's context is a folder of plain files that every Session of the
[Project](#projects) reads: notes, plans, decisions, and handoffs. It belongs to the Project, not
to a harness. [Native memory](#memory) stays with each harness. [Portable Tag memory](#portable-tag-memory) follows one Tag and audience across Projects. Project context is shared by the Project's Sessions.

It is not a memory system. Nothing reviews, summarizes, or indexes it: it holds what the
Project's conversation writes there, in Markdown or any plain text, with one index,
`CONTEXT.md`, that says what the other files are.

Every turn of a Project, on every harness, starts with one short paragraph about the context:
where this turn's copy is, that it belongs to the Project and survives a change of harness,
whether this turn may change it, and to read `CONTEXT.md` first. The paragraph states facts and
grants nothing. Only the folder's path reaches the turn; it reads the files it needs with its
file tools, so the context never fills a prompt.

| Turn | The Project's context |
| --- | --- |
| A turn of the Project's conversation, a work Session's report there too | Reads it, and what it changes is kept |
| A work Session's own turn | Reads it. It reports to the conversation, which records what matters |
| A turn a GitHub or Linear event, or an event posted to a Trigger, started | Reads it: an issue, a pull request, or an event may hold text someone outside wrote |
| A turn outside any Project | Gets no context and no paragraph |

- **Where it lives.** On one [Worker Host](glossary.md#worker-host), in its artifact storage
  (`--artifact-directory`, by default `artifacts` in its state directory), at
  `projects/PROJECT/context/current`. The Control Plane never holds or relays the files. It
  records only which Worker Host holds them: `context_host_id` in `supertag get project ID`.
- **How a turn reads it.** Each turn gets its own copy, and its Run names that copy as one more
  [Workspace copy](resource-model.md#workspace-volume-copies) beside the checkout: read-write
  for a turn that may change the context, read-only for any other. So Codex, Claude Code,
  OpenCode, and Cursor each read it with their own file tools, under the rules they already
  apply to Workspace copies, and no harness's memory is involved. Reading needs `files:read`,
  and changing it needs `files:write`.
- **How read-only holds.** When the harness stops, the Worker Host keeps what a conversation
  turn left in its copy and deletes every other turn's copy. A harness's file tools refuse to
  write a read-only copy. A command that writes there anyway changes only a copy that is about
  to be deleted, on every harness, sandboxed or not.
- **Limits.** A context holds at most 200 files and 2 MiB, and a file at most 256 KiB. A turn
  whose changes would pass a limit, or that add a link or special file, keeps none of them: the
  context stays as it was before the turn. The paragraph tells each turn that may change it.
- **Two turns at once.** A conversation runs one turn at a time. If two copies are ever kept at
  once, they merge file by file as [memory does](#where-memory-lives): a file both changed keeps
  the later one, with the earlier beside it as `NAME.conflict-ATTEMPT.md`.
- **One host.** The first Worker Host that runs a turn of the Project's conversation holds the
  context from then on. SuperTag does not copy it between hosts. A turn of the Project on
  another Worker Host is told that the context is kept on that host and is not on its machine,
  so it never mistakes a missing folder for an empty one. Bind the owner Tag to one Worker Host
  to keep a Project's turns with its context.
- **When a turn cannot reach it.** The paragraph says why, and that the context is not empty
  for that: the turn's tools run in a remote Workspace sandbox, which never reaches the host's
  files; the turn has no Workspace, so no file tools; its harness reads only its Workspace
  (OpenAI Agents, or a custom adapter that does not declare `workspace-mounts`); or its Tag
  lacks `files:read`. A work Session that starts before the conversation has written anything
  is told that the host holds no context yet.
- **Closing the Project.** A completed or cancelled Project keeps its context on its host, for
  whoever reads the work afterwards.

Read a Project's context on the machine whose Worker Host holds it:

```sh
supertag project context handbook
supertag project context handbook notes/style.md
```

The first lists the files, `CONTEXT.md` first, with their sizes and the Worker Host
(`host_id`). The second adds one file's `text`. The files are read from the Worker Hosts that
`supertag up` runs here, over the same private socket as
[memory](#reading-and-deleting-memory), and never pass through the Control Plane. When the
context is on a Worker Host elsewhere, or no Worker Host runs here, nothing is listed:
`unavailable` says why, and `kept_on` names the host that holds it. People do not edit the
files directly: they tell the Project's conversation what to record.

### Quiet results

A Tag speaks when it has something to say. A recurring check that finds nothing, such as "check
CI every morning" on a green morning, ends with `stay_quiet` instead of a reply:

```text
stay_quiet(note: "CI is green on main; nothing changed since yesterday.")
```

- **Who may.** Only a turn no person is waiting on: a Schedule's wake-up, a Project's notice or
  idle wake, a memory review, or an inbox turn. A person's message is always answered: a turn a
  person's message started or joined, an approval's continuation, and a work Session's turns never
  get the tool, and the Control Plane ignores a quiet finish from them.
- **When.** Only when nothing changed since what the Tag last reported. A small change, or a
  problem it reported that is now resolved, is still reported; a problem the person already knows
  about and someone is handling, with nothing new, is not, and neither is movement within a stated
  normal range or a blip that recovered before the Tag reported it.
- **What it does.** The turn succeeds and nothing is posted to its thread or conversation. The
  conversation leaves it out, and it raises nothing unread. A reported Project status or a wait
  for approvals still posts.
- **What stays.** The Run, its events, and its result, which is the note. `supertag describe run` shows `quiet: true`, and the Schedule still names it as its
  latest turn.

**How a Tag's messages land.** The Control Plane counts a Tag's unprompted turns that had someone
to reach, a Schedule's wake-up or a Project's notice in a conversation or thread: each posted
reply, whether a person read it in their conversation or answered it in the same Session within a
day, and each check that stayed quiet. Collaboration surfaces have no read receipts, so there
only answers count.
`supertag describe tag` shows the last 30 days under `attention`:

```json
"attention": {"window_days": 30, "posted": 12, "read": 9, "answered": 4, "quiet": 20}
```

The desktop app shows the same counts under **Activity** in the Tag's details.

Nothing throttles a Tag on these numbers yet.

**Pacing.** At most one unprompted message reaches a person's conversation or a surface thread in
30 minutes. A later one is held: it posts nothing, stays out of the conversation, and counts as
nothing unread. When the 30 minutes end, the held messages go out together. In a conversation each
appears as the newest message. In a surface thread they post as one reply: the newest in full,
under a list of the earlier ones' first lines ("2 earlier updates from lead:"). A message from the
person releases them at once, before the Tag answers. In a conversation only a Schedule's turn is
held, since the desktop app shows any other unprompted turn while it runs. A
reported Project status or a wait for approvals is never held.

### Identity and preconditions

- Coordination calls are authenticated by a credential scoped to the active Attempt. The
  Control Plane derives the acting Tag from that Attempt and never accepts a caller-supplied
  identity.
- A Run cannot use that credential after its lease ends. A **lease** is the Control Plane's
  time-limited claim that one Attempt is running.
- `to` on `send_message` and `post` takes a Tag's name or its ID. An
  active Tag's ID matches first; otherwise SuperTag uses the active Tag with that name. Active Tag
  names are unique.

## Mailbox

A Tag's Mailbox is its own inbox. Messages other Tags send it arrive there, and every message
waiting when a turn starts is handled together in that one turn.

- A message carries plain text, 1 to 8,000 characters. An optional `review` links a
  commit review request or verdict to a Project.
- A message has no type or priority. A message wakes its recipient; a Workstream post wakes
  nobody.
- `send_message {to, text, replyTo?}` is allowed from a Tag's conversations with people and its own
  inbox turns. A Project's conversation cannot send: it asks its own Tag with `ask_tag`. A work
  Session cannot send: its result reaches the Session that started it. A
  [conflict warning](#conflict-warnings) changes none of this: it gives `message_session`, which
  reaches one Session, and never `send_message`.
- An inbox turn answers its Tag's Project with `send_message {project, text}`; see
  [Asking the Tag](#asking-the-tag).
- A Tag may message another when they share a Team, or when the recipient accepts messages from
  it. A grant is exactly that: "this recipient accepts messages from this sender". Operators set
  one with `supertag mailbox-grant allow SENDER RECIPIENT` and remove it with
  `supertag mailbox-grant revoke SENDER RECIPIENT`; a Tag manifest's `acceptsMessagesFrom`
  declares the same thing. `supertag get mailbox-grant --tag TAG` lists them. Without either,
  the call returns 403 and names the reason.
- A message to a Tag that is retired, or to the sender itself, is refused.

### Delivery and batching

Sending stores the message and wakes the recipient: it records one pending wake per recipient
and conversation, which later messages join. A wake is due 3 seconds after its first message.
Once a wake is due, the Control Plane's sweep, at most
a second later, starts one inbox turn for the recipient unless one is already waiting to start.
Three messages that arrive together become one turn, not three.

The turn takes the recipient's due wakes when it starts, oldest first. From each woken
conversation it takes every message to the Tag since the last turn's, and after them the direct
messages the [backlog](#wake-limits) held back. One turn takes the messages of every Tag that
wrote, at most 16 messages; the rest become the next turn. The turn's prompt opens with a
count such as `3 unread messages, 2 address you.`, then the [Workstream digest](#workstream) of
each of the Tag's Teams, then the messages, each marked with its sender. A question
from one of the Tag's own Projects appears as a `<project-message project="ID">` entry. The count
includes the unread posts and the posts that address the Tag. A message counts as seen once a
turn takes it; Tags send no read receipts.

A message that arrives between the claim and the binding is not lost: the turn takes it if its
wake is due, and otherwise the next turn does. An inbox turn that SuperTag runs again after a lost
Worker shows the same messages; mail that arrived meanwhile waits for the next turn. An inbox turn
that binds nothing settles completed without dispatch.

An inbox turn runs in the Tag's own inbox Session under the Tag's own Roles. It carries no Project and draws on no pool. SuperTag records
its final reply in the Session. Answering a sender takes another `send_message`.

### Replies

A reply returns to the Session that asked. A message a Tag sends from a Session other than its
inbox, such as its conversation with a person or a surface thread, waits for one reply. The
recipient replies with `send_message {to, text, replyTo}`, where `replyTo` is the message's ID
as its inbox turn showed it and `to` is the Tag that sent it.

- The reply is stored as a direct message and starts one turn in the asking Session at once,
  with no debounce and no inbox wake. The turn runs under the policy SuperTag accepted for the
  Run that asked, for the same requester and audience, so a private conversation stays private.
  It waits behind a turn already running in that Session.
- The turn shows the reply as another Tag's text, not a person's. Nobody is waiting on it, so it
  gets `stay_quiet`.
- The reply continues its chain: it carries one more hop than the messages its sender's turn
  handled, and what the new turn sends carries one more again. It counts against the
  [wake limits](#wake-limits) as the inbox wake it replaces would, and always counts, since it
  always starts a turn.
- Each message gets one reply this way. A later reply to it, a reply to a message sent from an
  inbox turn, a reply sent to another Tag than the message's sender, and a reply over a wake
  limit are ordinary messages to the inbox; over a limit the message stays open for a later
  reply.
- `replyTo` naming a message the caller did not receive directly is refused with 400, whether
  or not the message exists. A commit review request or verdict takes no `replyTo`, and neither
  does an answer to a Project.
- A Worker Host from a release before `replyTo` sends none, and its replies go to the inbox.

### Limits

- At most **3** messages per Run, `send_message` and `message_session` together. A fourth
  returns 429.
- A chain of messages may pass through at most **4** inbox turns. A message sent from an inbox turn
  carries one more hop than the messages that turn handled; above the limit the call returns 409
  and tells the Tag to answer in its reply instead.

### Wake limits

A Tag's message counts against these limits only when its wake would start an inbox turn: when
the recipient has no wake waiting already. Messages from people never count.

| Limit | Default | Counted per |
| --- | --- | --- |
| Mutual wakes | 3 | Pair of Tags and originating Run, both directions |
| Wakes of a Tag by other Tags | 20 | Woken Tag and clock hour |
| Wakes by a Project's Tags | 60 | The sender's Project and clock hour |

The originating Run is the sending Run, or for an inbox turn and its approval continuations,
the Run that started the chain it continues. A Team overrides the limits with
`spec.wakeLimits` (`mutualPerRun`, `perTagPerHour`, `perProjectPerHour`, each 0 to 1,000;
0 allows no wake). A message uses the limits of its sender's Workstream Team; otherwise the
defaults apply.

Over a limit, the message is stored and never dropped:

- The message gets a deferred wake, due when the hour ends. For the
  mutual limit it is due an hour later, or sooner when the originating Run ends: the transaction
  that ends that Run releases it. A wake deferred after the originating Run ended waits the
  hour. Its turn says why it waited.
- The response's `wake_deferred` tells the sender why. It is empty when the message woke its
  recipient or joined a waiting turn.
- The operator Inbox shows one `wake-limit` item (`INBOX_ITEM_KIND_WAKE_LIMIT`) per tripped
  limit and window for 24 hours, with how many messages waited and the Tags the first one went
  between. A client sees only the items of Projects it created.
- The trip also sends one [operator notification](../guides/notifications.md) through the
  configured destinations, naming the Tags, the limit, and what it holds. Later messages the same
  trip holds send no more.

A Tag with 64 wakes waiting gets no new wake: a message in a conversation that has no wake
waiting is held for the Tag's next turn, and the sender is told the Tag is behind. Messages held
for the next turn count toward neither the 64 nor the wake limits.

### Commit reviews

- A Project's conversation asks its own Tag for a review with `ask_tag`, naming the commit.
  The inbox turn sends `send_message {to, text, review: {commit}}` to the reviewer. The full Git
  hash must match a current verified delivery by a work Session of one of the Tag's open
  Projects.
- The requested reviewer sends `send_message {to, text, review: {requestId, verdict}}` from a
  root Session. `to` is the requester. The request fixes the Project and commit, and
  `verdict` is `approved` or `changes_requested`. The Control Plane records one verdict per
  request and accepts a repeat of the same verdict and text. The tool returns `recorded`.
- `read_review_patch` reads the patch on the reviewer's Worker Host, never through the Control
  Plane. The host reads it from its own storage when it holds the delivery. Otherwise it fetches
  the delivery's Session branch from a remote Workspace's git remote with a read-only credential
  for that one operation, rebuilds the patch, and checks its length and SHA-256 against the
  delivery. A local Workspace's patch is readable only on the Worker Host that holds it, and a
  Session branch that hasn't been pushed yet fails `Unavailable`.
- The Project overview lists requests and verdicts, and a working Project receives the
  verdict as a conversation turn. The verdict neither approves a Project nor grants actions.

### Status and history

A message's status is the status of the inbox turn that took it: `pending` until a turn takes
it, then `handled` when that Run completed, or `failed` when it failed or was cancelled. The
Mailbox also lists the Workstream posts that address the Tag. Such a post is `pending` until a
digest shows it to the Tag, then `handled`, and no turn holds it. A post addressed to several Tags
has one status per addressee.

`supertag get message --mailbox TAG [--limit N]` lists the messages a Tag sent and received,
newest first, with a cursor for older pages. The Tag reads its own Mailbox with `read_mailbox`.
Neither read moves the Tag's read position.

`supertag watch message` streams a `WATCH_KIND_MAILBOX_MESSAGE` notice for each direct message
as its send commits: the notice's `id` is the message, its `tag_id` the recipient, and its
`project_id` the sender's Project. A post is a `WATCH_KIND_WORKSTREAM_POST` notice for its
Team instead, even when it addresses Tags. Only operators see either notice, as only they read
Mailboxes and Workstreams. A Tag needs no notice: the send creates its inbox turn once the wake is
due, and a Worker Host holding a claim takes that turn at once.

## Workstream

A Team's Workstream is its shared record of posts. Every member can read it, and every post stays.

- `post {text, to?}` adds one post. A post wakes nobody, so it never counts
  against a [wake limit](#wake-limits). Each Tag named in `to` must be a Team member; it gets one
  more mention and sees the post first in its next digest. To wake another Tag, send a message
  instead.
- The Team is the Tag's [home Team](#the-home-team): its only Team, or the one an operator named among
  several. A Tag in several Teams with no home Team named gets 409 saying so, and so does a Tag
  in none. A Project's conversation has no Workstream.
- A post body holds 1 to 16,384 characters, and `to` names at most 20 Tags.
- Posting the same text to the same Tags again in the same Run stores nothing new and returns
  the earlier post.
- Posts carry information only. A post cannot approve, assign, accept or close anything.
- `read_workstream` returns the newest posts, or the posts after `afterSequence`, oldest first.
  Each post has its sequence in the Team's Workstream, from 1.
- `supertag get workstream-post --team TEAM [--after-sequence N] [--limit N]` reads the same
  record as an operator, and `supertag watch workstream-post` streams a notice for each new post.
- Each member has a read position in the Workstream. Every inbox turn of a member opens with a
  digest of the posts after it, the ones that address the member first, in about 8 KiB, and
  moves it to the latest post. Posts past the budget are counted, with the `afterSequence` to
  read them from. A Tag that joins starts at the latest post. `read_workstream` moves nothing.

## Teams

A Team is a unit of the organization. It has member Tags, member Users, an optional lead, and
an optional parent Team. It scopes the Workstream and messaging of its member Tags' inbox
Sessions and conversations with people. Projects name no Team.

| Field | Flag | Manifest | Rule |
| --- | --- | --- | --- |
| Member Tags | `--member TAG` | `spec.members` | Active Tags, at most 100. A Team may have none |
| Member Users | `--member-user USER` | `spec.memberUsers` | Users who were not removed, at most 100 |
| Lead | `--lead user:NAME` or `--lead tag:ID` | `spec.lead` | A User who was not removed, or one of the member Tags |
| Parent | `--parent TEAM` | `spec.parent` | Another Team. At most three levels: a Team, the Teams under it, and the Teams under those |

- `supertag team create NAME [--member TAG ...] [--member-user USER ...] [--lead LEAD]
  [--parent TEAM]` creates one, and so does a Team manifest; see
  [Declarative resources](../operations/resources.md). The name must be unused.
- `supertag team update NAME [--member TAG ...] [--member-user USER ...] [--lead LEAD]
  [--parent TEAM] [--name TEXT] [--expected-revision N]` replaces the fields it names; see
  [Statuses](#statuses) for the revision check. `--member` and `--member-user` replace the whole
  list, and `none` empties it. `--lead none` removes the lead, and `--parent none` moves the Team
  to the top. `supertag get team` and `supertag get team NAME` read them.
- `supertag delete team NAME` deletes the Team. Its Workstream posts stay in the Mailboxes of the
  Tags they addressed. A Team created again with a deleted Team's ID continues after the deleted Team's last
  revision, so a revision read before the deletion cannot update the new Team.
- Membership lets member Tags message one another without a grant, and gives them the Team's
  Workstream. A member User gains neither: membership lists the User with the Team in
  `supertag get org` and grants nothing else.
- `supertag team halt NAME` halts the Team and `supertag team resume NAME` resumes it;
  `UpdateTeamRequest.halted` does the same in the `Teams` service. A halt reaches
  [down the tree](#halts-and-the-tree): while `Team.halted_at_ms` is set, the member Tags of the
  Team and of every Team under it start no Attempt. A claimed one is released, and a
  running one is cancelled, its Run queued again once its Worker Host confirms it stopped. Their
  queued Runs wait with the placement requirement `team-halted`. Halting pauses each open
  Project those Tags own and records which; resuming unpauses only those, so a Project an
  operator paused separately stays paused. Both are idempotent, raise the revision only when they
  change the Team, and are audited as `team.update`. Deleting a halted Team resumes it first. A
  manifest does not declare a halt.

### The Team tree

A Team sits under at most one parent. SuperTag refuses, with 409 and the reason:

- a parent that would put a Team under itself or under a Team below it;
- a parent that would make the tree deeper than three levels, counting the Teams under the one
  that moves;
- deleting a Team that has Teams under it. Move or delete those first.

The tree grants nothing by itself. A Tag in one Team gets no access to the Team above or below:
it messages only the members of its own Teams, and Tags that granted it a route.

### Halts and the tree

A halt is a limit, and limits flow down the tree. A Tag starts no Attempt while any Team it
is a member of, or any Team above one of those, is halted.

- SuperTag stores a halt once, on the Team an operator halted. Halting or resuming a Team leaves
  `halted_at_ms` unset on the Teams under it. `Operator.GetOrganization` and `supertag get org`
  show the halt: `halted_at_ms` on the halted Team, and `stopped_by` on each Team under it, the
  ID of the nearest halted Team above.
- The `team-halted` placement explanation names the halted Team that stops the Tag. With several,
  it names the first by name.
- SuperTag checks the rule against the tree as it is when a Worker Host asks for the Run. A Tag
  added to a Team under a halted Team, or a Team moved under one, starts no Attempt from
  then on. A Tag removed from the Team, or a Team moved out or deleted, starts work again at once.
- The halt itself acts once, on the Tags under the Team when it is halted: it cancels their
  running Attempts and pauses their open Projects. A Tag that arrives later keeps an
  Attempt that is already running, and its Projects stay open. A Project the halt paused
  stays paused after its Tag leaves, until the halted Team resumes or an operator resumes the
  Project.
- A Team under a halted Team may be halted too, and the two resumed in either order. Resuming
  one leaves a Project paused while the other still stops its Tag; resuming the other
  unpauses it. The same holds for a Tag in two halted Teams.

### The lead

A Team names at most one lead, a point of coordination. A lead gains no authority over the
other members' Sessions, Roles, or Permission Sets, whoever it is.

| Lead | Rule | Effect |
| --- | --- | --- |
| `user:NAME` | A User who was not removed. They need not be a member | The [Sponsor](resource-model.md#sponsors) of each Tag whose home Team this is, or is under this one with no nearer User leading, unless the Tag is personal or names a Sponsor |
| `tag:ID` | One of the Team's member Tags. Removing it from the members is refused until the Team names another lead | None in SuperTag: the Tag coordinates by message and post, as any member does. It decides no approval and is no one's Sponsor |

Removing a User hands the Teams they led to `--transfer-to`, or leaves those Teams with no
lead, and reports them as `led_team_ids`. See [Users](resource-model.md#users).

### The home Team

A Tag may be a member of several Teams. One of them is its home Team:

| The Tag is in | Its home Team |
| --- | --- |
| No Team | None |
| One Team | That Team |
| Several Teams, one named | The named Team |
| Several Teams, none named | None |

`supertag tag put TAG --instructions TEXT --home-team TEAM` names it, by Team ID or name. The Tag must be a member of that
Team. `--home-team none` removes the name. A Tag that leaves the Team it named has no named
home Team afterward. `supertag get tag TAG` prints `home_team`.

The home Team decides four things: the Workstream the Tag posts to and reads with
[`post` and `read_workstream`](#workstream), the Team whose [wake limits](#wake-limits) apply
to the messages it sends, the Team whose lead is its Sponsor, and the Team that
`supertag spend --by team` counts the Tag's spend toward. It changes nothing else. A
Tag still messages the members of every Team it is in, and every inbox turn still opens with a
digest of each of those Teams' Workstreams.
- A Team manifest's `spec.wakeLimits` overrides the [wake limits](#wake-limits). Declared limits
  replace all three; `Team.wake_limits` shows the overrides, and is absent with the defaults.
- No coordination tool creates or changes a Team. Teams are operator configuration.

## Approval requests

An approval request records one ask for a person or a named approver. SuperTag creates one when
a Run is about to perform an action whose permission has `approvalRequired: true`: an MCP tool
call that the Worker's policy proxy forwards, a Mailbox message, or a Workstream post.

Each request stores the Project, Run, Attempt, Session, requesting Tag, the action and
resource, the canonical tool arguments and their `sha256` digest, a short summary, and who may
decide it.
Its status is `pending`, `approved`, `denied` or `expired`. A pending request expires when its
Run finishes, unless the Run ended waiting on it. When the Project is completed or cancelled,
every pending request expires.

### Matching a call to a decision

For each gated call, the Control Plane checks in order:

1. An approved `project`-scope request in the same Project covers the same Tag, action and
   resource, and has not passed `validUntil`. The call runs.
2. An approved `once`-scope request for the same Run, action and arguments digest has not been
   used. The Control Plane marks it consumed, and the call runs. A request from any Run of the
   same Session matches.
3. The latest identical request was denied. The call returns the denial reason, and a denial in
   one Run of a Session holds for its later Runs too. Work the person later allows takes a new
   Session.
4. Otherwise the Control Plane reuses an identical pending request, from the same Run or any Run
   of the same Session, or creates one. The call returns "approval pending" with the request ID.

A pending call does not run and holds no execution capacity.

### A turn waiting on approval

When a gated call is pending, the call is not made, and its tool result names the request and tells
the turn to end with a brief final reply. Then:

1. The Run completes, and its outcome records `approvals`: the IDs of the requests it was told to
   end on, oldest first. That includes a request decided while the Run still ran, as long as no
   call used the decision. A Run with a question or approvals ends waiting.
2. SuperTag posts a notice once per permission, in its own words. A Project's turn posts it to
   the home thread, a work Session's to the Session that started it, and an inbox turn's to the
   operator inbox only.
3. The request stays pending while that Run is completed, lists the request in `approvals` and is
   still its Session's latest Run. Otherwise it expires like any other request.
4. Approving or denying admits the Session's next Run. A decision made while the Run still ran
   does this when the Run completes. The Run's message lists each request's ID and decision,
   with any denial reason, and asks the Tag to retry an approved action with its exact arguments
   or choose another approach for a denied or expired one. It runs under the waiting Run's own authorization and context, with no
   new grants. The approval records it as `continuation_run_id`.
5. The retried call matches the approval, because a `once` approval covers the same action and
   arguments in any Run of that Session. The Control Plane records `consumed_at_ms` on the
   approval.

The Control Plane continues a waiting Session after each decision, and also retries every few
seconds and on start, so a restart does not leave it waiting. It continues each waiting Run once;
a second decision for the same Run admits nothing, because that Run is no longer its Session's
latest.

A work Session does not continue when the Tag's permissions changed while it waited, or when too
little of its budget is left. The conversation then gets a notice in SuperTag's words, and the
Session waits on nothing. After a permission change, start a new work Session.

### Deciding

| Decider | Interface |
| --- | --- |
| Operator | `supertag get inbox-item --kind approval` or `supertag get approval`, then `supertag approval approve ID` or `supertag approval deny ID --reason TEXT` |
| Named approver | A Permission Set's `approvers` names the operators or Users that may decide; see [IAM approval](iam.md#approval). Tags never decide approval requests |
| The Tag's Sponsor | The User accountable for the Tag decides any of its requests with the same commands, from any of their devices; see [Sponsors](resource-model.md#sponsors) |

- An approval chooses `once` (the default) or `project` scope, optionally until `validUntil`.
  A `project` approval covers every matching call in that Project until `validUntil`.
- A denial requires a reason.
- Pending requests are batched into one notice per Project to its notification destination,
  when one is configured. The [operator channel](../operations/control-plane.md#operator-notifications), when
  configured, also receives requests that no Project thread carries.

`supertag get approval ID` shows each step: `requested_at_ms`, the decider in `decided_by` with
`decided_at_ms` and any `reason`, `valid_until_ms`, and `consumed_at_ms`. The operator API mirrors
the CLI with the `Inbox` service's `ListApprovals`, `GetApproval`, and `DecideApproval`; see
[Control Plane API](control-plane-api.md).

## Overlap warnings

Two work Sessions of one Project can edit the same file in separate worktrees. A local Worker
Host compares each running Attempt's worktree with its base on every heartbeat, about every
30 seconds, using git diff and status, including untracked files. Renames count as both paths, and
`.git/` is ignored. It reports at most 500 changed paths per Attempt; more are marked
truncated and are not compared.

When two running Attempts of the same Project change the same path in the same repository,
SuperTag delivers one notice to the Project's conversation naming both Runs, up to 20 shared
paths and the repository, and asks the owner to coordinate them. Each pair of Attempts and
batch of paths is reported once. A remote environment without a readable local worktree is
skipped.

## Conflict warnings

[mascc](supertag-yaml.md#workspaces) is a separate tool that ships with SuperTag and that an
operator can turn on for a local Workspace. It records what each Session reads and changes in the repository, and warns a turn
when another Session's work touches its own. A remote Workspace can opt in too: then each Worker
Host, a machine that runs Runs, exchanges mascc's records with the others through the
Workspace's git remote, and a Session is warned about work on other hosts
([mascc across Worker Hosts](supertag-yaml.md#mascc-across-worker-hosts)). SuperTag passes those warnings to the turn. Claude Code,
Codex, Cursor, and OpenCode all report to mascc and all offer `message_session`. Claude Code,
Codex, and Cursor turns read a warning as they work; an OpenCode turn reads the warnings mascc
holds when it starts, and nothing more until its next turn
([what each harness reports](supertag-yaml.md#workspaces)).

A warning is text in the turn's context, beside the tool call it arrived with. It tells the Tag
what the other Session changed; the Tag decides what to do about it. Most warnings need no
message to anyone: the Tag reads the other change, adjusts its own, and goes on.

mascc marks a warning `conflict` when the two Sessions' changes cannot both stand, such as both
changing the same lines. A conflict warning does one more thing: it lets the warned Session
message the Session it names.

```text
Tag builder, work Session "Rework charge()"        Tag reviewer, work Session "Fix billing"
  edits src/billing.rs
  mascc: conflict with reviewer's "Fix billing"
  message_session {session: "reviewer/work/…",
                   text: "I own charge(); …"}  ──▶  next turn: <session-message from="builder/work/…">
                                               ◀──  message_session {session: "builder/work/…", …}
  next turn: <session-message from="reviewer/work/…">
```

- The Worker reports each conflict warning to the Control Plane, which records the conflict
  between the two Sessions. A warning that names a Session the Control Plane does not know, a
  closed work Session, or the turn's own Session records nothing.
- A Session with no turn running or queued is woken for a conflict, once per warning. The
  machine that maps the Workspace reads the warnings mascc holds for idle Sessions about once a
  minute and reports each conflict that mascc would interrupt the agent with. The Control
  Plane records the conflict the same way and starts one turn in the Session. Its prompt is
  SuperTag's own: where the conflict is, which Session `message_session` reaches, and that the
  turn may end quietly. mascc's own words reach the Tag from mascc, as the turn works. A
  Session with a turn running or queued is not given a second one: that turn hears the
  warning itself. The wake counts against the [wake limits](#wake-limits) of the Session's Tag
  and Project; over a limit it waits for a later pass, and no limit notice is recorded. A
  closed work Session, a Session of a retired Tag, and a Session the Control Plane does not
  know are skipped.
- Across Worker Hosts, a running Session hears of another host's work at its next tool call
  after its own host's exchange, about 90 seconds at most. A warning names the other Session the
  same way on every host, so the conflict, `message_session`, and its limits work as above. An
  idle Session is not woken for work on another host: its next turn hears the warning.
- From then on the warned Session has `message_session {session, text}`. `session` is the other
  Session's Tag ID and Session ID, `TAG_ID/SESSION_ID`, as the warning's last sentence gives it.
  It reaches that Session and no other: any other `session` is refused, and the refusal names
  this rule. It
  works the same from a work Session, a Project's conversation, and any other Session, across
  Tags and between two Sessions of one Tag, whether or not the Tags share a Team.
- The message runs as the recipient Session's next turn, behind a turn already running there. A
  work Session takes it as a turn of its own, under the budget of the Run that started its
  latest turn, and reports that turn to its parent as usual. A Project's conversation takes it
  as a Project turn. A conversation with a person takes it for the same person and audience.
  The turn shows the message as `<session-message from="TAG_ID/SESSION_ID">` with the path and
  what conflicts. Nobody is waiting on it, and its text grants nothing.
- The recipient may answer: delivering the message lets the recipient Session message the
  sender, and only the sender, the same way. Its later turns are told which Sessions
  `message_session` reaches. The tool is for a question, a decision, or a fact the other
  Session needs. Every message costs that Session a turn, so the prompts tell a Session with
  nothing to add to end its turn without a message, and not to acknowledge one.
- A conflict lets its Sessions message each other while both are open and its last warning is
  under a day old. A closed work Session neither sends nor receives; reopening it within the
  day restores the conflict. A message to a closed or cancelled work Session, a closed
  Project, or a Project that is paused or past its deadline is refused with the reason.
- A message counts toward the [3 messages](#limits) a Run may send and continues its chain's
  hops. It counts against the [wake limits](#wake-limits) as an inbox wake would. Over a wake
  limit it is refused with the reason and not stored, since it may reach only the one Session
  and never its Tag's inbox.
- A Tag with an approval rule for `mailbox:send` needs the same approval for `message_session`;
  the approval's resource is the recipient's Tag.
- The message is stored in the two Sessions' own conversation. No inbox turn delivers it, and
  no Mailbox lists it.

mascc adds context and decides nothing. SuperTag reads two things from its answer: the text for
the Tag and the list of warnings. A permission decision, a block, or a stop in mascc's answer is
dropped, so mascc cannot allow or deny a tool call or end a turn. The text loses its control
characters and is cut at 8 KiB. An answer that is malformed, late, or from a failed call passes
nothing.

## Overview fields

`supertag describe project ID` presents one view of a Project; see
[Check a Project's progress](../guides/project-overview.md).
`supertag describe project ID --output json` prints the same view as JSON:

| Field | Holds |
| --- | --- |
| `project` | The Project record, including status, revision, budget and deadline |
| `as_of_ms` | When the Control Plane read the view |
| `pool` | The budget pool: its measure, currency, limit, spend, what is left, any overrun, and the Attempts with unknown or estimated cost |
| `deadline` | The deadline, the time left or since it passed, and the end of its grace period |
| `attention` | Approval, question, review, pause, budget and deadline items needing a person, each with its next commands |
| `sessions` | Each of the Project's Sessions with the Tag running it, its status, its `stage`, who and what it waits on, its `landing`, its `summary`, its latest Run's delivery, and the failure of a failed latest turn |
| `total_sessions` | The number of Sessions, including any the view leaves out |
| `conversation` | The newest turns of the Project's conversation |
| `runs`, `total_runs`, `next_offset` | One page of Runs, the number on all pages, and the offset of the next page |
| `notices` | Limit and coordination notices raised for the Project |
| `pending_approvals` | The number of the Project's approval requests waiting for a decision |

`supertag watch project ID` prints the Project's progress as a timeline until it closes.

### Session stages

Each Session has one `stage`, which says where its work stands. The first that applies wins:

| Stage | The Session |
| --- | --- |
| `PROJECT_SESSION_STAGE_WAITING_ON_PERSON` | Waits on a person: a question a person must answer, which stays open through the Session's later turns, or an approval request its latest turn asked for. `waiting_on` names who: the people the approval names and the Tag's Sponsor, such as `user alice`, or `an operator` |
| `PROJECT_SESSION_STAGE_WORKING` | Has a turn queued or at work, or is a work Session whose question waits on the Project's conversation |
| `PROJECT_SESSION_STAGE_IN_REVIEW` | Delivered a commit that is in a pull request, or whose [commit review](#commit-reviews) no reviewer has decided |
| `PROJECT_SESSION_STAGE_LANDED` | Delivered a commit that was merged into its Workspace's target |
| `PROJECT_SESSION_STAGE_UNSPECIFIED` | None of these: idle, failed, cancelled, or delivered without merging, such as a pushed branch. `status` and `landing` say which |

`summary` is the Session's [summary](#session-summaries), up to 600 characters. For a Session
whose turns wrote none, it is the latest finished turn's result. `read_project` returns the same
`sessions` to a Tag's turn, without failure text.

### Allocation and usage

- `pool` always describes the whole Project, even on a later Run page.
- It sums each Attempt's latest cumulative report exactly once and counts the Attempts
  that reported no cost or no tokens. Missing reports stay unknown, never zero.
- Amounts in different currencies stay separate and are never converted.

### Queue time

Queue age alone does not establish a capacity shortage: the Tag's other running work and Worker
Host availability both delay a claim.

### Waiting turns

A turn queued with nothing running it says why through
`supertag placement explain RUN_ID`: it names each bound Worker Host and why it cannot take the
Run, such as a disconnected host, a missing harness or Workspace, or labels that do not match.

### Access

The overview requires an operator credential. See the [Control Plane API](control-plane-api.md).

## Operator inbox

`supertag get inbox-items` lists the questions and work waiting for an operator, computed from
pending state when you ask. It creates no resource and grants no authority: the operator acts
through the same commands as always. Filter it with `--project ID` or `--kind KIND`, and page
with `--limit` and `--cursor`. It prints JSON with `items`, `next_cursor`, and `truncated_kinds`,
the kinds with more pending items than the page holds. `supertag watch inbox-item` takes the same
`--project` and `--kind` filters and prints each item once as it appears: every item already
waiting first, then new ones. It rereads the inbox every two seconds, and an item that leaves the
inbox and returns prints again.

A Tag with a [Sponsor](resource-model.md#sponsors), the User accountable for it, can ask that
person outside a Project. A personal Tag's owner is its Sponsor, and an operator may name one
for any other Tag. The Tag's inbox Session, or a conversation with someone other than the
Sponsor, may call `ask`. The question appears in the Sponsor's inbox. The Sponsor or an operator
answers with `supertag question answer RUN_ID "answer"`. The question stays open until it is
answered or the Tag's next `ask` in the same Session replaces it; the Session's later turns
don't close it, and each one's context repeats it. A Tag with no Sponsor has no one to ask this way; a Project's
question still goes to its home thread and the operator inbox.

| Kind | Appears when |
| --- | --- |
| `approval` | An approval request waits for a decision |
| `question` | A Project, or a Tag with a Sponsor, called `ask` and waits on the answer |
| `budget` | The Project's budget pool is used up |
| `limit` | A budget warning, budget exhaustion, deadline warning or deadline passage |
| `run-attention` | A Run needs a person: an [uncertain Attempt](scheduling-and-recovery.md#uncertain-attempts) of any Run, a conversation turn included, or for a week, a Run that was interrupted and not [redelivered](scheduling-and-recovery.md#redelivery) |
| `mcp-login` | A queued Run needs an MCP server whose login lapsed on every Worker Host serving it |
| `wake-limit` | A [wake limit](#wake-limits) held a Tag's messages in the last 24 hours |
| `team-halt` | An operator halted a Team; operators only |
| `credential-expiry` | A reusable Auth Key or an Operator Token expires within 7 days; operators only |

- Each item carries `key`, `occurrence`, `kind`, `project_id`, `run_id`, `reason`, and
  `operator_eligible`, which is false for an item only a Tag can act on. A `question` item
  carries the question, an `approval` item the approval's ID, requesting Tag, action, resource
  and summary. A `run-attention` item for an uncertain Attempt carries `uncertain_attempt`:
  its Tag and Session, `blocked_runs` (the Session's later turns that wait), the execution
  report's `cleanup` and `complete`, and `auto_resolve_at_ms` when SuperTag will record it as
  failed on its own, else `held_reason`, why a person must decide. A client sees these items for
  its own Runs only.
- To answer a `question` item, use `supertag question answer RUN_ID TEXT`; pass `-` as the text to read the answer from standard
  input, which keeps it out of the process list. Decide an approval with
  `supertag approval approve APPROVAL_ID` or `supertag approval deny APPROVAL_ID --reason TEXT`.
- Item identity for notification is the item's `occurrence`: its `key`, plus the Attempt
  when the item cites a Run. The same decision after another Attempt is a new occurrence.
- `notification.status` says whether the operator heard about the item: `not configured`,
  `pending`, `delivered`, `failed` or `unavailable`.
- A `limit` item appears once per warning or passage and disappears when the operator raises the
  budget or moves the deadline, or when the Project finishes.
- An `mcp-login` item names the server; log the Worker Host in with `supertag mcp login SERVER`.
  See [MCP OAuth login](../surfaces/worker-tools.md#write-the-hosts-catalog).
- A `team-halt` item has the key `team_halt:TEAM_ID` and names the command that resumes the Team,
  `supertag team resume TEAM_ID`. Only the halted Team is listed, not the Teams under it that the
  halt also stops. The item goes away when the Team is resumed or deleted. Its `team_halt`
  carries the Team's ID, name, and `halted_at_ms`, and `UpdateTeamRequest.halted` false resumes
  it. A client whose Auth Key limits its Tags sees only Teams made entirely of those Tags.
- A `credential-expiry` item has the key `credential_expiry:auth_key:NAME` or
  `credential_expiry:operator_token:NAME` and appears 7 days before the credential expires. Its
  `credential_expiry` carries `credential` (`auth_key` or `operator_token`), `name`, and
  `expires_at_ms`. It names the command that renews it: `supertag auth-key create` for a
  replacement key, or `supertag operator-token rotate NAME`. Single-use Auth Keys and User invite
  keys get no item, and only the admin operator sees Operator Tokens. The item goes away when the
  credential is revoked, rotated, or expires.

The inbox remains the stored route in a headless deployment; external delivery is optional. A
missing or unusable destination never removes an item. `supertag test notification [--project
ID]` sends one sample through every destination the Gateway notifies and reports the result for
each. It creates no item. Destination order is
in [Operator notifications](../operations/control-plane.md#operator-notifications).

## After a Control Plane restart

- Restarting the Control Plane preserves admitted work. Acceptance is recorded before
  acknowledgement, and disconnecting an event observer does not cancel execution.
- A Worklet keeps running its Attempts while it reconnects, and it records their events,
  results and deliveries only while it still holds their leases. An Attempt whose host lost
  its lease is never run again on its own: it becomes uncertain and needs an operator decision.
  An Attempt its host reclaimed after proving its processes stopped may be
  [redelivered](scheduling-and-recovery.md#redelivery).
  See [Leases and unknown outcomes](scheduling-and-recovery.md#leases-and-unknown-outcomes).
- Inspect results and any external effects before starting the work again. Successful recovery is
  not proof that an external action did not happen.
- Coordination credentials are bound to one Attempt and its lease. They do not broaden the
  Tag, Project, Run or tool authority captured at admission, and they stop working when the
  lease ends.

`supertag describe run RUN_ID` shows the Run's state and its Attempts.
