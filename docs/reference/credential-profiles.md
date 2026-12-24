# Credential profiles

A **credential profile** is another provider account that a Worker Host may use for Claude Code,
under a name its operator chose, such as `backup`. Use one when a Session should go on after its
account runs out of quota: an operator moves the Session to the profile with one command, and it
stays there.

These SuperTag terms appear on this page. A [Tag](glossary.md#tag) is an AI actor. A Session is one
Tag's thread of work, a [Run](glossary.md#run) is one turn of it, and an
[Attempt](glossary.md#attempt) is one execution of a Run. A [Worker Host](glossary.md#worker-host)
is a machine that executes Runs, and its Worklet is the program that claims them. The
[Control Plane](glossary.md#control-plane) stores the organization and schedules the work.

SuperTag decides nothing about quota. It does not watch usage, pick an account, or move a Session
by itself. An operator, or a program that holds an operator's credential, does that.

## Why a move starts a new conversation

Claude Code's conversation belongs to the account it began on. Another organization's account that
tries to restore it gets HTTP 403. So a move always starts a **new native conversation**, and you
authorize that explicitly. The SuperTag Session stays the same: its ID, its history, its place under
a parent Session, and its Workspace.

| The new conversation has | It does not have |
| --- | --- |
| The Run's request, the Tag's instructions, Context Items and Project context, and the accepted permissions | The old conversation: its transcript, reasoning, and tool output. Nothing of it is copied |
| SuperTag's recap of the Session: recent requests, replies and messages, each shortened, and its written summary | The Tag's native memory. A Session on a profile neither reads nor writes it |
| The Workspace, from the Session's last verified delivery | Changes the last Attempt made but did not deliver |
| The tools it had, including those that read the Tag's earlier Sessions and stored traces | Native tasks, background processes, and temporary files |

The new account's provider receives what is in the left column. Do not move a Session to an account
whose provider agreement does not cover that content.

## Configure profiles on a Worker Host

Put each account's credential in its own file, readable only by the host's user. For a Claude
subscription, `claude setup-token` prints a token to store. Then write a profiles file, also
readable only by that user:

```json
{
  "version": 1,
  "profiles": {
    "backup": {
      "variable": "CLAUDE_CODE_OAUTH_TOKEN",
      "credential-file": "/home/me/.supertag/profiles/backup.token",
      "tags": ["lead"]
    }
  }
}
```

| Key | Meaning |
| --- | --- |
| `profiles.NAME` | The profile's name: 1 to 63 lowercase letters, digits, and hyphens. At most 32 profiles. The name is not secret |
| `variable` | How Claude Code takes the credential: `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY`, or `ANTHROPIC_AUTH_TOKEN` |
| `credential-file` | The absolute path of a file holding that one credential |
| `tags` | The Tag IDs the profile may serve, or `["*"]` for every Tag this host runs |

On macOS, a dedicated Claude Code login can also use `CLAUDE_SECURESTORAGE_CONFIG_DIR`
as its `variable`. For this option, `credential-file` names the absolute, canonical path
of that login's private configuration **directory**. The host user must own it, with no
group or other access. Sign in separately for each account and verify its identity in the
same macOS Keychain context as the Worker Host. Use an explicit Tag allowlist and verify
the profile name points to the intended account before routing work. A directory check
alone cannot establish that the login is valid.

Name the file in the host's service in `supertag.yaml`, and restart the host:

```yaml
services:
  laptop:
    type: host
    harnesses: [claude-code]
    credential-profiles: ./credential-profiles.json
```

`supertag worklet` takes the same file as `--credential-profiles FILE`. `supertag get hosts` lists
the names each host offers in `credential_profiles`. A profile whose credential cannot be read is
left out, with a warning in the host's log. A profiles file that is not in the format above stops
the host from starting.

The host reads the profiles file and the credential again for each Attempt. A replaced credential, or a
Tag removed from `tags`, takes effect at the next Attempt. Adding a profile needs a restart.

On macOS a signed-in subscription can use `CLAUDE_SECURESTORAGE_CONFIG_DIR` as the variable.
In this mode `credential-file` points to the absolute, private profile directory used at login.
The adapter reads the macOS Keychain in that namespace. No token export is needed.
Use a dedicated profile per account. Never select another organization unless the operator
has authorized the new account to read this Session's workspace and history.

## Move a Session

```sh
supertag session route start \
  --operation-id failover-42 \
  --session work/8f7c2f4e-5d0b-4c7e-9a34-0d9f3c1b2a10 \
  --expected-run 0b0f6a52-7f0e-4e0a-8c55-3b9f5f0f7d11 \
  --profile backup \
  --new-conversation
```

This starts one Run of the Session on the profile and keeps the Session there. Later Runs use the
same profile and resume the new conversation as any Session does.

| Argument | Meaning |
| --- | --- |
| `--operation-id` | Your key for this move, 1 to 256 bytes, unique in the deployment |
| `--session` | A Work Session, or a Session operators submit Runs to with `supertag run submit` |
| `--expected-run` | The Session's latest Run as you last saw it. The move is refused if there is a newer one |
| `--profile` | The profile's name |
| `--new-conversation` | Required: your authorization of a new conversation |
| `PROMPT` | What to ask. Leave it out to run the expected Run's own request again, if that Run failed |

It prints the receipt:

```json
{
  "operation_id": "failover-42",
  "session_id": "work/8f7c2f4e-5d0b-4c7e-9a34-0d9f3c1b2a10",
  "profile": "backup",
  "conversation": "fresh",
  "run_id": "5d1c1b1e-1f5c-4a5e-8d53-9b4b4f6f2c55",
  "tag_id": "lead",
  "expected_run_id": "0b0f6a52-7f0e-4e0a-8c55-3b9f5f0f7d11",
  "accepted_at_ms": 1798070400000,
  "not_carried": ["..."],
  "carried": ["..."]
}
```

The receipt says the Run was accepted, not that it succeeded. Follow it with
`supertag get run RUN_ID`, whose `credential_profile` names the profile.

To move the Session again, route it to another profile. To return it to the account the host uses by
default, define a profile for that account too.

## Find out what an operation did

A start can lose its answer. Ask by operation ID:

```sh
supertag session route get failover-42 --fence
```

```json
{ "operation_id": "failover-42", "known": "started", "receipt": { "run_id": "..." } }
```

| `known` | Meaning |
| --- | --- |
| `started` | The Run was accepted. `receipt` is the receipt `start` printed, in full |
| `absent` | Nothing started, and nothing will. `receipt` is null |
| `unknown` | Nothing is recorded, but a start could still arrive. Only an answer without `--fence` says this |

`--fence` is what makes `absent` final. If the ID started nothing, the same transaction retires it,
and a start that arrives later is refused. Use a new operation ID to try again. Without `--fence`,
the query changes nothing.

A program that must never start twice does this after any start that did not print a receipt, whatever
the error: ask with `--fence`, take the receipt if `known` is `started`, and otherwise begin again
with a new ID.

## When a move is refused

A refused start exits with a nonzero status, prints the reason on standard error, prints no receipt,
and changes nothing. The operation ID stays free.

| Reason | gRPC status |
| --- | --- |
| The caller is not an operator | `PERMISSION_DENIED` |
| A malformed profile name or ID, no authorization of a new conversation, or no prompt when the expected Run succeeded or had artifact inputs | `INVALID_ARGUMENT` |
| The Session has no such Run, or it belongs to another operator's conversation | `NOT_FOUND` |
| The operation ID was used for a different request | `ALREADY_EXISTS` |
| The operation ID was retired by `--fence` | `FAILED_PRECONDITION` |
| The expected Run is no longer the Session's latest | `FAILED_PRECONDITION` |
| The latest Run is queued, running, cancelled, or has an unknown outcome, or an earlier one is not known to have stopped | `FAILED_PRECONDITION` |
| The last Attempt's cleanup is not confirmed, or it began a Workspace delivery that was never verified | `FAILED_PRECONDITION` |
| Something the Session began is open: an external write or MCP call without an outcome, an approval, a question, or a message with an unknown delivery | `FAILED_PRECONDITION` |
| No connected Worker Host that can run the Session offers the profile. For a local Workspace, that must be the host holding the Session's last delivery | `FAILED_PRECONDITION` |
| The Session does not run on Claude Code, is a closed Work Session, or is of another kind, such as a conversation or a surface thread | `FAILED_PRECONDITION` |
| 32 routed Runs are already queued or running | `FAILED_PRECONDITION` |

A Session bound to a profile never falls back to the host's own account:

- If no connected host offers the profile, the Run waits. `supertag placement explain RUN_ID`
  reports `credential-profile`.
- If the host may not use the profile for the Tag, or cannot read its credential, the Run fails
  before Claude Code starts, and its result says why. The host advertises only names, so the Control
  Plane learns that a Tag is not allowed only here. Fix the file, or move the Session again.

## API

`SessionRoutes` serves both commands, to operators only. Clients, Gateways, Worker Hosts and
Attempts are refused.

| Method | Request | Response |
| --- | --- | --- |
| `Start` | `StartSessionRouteRequest`: `operation_id`, `session_id`, `expected_run_id`, `profile`, `conversation` (must be `NATIVE_CONVERSATION_FRESH`), `prompt` | `SessionRouteReceipt` |
| `Get` | `GetSessionRouteRequest`: `operation_id`, `fence` | `SessionRouteObservation`: `operation_id`, `state` (`STARTED`, `ABSENT`, or `UNKNOWN`), `receipt` |

`Start` makes every check and every change in one database transaction: the operation record, the
Session's binding, the end of the old conversation's checkpoint, and the new Run. Two starts, or a
start and a fence, are strictly ordered, also across Control Plane replicas. Operation records are
never deleted.

A Worker Host reports its names in `HarnessExecutionProfile.credential_profiles`, and `Run.credential_profile`
names the profile a Run uses. The Control Plane gives such a Run only to a host that offers the
name, so a host from a release without profiles never receives one. `Operator.GetServerInfo` lists
the `credential-profiles` capability.

## What stays private

- Credentials, their file paths, and the `tags` lists never leave the Worker Host. Calls to the
  Control Plane, its database, both services' logs and errors, and CLI output carry only names.
- An Attempt on a profile gets that profile's credential and none of the host's own. Other Attempts,
  including ones running at the same time, never receive it. The host's own sign-in does not change.
- If the harness repeats the credential in a reply, an event, or a trace, the Worker hides it before
  it leaves the host.
- On a host that runs commands unsandboxed or in Claude Code's sandbox, the credential stays in the
  Worker, and Claude Code gets a placeholder, as for
  [other model keys](worker.md#built-in-harnesses).
- The audit log records each move and each fence with the operator who made it.

## Limits

- Claude Code only. A custom adapter cannot offer profiles.
- A profile holds one key or token. It cannot name a Claude Code sign-in directory or Keychain entry.
- Files are private to the host's OS user, not to a Tag. A command that runs unsandboxed as that user
  can read them. See [Unsandboxed harnesses](supertag-yaml.md#unsandboxed-harnesses).
- If a Worker is killed in the middle of a turn, the harness's own trace records stay in an
  owner-only directory of the host's state, as the harness wrote them.
- An external write whose outcome was never reported blocks every later move of its Session. Start a
  new Session for that work.
- A move ends the old conversation for good. Moving back to its account also starts a new one.

## Next

- [Host services in `supertag.yaml`](supertag-yaml.md)
- [Scheduling and interrupted execution](scheduling-and-recovery.md)
- [Credential storage](credential-storage.md)
