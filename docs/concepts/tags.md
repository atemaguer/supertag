# Tags

A **Tag** is a persistent, proactive, multiplayer AI actor. You can address it by name
and decide which information and tools it can use. For example, a personal assistant
might summarize new reading material, while a shared reviewer examines proposed changes.

- **Persistent.** Each conversation is a **Session** and each turn is a **Run**. The
  Tag keeps its identity, permissions, and work history across Sessions. The context
  available in a particular Run depends on what the Tag can access.
- **Proactive.** A [Trigger for incoming events](../guides/triggers.md) can start a Run without a
  new message from you. [Keep a host online](../guides/persistent-worker-host.md) if
  the Tag needs to respond while your laptop is off.
- **Multiplayer.** People can work with the same Tag in different conversations.
  A Tag can also receive messages from other Tags in its **Mailbox**.
  See [multiplayer](multiplayer.md).

A Tag keeps the harness it was created with. To use another harness, create a new Tag
or have the Tag start a work Session on that harness. See [Harness capabilities](../reference/harnesses.md).

In security terms, the Tag is a non-human identity in SuperTag's identity and access
management (IAM) model. Each Run still has its own requester, source, policy, and execution needs.

The Tag's identity anchors security and accountability. Knowledge, authority, and audit history
attach to the Tag across harness sessions and execution processes.

Terms used on this page (see the [glossary](../reference/glossary.md)):

- A **Role** defines reusable instructions and permissions for a Tag.
- A **Team** is a group of member Tags and people.
- A **Session** groups Runs from the same conversation.
- A **Context Set** selects reusable knowledge that may be added to a Run; a **Permission Set**
  selects allowed actions.
- A **harness** is the agent system a Run executes on, such as Codex, Claude Code, or Cursor; a
  **Worker Host** is the machine it runs on.
- A **Skill** is a reusable instruction package.
- The **Control Plane** is the service that stores and coordinates the organization; a
  **collaboration surface** links it to an external work tool such as Slack.

Several people can steer the same Tag, continue its work, and use approved results across Runs,
channels, and platforms. Unrelated conversations still remain separate Sessions.

## What defines a Tag

| Dimension | Team-facing meaning | SuperTag mechanism |
| --- | --- | --- |
| Identity | Which Tag is acting | Stable Tag ID and audit identity |
| Availability | Where it can be invoked | Tag added to an exact channel, repository, chat, or team |
| Knowledge | What a Run may know | Session continuity and Context Sets |
| Permissions | What it may do | Permission Sets and provider-native authorization |
| Standards | How it works, and to what standards | Roles listed on the Tag |
| Responsibilities | What it must achieve or maintain | Projects it owns |
| Way of working | How each Run executes | Execution settings (harness, models, efforts), Skills, and environment |

## Who answers for a Tag

Every Tag can have a **Sponsor**: the person accountable for it. When the Tag needs sign-off on a
sensitive action, its Sponsor may give it. When the Tag has a question that no conversation
answers, it asks its Sponsor.

A **User** is a person admitted to the organization, and each gets a personal Tag when they
join. A personal Tag is sponsored by its owner. An operator, one of the people who administer the
organization, may name a User as the Sponsor of any other Tag. Otherwise the Tag's Teams decide:
its Sponsor is the person who leads its home Team, or the nearest Team above that one. A Tag
with no Sponsor answers to the operators.

A Tag can be in several Teams. Its **home Team** is the one it belongs to first: the Team whose
status record it posts to, and whose lead answers for it. A Tag in one Team has that Team as its
home.

A Sponsor is always a person. No Tag sponsors another Tag, and no Tag approves another Tag's
work, even a Tag that leads a Team. See
[the organizational model](organization.md#people-in-the-organization).

## Where people can call on a Tag

People mention the provider-facing `@SuperTag` identity. The channel, repository, chat, or team
determines which Tag receives the request:

```text
@SuperTag in #engineering -> engineering Tag
@SuperTag in #security    -> security Tag (or another configured Tag)
```

Adding a Tag associates it with one stable surface-account scope. A scope can have at most one
enabled Tag, so every request has one clear destination. The Control Plane stores that association
as part of the Tag's configured locations rather than exposing another resource.

The answer shows which Tag spoke where the provider lets one app post under more than one name.
In Slack, each reply appears under the Tag's ID. On the other collaboration surfaces, replies
appear under the one connected account, and the location tells people which Tag answered.

## Where a Tag appears is separate from what it can do

Adding a Tag to a location does not give it general access to everything there. When someone sends
it a request, that request provides only enough access to handle the originating interaction:

- receive the invocation;
- read its originating thread or work item;
- reply to that same origin.

It does not implicitly grant channel history, repository contents, issue creation, or broader tools. Add those through Permission Sets.

## How a request becomes a Run

Before work starts, SuperTag combines the Tag with the current request:

```text
Tag + origin + requester + active context + active permissions + execution settings
  = Run with recorded policy
```

The source and requester may reduce what the Run can do; they cannot add authority. Policy changes
affect later Runs, while accepted Runs keep the policy recorded when they were created.

## Assign responsibilities

A Tag lists the Roles it holds. For example, this actor is both a release manager and a security
reviewer:

```yaml
apiVersion: supertag/v1
kind: Tag
metadata:
  name: release-manager
spec:
  roles:
    - release-manager
    - security-reviewer
```

All active Roles listed on a Tag apply to its work. A Tag can also hold a Permission Set or Context
Set directly, without a Role, when only that Tag needs it; see
[How a Role carries knowledge and permissions](roles.md#how-a-role-carries-knowledge-and-permissions).
A Role does not create another actor or choose which Run to run. If a responsibility needs its own name, Mailbox, Run history, Team membership,
or accountability, create a separate Tag instead. See
[When to use a Tag or a Role](roles.md#when-to-use-a-tag-or-a-role) for examples.

## Next

- Follow one request through [Runs and Sessions](runs.md).
- Learn when to use [Context Sets versus Permission Sets](context-and-permissions.md).
- Decide whether a responsibility needs a [Tag or a Role](roles.md#when-to-use-a-tag-or-a-role).
- See how shared work enables [multiplayer](multiplayer.md).
- For policy snapshots, actions, and security invariants, continue to the [IAM reference](../reference/iam.md).
