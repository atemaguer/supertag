# MCP tools for GitHub, Slack, Linear, Teams, and Lark

An MCP server gives a **Run**, one request accepted for a **Tag** (a proactive, always-on, multiplayer AI actor with
its own identity, responsibilities, permissions, and work history), tools to read or change an external service. The
**Worker Host**, the machine that executes the Run, offers MCP servers from its catalog and holds
their credentials. Each Attempt's **Worker**, the process that runs it, starts or connects
to them. A **Permission Set**, a set of allowed actions, selects which tools and
resources a Run may use. The **Surface Account**, the connected account the Gateway uses for
incoming messages and thread replies, is separate. See the [glossary](../reference/glossary.md)
for other terms.

Catalog tools serve Claude Code Runs.

## Write the host's catalog

The catalog is an owner-only JSON file that the Worklet reads with `--mcp-catalog`. A
**preset** names an official server, its URL, and how its tool arguments map to resources:

```json
{
  "version": 1,
  "servers": [
    { "name": "github", "preset": "github", "headerEnv": { "Authorization": "GITHUB_MCP_AUTH" } },
    { "name": "slack", "preset": "slack", "headerEnv": { "Authorization": "SLACK_MCP_AUTH" } }
  ]
}
```

Each `headerEnv` value names a Worker Host environment variable that holds the full header value,
such as `Bearer TOKEN`. Use credentials restricted by the provider to the repositories and
channels the Tags need. The Worklet sends the headers with each request; the agent and its
shell never receive them.

```sh
chmod 600 ~/mcp-catalog.json
supertag mcp list --mcp-catalog ~/mcp-catalog.json
supertag worklet --control-plane https://supertag.example.com \
  --state-directory ~/.supertag-host --harness claude-code --mcp-catalog ~/mcp-catalog.json
```

`mcp list` shows each server, its auth form, and whether its credentials are ready, without
printing them. A server can also sign in with OAuth (`"oauth": true`, then
`supertag mcp login NAME --mcp-catalog PATH`), or mint credentials per Attempt from a refresh
token, client credentials, a GitHub App, or a helper command. See
[`supertag worklet`](../reference/cli.md#supertag-worklet) for every catalog form.

## Servers run for the whole host

The Worklet, the program that connects a Worker Host and runs its work, starts every catalog
server when it starts. It keeps each one running and stops them when it stops. Every Tag on the
host shares the one server: a stdio server is one process, and an HTTP server is one session.
A Run still sees and calls only the tools its Permission Sets grant.

| Event | What the Worklet does |
| --- | --- |
| The Worklet starts | Starts each server and lists its tools once. It waits for none of them. |
| An Attempt starts | Gives it the tool list it holds, filtered by the Run's grants. Nothing is launched. |
| A server exits, leaves a request unanswered for 10 seconds, or breaks its stream | Fails the calls in flight on that server and starts it again. |
| A server says its tool list changed | Lists the tools again. Running Attempts keep the tools they started with. |
| A stdio server's credential file changed | Starts the server again when the next Attempt that uses it starts. |
| The catalog file changes, or the Worklet gets SIGHUP | Reads the catalog again. Starts added servers, stops removed ones, and starts changed ones again; unchanged ones keep running. |
| The Worklet stops | Stops each stdio server and its process group: SIGTERM, then SIGKILL after 2 seconds. |

A server that ran for a minute starts again at once. Otherwise the Worklet waits 1 second, then
doubles the wait after each failure in a row, up to 60 seconds. It keeps trying for as long as it
runs, and prints a line when a server stops and when it runs again.

To change the catalog, edit the file; you don't restart the host. The Worklet notices the edit
within a second, and Attempts that start afterwards use the new catalog. SIGHUP, such as
`kill -HUP PID` with the Worklet's process ID, forces a reload at once. An Attempt already
running keeps its tool list, but loses the calls of a server the reload removed or changed. SIGHUP
exists on Linux and macOS only.

One bad server does not take the host down. At start and at each reload, the Worklet leaves out
each server that fails its checks and offers the rest. It prints one warning per server left out,
naming it and why:

```text
The Worker Host does not offer MCP server slack: env must map variable names to Worker Host variables not named SUPERTAG_*
```

Runs that need a server left out wait for a host that offers it. Fix the entry and save the file;
the next reload offers it. A file that can't be read as a catalog, such as one with broken JSON,
starts the host without MCP servers. At a reload, the Worklet prints why once and keeps the
servers it runs.

A server that is down holds up nothing else. The host still starts, and Runs that do not need the
server run. An Attempt that needs it asks for a start right away and waits for that one start.
If the start fails, the Attempt fails before its harness starts. A call made while the server
restarts waits up to 5 seconds for it.

One Attempt's slow call does not delay another's. Each call waits only for its own answer,
and no answer reaches another Attempt. A call that got no answer may still have run, so its
Attempt sends that server no further call.

Because Tags share a server, they share what the server itself remembers between calls, such as
an open browser page. Give Tags that must not share such state separate Worker Hosts.

The Worklet signs in to an `"oauth": true` server when it starts. A login the server refuses
lapses then, and Runs that need the server wait for `supertag mcp login NAME`. A server this host
never logged in to is left out, with a warning that names the command.

A Worklet that was killed can leave stdio servers running. The next Worklet of that host stops
them before it starts its own.

## Grant the tools

Grant exact tools, and optionally resources, in a Permission Set:

```yaml
apiVersion: supertag/v1
kind: PermissionSet
metadata: { name: review-tools }
spec:
  permissions:
    - { target: mcp, action: github/get_file_contents, resource: "repository:acme/api" }
    - { target: mcp, action: github/create_pull_request, resource: "repository:acme/api", approvalRequired: true }
    - { target: mcp, action: slack/slack_read_channel, resource: "channel:C0123456789" }
```

The action is `SERVER/TOOL`, where `SERVER` is the catalog name. A call that requires approval
waits in the operator inbox. A scoped call whose arguments cannot be checked against the resource
fails. See [MCP server tools](../reference/iam.md#mcp-server-tools).

Then give the set to the Tags that use the tools. Reference it from a **Role**, a reusable job
description, when every Tag in that job needs the tools. When one Tag needs them, let it hold the
set directly:

```sh
supertag tag put assistant --instructions "Keep my task list tidy." --permission-set review-tools
```

A manifest does the same with `spec.permissionSets: [review-tools]` on the Tag. Either way, the
Tag's Runs execute only on a Worker Host that offers each granted server, as they would through a
Role.

## GitHub

The `github` preset maps `owner` plus `repo` or `repository` to `repository:OWNER/REPO`.

Git credentials for a GitHub **Workspace**, a repository that Runs work in, are separate from MCP
credentials; see [Workspaces](../guides/workspaces.md).

## Slack

The `slack` preset maps `channel_id`, `channelId`, or `channel` to `channel:ID` for
`slack_read_channel`, `slack_read_thread`, and `slack_send_message`.

## Linear

The `linear` preset uses Linear's official server. It maps `team_id`, `teamId`, or `team` to
`team:ID` for `list_issues` and `create_issue`. Tools that take only an issue or comment ID, such
as `get_issue`, are granted per tool, without a `resource`.

## Teams

The `teams` preset uses Microsoft's preview Agent 365 Teams MCP server and needs `"tenantId"`, the
Microsoft Entra tenant ID or domain. It maps `team_id` plus `channel_id` to
`team:TEAM_ID/channel:CHANNEL_ID`. The Microsoft permission covers the whole tenant, so restrict
the identity's Teams access as a second boundary.

## Lark / Feishu

Lark's server runs only over stdio. The `lark` preset runs `lark-mcp`, from the
`@larksuiteoapi/lark-mcp` npm package, from the Worker Host's `PATH`:

```json
{ "name": "lark", "preset": "lark", "env": { "APP_ID": "LARK_APP_ID", "APP_SECRET": "LARK_APP_SECRET" } }
```

The Worklet starts the server with only the variables its `env` names, and keeps it running
[for the whole host](#servers-run-for-the-whole-host). A chat-scoped grant names `chat:ID`.

## Other servers

Any HTTPS server can be a catalog entry with `"url"` in place of `"preset"`, and any local
command a stdio entry with `"command"`. An optional `resources.tools` object maps a tool's
arguments to resources. HTTP endpoints must use TLS, except on loopback.

For a trusted stdio command in the Worker Host catalog, add
`"includeRunIdentity": true` to its server entry to receive the assigned
`tag`, `session`, `run` and `attempt` IDs under `params._meta.supertag` on
authorized `tools/call` requests. The Worklet sets these fields. They are
identifiers, not credentials. Only trust them on the private pipe from
the Worklet. This setting defaults to off and is unavailable to HTTP
servers, presets and Workspace servers. Changing it changes the provider
binding.

## Secret handling

Credentials stay on the Worker Host. They reach a server only through the headers or environment
the catalog names, never Permission Sets, prompts, Session state, or command-line arguments.
Known secret values are redacted from events and errors. See
[credential storage](../reference/credential-storage.md).
