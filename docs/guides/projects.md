# Define and complete a Project

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. A
**Project** is an outcome owned by a Tag, with a budget, a deadline, and a status. A **Session**
is one Tag's thread of **Runs**, and a Run is one turn of a Session; an **Attempt** is one
execution of a Run. The **Control Plane** is the
SuperTag service that stores and runs this work. See the [glossary](../reference/glossary.md) for
other terms.

A Project is a conversation with a goal. You can direct it from the CLI or its home
thread. Its owner Tag asks you a question when it needs a decision. Work happens in work Sessions
of the owner Tag started beneath it. For a short question to another Tag, it asks its own Tag's inbox.

Use this guide to record an outcome, follow the owner's work, and close the Project with an
explicit assessment. Ordinary questions and small requests do not need a Project. See
[Talk to a Tag from your terminal](talk-to-a-tag.md).

## Before you start

- The `supertag` CLI configured with operator access to a Control Plane.
- An active Tag to own the Project, such as `lead`, bound to a connected **Worker Host**: a
  machine or sandbox that runs work.

## Write a Project a Tag can finish

Start with an outcome statement in plain language. Describe the result, how to verify it, what to
preserve, and when to ask a person. Set a budget or deadline when you want to bound the work.

Write the statement so that someone other than the owner could check the result. "Improve billing"
gives the owner nothing to check. This does:

> Customers are billed for metered usage. Done when the billing reconciliation suite passes and a
> billing review accepts the change. Keep the public API unchanged. If a migration could drop
> data, stop and ask.

A statement that follows this template gives the owner everything it needs. Every sentence after
the first is optional:

> \<desired end state\>. Done when \<specific evidence\>. Keep \<constraints\>. Use
> \<boundaries\>. Between steps, \<how to choose the next action\>. If blocked, stop and report
> \<what you tried and what would unlock it\>.

The owner follows a "Between steps" sentence when it chooses each next action, and an "If blocked"
sentence when it stops. See [Write a Project](write-a-project.md) for worked examples.

Which actions the Project's work may take, and which need a person, come from **Permission
Sets** (lists of allowed actions) and approvals, not the statement.

Limits behave the same way for every Project:

- A budget with a currency caps provider-reported spend across the whole Project. You get one
  warning at 80%. When the pool is spent, the Project becomes `limited` and no new turn starts.
  A Claude Code turn runs with what is left as a USD limit. Codex, Cursor, and OpenCode enforce no
  cost limit, so their turns run without one and a running turn can spend past the budget. Codex
  and Cursor report estimated USD cost; OpenCode reports none, so a budget never stops it.
- A deadline warns you and the owner 24 hours before, 1 hour before, and when a quarter of the
  time remains. At the deadline, nothing new starts.

See [monetary budgets](../reference/coordination.md#the-budget-pool) and
[deadlines](../reference/coordination.md#deadlines).

## 1. Create the Project

Send `lead` a goal in its conversation, from the desktop app or the CLI:

```sh
supertag message lead "/project Customers are billed for metered usage. Done when the billing reconciliation suite passes and a billing review accepts the change."
```

The Control Plane creates the Project, answers in the conversation with its ID, and starts the
owner's first turn. `supertag describe project ID` shows its progress. The owner's turns work in
the owner Tag's [Workspace](../reference/resource-model.md#workspaces).

Already discussing a goal? Send `/project` by itself to preview a statement based on a recent
request. For example, after asking a Tag to compare lost sales opportunities, you might want to
limit the work to one quarter. Use the confirmation code from the reply and append the revised
statement. For example, send `/project --confirm 3a14761af395 Compare lost opportunities in Q3`.
Omit the statement to accept the draft as written. Only you can confirm it, in the same
conversation, within 30 minutes.

People who can view the Project can read the confirmed statement. SuperTag links the original
turn in place and keeps the conversation history private. You can keep asking unrelated questions
in your direct conversation. In Slack and Microsoft Teams, mention the app before both commands.
The thread becomes the Project's home, so later replies there steer it.

Use `supertag project create` when scripting creation, choosing the Project's ID, or setting a
budget or a deadline. You can also [declare the Project in a manifest](../operations/resources.md#declare-projects).

```sh
supertag project create usage-billing \
  "Customers are billed for metered usage. Done when the billing reconciliation suite passes and a billing review accepts the change. Keep the public API unchanged." \
  --owner lead --deadline 2027-03-31T23:00:00Z --budget-minor 200000 --currency USD
```

The command prints the Project as JSON, including its `session_id` and the
`starting_run_id` of the owner's first turn.

Creating the Project starts it: the owner takes its first turn at once, in the Project's own
conversation. Running the same command again is refused, because the ID already exists. To retry
after a lost response, pass the same `--operation-id` both times; the retry returns the first
result and never starts a second turn.

The owner does the work in its own work Sessions. When it needs another Tag, it asks its own
Tag's inbox, which messages that Tag; see [Watch the owner work](#3-watch-the-owner-work).

Read it back, and list Projects; filter the JSON with a tool such as `jq`:

```sh
supertag get project usage-billing
supertag get project | jq '.projects[] | select(.owner_tag_id == "lead")'
```

A list page holds up to `--limit` Projects (at most 100), each with its completion summary and
its created, updated, and closed times. A page holds fewer when more would not fit in one
response. When more remain, the page's `next_cursor` is set: pass it as `--cursor` for the next
page. The other `supertag project` commands each print the updated Project as JSON. The outcome,
owner and Workspace are fixed once created; an operator can later move the deadline, raise the
budget, or change the instructions or runtime actions.

Standing work belongs in configuration instead. A `Project` manifest declares the same fields,
and `supertag apply` creates and starts it. See
[Maintain an ongoing responsibility](ongoing-responsibilities.md).

### Runtime actions

Runtime actions let the Project's work act on a machine, such as `files:write` to edit files and
`commands:execute` to run commands. By default, a Project gets every runtime action the owner's
Permission Sets allow through its **Roles**, which describe how it works and what it may do. Each
turn of the Project runs with its Tag's Roles, narrowed to this list; a location's Permission
Sets never apply, because the Project is not a conversation there.

SuperTag records the list at creation, and `supertag get project` shows it as `runtime_actions`.
A later Permission Set change does not rewrite it. To keep a Project narrower, list the actions
it may use:

```sh
supertag project create docs-review \
  "Fix the broken links in the docs. Done when the link checker passes." \
  --owner lead --runtime-action files:write
```

A list can only narrow. An action the owner's Permission Sets do not allow is left out, with a
warning. To change the list later, replace it:

```sh
supertag project set-runtime-actions docs-review --runtime-action files:write \
  --runtime-action commands:execute
```

The update applies to turns that start afterwards. An action marked `approvalRequired: true` still
waits for approval, whoever runs it. See [Approval](../reference/iam.md#approval).

### Instructions

The outcome says what must be true at the end, and it is fixed. **Instructions** say how to work
on the Project, and you can change them while it runs: conventions, people to consult, places to
look. They hold up to 16,000 characters.

```sh
supertag project create docs-review \
  "Fix the broken links in the docs. Done when the link checker passes." \
  --owner lead --instructions "Fix a link at its source page. Never delete a page."
```

The owner reads them at the start of every turn of the Project's conversation, and each work
Session it starts reads them in its first turn. Replace them from text or a file, or remove
them:

```sh
supertag project set-instructions docs-review --instructions-file review-rules.md
supertag project set-instructions docs-review --clear
```

A change reaches the conversation's next turn and work Sessions started afterwards. A work Session
already under way keeps the instructions it started with.

### A Workspace of its own

A **Workspace** is a named repository that Runs work in. A Project works in its owner Tag's
Workspace. To do the work in another repository without moving the Tag, name a Workspace when you
create the Project:

```sh
supertag project create docs-review \
  "Fix the broken links in the docs. Done when the link checker passes." \
  --owner lead --workspace docs --workspace-ref main --workspace-reference app
```

The Project's conversation and its work Sessions then check out, deliver and land in `docs`, and
read `app` beside it. The Tag's other conversations stay in the Tag's Workspace, and the Project's
turns keep the Tag's permissions. A local Workspace needs `--workspace-ref` or `--workspace-base`;
a remote one takes neither.

Only an operator names a Workspace, and it cannot change afterwards. A Worker Host bound to the
owner Tag must already serve the Workspace and everything it reads; otherwise creation is refused
and names what is missing. See
[A Project's Workspace](../reference/coordination.md#a-projects-workspace).

### Context the Project keeps

Instructions are what you tell the Project. Its **context** is what it learns: a folder of plain
files, with an index named `CONTEXT.md`, where the Project's conversation keeps notes, plans,
decisions, and handoffs. Every Session of the Project reads it, on any harness, so a work
Session on Codex reads what a conversation on Claude Code wrote, and the notes stay when the
owner Tag changes harness. A harness's own memory does neither.

You don't set it up. The first turn of the conversation starts the folder, and each later turn
is told where it is. Tell the conversation what to record ("note in the context that we ship in
May"), and read it on the machine whose Worker Host runs the Project:

```sh
supertag project context docs-review
supertag project context docs-review CONTEXT.md
```

Only the conversation changes it. A work Session reads it and reports back, and the
conversation records what matters. The folder lives on one Worker Host, holds up to 200 files
and 2 MiB, and is not copied between hosts: a turn that runs elsewhere is told the context is
not on its machine. See [Project context](../reference/coordination.md#project-context).

### When the first turn waits

Creation refuses an unknown owner Tag and an ID that already exists. Unless the Project names a
Workspace, it does not check whether a Worker Host can run the owner's turns: the first turn is
accepted and waits until one can. If nothing starts, find the waiting Run under **Work** in
`supertag describe project ID`, then run `supertag describe run RUN_ID` or
`supertag placement explain RUN_ID` to see why each bound Worker Host cannot take it. See the
[creation rules](../reference/coordination.md#creating-a-project).

## 2. Create it from a collaboration thread instead

In a verified Slack or Microsoft Teams channel, an authenticated person can start a Project by
mentioning the app with `/project`:

> @SuperTag /project Customers can see their current usage in the dashboard, verified by the
> end-to-end usage dashboard suite, within two weeks and a $2,000 budget.

SuperTag creates the Project and answers with its ID. That thread becomes the Project's home
thread: every reply the owner writes posts there, and a plain reply in the thread reaches the
owner as its next turn. See
[Respond to a Project](project-decisions.md#reply-from-a-collaboration-thread).

Rules:

- Only `/project`, at the start of a person's own message and right after the mention, creates a
  Project. An ordinary mention cannot, and the Tag cannot create one on its own. Quoted commands and
  commands embedded in other text do not count.
- The Project inherits the requesting turn's runtime permission ceiling. The request cannot
  grant additional collaboration surface access.
- The Project's work runs in the Workspace of the owner's turn, and Sessions it starts work
  there too. See
  [Work in a repository with Workspaces](workspaces.md).
- In the home thread, `@SuperTag approve`, `@SuperTag pause`, and `@SuperTag resume` act on the
  Project. A chat message saying "approved" approves nothing, and an action approval goes
  through `supertag approval approve`.
- A custom [harness adapter](harness-adapters.md) offers the coordination tools through the Worker
  Host's harness services to support this flow.

## 3. Watch the owner work

The owner plans the work and starts it in work Sessions of its own Tag beneath the Project.
Each Session reports back into the Project's conversation when it ends, and the owner reviews
the report, accepts it in its reply, or sends fixes.

```sh
supertag watch project usage-billing
supertag describe project usage-billing
```

`describe` answers "where are we?" under **Work**: the Project's conversation and every Session
beneath it, grouped by where each stands, with the first line of its summary:

```text
Work: 3 Sessions
  Waiting on a person:
    Project conversation (lead): waits on an operator to answer "Which plans should the first invoice run cover?" (2 Runs, latest Run 3a7d1f92-5c08-4b21-ae6f-1d94c2b70e35)
  Working:
    Add the usage tables (lead): running (1 Run, latest Run 9ab3…)
  Landed:
    Meter API calls per customer (lead): merged into main (1 Run, latest Run 2f1c…)
      Counts calls per customer per hour, with a backfill.
```

See [Check a Project's progress](project-overview.md) for the whole view. You can also ask the
Tag in the Project's conversation: its `read_project` tool returns the same Sessions in one
call, and its `list_sessions` tool lists the Project's own work Sessions, not everything else
the Tag is doing.

The owner can break the plan into steps called **Tasks**. Each work Session claims one at
a time. If a Session marks a Task blocked, its note tells the owner what it needs.

You can also add a Task and check the list yourself. Each Task has a stable number and a
revision that changes when someone edits it.

```sh
supertag project task create usage-billing "Backfill last month's usage" --position 1
supertag project task list usage-billing
```

Suppose the customer already sent the records and Task 3 is at revision 2. Cancel it and
check the history.

```sh
supertag project task update usage-billing 3 --expected-revision 2 --state cancelled
supertag project task list usage-billing --all
```

Cancellation is permanent. To release a claim so another work Session can take over,
use `--state open` instead. If the revision changed, read the list again before deciding
whether to make the change. See
[Task lists](../reference/coordination.md#task-lists).

Three rules shape what the owner can do:

- **One budget pool.** The owner's turns and every Session beneath it draw on the same budget. A
  turn may spend at most what the budget has left; below a small floor, no new turn or Session
  starts and the Project becomes `limited`.
- **A short question goes through the Tag's inbox.** To
  get help from another Tag, a turn calls `ask_tag` and goes on working. The Tag's inbox turn
  messages the other Tag, which takes the work in a turn of its own, then answers the Project.
  The answer is the Project's next turn, and while it is due the Project is not idle.
  For work that needs its own owner, an authorized Project can instead
  [delegate part of its budget](tag-messaging.md#delegate-sustained-work).
- **The Project keeps moving or stops.** When a turn ends with nothing running and no question
  asked while the Project is still `working`, SuperTag wakes the owner once and asks it to
  continue or to report the Project's status. If that woken turn also ends that way, the Project
  stays `working` and shows "Idle since …" in `supertag describe project` and its owner Tag's
  **Activity**, until a person messages it or acts on it. Only
  the owner's `report_project` makes it `blocked` or finished from a turn. An `--ongoing`
  Project is exempt: it may rest until its next message.

An outstanding commit review also keeps a Project waiting for work. The Project asks its
Tag with `ask_tag` to get a commit reviewed, and the inbox turn requests the review. When the
reviewer records a verdict, SuperTag attaches it to the exact commit and delivers it to the lead
in the Project's conversation. See [Request a commit review](tag-messaging.md#request-a-commit-review).

## 4. Answer a question

When the owner needs a decision, it asks and ends its turn. Answer it with
`supertag question answer RUN_ID TEXT`; `supertag get inbox-item` lists the questions. The answer is the owner's
next turn. You can also answer in the Project's home thread. See
[Respond to a Project](project-decisions.md).

## Measure a result

A success criterion is one optional numerical test for a Project or a
[Role responsibility](../reference/resource-model.md#role-responsibilities). An operator
sets the target and supplies readings. The Control Plane compares each reading with the
target without calling a model. Keep the collector, source files and credentials on your host.

Suppose the marketing Tag owns a Project called `launch`. The campaign started with 40
conversions and needs 100. A daily reading stays current for 24 hours. Allow the owner
one turn to assess the evidence when the goal is reached.

```sh
supertag outcome set project:launch --measure conversions --source analytics \
  --baseline 40 --target 100 --max-age-ms 86400000 --wake-limit 1
supertag outcome observe project:launch --source analytics --revision 1 \
  --event-id daily-1 --observed-at-ms "$(date +%s)000" --value 103
supertag get outcome project:launch
```

Use the time the measurement was taken, in Unix milliseconds. A retry must repeat the
same time, event ID and value. Each new reading must be later than the last one. Use
`--missing` in place of `--value` when the collector has no result. The response includes
up to 50 readings, newest first. The latest reading determines `met` or `missed`.
A missing or stale reading gives `unknown`. Reaching a finite target invites an assessment.
The owner still has to finish the work.

For an operations Role called `support` with a standing duty called `response-time`,
investigate after three consecutive readings above 15 minutes. Allow two investigations.

```sh
supertag outcome set duty:support:response-time --measure "response minutes" \
  --source helpdesk --baseline 22 --target 15 --at-most --max-age-ms 3600000 \
  --consecutive 3 --wake-limit 2
```

Ongoing Projects and duties stay quiet while healthy. A missing or stale reading breaks
the streak. A continuous breach wakes the holder once, subject to the duty's own limits.
The wake limit defaults to zero and applies across the whole revision. To replace a
criterion, pass its current revision to `--expected-revision` on `supertag outcome set`.
Use the returned revision for future readings. A new revision starts with no evidence
and its own wake limit.

## 5. Complete it, or review it first

The owner reports its assessment, with the evidence for each condition, in the Project's
conversation. It calls `report_project` with a summary and either `completed` or
`ready_for_review`. The owner can also report `blocked`.

A Project needs no Tasks. If you added any, finish or cancel them before completion.
For example, a renewal can look complete while a Task to confirm payment remains open.
SuperTag keeps the owner's result and leaves the Project open. Check
`supertag describe project ID` for outstanding work, decisions, deliveries and any
unmet success criterion. The owner can continue once the missing information arrives.

If the owner stopped at `ready_for_review`, run `supertag describe project ID` to read the
owner's assessment and the branch each Session delivered. Request changes with
`supertag project review usage-billing request-changes --feedback TEXT`. The Project returns
to `working` and the owner acts on your text. To approve, run
`supertag project review usage-billing approve`; approval completes the Project with the
owner's assessment as the summary.

Complete a Project directly with your own assessment:

```sh
printf '%s\n' "Reconciliation suite passed in CI run 1482; billing review approved." | \
  supertag project complete usage-billing --summary-file -
```

SuperTag checks its records. You still need to verify claims in the assessment.
If a requirement no longer applies, an operator can add `--override-reason TEXT` to
`project complete`. Explain why the remaining work can end. SuperTag records the
reason with the assessment and sends a report to the Project's home thread, if it has one.
Use text everyone in that thread can read. Completion cancels remaining Runs.

**Check:** `supertag describe project usage-billing` shows `completed` and your summary as its
**Result**.

## Change the deadline or budget

Only an operator can change limits:

```sh
supertag project set-limits usage-billing --deadline 2027-04-15T23:00:00Z
supertag project set-limits usage-billing --budget-minor 300000
```

A new deadline can replace one that already passed. A budget can only increase. A new deadline
reaches the owner as a notice in its conversation, and the Project leaves `limited` once
its limits leave room, so work can continue. Warnings restart for the new deadline, measured from when you set it.

Without `--expected-revision`, the change applies to the Project as it is now. Pass
`--expected-revision N` to refuse the change when the Project changed since you read revision
`N`.

**Check:** `supertag describe project usage-billing` no longer lists the budget or deadline
limit under **Needs you**.

## Wake a Project on a schedule or an event

A **Schedule** wakes a Tag later, once or on a recurrence, and a **Trigger** lets another system
wake it by posting a signed event. Both may name a Project, so the wake-up is the next turn of
the Project's conversation, under its budget:

```sh
supertag schedule create --project usage-billing --every "0 9 * * MON" "Report progress and what is blocked"
```

A Project's own turn can also schedule its follow-ups with its `schedule` tool. To wake the
Project when CI fails or an alert fires, declare a Trigger with `spec.project`; see
[Wake a Project instead](triggers.md#wake-a-project-instead). A paused Project keeps these turns
until it resumes, and closing it cancels its Schedules and makes its Triggers refuse events.

## Keep a responsibility open

For a continuing responsibility, such as keeping dependencies patched as advisories arrive, create
the Project with `--ongoing` (`ongoing: true` in a manifest). Only an operator can end it, and
it is exempt from the stall rule: when nothing needs doing, the owner ends its turn and waits for
the next message, report, or notice. `--ongoing` alone does not schedule periodic work.

**Check:** follow [Maintain an ongoing responsibility](ongoing-responsibilities.md) to wire up the
evidence that wakes it.

## Pause and resume a Project

Pause a Project to hold its work without losing any of it, for example while you review its
direction. Only an operator can pause or resume. Tags cannot, including the owner.

```sh
supertag project pause usage-billing
```

While a Project is paused:

- no turn starts in the Project's conversation or in any Session beneath it;
- Attempts that are already running finish and record their results;
- messages, reports, and notices wait, so nothing is lost;
- `supertag describe project` lists the pause under **Needs you** with the resume command.

```sh
supertag project resume usage-billing
```

Resuming gives the owner a turn with a summary of how long the Project was paused and what
changed meanwhile. Pausing a paused Project, or resuming one that is not paused, changes
nothing. In the Project's Slack or Lark thread, `@SuperTag pause` and `@SuperTag resume` do the
same.

**Check:** `supertag describe project usage-billing` shows the pause under **Needs you**, and no
longer does after you resume it.

## Cancel a Project

Cancel a Project when the outcome no longer matters. Only an operator can cancel.

```sh
supertag project cancel usage-billing --reason "Billing moved to next quarter"
```

Cancellation is final. SuperTag cancels every open Run of the Project, so running Attempts
stop, and records your reason on the Project.

Cancel takes no revision. Repeating it is harmless. A completed Project cannot be cancelled,
and a cancelled one cannot be reopened; create a new Project to pick the work back up.

**Check:** `supertag describe project usage-billing` shows status `cancelled`, the time, and the
reason.

## If something goes wrong

- **Creation is refused because the Project ID already exists.** Choose a new ID; see
  [creation rules](../reference/coordination.md#creating-a-project).
- **A status update reports a conflict.** Someone changed the same field while you were updating
  it. Reload the Project before deciding whether to retry.
- **The first turn stays queued.** No Worker Host can take it yet. Run
  `supertag placement explain RUN_ID` with the Run that `supertag describe project ID` lists
  under **Work**; it names each bound host and why it cannot take the Run.
- **The Project is `blocked`.** Its turns ended twice with nothing running and nothing asked.
  Review its last turn with `supertag describe project ID`, then send its owner a direction as a
  turn in the Project's Session.
- **The Project is `limited`.** Its budget pool is spent or its deadline passed. Raise the
  budget or move the deadline to let work continue.
- **Nothing starts although the budget has room.** The Project may be paused. Check
  `supertag describe project ID`.
- **The Project waits on its Tag.** It asked its Tag's inbox with `ask_tag`, and the answer has
  not come. Read the Tag's inbox Session with `supertag get session inbox:TAG`; the inbox may be
  waiting on another Tag.
- **Work stopped before the deadline or budget should have been reached.** Reported spend counts
  only what each **harness** (the coding agent that runs a Run, such as Claude Code or Codex)
  reports; unpriced Attempts are listed on the budget line.

## Next

- [Check a Project's progress](project-overview.md)
- [Respond to a Project](project-decisions.md)
- [Organize Tags into Teams](teams.md)
- [Share a Team's Workstream](workstreams.md)
- [Project coordination reference](../reference/coordination.md)
- [Control Plane API](../reference/control-plane-api.md)
