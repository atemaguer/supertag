# Roles

> **A Role describes a job: what it is for, what it keeps up, how it is done, and what it may do.**

A **Tag** is a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work
history. A **Role** is a reusable job description for that actor, like one a company writes for
an employee: its purpose, its responsibilities, how it works, what success looks like, its
knowledge, and its permissions. Other terms on this page (see the
[glossary](../reference/glossary.md)): a **Task** is one accepted assignment; a
**Mailbox** is the Tag's inbox for messages from other Tags; a **Team** is a flat list of member
Tags; an **Objective** is an outcome owned by a Tag; a **Worker Host** is the machine that
runs a Task. Together, your Teams of Tags make up an **autonomous organization**: Teams may
pursue different Objectives but share one Control Plane, its rules, and its record of the work.

A Role can include:

- a **purpose**: one sentence on what the job is for;
- **responsibilities**: the ongoing duties of the job, in order;
- **instructions**: how the Tag works in the job, its standards and habits;
- **success**: what success looks like;
- **Context Sets** that add approved knowledge or reusable instruction packages called **Skills**; and
- **Permission Sets** that authorize collaboration surface and runtime actions.

The Tag reads its Roles' purpose, responsibilities, instructions (as "how you work"), and success
at the start of every Task.

A Role does not act on its own. It cannot own Tasks, receive mail, run an agent system, or belong to
a Team. The Tag still performs the work. Team membership places the Tag in the organization, and
each Task tells it what to do now.

A Role describes the job. The live, tracked work is an **Objective**: an outcome a Tag owns, with
a status. A `Reliability Engineer` Role lists "keep main green" among its responsibilities and
holds the standards and permissions for reliability work. If a statement would make sense on two
Tags, put it in a Role; if it has a deadline, a budget, or a status of its own, make it an
Objective.

### Standing responsibilities

Most responsibilities only describe the job. Mark one **standing** when every Tag in the job
should track it as live work. For each Tag that holds the Role, the Control Plane keeps one open,
ongoing Objective per standing responsibility, owned by that Tag:

- Assigning the Role, or adding or marking a standing responsibility, opens the Objective. Like any
  new Objective, it starts a first turn of the Tag.
- Removing the Role from the Tag, or removing or unmarking the responsibility, cancels the
  Objective. It is closed, not deleted, so its history stays.
- Changing the Role again changes nothing for responsibilities that stay.

The Control Plane finds a standing responsibility's Objective by the Role and the responsibility's
ID. Give a standing responsibility an `id` to keep its Objective when you reword it; without one,
its ID comes from its text, so rewording it cancels the old Objective and opens a new one. An
Objective keeps the outcome text it started with. If you cancel a standing Objective yourself, the
Control Plane does not reopen it until the Tag loses and regains the responsibility. A standing
Objective does not keep its Tag from retiring: retiring the Tag cancels it.

A Tag can hold several Roles, as a person can hold more than one job. All active Roles listed on
a Tag apply to all of that Tag's work. Assign only Roles that can coexist. Two Roles that set one execution setting, such as the model, to different values
conflict, and SuperTag refuses the assignment unless the Tag sets that value itself. A Tag's
permissions are its own and those of all its Roles together: `supertag describe tag` lists each
permission with the Roles and Permission Sets that grant it, and `supertag apply` and
`supertag role-assignment create` say when a Tag gains one. SuperTag captures the applicable Role policy when it admits a Task, so later configuration
changes affect later Tasks without changing work already accepted.

## When to use a Tag or a Role

Create a **Tag** when you need a distinct actor with its own name, Mailbox, Task history, Team
membership, or accountability. Create a **Role** when you need a job description, with its
standards and permissions, that can guide one or more existing actors.

| Need | Use | Example |
| --- | --- | --- |
| Someone must own release work and receive messages about it | Tag | `release-manager` |
| Several actors should follow the same security review policy | Role | `security-reviewer` |
| Research needs its own work, results, and Team placement, separate from engineering | Tag | `researcher` |
| Every Tag on a Team should document its work the same way | Role | `documentation-steward` |

If a security reviewer must independently receive work, report progress, and be accountable
for approval, make it a Tag. If release and payments actors should each apply the same review rules
as part of their existing work, assign both Tags the `security-reviewer` Role.

## Configure a Role

A Role manifest defines the reusable description. Its `metadata.name` is the Role's ID, which
follows the [resource ID rule](../reference/resource-model.md#resource-ids); `spec.displayName`
is the name people see:

```yaml
apiVersion: supertag/v1
kind: Role
metadata:
  name: security-reviewer
spec:
  displayName: Security Reviewer
  purpose: Review changes that affect customer data.
  responsibilities:
    - Review every change that touches customer data before it merges.
    - id: dependency-audit
      text: Keep the dependency audit free of known high-severity vulnerabilities.
      standing: true
  instructions: Require evidence and state unresolved risk.
  success: No change reaches customers with an unreviewed data path.
  contextSets:
    - security-guidelines
  permissionSets:
    - engineering-read
```

A Tag manifest selects the Roles that guide that actor:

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

Apply and inspect them with the normal commands:

```console
supertag apply -f security-reviewer.yaml
supertag apply -f release-manager.yaml
supertag describe tag release-manager
supertag get role security-reviewer
```

A Role can also set the harness, models, and reasoning effort its Tags run with, such as Codex at
medium or high effort. A Tag's own settings override its Roles'. See
[execution settings](../reference/resource-model.md#execution-settings).

Apply the Tag manifest again whenever its Role list changes. Removing a Role from `Tag.spec.roles`
removes its instructions and sets from future Tasks, and cancels the Tag's Objectives for the
Role's standing responsibilities. A Role's status shows which Tags use it, but you edit
the Tags to change that list.

## How a Role carries knowledge and permissions

Put a set in a Role when it belongs to a job: every Tag that holds the Role gets it for all its
work. A Role is the reusable path, not the only one. When one Tag needs a set for all its work,
such as one MCP server or a few Skills, let the Tag hold the set directly instead of writing a
Role for it:

```yaml
apiVersion: supertag/v1
kind: Tag
metadata:
  name: assistant
spec:
  permissionSets: [ticktick]
  contextSets: [planning-skills]
```

A set the Tag holds applies exactly as if a Role it holds referenced it. Use a direct Context Set
or Permission Set activation at a surface location for knowledge or authority that applies only
at that location. A Role does not bypass normal authorization: the Task's origin, requester, approval
state, the Worker Host's harness sandbox, and provider-native access can still narrow what the Tag may do.

## Where to go next

- Return to [core concepts](README.md).
- Learn how [Context Sets and Permission Sets](context-and-permissions.md) carry knowledge and authority.
- Follow [Define and complete an Objective](../guides/objectives.md) to use Roles in a running organization.
