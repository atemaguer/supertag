# Check a Project's progress

Use this guide when work appears stuck, results need review, or you want to compare the budget
with reported usage. The overview reads existing records; it does not start, approve, cancel, or
retry work.

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. A
**Project** is an outcome owned by a Tag. It works in **Sessions**: threads of **Runs**, one
Run per turn, and each execution of a Run is an **Attempt**. A **Workspace** is a
named repository the work happens in. A **Worker Host** is a machine or sandbox that runs work.
The **Control Plane** is the SuperTag service that stores and runs it. See the
[glossary](../reference/glossary.md) for other terms.

## Before you start

- The `supertag` CLI configured with operator access to the Control Plane.
- A Project ID, from `supertag get project`.

## 1. Read the overview

```sh
supertag describe project PROJECT_ID
```

The view leads with what you decide on, then the details:

```text
Project usage-billing-7f3k: working
Outcome: Bill customers for metered usage. Done when the reconciliation suite passes.
Owner: lead
Budget: $12.40 of $2,000.00 spent
Deadline: 2027-03-31T23:00:00.000Z (about 138 days left)

Needs you:
  1 approval request waits for a decision.
    supertag get inbox-items --project usage-billing-7f3k

Work: 4 Sessions
  Waiting on a person:
    Project conversation (lead): waits on an operator to approve Run the billing migration (2 Runs, latest Run 8d50…)
      Metering is merged; the invoice run needs the migration.
  Working:
    Add the usage tables (lead): running (1 Run, latest Run 9ab3…)
  In review:
    Draft the invoice email (lead): in review at https://github.com/acme/app/pull/41 (1 Run, latest Run 77c0…)
      Email template and its tests.
      Commit 4567890abcde on branch supertag/session/a31f… in Workspace app, 2 changed files since fedcba987654
  Landed:
    Meter API calls per customer (lead): merged into main (1 Run, latest Run 2f1c…)
      Counts calls per customer per hour, with a backfill.
      Commit 0123456789ab on branch supertag/session/5e1d… in Workspace app, 4 changed files since fedcba987654

Details:
  Revision: 7
  Runs: 4 Runs
  Follow it: supertag watch project usage-billing-7f3k
  Full record: supertag describe project usage-billing-7f3k --output json
```

- **Owner** is the owner Tag.
- **Budget** is unlimited, or how much of the pool is spent. One pool covers the Project's own
  conversation and every Session beneath it. Attempts with unknown cost are called out,
  because the budget cannot count them.
- **Needs you** lists approval requests, questions, results submitted for review, pauses, and
  budget or deadline limits, each with the command that acts on it. A question appears in full.
  Answer it with `supertag question answer RUN_ID TEXT`.
- **Work** answers "where are we?". It groups the Project's conversation and each work Session
  beneath it by where it stands:
  - **Waiting on a person**: it asked a question a person must answer, or an approval request
    waits for a decision. The line names who it waits on and what for.
  - **Working**: a turn is queued or running, or a work Session asked the Project's
    conversation a question.
  - **In review**: what it delivered is in a pull request, or a commit review of it is undecided.
  - **Landed**: what it delivered was merged into the Workspace's target.
  - **Not working**: none of these, such as an idle, failed, or cancelled Session, or one whose
    branch was pushed and not merged. The line gives its latest turn's status and its landing.

  Under each Session comes the first line of its
  [summary](../reference/coordination.md#session-summaries), then its latest delivery: its
  commit, its branch, and changed files in the Workspace. This commit replaces any commit the
  Tag made in its checkout, so a commit ID in the Tag's own summary may not exist. A branch
  delivery is imported into your repository as the Session's branch under `supertag/session/`;
  see [Workspaces](workspaces.md#3-see-the-branches-appear). Under a failed turn, the Control
  Plane explains why in its own words, with the next command to run.

  The Project's conversation gets the same answer in one call of its `read_project` tool, so
  you can also ask the Tag where the Project is.
- **Tasks** lists the Project's [task list](../reference/coordination.md#task-lists): each
  Task that is not done, in order, with its state, the work Session that claimed it, and its
  note, then how many are done. It appears once the list has a Task.
- **Project conversation** lists the owner's turns with the first line of each reply.
- **Details** carries the revision, the Project's instructions, notices such as budget and
  deadline warnings, and the commands that follow the Project.

When a turn is queued but nothing runs it, ask why with
`supertag placement explain RUN_ID`. It names each bound Worker Host and why it cannot take the
Run, such as a disconnected host, a missing harness, or labels that do not match.

When the owner submits the Project for review, the overview shows its assessment. Request
changes with `supertag project review ID request-changes --feedback TEXT`, or accept the result
with `supertag project review ID approve`. See [reviewing a result](project-decisions.md#6-review-a-result).

## 2. Follow it as it happens

```sh
supertag watch project PROJECT_ID
```

`watch` prints one line per event, with its time and actor, until the Project is completed or
cancelled:

```text
2026-10-01 15:40:02Z  operator      Project usage-billing-7f3k created for lead: Bill customers for metered usage. Done when the reconciliation suite passes.
2026-10-01 15:42:10Z  lead          Started Meter API calls per customer
2026-10-01 15:47:12Z  lead          Project conversation: Run 8d50c417-3e6b-49aa-b2f1-c07d5e9143ab waiting: Which plans should the first invoice run cover?
2026-10-01 15:49:31Z  lead          Meter API calls per customer: Run 2f1c… delivered Commit 0123456789ab in Workspace app, 4 changed files since fedcba987654
```

Events cover the Project's creation and status changes, each Session's start, every turn's
status and delivery, the number of approval requests waiting, and budget and deadline notices. The first lines replay what already happened. When the Project
closes, `watch` prints its result and deliveries and exits. Press Ctrl-C to stop earlier; the
work continues. `--output json` prints one JSON object per line instead, with `kind`,
`project_id`, `at`, `actor`, `message`, and, where they apply, `session_id`, `run_id`,
`status`, `workspace_id`, `head_commit`, `changed_files`, and `pending`.

## 3. Inspect one turn

```sh
supertag describe run RUN_ID
supertag run events RUN_ID
```

`describe run` shows a turn's state, its Tag, what it delivered, and why it waits when it has
not started; `run events` shows its execution events. Captured **artifacts** are saved output files; their IDs and paths connect
results to the producing Attempt. See [using artifacts](../reference/artifacts.md) to read
them or pass them to another turn. The overview does not download their contents or native
conversation transcripts.

## 4. Read the whole record

```sh
supertag describe project PROJECT_ID --output json
```

It prints the overview as JSON: the Project, its Sessions with their latest Run, spend against
the budget for the whole Project, and the first page of Runs. Applications page through the
rest with `ProjectOverviews.GetProjectOverview` in the
[Control Plane API](../reference/control-plane-api.md). Ordinary `supertag get project` returns
the plain Project record. `supertag project commit-reviews PROJECT_ID` lists commit review
requests and their verdicts by exact Git commit.

## 5. Find what needs you across Projects

The overview's **Needs you** covers one Project. The operator inbox covers every Project:

```sh
supertag get inbox-item
supertag get inbox-item --project PROJECT_ID
supertag watch inbox-item
```

Each item names its kind, its Project or Run, and why it waits; an approval item carries the
requested action, and a question shows up to 500 characters of its text. `watch inbox-item`
prints each item on one line as it appears; press Ctrl-C to stop. To be told without watching,
[set up operator notifications](notifications.md). How to decide each
kind is in [Respond to a Project](project-decisions.md).

## Check that it worked

Every Session you expected appears across the pages, and each held or waiting turn shows a reason.

## Reasons and next actions

The overview explains questions, pending approvals, reviews, pauses, budget or deadline limits,
and failed turns. To
learn why no bound Worker Host takes a waiting turn, run `supertag placement explain RUN_ID`.
Explanations are evidence and suggested next steps, not permission grants.

- A spent budget pool stops new turns. The Project's status becomes `limited`; raise the budget
  to let work continue.
- A Project marked `blocked` ended two turns with nothing running and nothing asked. Send its
  owner a turn in the Project's Session to direct it. See
  [restart a blocked Project](project-decisions.md#5-restart-a-blocked-project).
- A `cancelled` Project shows when it was cancelled and the operator's reason. No new work
  starts for it. See [Cancel a Project](projects.md#cancel-a-project).
- No recorded blocker does not establish that work can proceed. Worker Host availability and other
  admission conditions can change between one reading and the next.

## If something goes wrong

- **Access is denied.** The overview needs operator access to the whole Project; see
  [access](../reference/coordination.md#access).
- **A turn stays pending with no blocker.** Check Worker Host availability with
  [troubleshooting](troubleshooting.md).
- **A running lease expired.** See
  [After a Control Plane restart](../reference/coordination.md#after-a-control-plane-restart).

## Next

- [Respond to a Project](project-decisions.md)
- [Define and complete a Project](projects.md)
- [Overview fields](../reference/coordination.md#overview-fields)
