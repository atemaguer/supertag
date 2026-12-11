---
name: configure-tags
description: Create Tags and grant them knowledge and authority with Context Sets and Permission Sets, using imperative commands or declarative manifests. Read when a Tag needs to do more than reply in its thread.
---

# Configure Tags, permissions, and context

A Tag starts with the mention lifecycle only: receive an invocation, read its originating
thread, reply there. Everything beyond that is granted explicitly.

The distinction that governs every decision here:

> **Context Sets define what equips a Task. Permission Sets define what the Task is authorized
> to do through collaboration surfaces and harness/runtime tools.**

Knowledge is not authority. A captured artifact may mention a repository; that does not
authorize repository access. Context, declared authority, and native provider access must all
agree, or the Task fails closed.

For the vocabulary, see [Tasks and Sessions](../../docs/concepts/tasks.md) and the
[glossary](../../docs/reference/glossary.md). Operator commands use the local services unless
they pass `--gateway NAME`.

## Create a Tag

```sh
supertag tag put reviewer --instructions "Review changes for correctness and tests." \
  --allow files:read --harness claude-code
```

`tag put` creates or replaces a Tag's instructions, allowed actions, harness, models
(`--model`, default first), efforts (`--effort`), and Workspace (`--workspace`, with a pinned
`--workspace-base COMMIT` or a followed local branch, `--workspace-ref BRANCH`). Each
`--workspace-reference WORKSPACE` adds another Workspace the Tag's Tasks read: a read-only copy
beside the checkout, never delivered; see
[Read other repositories](../../docs/guides/workspaces.md#read-other-repositories). To detach a
Tag's Workspace, apply its manifest without `workspace`. A Worker Host
runs a Tag only when the host may run it: a local host runs every Tag, and a shared one runs the
Tags its Auth Key names. `supertag placement runs-on TAG LABEL...` keeps a Tag on hosts with those
labels. `supertag tag retire TAG` retires a Tag and keeps its history; `--dry-run` shows what
retirement would detach.

A Tag can name a Sponsor, the User accountable for it: `tag put TAG --sponsor USER` or a
manifest's `spec.sponsor`, and `--sponsor none` removes it. The Sponsor may decide the Tag's
approval requests, beside the operators and named approvers, and receives the questions the Tag
asks from its inbox Session. A personal Tag's owner is already its Sponsor, so it refuses the
flag. `supertag get org` prints who answers for each Tag and why, and the tree of Teams.

A Team is a unit of the organization: `team create TEAM --member TAG --member-user USER --lead
user:NAME --parent TEAM`, or a Team manifest's `spec.members`, `spec.memberUsers`, `spec.lead`,
and `spec.parent`. Teams nest at most three levels. A lead is `user:NAME` or `tag:ID` (a member
Tag) and only coordinates: it gains no authority over other members. A User who leads is the
Sponsor of the Team's Tags that have no owner and no named Sponsor, and so is the User leading
the nearest Team above; a Tag that leads is passed over and never approves. A Tag in several
Teams posts to no Workstream until `tag put TAG --home-team TEAM` names its home Team.

One Tag may be the Control Plane's lead Tag, the default Tag `supertag init` creates, which the
desktop app shows first. `tag put TAG --lead` or a manifest's `spec.lead: true`
makes a Tag the lead; the Control Plane refuses a second lead and names the current one, so clear
it first with `--lead false`. `tag put` without `--lead` keeps the Tag's current value. An
operator can also create a Tag from the desktop app's New Tag dialog, which offers every harness
and Workspace the connected Worker Hosts serve and, on the local services, can add a folder as a
new Workspace (`supertag workspace add PATH` does the same from the CLI). Its **Web access**
switch, on by default, grants `web:fetch`: the Tag can read web pages and its commands can reach
the network. Switch it off for a Tag that handles secrets. It starts off for a harness whose hosts
run Tasks only in sandboxes without network, where a Tag with an unscoped `web:fetch` can't run,
and stays off for Cursor, which has no tool for reading web pages.

A Tag may have 8 [work Sessions](../../docs/reference/coordination.md#open-work-sessions) open at
once by default. Raise or lower it, from 1 to 1,024, with `tag put TAG --max-work-sessions N` or a
manifest's `spec.maxWorkSessions`.

## Grant authority and knowledge

Permission Sets and Context Sets are **shared** resources. Declare them in manifests, then
reference them through a Role, let a Tag hold them directly (`spec.permissionSets` and
`spec.contextSets` on the Tag, or `tag put TAG --permission-set SET --context-set SET`), or
activate them at a surface location. The binding decides where a set applies. Use a Role when
the sets belong to a job several Tags may do; hold them on the Tag when one Tag needs them for all
its work, such as one MCP server. See
[Manage Control Plane resources](../../docs/operations/resources.md).

Grant the narrowest thing that works. Harness tools use the `runtime` target with portable
actions; MCP tools use the `mcp` target with `SERVER/TOOL`:

```yaml
apiVersion: supertag/v1
kind: PermissionSet
metadata: { name: engineering-access }
spec:
  permissions:
    - { target: runtime, action: commands:execute }
    - { target: runtime, action: files:write }
    - { target: mcp, action: github/create_pull_request, resource: "repository:acme/api", approvalRequired: true }
---
apiVersion: supertag/v1
kind: Role
metadata: { name: builder }
spec:
  displayName: Builder
  purpose: Implement bounded changes with tests.
  responsibilities:
    - Keep each change small enough to review in one sitting.
    - { id: main-green, text: Keep main green., standing: true }
  instructions: Run the repository's checks before reporting, and report the exact commands.
  success: Every change lands with passing checks and a test that covers it.
  permissionSets: [engineering-access]
  execution: { harness: claude-code }
---
apiVersion: supertag/v1
kind: Tag
metadata: { name: builder }
spec:
  roles: [builder]
```

```sh
supertag diff -f team.yaml
supertag apply -f team.yaml
```

A grant with `approvalRequired: true` waits in the operator inbox for each call.

A Role reads like a job description: `purpose`, ordered `responsibilities`, `instructions` (how
the Tag works), and `success`; the Tag reads them on every Task. A Tag can hold several Roles. A
`standing: true` responsibility gives every Tag holding the Role one ongoing Project for it,
opened on assignment and cancelled when the Role or the responsibility goes. Give a standing
responsibility an `id` so rewording it keeps its Project. See
[Role responsibilities](../../docs/reference/resource-model.md#role-responsibilities).

A Context Set's `supertag/skill` item loads Skills (SuperTag's reusable instruction packages).
`config.reference` names one Skill, or is `"*"` for every Skill the Task's Worker Host has: the
host user's `~/.claude/skills` and `~/.agents/skills`, the repository's `.claude/skills` and
`.agents/skills` at the Task's commit, and any catalog the host's `skills` path names, which takes
precedence. A `*` item must be `required: false` and carries no `version` or `digest`.
`supertag init` gives the lead's Role a `skills` Context Set with one such item. A Tag without a
Skill item loads none, not even its harness's own. Cursor loads no Skills. See
[Skills](../../docs/reference/context-resolution.md#skills).

```yaml
apiVersion: supertag/v1
kind: ContextSet
metadata: { name: skills }
spec:
  items:
    - { itemKey: "skill:all", type: supertag/skill, version: 1, required: false, config: { reference: "*" } }
```

A Tag sets [Schedules](../../docs/reference/coordination.md#schedules), wake-ups for itself,
only when it holds `{ target: runtime, action: schedule:create }`. `supertag init` grants it to
the lead; add it to a set to let another Tag follow up on its own, and leave it out to stop one.

To wake a Tag from another system (CI, monitoring, a cron job elsewhere), declare a `kind: Trigger`
with the Tag, a secret file on the Gateway's machine, and a prompt with `{{event}}`; the system
posts signed JSON to `<gateway>/triggers/ID`. `supertag trigger test ID --body FILE` checks it. With
`project: ID` in place of `tag`, each event is the next turn of that Project's conversation. See
[Wake a Tag from another system](../../docs/guides/triggers.md).

Every Tag keeps [Memory](../../docs/reference/coordination.md#memory) unless its spec sets
`memory: false` (or `supertag tag put TAG --memory false`): its harness's own memory (Claude
Code's auto-memory, Codex's memory notes, or the memory folder Worklets keep for OpenCode and
Cursor), which Worklets keep per Tag and audience, and a daily
review that corrects it against the Tag's Sessions and merges what Work Sessions proposed. Turn it
off for a Tag that must not carry anything between conversations. `supertag delete memory --tag
TAG` drops all of it.

`supertag describe tag TAG` shows `harness_support`: what the Tag's harness supports on its bound
hosts, and a gap for each of its settings the harness cannot honor. `tag put` and `apply` print
those gaps, and refuse a change that adds a Permission Set or approval rule no host of the harness
can enforce. The matrix is [Harness capabilities](../../docs/reference/harnesses.md).

Two harness rules decide whether `commands:execute` works:

- Claude Code runs commands in its own sandbox only on a host with `sandbox-commands:
  [claude-code]`, which `supertag init` sets where that sandbox can start. Cursor and OpenCode run
  commands without a sandbox. Otherwise these harnesses' Tasks that may run commands run only on a
  host with `environment: local-vm` or the harness in `allow-unsandboxed-commands`; without one
  of these, as the `builder` Role above needs, they wait.
- Current Codex models run commands only in Codex code mode, which SuperTag starts only for a Task
  that also has `web:fetch`. A Codex Tag that should run commands needs
  `{ target: runtime, action: web:fetch }` too, which also opens the network to its commands; see
  [Codex commands and models](../../docs/operations/requirements.md#codex-commands-and-models).

To apply a set only in one channel, activate it at that location:

```sh
supertag permission-set activate engineering-access --tag builder --provider slack \
  --channel-id C0123456789
```

## Manage an organization as a set

`--set NAME` makes an apply set own the resources and Tag relationships it declares; with
`--prune`, it removes those the files no longer declare and never touches others. Preview with
`diff` first:

```sh
supertag diff -f org/ --set org --prune
supertag apply -f org/ --set org --prune
```

## Inspect

```sh
supertag describe tag builder
supertag get role
supertag get permission-set engineering-access
supertag get role-assignment
supertag get surface-location
```

## Cross-surface continuity

A Tag is one actor across every surface. A Session started in Slack stays a Slack thread; the
same Tag asked on GitHub starts its own Session. Share results between them with captured
artifacts and Context Sets, not by granting one location's history to another.

## Verify

- `describe tag` shows the expected Roles, harness, and Workspace.
- `diff` against the same files prints nothing to change after `apply`.
- A Task that needs a missing grant fails closed, and `describe task` names the refusal.
