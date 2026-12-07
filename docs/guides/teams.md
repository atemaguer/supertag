# Organize Tags into Teams

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history. A **Team** is
a group of member Tags and people, which may have a lead and sit under another Team. An **Objective**
is an outcome owned by a Tag, worked on in **Sessions**: threads of **Tasks**, one Task per turn.
The **Control Plane** is the SuperTag service that stores and runs this work. See the
[glossary](../reference/glossary.md) for other terms.

A Team answers four questions:

- Which Tags may message each other without a grant.
- Who shares the **Workstream**, the Team's record of posts.
- Where the Team sits in the organization: under which Team, and who leads it.
- Who answers for its Tags: a person who leads the Team is the **Sponsor** of its Tags, the
  person who decides their approval requests and receives their questions.

A Tag reaches its teammates from its inbox and from its conversations with people. An
Objective's turns ask their own Tag instead.

Together, your Teams of Tags make up an **autonomous organization**: Teams may pursue different
Objectives but share one Control Plane, its rules, and its record of the work. A **Role**
describes a job a Tag holds: its purpose, responsibilities, how it works, and what it may do; membership of a Team is separate and grants
no permissions. Local subagents that an agent system creates inside one execution are not members.

## Before you start

- The `supertag` CLI configured with operator access to the Control Plane. Creating a Team is an
  operator action; Tags do not create Teams.
- Active Tags for the members, each bound to a **Worker Host**: a machine or sandbox that runs
  work.

## 1. Create a Team

This example moves 12 production services from shared API keys to short-lived credentials
issued to each service. Configure each member's access separately. Give `identity` access to
the trust policy repository and `migration` access to the service repositories. Give
`verification` read-only access to test results and telemetry, and `rollout` access to the
staging tools it uses to rehearse cutovers and rollbacks.

```sh
supertag team create service-identity --member lead --member identity --member migration \
  --member verification --member rollout
supertag get team
supertag get team service-identity
```

`team create` and `get team NAME` print the Team as JSON: its ID, name, member Tags, member
Users, lead, parent, revision, and `halted_at_ms` when it is halted. `get team` alone lists
every Team.

A Team has no Objective of its own. Declare a Team in a manifest to keep it in version control;
see [Declarative resources](../operations/resources.md).

## 2. Change the membership

`--member` replaces the whole member list, so pass every member you want to keep:

```sh
supertag team update service-identity --member lead --member identity --member migration \
  --member verification --member rollout --member observability
```

The CLI reads the Team's current revision for you and retries once after an unrelated change.
Pass `--expected-revision N` to fail on any concurrent change instead. A stale revision still succeeds,
without a change, when the Team already has the values you set.

## 3. Place the Team in the organization

Give the Team a lead and put it under another Team. This example makes `alice`, a **User** (a
person admitted to the Control Plane), the lead of an `engineering` Team of people, and puts
`service-identity` under it with the `lead` Tag coordinating:

```sh
supertag team create engineering --lead user:alice --member-user alice --member-user bob
supertag team update service-identity --parent engineering --lead tag:lead
supertag get org
```

| Flag | Names | Rule |
| --- | --- | --- |
| `--lead user:NAME` | A person as the lead | A User who was not removed |
| `--lead tag:ID` | A Tag as the lead | One of the Team's member Tags |
| `--member-user USER` | A person as a member | Lists them with the Team; grants nothing else |
| `--parent TEAM` | The Team above | At most three levels of Teams |

A lead coordinates. It gains no authority over the other members, whoever it is. The difference
between the two kinds is accountability:

- A person who leads is the Sponsor of the Team's Tags that have no Sponsor of their own.
- A Tag that leads routes and advises. It approves nothing. Sign-off passes over it to the
  person who leads the Team above.

Here `lead` coordinates `service-identity`, and `alice` answers for its Tags, because she leads
the Team above. `supertag get org` prints the tree and says who answers for each Tag and why.
`--lead none` removes a lead, and `--parent none` moves a Team back to the top. A Team with Teams
under it cannot be deleted until they move or go.

A Tag in several Teams needs a **home Team**: the one whose Workstream it posts to and whose
lead answers for it. Name it on the Tag:

```sh
supertag tag put verification --instructions "Verify each rollout wave." --home-team service-identity
```

`tag put` writes the whole Tag, so pass its other settings as you normally do. A Tag in one Team
needs no home Team named.

`supertag spend --by team` reports recorded spend down the same tree. Each Tag's spend counts
toward its home Team, and a Team's line also totals the Teams under it.

## 4. Give an Objective to a member

An Objective names no Team. Its owner Tag works on it in its own work Sessions, and asks its own
Tag's inbox when it needs another member:

```sh
supertag objective create service-identity-migration \
  "Move 12 production services to short-lived credentials issued to each service. Keep requests working through each rollout wave. Done when service checks pass and the old keys are retired. Ask me to approve each production cutover and retirement of the shared keys." \
  --owner lead
```

`lead` owns the Objective. When a wave needs `migration` or `rollout`, the Objective's turn calls
`ask_tag`. The inbox turn of `lead` messages those Tags, and they each take the work in their own
turns, under their own Roles. When they answer, `lead`'s inbox answers the Objective, and the
answer becomes the Objective's next turn. The operator approves production cutovers and
retirement of the shared keys.

Each Tag weighs a request against its other work and may push back; no Tag runs another Tag's
Roles. See [Asking the Tag](../reference/coordination.md#asking-the-tag).

## 5. Halt the Team

Halt a Team to stop all of its work at once, for example when its Tags are working from a wrong
assumption. Resume it when they may continue:

```sh
supertag team halt service-identity
supertag team resume service-identity
```

A halt reaches down the tree. It stops the Team's member Tags and the member Tags of every Team
under it, so `supertag team halt engineering` stops `service-identity` too. While a Team is
halted:

- Those Tags start no Task Attempt (one run of a Task). Their queued Tasks wait, and
  `supertag placement explain TASK_ID` names the halted Team.
- Each running Task Attempt of those Tags is cancelled, and its Worker Host stops it. Once the
  host confirms it stopped, the Task is queued again, so it runs after you resume.
- Those Tags' open Objectives are paused.

`supertag get team engineering` shows `halted_at_ms` while the Team is halted. A Team under it
is not halted itself: `supertag get org` marks the halted Team and shows which Team stops each
Team under it. Here are its Team lines, without the member Tags:

```text
Teams
  engineering: lead alice; Users alice, bob; halted
    service-identity: lead Tag lead; stopped by engineering
```

While the Team is halted, the operator inbox lists it as a `team-halt` item that names the
resume command. It lists only the Team you halted, not the Teams under it, and the item goes
away when you resume the Team:

```sh
supertag get inbox-item --kind team-halt
```

Resuming unpauses only the Objectives the halt paused: one you paused yourself stays paused. Both
commands are idempotent. A Tag starts no work while any Team it is in, or any Team above one of
those, is halted. You may halt a Team under a halted Team and resume the two in either order:
its Tags and their Objectives wait until both are resumed.

The rule follows the tree as it is now. A Tag you add to a Team under a halted Team, or a Team
you move under one, starts no Task Attempt from then on; a Task Attempt already running finishes,
and its Objectives stay open. A Tag that leaves, or a Team that moves out, starts work again at
once. An Objective the halt paused stays paused until you resume the halted Team, or resume the
Objective yourself with `supertag objective resume OBJECTIVE_ID`.

## 6. Delete the Team

```sh
supertag delete team service-identity
```

Verify the deletion with `supertag get team`. Its Workstream posts stay in the Mailboxes of the
Tags they addressed.

Deleting a halted Team resumes it first, so the Objectives its halt paused are unpaused. A halted
Team with Teams under it cannot be deleted until they move or go, as any Team with Teams under it.

## Change how often Tags wake each other

Wake limits stop the Team's Tags from waking each other in a loop. The defaults are 3 wakes
between two Tags for one originating Task, 20 wakes of one Tag by other Tags per hour, and 60
wakes by one Objective's Tags per hour. Over a limit nothing is dropped: messages wait for the
recipient's next turn or are delivered late, and you get one Inbox item. See
[Wake limits](tag-messaging.md#wake-limits).

Change them in the Team's manifest. Declared limits replace all three; one left out keeps its
default, and each is 0 to 1,000, where 0 allows no wake:

```yaml
apiVersion: supertag/v1
kind: Team
metadata:
  name: service-identity
spec:
  members: [lead, identity, migration, verification, rollout]
  wakeLimits:
    mutualPerTask: 6
    perTagPerHour: 40
```

`supertag get team service-identity` shows the overrides under `wake_limits`. Declare
`wakeLimits: {}` to return to the defaults; a manifest without `wakeLimits` keeps the current
limits.

## Messaging inside and outside the Team

Two Tags in the same Team may send each other messages with no further configuration: a message
arrives in the recipient's inbox and it handles it in a turn of its own. To let a Tag accept
messages from a Tag outside its Teams, grant the route explicitly:

```sh
supertag mailbox-grant allow on-call rollout
supertag get mailbox-grant --tag rollout
```

A grant says only "this recipient accepts messages from this sender". It is directional, and it
grants no execution authority. See [Send messages between Tags](tag-messaging.md).

Every member also shares the Team's Workstream: a post is a note every member can read, and a post
addressed to Tags reaches their inboxes. See [Share a Team's Workstream](workstreams.md).

## If something goes wrong

- **An update fails with a revision conflict.** Read the Team again and retry with its current
  revision.
- **A teammate's work waits.** The teammate takes it in a turn of its own. It must be active and
  runnable by a Worker Host; `supertag placement explain TASK_ID` says why its Task waits.
- **A Tag cannot message another Tag.** They share no Team and there is no grant; see
  [Send messages between Tags](tag-messaging.md). A Team above or below gives no route.
- **A post fails because the Tag is in several Teams.** Name its home Team with
  `supertag tag put TAG --home-team TEAM`.
- **A Team will not move under another.** The move would make a cycle, or more than three
  levels of Teams. The error says which.
- **The Inbox says Tags hit a wake limit.** They woke each other more often than the Team allows.
  If they are looping, give the work to one Tag; if the traffic is expected, raise
  `spec.wakeLimits`.

## Next

- [Define and complete an Objective](objectives.md)
- [Share a Team's Workstream](workstreams.md)
- [Send messages between Tags](tag-messaging.md)
- [Team rules](../reference/coordination.md#teams)
