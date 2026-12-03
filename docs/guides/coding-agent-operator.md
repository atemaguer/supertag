# Run SuperTag from your coding agent

An operator thread is one lasting conversation in your coding agent that runs SuperTag for you. You
describe a goal; it checks progress, handles routine questions, and brings decisions back. It works
like a Project's coordinating conversation, but the team it directs is SuperTag's. A **Tag** is a
persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. An **Objective** records a
desired outcome and how to verify it. The lead Tag owns that Objective.

For example, ask your coding agent to coordinate a documentation fix while you work elsewhere.
The agent uses the CLI to follow the team, answer questions, and send messages. It presents the
result for your review.
This operator session holds the administrator CLI credential. Never read or print `~/.supertag`.
Never put secrets in Objective or message text; SuperTag stores that text and delivers it to AI
actors.

## Set up the operator skill

Follow the [quickstart](../../README.md#get-started) to install SuperTag, run `supertag init`,
and get a reply from `lead`. Use the same checkout when you ask your coding agent to direct
SuperTag. The CLI, the desktop app, and your coding agent use the same local services.
The operator skill is a separate text file; download it from the SuperTag repository:

```sh
mkdir -p ~/.local/share/supertag-operator
curl --fail --location \
  https://raw.githubusercontent.com/atemaguer/supertag/main/skills/operate-supertag/SKILL.md \
  --output ~/.local/share/supertag-operator/SKILL.md
```

Tags work in Teams, groups of member Tags and people. Together,
your Teams of Tags make up an **autonomous organization**: Teams may pursue different Objectives but
share one Control Plane, its rules, and its record of the work. The **Control Plane** stores the
organization and schedules work. A **Worker Host** provides execution capacity. Check that `supertag status`
shows the host `ready`. Note the lead Tag's name; the example below uses `lead`. Do not start a
second Control Plane. Operator commands use your local services unless you name another Control
Plane: add `--gateway NAME` for a shared one saved with `supertag connect`.

Give your agent the
[operate-supertag skill](../../skills/operate-supertag/SKILL.md).
Prefer a user-level installation outside the repository the team changes. Tags can edit
project-level agent instructions in that repository. Treat changes to `.claude/skills/` and
`AGENTS.md` there as needing your explicit review before the agent follows them.
The examples below use the skill file downloaded above.

For a shared Control Plane, give the agent its own [Operator Token](../operations/control-plane.md#give-teammates-operator-tokens)
through the coding agent's secret configuration, as `SUPERTAG_OPERATOR_TOKEN`, so its changes are
recorded under its name.

### Claude Code

Install a user-level skill for all your projects:

```sh
mkdir -p ~/.claude/skills/operate-supertag
cp ~/.local/share/supertag-operator/SKILL.md \
  ~/.claude/skills/operate-supertag/SKILL.md
```

Start a new session after installation. Ask Claude Code to use `operate-supertag` and
confirm it read the skill. The skill uses a directory containing `SKILL.md`; see
[Claude Code skills](https://code.claude.com/docs/en/skills).

### Codex

Start Codex from the application repository:

```sh
cd ~/code/app
codex
```

In your own conversation, give it the absolute path to the skill and ask it to read the file
before creating work. Keep that instruction outside the application repository.

### Cursor

Cursor supports [Agent Skills](https://cursor.com/docs/skills.md). Install the operator skill
at user level so it is available across your projects:

```sh
mkdir -p ~/.cursor/skills/operate-supertag
cp ~/.local/share/supertag-operator/SKILL.md \
  ~/.cursor/skills/operate-supertag/SKILL.md
```

Start a new Cursor agent conversation in the application repository. Ask it to use
`operate-supertag` and confirm it read the skill. This operator conversation is separate from
running Cursor as a SuperTag harness. A Worker Host needs its own Cursor API key; see
[Cursor setup](../operations/requirements.md#cursor-setup-and-limits).

### Any other coding agent

Give it the absolute path directly in the conversation:

> Read `/absolute/path/to/supertag-operator/SKILL.md` and use it to
> coordinate SuperTag for this repository.

The agent needs permission to read that file and run the configured `supertag` CLI. If its sandbox prevents access, it should report the missing access.

## Work through one Objective

The [operate-supertag skill](../../skills/operate-supertag/SKILL.md) holds the procedure: the
commands, how the agent keeps statement and answer text out of shell commands, and which
decisions it brings to you. This example shows what you say and what comes back.

### 1. State the goal and review the statement

Example user prompt:

> Use operate-supertag. Make this application's setup docs usable by a new contributor.
> Draft the Objective for me to review before creating it. Budget: USD 10. Deadline: tomorrow
> at 17:00 UTC. Keep the scope to documentation and ask me before merging.

The agent checks the repository, resolves the deadline to an absolute timestamp, and shows
an Objective statement before creating it. For example:

> A new contributor can install and run the application using its setup docs. Done when a clean
> checkout walkthrough succeeds and a reviewer verifies every documented command. Change only
> documentation. Ask before changing scope, adding commands or configuration, increasing spend,
> or merging. Deliver the branch and verification evidence.

See [writing an Objective](objectives.md) for the statement's structure. After you confirm the
budget and deadline, the agent creates the Objective `setup-docs`, owned by `lead`, with
`supertag objective create`. Only Claude Code stops a turn at the budget; with other harnesses
the budget stops the next turn, and OpenCode reports no cost; see
[Define and complete an Objective](objectives.md#write-an-objective-a-tag-can-finish).
Creation queues the lead's first turn.

### 2. Check progress and answer questions

Example user prompt:

> Check setup-docs every 20 minutes while this thread stays open. Answer questions the agreed
> scope already settles. Bring me any scope, configuration, merge, or spending decision.
> If you cannot run timed check-ins here, tell me and I will ask for each check-in.

A requested cadence is not a timer. Agree how check-ins will happen in the running agent;
this guide does not assume it offers a scheduler. Without one, return to the thread and ask
for another check.

At each check-in the agent reads the Objective, its pending questions, and its spend before it
sends anything. If the Objective asks whether the docs may reorder existing setup steps, the
agreed scope permits that, so the agent quotes the question and answers the Task that asked. To
reply yourself, run `supertag question answer TASK_ID -` and type the answer.

If the Objective asks to change application configuration or spend more, the agent presents
the question, relevant evidence, and its recommendation to you. It waits for your decision.
The administrator credential alone is not your approval.
A message alone does not raise a budget or approve a separately recorded approval request;
see [operator decisions](objective-decisions.md).

### 3. Review the result before merging

When the lead reports completion, the agent reads the full delivered diff and the verification
evidence, and runs checks only where the SuperTag credential and your keys are out of reach.
It presents the branch, result, evidence, and remaining risks, and merges only when you
explicitly authorize that merge. “Ask before merging” in the statement is a request the lead
follows, not a gate.

When the owner submits the Objective for review, the agent asks you to review the assessment and
records your decision with `supertag objective review`.

## Coordinate several Objectives in one thread

One operator thread can follow several Objectives, like a project's overview. Keep their
IDs, repositories, budgets, deadlines, and decisions separate. Example user prompt:

> Check setup-docs and api-tests together. Summarize what changed, what needs me, spend against
> each budget, and the next check-in. Flag conflicts between their repository changes. Do not
> send progress nudges to their leads.

Run `supertag get objective`, then describe each selected Objective and read its inbox items. Use
`supertag spend --by objective --output json` for reported spend across them. A concise check-in
could look like this illustrative report:

| Objective | Progress | Needs you | Reported spend / budget | Next |
| --- | --- | --- | --- | --- |
| setup-docs | Walkthrough passed; review pending | Nothing | USD 3 / 10 | Check review in 20 minutes |
| api-tests | Blocked on proposed config change | Approve or decline the attached proposal | USD 6 / 15 | Wait for your decision |

Include evidence references and the time you read them. Shared capacity or conflicting changes
need a user decision when the existing priorities do not settle them.

## Current limits

- There is no notification channel into this operator thread yet. The agent or user must
  check the inbox. Separately configured operator notifications do not resume this thread.
- Keep the operator thread open and the agent running for check-ins. Closing it stops this
  coordination loop; SuperTag's team can continue while its services remain running.
- Read pending questions before messaging. A message becomes the Objective's next turn, so send
  one only when you have something to say. Do not use messages for polling.
- The operator thread's own model usage is billed separately from SuperTag's Objective
  budgets. Reported team spend can also be incomplete; preserve any coverage warnings.
