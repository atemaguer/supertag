# Harness capabilities

A **harness** is the agent system that does a Tag's work, such as Codex or Claude Code. A
**Tag** is a persistent AI actor; each Tag runs on one harness. Harnesses differ in what they can
enforce and what they do well. SuperTag names each difference as a **capability**, such as
`network-scope` or `live-input`, and keeps one table of which harness has which.

Use this page to choose a harness for a Tag, or to read the gaps `supertag describe tag` reports.

## Where capabilities show

Each **Worker Host**, a machine that runs Tasks, reports the capabilities of each harness it runs
(`HarnessExecutionProfile.capabilities`). A host fact can narrow the table: Codex keeps no path
scope in a remote Workspace sandbox, and Claude Code runs commands in its own sandbox only on a
host that turns on `sandbox-commands`.

Every Tag read with `supertag describe tag`, and every `supertag tag put`, returns
`harness_support`:

| Field | Meaning |
| --- | --- |
| `harness` | The Tag's harness, from the Tag or its Roles |
| `capabilities` | What every bound, online host lane of that harness reports. Without such a lane, SuperTag's own table |
| `partial` | What only some of those lanes report, such as `command-sandbox` on one host of two |
| `confirmed` | False when no bound host has reported, so `capabilities` comes from the table |
| `gaps` | One per setting of the Tag the harness cannot honor: `capability`, `class`, `setting`, `effect`, and `detail` |

`supertag tag put` also prints each gap on standard error, and `supertag apply` prints them under
each Tag it configures:

```text
configured Tag reviewer
  reviewer claude-code: refused network-scope.credentials (Permission Sets ci-tokens): Claude Code's sandbox cannot authenticate to SuperTag's egress proxy, ...
  reviewer claude-code: queued live-input.steer: Claude Code reads a new message to a running turn at its next tool call
```

A gap's `effect` is `refused` (the Tag's Tasks, or the actions the setting grants, do not run),
`ignored` (Tasks run without the setting), or `queued` (it takes effect later than asked).

## Classes

| Class | A missing capability | Checked |
| --- | --- | --- |
| `security` | Refuses the Tag's Tasks: no lane runs them with weaker policy | At placement, and when a Tag write adds the setting |
| `limit` | Refuses a Task that asks for the limit. An Objective budget runs without a per-turn cap | At submission |
| `function` | Leaves only a Task that needs it waiting | At placement |
| `convenience` | Runs the Task without it | Never refused |

A Tag write (`supertag tag put`, `supertag apply`) that would add a security gap no host of the
harness can close is refused, with the same reason placement gives. Gaps that depend on a host,
such as a missing `sandbox-commands`, show in `gaps` with the setting `bound Worker Hosts`.

A security or limit capability counts only when SuperTag's own table and the host's report both
include it, so a host never widens what SuperTag enforces. A host from a release before
capabilities reports none, and SuperTag uses its table.

## The table

"Local" means a lane that runs tools on the Worker Host. "Remote" means a lane whose tools run in a
remote Workspace sandbox; "relayed" means one whose sandbox traffic goes through SuperTag's egress
proxy (Modal, local-vm).

**Security**

| Capability | Codex | Claude Code | Cursor | OpenCode |
| --- | --- | --- | --- | --- |
| `path-scope`: file tools keep to the paths and exclude of the Tag's Permission Sets | Local | Yes | Remote | Yes |
| `path-scope.commands`: commands keep inside the write paths without a Workspace | Local | No | No | No |
| `path-scope.hidden-from-commands`: commands cannot read hidden paths | Local | With `sandbox-commands` | No | No |
| `path-scope.additional-directories`: grants directories outside the Workspace | Local | Local | No | Local |
| `network-scope`: web requests keep to the Tag's hosts and methods | Local, relayed | Local, relayed | Relayed | No |
| `network-scope.commands`: commands' traffic keeps to the network scope | Local, relayed | Where its sandbox can start, relayed | Relayed | No |
| `network-scope.credentials`: carries network credentials | Local, relayed | Relayed | Relayed | No |
| `command-sandbox`: commands run in an operating-system sandbox | Local | With `sandbox-commands` | No | No |
| `per-call-approval`: checks each native tool call, so a native action may require approval | No | Yes | No | No |
| `without-file-access`: runs a Task that may not read files | No | Yes | Yes | Yes |
| `any-action`: runs any allowed action, not a fixed set of scoped tools | Yes | Yes | No | Yes |

**Limit**

| Capability | Codex | Claude Code | Cursor | OpenCode |
| --- | --- | --- | --- | --- |
| `limit.tokens`: a reported token limit on a turn | Yes, may overshoot between reports | No | No | No |
| `limit.cost`: a reported cost limit, in USD | No | Yes | No | No |
| `limit.native-agents`: a native agent limit of 0 | Yes | No | No | No |

**Function**

| Capability | Codex | Claude Code | Cursor | OpenCode |
| --- | --- | --- | --- | --- |
| `mcp.task`: serves the MCP tools the Tag's Permission Sets grant | No | Local | Remote, Workspace servers only | No |
| `skills`: loads Skills | Yes | Yes | No | Local |
| `skills.required`: runs a Task that requires a Skill | Yes | Yes | No | No |
| `task-outputs`: keeps the output files a Task declares | Local | Yes | Remote | No |
| `artifact-inputs`: gives a Task the files it was handed | Local | Local | Yes | Local |
| `remote-workspace`: runs its tools in a remote Workspace sandbox | Remote | Remote | Remote | Remote |
| `remote-workspace.without-commands`: runs a Task without `commands:execute` there | No | Remote | Remote | Remote |
| `workspace-mounts`: mounts a Workspace's mounts | Yes | Yes | Yes | Yes |
| `web.search`: searches the web | Local | Local | Local | Local |

**Convenience**

| Capability | Codex | Claude Code | Cursor | OpenCode |
| --- | --- | --- | --- | --- |
| `cost.reported`: reports or prices what each turn cost | Yes | Yes | Yes | No |
| `effort`: applies a Task's reasoning effort | Yes | Yes | No | No |
| `live-input`: takes a new message into a running turn | Yes | At its next tool call | No | No |
| `live-input.steer`: takes it at once | Yes | No | No | No |
| `native-memory`: keeps the Tag's memory in the harness's own format | Yes | Yes | No | No |
| `native-memory.consolidation`: consolidates its own memory | Yes | No | No | No |
| `resume`: resumes a Session's native state from a checkpoint | Yes | Yes | Yes | Yes |
| `traces.atif`: records each turn's trace in ATIF | Yes | Yes | Yes | Yes |

OpenAI Agents has `without-file-access`, `any-action`, and local `artifact-inputs`.

## Custom adapters

A **harness adapter** is an executable that speaks SuperTag's harness protocol
([Write a harness adapter](../guides/harness-adapters.md)). The table gives a custom adapter no
capabilities. Its operator declares the function and convenience ones it supports with
`adapter-capabilities` in `supertag.yaml`, or `--adapter-capability` on `supertag worklet`;
SuperTag shows them and routes Tasks by them. A custom adapter's security settings and limits are
confirmed when each Task runs, never declared: SuperTag refuses a security or limit name there.

```yaml
services:
  trainer:
    type: host
    adapter: ./my-adapter
    adapter-capabilities: [live-input, resume]
```
