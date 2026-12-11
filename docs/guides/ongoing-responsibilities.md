# Maintain an ongoing responsibility

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. A **Role**
describes a job a Tag holds: its purpose, responsibilities, how it works, and what it may do. A **Project** is an outcome owned by a Tag, with a
budget, a deadline, and a status; it works in **Sessions**, threads of **Tasks** with one Task per
turn. A **Team** is a group of member Tags and people, and its **Workstream** is the Team's shared record
of posts. A **Worker Host** is a machine or sandbox that runs work. See the
[glossary](../reference/glossary.md) for other terms.

Use this guide to keep a Tag responsible for work that becomes necessary again as conditions
change. A Tag with an ongoing Project acts on it without being asked: a new Sentry error,
a PagerDuty alert, a failed CI run on main, or a dependency advisory wakes it, and it decides
what to do. Each responsibility is its own ongoing Project. Give related ones to the same
Tag, so it can recall what it learned under each; give a Tag of its own only to work that needs
different permissions. In the example, a support manager maintains the Team's response policy as overdue tickets
reveal gaps.

An ordinary Project must keep moving: a turn that ends with nothing running and nothing asked
gets one wake, and a second such turn blocks the Project. **An ongoing Project is exempt.**
When nothing needs doing it ends its turn and rests until its next message, report, or notice.
Only an operator can end it.

## Before you start

- Tags for the manager (`support-manager`) and a specialist (`support-specialist`), each bound to
  a connected Worker Host.
- A Role such as `Support Policy Owner` assigned to the manager. Its instructions set the
  standards for any policy work, such as how to cite evidence, and its Permission Sets say who
  may apply changes. The condition to watch and the evidence a change needs belong in the
  Project's outcome. See [Roles](../concepts/roles.md).

## 1. Declare the Project and the Team

Standing work belongs in configuration, beside the Tags that do it. Save the responsibility as
`support-policy.yaml`:

```yaml
apiVersion: supertag/v1
kind: Team
metadata:
  name: support
spec:
  members: [support-manager, support-specialist]
---
apiVersion: supertag/v1
kind: Project
metadata:
  name: support-policy
spec:
  ownerTagId: support-manager
  outcome: >-
    Maintain the support response policy. Investigate each overdue-ticket report that arrives in
    this conversation, and change the policy only after a specialist's written proposal.
    Have every policy change posted to the Workstream. Between steps, handle the oldest unresolved
    report first. If blocked, stop and report what you tried and what would unlock it.
  ongoing: true
  budgetLimitMinor: 50000
  budgetCurrency: USD
```

`metadata.name` is the Project's ID. `outcome` is one statement of the result, how it is
verified, and what must not change. `ongoing: true` makes this a continuing responsibility that
only an operator can end. The Team lets the manager and the specialist message each other and
share a Workstream; the Project names no Team.

Preview and apply it:

```sh
supertag diff -f support-policy.yaml
supertag apply -f support-policy.yaml
```

Applying creates the Team and the Project, and starts the manager: it takes its first turn in
the Project's own conversation. Applying again changes nothing. Keep the manifest in a
directory with the Tags it names, and apply them together, such as
`supertag apply -f support/ --set support`. An apply set owns the resources it creates, such as the
Team; a Project never belongs to one.

The same Project can be created with a command instead:

```sh
supertag team create support --member support-manager --member support-specialist
supertag project create support-policy \
  "Maintain the support response policy. Investigate each overdue-ticket report that arrives in this conversation, and change the policy only after a specialist's written proposal." \
  --owner support-manager --ongoing --budget-minor 50000 --currency USD
```

**Check:** `supertag describe project support-policy` shows `working` and the manager's first
turn under **Work**. `supertag get team support` lists both members.

### When every Tag in a job keeps the same responsibility

If every Tag that holds a Role should keep the same responsibility, mark it **standing** in the
Role instead of declaring one Project per Tag:

```yaml
apiVersion: supertag/v1
kind: Role
metadata:
  name: support-policy-owner
spec:
  displayName: Support Policy Owner
  purpose: Keep the support response policy current.
  responsibilities:
    - id: response-policy
      text: Maintain the support response policy as overdue tickets reveal gaps.
      standing: true
```

Each Tag that holds the Role then owns one ongoing Project for it, opened when it gets the Role
and cancelled when it loses it. Such a Project has no budget or deadline; declare the Project
yourself, as above, when it needs them. See
[standing responsibilities](../concepts/roles.md#standing-responsibilities).

## 2. Deliver evidence to the Project

An ongoing Project wakes when a message, Session report, approval decision, or budget or
deadline notice reaches its conversation. To send a finding, submit it as the manager's
next turn in the Project's Session with `supertag task submit`. For example, “Overdue ticket
42: first response took 90 minutes against a 30-minute target. Plan: enterprise.”

For a monitoring script, or a small webhook relay that forwards alerts from tools like Sentry,
PagerDuty, or your CI, call the [Control Plane API](../reference/control-plane-api.md) with an
Operator Token. `supertag get project support-policy` shows the Project's `owner_tag_id` and
`session_id`. Check `Inbox.ListItems` first and hold the report while the manager waits for an
answer. Then send the report as the next turn of the Project's conversation with
`Conversations.SendMessage`: `tag_id` is the owner, `conversation` is the Project's
`session_id`, `text` is the report's summary, and `operation_id` is a key unique to that report,
such as the alert's ID.
Reuse the same key when retrying delivery, so a lost response never sends the report twice.

If the Project has a Slack or Lark home thread, you can also reply there. See
[Respond to a Project](project-decisions.md#reply-from-a-collaboration-thread).

**Check:** `supertag watch project support-policy` shows the manager's turn starting within
seconds of the message.

## 3. Let the manager ask the specialist

The Project's turns know only their own Tag. The manager investigates, then asks its own Tag
for a proposal with `ask_tag`, and goes on with what it can do alone. The manager's inbox turn
messages `support-specialist`, which writes the proposal in a turn of its own, under its own
Roles, and sends it back. The manager's inbox then answers the Project, and the answer arrives
as a turn in the Project's conversation. The manager reviews it and accepts it or asks again.

```sh
supertag describe project support-policy
supertag get message --mailbox support-specialist
```

Once the manager applies a change, its Project asks its Tag to post the decision. The inbox
turn posts it to the Team's Workstream, where every member reads it:

```sh
supertag get workstream-post --team support
```

With nothing left to do, the manager ends its turn. The Project stays `working` and waits. No
wake is scheduled, and it is never marked `blocked` for resting.

## 4. Answer the manager's questions

When the manager needs a decision, it asks and ends its turn. Answer it with
`supertag question answer TASK_ID TEXT`. You can also reply in
the Project's home thread.

Apply any resource change, such as a budget increase, before you answer. A message alone
changes neither budgets nor permissions. See [Respond to a Project](project-decisions.md).

## 5. Change or end the responsibility

The owner treats the Project's definition as the work, so `ownerTagId`, `outcome`, `ongoing`,
`runtimeActions`, and `workspace` are fixed. Applying the manifest again with a new `deadline` or
`budgetLimitMinor` changes those limits, with the same rules as `supertag project set-limits`,
and new `instructions` replace the old ones, as `supertag project set-instructions` does.
Change runtime actions with a command, and give a declaration a new name to create a new
Project:

```sh
supertag project set-limits support-policy --budget-minor 80000 --currency USD
supertag project set-runtime-actions support-policy --runtime-action files:write
```

Change the Team's members in its manifest and apply it again.

To end the responsibility, cancel it. Removing it from the file does not, because `--prune` never
removes a Project. See
[Manage Control Plane resources](../operations/resources.md#declare-projects).

```sh
supertag project cancel support-policy --reason "Policy moved to the new support platform"
```

**Check:** `supertag describe project support-policy` shows `cancelled`, when, and your
reason.

## Rules for your application

- Treat each report as evidence to assess. Receiving one does not authorize the actions it
  describes.
- SuperTag does not poll your ticket system. Something outside SuperTag decides when a finding is
  worth a message. A cron job can send it through the [Control Plane API](#2-deliver-evidence-to-the-project).
- Include an identifier, such as the ticket number, in every message. The manager reads the
  conversation's history, so a repeated identifier is how it recognizes a report it already
  handled.
- Review before application is your policy, not SuperTag's. Say it in the outcome statement and
  require the evidence in the "Done when" sentence.
- For changes to an external system, use its own authorization, version checks, and operation IDs.
  A network timeout does not establish whether a write happened; inspect the external operation's
  status before retrying. See [action effects](../reference/action-effects.md).

## If something goes wrong

- **The manager never woke after a message.** Check `supertag describe project support-policy`
  for a pause or a spent budget pool, and run `supertag placement explain TASK_ID` on its queued
  turn to see why no Worker Host takes it.
- **The Project is `limited`.** The budget pool is spent. Raise it with
  `supertag project set-limits support-policy --budget-minor AMOUNT`; a budget can only increase.
- **The Project waits on its Tag.** It asked with `ask_tag` and the inbox has not answered.
  Read the inbox Session with `supertag get session inbox:support-manager`.
- **A turn needs attention.** Run `supertag get inbox-item --kind task-attention`.
- **Apply refuses a change.** `ownerTagId`, `outcome`, `ongoing`, `runtimeActions`, and
  `workspace` are fixed once the Project exists. Create a new Project for a different definition.

## Next

- [Define and complete a Project](projects.md)
- [Respond to a Project](project-decisions.md)
- [Share a Team's Workstream](workstreams.md)
- [Check a Project's progress](project-overview.md)
