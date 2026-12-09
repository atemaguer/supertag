# Context Sets and Permission Sets

SuperTag keeps knowledge and authority separate for every **Task**, one assignment accepted for a
**Tag**, a persistent, proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work history.
This is a basic security and governance rule:

> **Context Sets control which reusable knowledge may be added to a Task. Permission Sets control
> what the Task can do.**

Before a Task runs, SuperTag decides which reusable knowledge may be added and which actions are
allowed. Other terms on this page (see the [glossary](../reference/glossary.md)): a **Session**
groups Tasks from the same thread of work; an **Objective** is an outcome a Tag owns; a **Team**
is a group of member Tags and people; a **Skill** is a reusable package of instructions and supporting files; a
**Worker Host** is the machine where a Task runs, and a **harness** is the agent system the Task
runs on; the **Control Plane** stores the **autonomous organization**, all your Teams of Tags with
their shared rules and record of the work, and applies its policy; a **collaboration surface**
links SuperTag to an external work tool.

A [Role](roles.md) describes a job a Tag holds: its purpose, responsibilities, how it works, and what it may do. It can combine both kinds of
set with a purpose and behavioral instructions. Each Role listed on a Tag contributes its sets to
that Tag's work.

| Concept | Question |
| --- | --- |
| Tag location | Where can people call on the Tag? |
| Context Set | Which shared work, knowledge, and Skills may be added here? |
| Permission Set | Which actions may it perform on connected resources here? |

## Context Sets

Use a Context Set to select:

- Skills the Worker Host has: its user's, the repository's, and any catalog its operator
  configured;
- metadata summaries of captured [artifacts](../reference/artifacts.md), such as research reports,
  from named source locations for the Tag.

Earlier work from the same conversation is available automatically. Use a Context Set when work
from another Session or tool should be available too. Artifact selections provide IDs and bounded
metadata; the agent retrieves chosen content through its artifact tools. A chat response does not
become a shared artifact unless the agent explicitly captures an output.

Define the set in a resource manifest, apply it, and then activate it for a Tag and location:

```yaml
apiVersion: supertag/v1
kind: ContextSet
metadata:
  name: shared-engineering
spec:
  items:
    - itemKey: skill:code-review
      type: supertag/skill
      version: 1
      required: true
      config:
        reference: code-review
```

```sh
supertag apply -f shared-engineering.yaml
supertag context-set activate shared-engineering --tag engineering \
  --provider github --repo acme/api
```

A Skill item can name one Skill, as above, or every Skill with `reference: "*"`. A Task then loads
whatever Skills its Worker Host has: those in the user's `~/.claude/skills` and `~/.agents/skills`,
those in the repository's `.claude/skills` and `.agents/skills`, and any catalog the operator
configured. A `*` item is always optional. `supertag init` gives the Tag it creates a Context Set
named `skills` with one such item, so your own Skills work from the first Task. Without a Skill
item, a Task loads no Skill, not even the harness's own.

A Skill adds instructions, never authority. A Skill may ask for tools or a model in its own
settings; a Task ignores that, and its Permission Sets still decide what it may do.

Artifact selectors use exact collaboration-surface sources and same-Tag work. They are not
available on an Objective's own Tasks through Roles; those Tasks use the catalog's Objective
visibility rules instead.

A **Context Item** is one entry in a Context Set. Two types exist: `supertag/skill`, Skills that the
**Worklet**, the program on each Worker Host, resolves from its host's Skill sources, and `supertag/artifacts`, artifact selections the Control
Plane resolves. A Task with a required Item runs only on a Worker Host that can resolve it. See
the [context resolution reference](../reference/context-resolution.md).

Activating a set makes it apply at a particular location. Activation is one-way: this example makes
selected Slack work available from `acme/api`; it does not expose GitHub work back to Slack.

## Permission Sets

Use a Permission Set for collaboration surface resource/actions such as:

- `slack/slack_read_channel` on a Slack channel;
- `messages:read` in a Lark/Feishu chat;
- `issues:read` in a Linear team;
- `messages:read` in a Teams channel.

Permission Sets also control powerful tools supplied by a harness or execution environment:

- `files:read` allows file-reading tools;
- `files:write` allows file-editing tools and a writable workspace;
- `commands:execute` allows command or shell tools;
- `web:fetch` and `web:search` allow their respective web tools;
- `browser:use` allows browser or computer-use tools. No built-in harness supports it yet, so a
  Task that needs it cannot run on one.

A Task never runs with an action its harness cannot enforce: it waits for a host that can run it,
or fails. Current Codex models run commands only in Codex's code mode, which can reach
the network. A Codex Tag therefore needs `web:fetch`, and the `files:write` that Codex requires
with it, as well as `commands:execute` to run commands. A Codex Tag with only `files:read` reads
with offline, read-only commands and needs neither. Claude Code, Cursor, and OpenCode run commands in a sandbox such as a local-vm container. Otherwise
Claude Code, OpenCode, and Cursor run commands only on a Worker Host that allows unsandboxed
commands.

```yaml
apiVersion: supertag/v1
kind: PermissionSet
metadata:
  name: engineering-access
spec:
  permissions:
    - target: runtime
      action: commands:execute
    - target: runtime
      action: files:write
    - target: runtime
      action: web:fetch
```

```sh
supertag apply -f engineering-access.yaml
supertag permission-set activate engineering-access --tag engineering \
  --provider slack --channel-id C_ENGINEERING
```

A permission allows an action; it does not automatically add that resource to every prompt. Runtime
actions use names that work across harnesses. harness adapters translate them into harness-specific controls,
so Permission Sets do not contain names such as Claude Code `Bash` or Codex feature flags.

### Tools of MCP servers

An MCP server gives a Tag tools, such as Sentry's issue tools. A Worker Host's MCP catalog lists
the servers its machine provides; see [MCP tools](../surfaces/worker-tools.md).
A Task can use a server's tool only when a Permission Set grants it as `server/tool`:

```yaml
apiVersion: supertag/v1
kind: PermissionSet
metadata:
  name: triage
spec:
  permissions:
    - { target: mcp, action: "sentry/get_issue_details" }
    - { target: mcp, action: "sentry/update_issue", approvalRequired: true }
    - { target: mcp, action: "notion/*" }
```

`notion/*` grants every tool of the `notion` server. The Tag never sees a tool that no grant
names, and SuperTag refuses a call to one. A Task with these grants runs only on a host that
provides `sentry` and `notion`. See [MCP server tools](../reference/iam.md#mcp-server-tools) for
the exact rules.

### Actions that need a decision

Some granted actions should still wait for a person, such as merging a pull request or running
commands during a release. Mark those permissions `approvalRequired: true`. List `approvers` to let
specific operators, such as the release on-call, decide instead of any operator. A Tag never
decides an approval.

```yaml
apiVersion: supertag/v1
kind: PermissionSet
metadata:
  name: release-engineering
spec:
  approvers:
    - operator:release-oncall
  permissions:
    - target: mcp
      action: "github/merge_pull_request"
      resource: "repository:acme/api"
      approvalRequired: true
    - target: runtime
      action: commands:execute
      approvalRequired: true
```

A gated collaboration surface, MCP, or harness tool call does not run. It returns "approval
pending" with a request ID, and the AI actor's turn ends waiting for the decision, which continues
its work. Claude Code checks each shell command, file read or write, and web call this way.
Codex, OpenCode, and Cursor don't check each call yet, so a Task whose runtime action requires
approval waits for a Claude Code host. The decider approves once, or for every matching action in
the Objective, so repeated work does not ask again. See
[IAM approval](../reference/iam.md#approval) for precedence and scope.

A set reaches a Tag's work in one of three ways, and each serves a different need:

| Need | Path |
| --- | --- |
| The set applies only at one location or in one situation | Activate it at the Tag's surface location |
| The set belongs to a job that several Tags do, or may do later | Reference it from a Role the Tags hold |
| One Tag needs the set for all its work, such as one MCP server or a few Skills | Let the Tag hold it directly, in its `spec.permissionSets` or `spec.contextSets` |

Roles are the reusable path. A set a Tag holds directly applies to all of that Tag's work exactly
as if a Role it holds referenced it, without a Role written for one Tag. All three paths still
pass through the same admission and native-provider checks.

## Combine sets without a hierarchy

Multiple sets may be active at one origin:

```text
#engineering: engineering context + engineering permissions
#security:    engineering + security context, engineering + security permissions
```

This gives the security location both bundles without making the security bundle available from
the engineering location. You can combine sets directly without creating a policy hierarchy.

## The boundary to remember

An artifact may mention a repository, but it cannot authorize repository access. A credential may technically reach a workspace, but it cannot create a Tag permission. Context, declared authority, and native provider access must all agree.

This separation lets an operator share relevant organizational knowledge without silently granting
the ability to act on its source. The Control Plane resolves both dimensions at admission and
captures them independently for the Task.

For context resolution, immutable plans, Skills, and target selection, see the [context resolution reference](../reference/context-resolution.md).
