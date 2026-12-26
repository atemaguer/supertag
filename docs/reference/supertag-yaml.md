# supertag.yaml and local state

`supertag.yaml` lists the services that run SuperTag on one machine, much like a compose file.
`supertag up` reads it and brings those services up. There are two service types:

- A **`control-plane` service** runs a local **Control Plane**, the SuperTag service that stores
  your [organization](glossary.md#autonomous-organization) and schedules its work. A file has at
  most one. `supertag up` always runs a local **Gateway** beside it: the service the CLI and the
  desktop app connect to, which also carries collaboration surfaces and
  operator notifications.
- A **`host` service** runs a **Worklet** that connects this machine as a **Worker Host**, a
  computer that runs [Runs](glossary.md#run) for Tags, the proactive, always-on, multiplayer AI actors with their own
  identities, responsibilities, permissions, and work histories. A file can have any number.

The file declares how SuperTag runs on this machine, not what your organization contains:

| To change | Use |
| --- | --- |
| The local Control Plane, Gateway, and this machine's Worker Hosts | `supertag.yaml`, then `supertag up` |
| Tags, Roles, Permission Sets, Context Sets, Teams, and Projects | Manifests and `supertag apply -f` ([Manage Control Plane resources](../operations/resources.md)) |
| A shared Control Plane on a server or hosting platform | `supertag setup deployment` ([Self-host SuperTag](../guides/self-hosting.md)) |
| Operator access and joining keys | `supertag operator-token create NAME` and `supertag auth-key create NAME --role host` |

The file lives at `~/.supertag/supertag.yaml`, or in the directory `SUPERTAG_STATE_DIR` names.
`supertag init` writes it, and `-f PATH` (or `--state-directory DIR`) reads another. Without a
file, `supertag up` runs a `control-plane` service with the defaults. Nothing is written to your
repositories.

## Examples

### On your own

`supertag init` writes a file like this for the repository you run it in; outside a Git
repository, it writes the same file without the host's `workspaces` and the lead Tag, and on a
machine that already has a file, it adds only what is missing (see
[Add another repository](../operations/cli.md#add-another-repository)). It provisions a
`local-tools` Permission Set, a `skills` Context Set that loads every
[Skill](context-resolution.md#skills) the host has, a `lead` Role with both, and the Control
Plane's lead Tag, which follows the current branch. It grants `commands:execute` only when the host may run the lead's commands: always
for Codex; for Claude Code with `sandbox-commands`, which `init` sets wherever Claude Code's
sandbox can start; and for Cursor or OpenCode only with `environment: local-vm` or
`allow-unsandboxed-commands`. `local-tools` also grants `web:fetch`, so the lead can read web pages
and its commands can reach the network, except on a local-vm host, whose containers have no
network, and for Cursor, which has no tool for reading web pages. Remove it for a lead that handles secrets. Current Codex models need it to run commands;
see [Codex commands and models](../operations/requirements.md#codex-commands-and-models). The host
service is named after the machine:

```yaml
version: 1
name: supertag
services:
  control-plane:
    type: control-plane
    ports: ["127.0.0.1:3434"]
    provision:
      - apiVersion: supertag/v1
        kind: PermissionSet
        metadata: { name: local-tools }
        spec:
          permissions:
            - { target: runtime, action: commands:execute }
            - { target: runtime, action: files:read }
            - { target: runtime, action: files:write }
            - { target: runtime, action: web:fetch }
      - apiVersion: supertag/v1
        kind: ContextSet
        metadata: { name: skills }
        spec:
          items:
            - itemKey: "skill:all"
              type: supertag/skill
              version: 1
              required: false
              config: { reference: "*" }
      - apiVersion: supertag/v1
        kind: Role
        metadata: { name: lead }
        spec:
          purpose: "Own Projects for this repository: plan the work, make and verify changes, and report what changed."
          permissionSets: [local-tools]
          contextSets: [skills]
      - apiVersion: supertag/v1
        kind: Tag
        metadata: { name: lead }
        spec:
          lead: true
          roles: [lead]
          execution: { harness: codex }
          workspace: { id: app, ref: main }
  studio:
    type: host
    harnesses: [codex]
    concurrency: 3
    workspaces:
      app: /Users/you/code/app
```

`supertag up` starts the Control Plane and the Gateway, then the host, which joins on its own.

### A teammate's laptop

A teammate joins a Control Plane the team shares. The file has no `control-plane` service. The
host names the shared Control Plane's URL and the secret that holds its Auth Key:

```yaml
services:
  laptop:
    type: host
    control-plane: https://supertag.acme.dev
    auth-key: laptop-key
    harnesses: [codex]
    workspaces: { app: ~/code/app }
secrets:
  laptop-key: { file: ~/laptop.key }
```

The first `supertag up` joins with the key and stores the host's own credential. Later runs use
that credential and ignore the key, so the key file can be deleted.

`~/.supertag` always runs a local Control Plane and Gateway, so when this file is
`~/.supertag/supertag.yaml`, `supertag up` first adds the `control-plane` service `supertag init`
writes, on the first free port from 3434, prints that it added it, and leaves the host as it is.
A file with comments or `${...}` variables is not rewritten: `supertag up` stops and names the
entry to add by hand. A file in another state directory, or one named with `-f`, runs only the
services it lists.

## Commands

| Command | Does |
| --- | --- |
| `supertag up` | Brings up every service: starts new ones, stops removed ones, leaves unchanged ones running, and restarts changed ones after their running Attempts finish unless `--force` |
| `supertag up --foreground` | Runs the services in this terminal until interrupted |
| `supertag down` | Drains hosts, waits for running Attempts, and stops every service; `--force` does not wait |
| `supertag ps` | Lists services and their state |
| `supertag logs -f` | Follows service logs: `supervisor`, `control-plane`, `gateway`, or a host |
| `supertag config` | Prints the resolved file, or every problem in it; `--services` lists service names |

## File format

### Top level

| Key | Meaning |
| --- | --- |
| `version` | Optional. `1`, the only format. |
| `name` | Instance name, default `supertag`. Labels service units. |
| `services` | Service name to service: one to 33 services, at most 32 of them hosts. Names use lowercase letters, digits, `-`, and `_`, up to 63 characters. A host cannot be named `supervisor`, `control-plane`, or `gateway`. |
| `secrets` | Secret name to source. Services refer to secrets by name. See [Secrets](#secrets). |
| `surfaces` | Surface Accounts the local Gateway serves, and at most one mailbox (`provider: email`) with its `tag`, `imap`, `smtp`, `authentication-results`, and `allowed-senders`; see [Give a Tag a mailbox](../surfaces/email.md). `supertag setup surface` and `supertag tag update` write it; see [Connect a collaboration surface](../surfaces/README.md). |
| `updates` | Optional. `{ verify: COMMAND }` installs each new release on its own: every hour the supervisor looks for one, and runs `supertag update --wait --verify COMMAND` in a process of its own, logging to `logs/update.log`. The services switch only when COMMAND passes on the new release, and only once no Attempt is running; a release that fails is not tried again. See [Upgrade](../operations/install.md#upgrade). |
| `env_file` | A file, or a list of files, of `KEY=value` lines for interpolation, `environment` secrets, and provider credentials. The process environment wins over it. Default: `.env` beside this file, when present. |
| `x-*` | Ignored. Use these keys for YAML anchors. |

An unknown key is an error. `supertag up` and `supertag config` report the problem without
echoing secret values.

### control-plane service

| Key | Default | Meaning |
| --- | --- | --- |
| `type` | required | `control-plane` |
| `ports` | `["127.0.0.1:3434"]` | One entry, `"PORT"` or `"IP:PORT"`. The local listener must be loopback |
| `url` | `http://LISTENER` | Must match the listener when set |
| `database.url` | SQLite at `~/.supertag/runtime.sqlite3` | `postgresql://USER@HOST:PORT/DATABASE` without a password. `SUPERTAG_DATABASE_URL` also selects PostgreSQL |
| `database.password` | none | A secret name. It becomes `PGPASSWORD` for the Control Plane |
| `time-zone` | the machine's | An IANA name such as `Europe/Berlin`. Schedule times that name no time zone are read in it. `supertag init` writes the machine's |
| `partition-grace-seconds` | `300` | How long, beyond the 30 second lease, a running Attempt's Worker Host may be out of touch with the Control Plane before the Attempt counts as lost. See [Losing contact with the Control Plane](scheduling-and-recovery.md#losing-contact-with-the-control-plane) |
| `credentials` | `file` | The credential vault. The local supervisor supports `file` only |
| `notify` | none | One destination or a list: `webhook:https://HOST/PATH[#SECRET_NAME]` or `slack:CHANNEL_OR_USER` (optionally `slack:WORKSPACE/CHANNEL_OR_USER`). A webhook's secret name must exist under `secrets:`. See [Set up operator notifications](../guides/notifications.md) |
| `logging.audit` | off | Also write each audit entry as one JSON line to `stderr` or an absolute file path. The database keeps every entry either way. See [Audit log](../operations/control-plane.md#audit-log) |
| `traces` | `database` | Where the organization keeps the trace of each turn: `database` (this Control Plane's database), `host` (the Worker Host that ran the turn), or `{ volume: NAME }` (a registered Volume). See [Where traces are kept](control-plane.md#where-traces-are-kept) |
| `provision` | none | Manifests to create when missing, and Sets and Roles to add to existing Roles and Tags. See [Provision resources](#provision-resources) |
| `restart` | `no` | `unless-stopped` installs a service unit. See [Service units](#service-units) |

### host service

| Key | Default | Meaning |
| --- | --- | --- |
| `type` | required | `host` |
| `control-plane` | the file's `control-plane` service | A shared Control Plane's `https://` URL, with a path when it sits under one |
| `auth-key` | none | A secret name holding a host [Auth Key](resource-model.md#auth-keys). Only with a URL `control-plane`. Without it, `SUPERTAG_AUTH_KEY` |
| `operator-token` | none | A secret name holding an [Operator Token](resource-model.md#operator-tokens) for the URL `control-plane`. With it, `supertag up` merges, checks, and pushes the host's Sessions as its Workspaces' `land` says, as it does for a host of the file's own Control Plane. One `supertag up` lands for each Control Plane its hosts name, the file's own included, and keeps each one's landing state apart; hosts of one URL name the same `control-plane-ca` and `operator-token`. A remote host's `land` that merges or pushes needs it |
| `control-plane-ca` | none | A PEM file of the certificate authority the host trusts for its Control Plane, for a certificate from your own CA. A hosted Control Plane on Modal or Cloudflare presents its platform's public certificate and needs none. The supervisor also uses it to land the host's Sessions on that Control Plane. Relative paths resolve from this file. Without it, `SUPERTAG_SERVER_CA_FILE` |
| `harnesses` | required, unless `adapter` | Up to five of `codex`, `claude-code`, `cursor`, `opencode`, and `openai-agents` |
| `adapter`, `adapter-args` | none | An executable that speaks the harness protocol, in place of `harnesses`. See [Write a harness adapter](../guides/harness-adapters.md) |
| `adapter-capabilities` | none | The function and convenience [harness capabilities](harnesses.md) the adapter supports, such as `live-input`. SuperTag shows them and routes Runs by them; it refuses a security or limit name |
| `models` | none | Models per harness: one model, or a list whose first is the default. See [Host models](#host-models) |
| `workspaces` | none | Up to 128 Workspace names, each to a repository path or `{ path, land, setup }`. See [Workspaces](#workspaces) |
| `skills` | none | Local Skill directory or JSON catalog file selected by Context Sets, in addition to the user's and the repository's Skills; its Skills take precedence over theirs. Relative paths resolve from this file |
| `labels` | none | Placement labels the host carries, such as `[gpu]`, for a Tag's `runsOn`. See [Worker Host labels](resource-model.md#worker-host-labels) |
| `environment` | none | `local-vm` runs Claude Code, Cursor, OpenCode, and Codex Runs' commands and file tools in containers on this machine. See [local-vm containers](#local-vm-containers) |
| `allow-unsandboxed-commands` | none | `claude-code`, `cursor`, or `opencode` from `harnesses`. See [Unsandboxed harnesses](#unsandboxed-harnesses) |
| `sandbox-commands` | none | `claude-code` from `harnesses`. See [Sandboxed Claude Code commands](#sandboxed-claude-code-commands) |
| `opencode-auth-file` | none | OpenCode's sign-in file, usually `~/.local/share/opencode/auth.json`, for providers without a key variable. Needs `opencode` in `harnesses`. See [OpenCode sign-in](#opencode-sign-in) |
| `network-credentials` | none | Credential name to `{ secret, environment }`, added to a Run's requests by the egress proxy. Codex, or every harness on a local-vm host. See [Network credentials](#network-credentials) |
| `volumes` | none | Volume ID to an absolute, owner-only directory: a file Volume this host maps and writes directly, such as the copies of a Tag's captures. Tags on that Volume run only on hosts that map it. See [Keep every capture on a Volume](artifacts.md#keep-every-capture-on-a-volume) |
| `concurrency` | `1` | Attempts the host runs at once across all its harnesses, from 1 through 16. See [Host concurrency](#host-concurrency) |
| `harness-limits` | none | Harness to the most Attempts it runs at once, from 1 through 16, within `concurrency`. See [Host concurrency](#host-concurrency) |
| `attempt-timeout-seconds` | `3600` | Seconds an Attempt may run, from 1 through 86400 |
| `depends_on` | none | The file's `control-plane` service, to bring up first. Only a host of the local Control Plane takes it |
| `restart` | `no` | `unless-stopped` installs a service unit |

### Host enrollment

A host in the same file as its Control Plane joins on its own, with this machine's local operator
credential, and may run every Tag. A host of a shared Control Plane joins with its `auth-key` on
its first `supertag up` and may run the Tags its key names. A missing or rejected key fails on the
terminal. After joining, the host uses its stored credential.

### Host models

```yaml
    harnesses: [codex, opencode]
    models:
      codex: [gpt-6-sol]
      opencode: anthropic/claude-sonnet-4-5
```

The first model is the default for Runs that name none. A Run that names a model runs only on a
host that lists it. OpenCode requires a `provider/model`, written as OpenCode writes it, such as
`opencode-go/glm-5.3`.

An OpenCode host serves one provider: every model in its `opencode` list uses the default
model's provider. The host passes that provider's key, and keeps it behind its provider proxy, for
every Run. `supertag up` refuses a list that mixes providers and names the model and provider
that differ. To serve a second provider from the same machine, add another host service:

```yaml
  go:
    type: host
    harnesses: [opencode]
    models: { opencode: [opencode-go/glm-5.3, opencode-go/kimi-k3] }
    opencode-auth-file: ~/.local/share/opencode/auth.json
  zen:
    type: host
    harnesses: [opencode]
    models: { opencode: [opencode/deepseek-v4.1-flash-free] }
```

### OpenCode sign-in

OpenCode Runs execute in a private OpenCode home, so they never read your own OpenCode sign-in. They
get a provider's API key in one of two ways:

- From the provider's key variable in the `env_file`, for the providers SuperTag knows:
  `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GOOGLE_GENERATIVE_AI_API_KEY`, `GROQ_API_KEY`,
  `DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY`, `AZURE_OPENAI_API_KEY`, `MISTRAL_API_KEY`, and
  `XAI_API_KEY`.
- From OpenCode's sign-in file, for any other provider, such as `opencode-go`. Sign in with
  `opencode auth login`, then name the file. `supertag init --harness opencode` names it for you
  when the file has the provider's API key:

```yaml
  spike:
    type: host
    harnesses: [opencode]
    models: { opencode: [opencode-go/glm-5.3] }
    opencode-auth-file: ~/.local/share/opencode/auth.json
```

SuperTag stores only the path. The file must be a regular file, not a symlink, owned by the host's
user and readable only by it. Each Attempt reads its own provider's entry and copies only
that entry into its private OpenCode home. OpenCode's OAuth sign-ins are refused; use an API key.
A provider without an entry in the file uses its key variable, or runs with no key, as OpenCode
Zen's free `opencode/...` models do. Each Attempt reads the file afresh, so a new
`opencode auth login` needs no restart.

When a provider refuses a turn, the Run fails with the provider's reason, such as `OpenCode
execution failed: This API key has expired...` or `Model not found: PROVIDER/MODEL.`, in
`supertag get run`, `supertag describe run`, and `supertag logs`. Anything shaped like a key or
token is redacted.

### Host labels

```yaml
    harnesses: [codex]
    labels: [gpu, team:infra]
```

The Worklet reports these labels when it connects, in addition to its automatic ones. `supertag up`
checks them before starting any service: each must be a valid label, outside the reserved
`mcp:`, `mcp-login:`, `volume-credential:`, and `volume:` prefixes, and a host takes at
most 64. Changing a host's labels restarts that host's Worklet on the next `supertag up`, once its running
Attempts finish.

### Host concurrency

`concurrency` is the machine's total: how many Attempts the host runs at once, whichever
harness each one uses. The host's Worklet runs each in a [Worker](glossary.md#worker) process of
its own, and its harnesses share these slots. A harness with no work leaves its share to the
others:

```yaml
    harnesses: [codex, claude-code]
    concurrency: 3
    harness-limits:
      claude-code: 1
```

This host runs up to three Attempts at once. All three can be Codex, but at most one is
Claude Code. A harness that `harness-limits` doesn't name may use every slot. A free slot waits
for work of one harness at a time and takes the next harness in turn when none comes, so with
fewer slots than harnesses a queued Run can wait a few seconds before the Worklet claims it.

When only `concurrency` changes, `supertag up` changes the running Worklet without restarting it:
running Attempts finish, and a lowered size takes effect as they do. Changing
`harness-limits` restarts the Worklet. The host `supertag init` writes sets `concurrency: 3`.

### local-vm containers

Cursor and OpenCode have no sandbox of their own that SuperTag can enforce, and Claude Code has
one only with [`sandbox-commands`](#sandboxed-claude-code-commands). `environment:
local-vm` gives them one: each Attempt's Workspace lives in a container on this machine's
Docker, and every file and command tool runs there. The harness and its keys stay on the host.
This is the setup `supertag init` writes when Docker is running and the lead's harness is
Cursor or OpenCode, or Claude Code where its own sandbox can't start. Docker is the supported runtime.
A local-vm host refuses Podman for now: under Podman, a Run gets more privilege than local-vm
promises, so its Attempts fail to start and name Docker instead.

```yaml
    harnesses: [claude-code, cursor]
    environment: local-vm
    workspaces:
      app: ~/code/app
```

The container has no network, and none of your files but the Workspace copy. A
Run whose commands have a scoped `web:fetch` reaches only the hosts its
[network scope](iam.md#network-scopes) allows, through a relay to the Attempt's egress proxy on
the host; names do not resolve otherwise. Such a host can also take `network-credentials`. Its
commands run as an unprivileged user without sudo or any capability. Before the Workspace returns, SuperTag stops
every process the Run left running; the Run cannot hide a process from that step. The first
Attempt on a machine builds the container image, which takes a few minutes; the Worklet's log
shows the progress.

Package managers' downloads persist across a Tag's Attempts on a Workspace: npm, pnpm, yarn,
pip, uv, and Go keep their caches in a volume at `/supertag/cache`, so a reinstall needs no
network. Each Tag has its own cache; caches unused for 14 days are removed.

A local-vm host needs a Workspace and cannot take `allow-unsandboxed-commands`. When both a local-vm host and a host with `allow-unsandboxed-commands` could run a
Run with `commands:execute`, the local-vm host gets it unless it is busy. These variables, in the
shell or `env_file`, change the container:

| Variable | Default | Meaning |
| --- | --- | --- |
| `SUPERTAG_LOCAL_VM_RUNTIME` | `docker`, or `podman` when only it is installed | The container runtime. Podman is refused for now |
| `SUPERTAG_LOCAL_VM_IMAGE` | a Debian image with Git, Python, Node, and ripgrep | An image with `python3`, `git`, and a POSIX shell. An Attempt fails to start when the image lets its user write `python3`, `git`, or what they load, such as a Python installed under the user's home |
| `SUPERTAG_LOCAL_VM_USER` | `user` | The image's unprivileged user. Root is refused |
| `SUPERTAG_LOCAL_VM_MEMORY` | `8g` | The container's memory limit |

A repository's `.devcontainer` settings add to the image; see
[Devcontainer settings](devcontainer-subset.md). A host started without supertag.yaml takes
`supertag worklet --local-vm`.

A Codex host can use local-vm too, for Runs with `commands:execute` and no path scope. Codex
stays on the host with its keys, and runs its commands and file edits in the container through
its own exec-server; see [Remote sandboxes](worker.md#remote-sandboxes).
Each image gets a last layer that installs exactly the host's Codex version from npm's Linux
package, checked against its SHA-512, so the first Attempt after a Codex upgrade builds the
image again.

### Unsandboxed harnesses

Codex runs commands in its own sandbox, and Claude Code runs them in its own with
[`sandbox-commands`](#sandboxed-claude-code-commands). Cursor and OpenCode have none that SuperTag
can enforce. Prefer [local-vm containers](#local-vm-containers) for them.
Otherwise a host does not run their Runs that may run commands (`commands:execute`) unless
the harness is listed in `allow-unsandboxed-commands`; such a Run waits for a host that allows
it. Commands then run as your user, with your files, network, and the environment the harness
receives, which may include its provider key. Cursor also needs `files:write` to run commands.

```yaml
    harnesses: [codex, claude-code]
    allow-unsandboxed-commands: [claude-code]
```

A host started without supertag.yaml takes the same opt-in with `supertag worklet
--allow-unsandboxed-commands`. Its Worklet prints what the opt-in allows each time it starts.
SuperTag keeps model keys out of those commands' environment where it can (see
[Credentials available during Runs](../operations/requirements.md#credentials-available-during-runs)),
which stops accidental leaks but is not a boundary.

### Sandboxed Claude Code commands

`sandbox-commands: [claude-code]` runs Claude Code's commands (its Bash tool, and every process a
command starts) in Claude Code's own operating-system sandbox: Seatbelt on macOS, and on Linux
bubblewrap, which needs `bwrap`, `socat`, and unprivileged user namespaces. `supertag init` sets it
for a Claude Code host wherever that sandbox can start, and says why when it can't.

```yaml
    harnesses: [codex, claude-code]
    sandbox-commands: [claude-code]
```

Under it, a Run's commands:

- write only the Run's Workspace, its read-write Workspace copies, and its `files:write`
  `additionalDirectories`, plus a temporary folder of the Attempt's own. Without
  `files:write`, they write only that temporary folder.
- never write the Workspace's `.git`, `.codex`, `.agents`, `.aws`, `.claude`, `.cursor`,
  `.opencode`, or `.supertag`, or its read-only and hidden paths. The Worklet commits the Run's
  changes after Claude Code finishes, so a command cannot commit itself.
- cannot read hidden paths, or these credential locations in your home: `~/.ssh`, `~/.aws`,
  `~/.gnupg`, `~/.netrc`, `~/.npmrc`, `~/.pypirc`, `~/.docker`, `~/.kube`, `~/.codex`,
  `~/.claude`, `~/.claude.json`, `~/.config/gh`, `~/.config/opencode`, `~/.supertag`, the
  saved Gateways and deployments of the CLI and desktop app (`~/.config/supertag` and
  `~/.config/ai.supertag.desktop` on Linux, the same names under `~/Library/Application Support`
  on macOS), `~/Library/Keychains`, and everything in the host's state directory beside the Run's
  own checkout, such as the host's credential and other Runs' checkouts. They can read your other
  files. Codex's commands cannot
  read these locations either, nor the Run's copy of the Codex sign-in.
- have no network unless the Run has `web:fetch`, which the lead `init` creates has by default.
  A [network scope](iam.md#network-scopes) limits
  them to its hosts, through the Attempt's egress proxy. They may listen on loopback, so a test
  suite can start a local server.

Claude Code fails the Attempt rather than run a command outside its sandbox, and ignores a
request to skip it. `paths` that narrow Workspace writes are still checked at delivery, as for an
unsandboxed host. Hidden paths are kept from commands, so a Claude Code Run with hidden paths and
`commands:execute` runs on such a host; see
[Path scope enforcement](iam.md#path-scope-enforcement). When both a host with `sandbox-commands`
and one with `allow-unsandboxed-commands` could run a Run with `commands:execute`, the sandboxed
host gets it unless it is busy.

The host needs Claude Code 2.1.323 or later, whose sandbox fixes cases where a command ran
outside it; with an older `claude` the Worklet refuses to start and asks you to run `claude update`.
A host names a harness in `sandbox-commands` or `allow-unsandboxed-commands`, not both, and
cannot combine it with `environment: local-vm`. A host started without supertag.yaml takes
`supertag worklet --sandbox-commands`.

### Network credentials

```yaml
secrets:
  github-token: { environment: GITHUB_PAT }
services:
  laptop:
    type: host
    harnesses: [codex]
    network-credentials:
      github: { secret: github-token, environment: GITHUB_TOKEN }
```

A Permission Set's `web:fetch` grant names a credential by its name, here `github`; see
[Network scopes](iam.md#network-scopes). `secret` names an entry in `secrets`. `environment` is
the variable a Run's commands see, holding a placeholder instead of the secret. The Worker's
egress proxy swaps the placeholder for the secret only in requests the grant allows. Names are
lowercase letters, digits, and `-`. `environment` cannot be a proxy, certificate, `PATH`, or
`HOME` variable, or start with `SUPERTAG_`, `CODEX_`, `GIT_`, or another harness's prefix.

Only the Workers of the host's Codex harness receive the secrets, and the Control Plane learns
only the names. A host started without supertag.yaml takes `supertag worklet --network-credential
github=GITHUB_TOKEN` and reads the value from `SUPERTAG_NETWORK_CREDENTIAL_GITHUB`.

### Workspaces

```yaml
    workspaces:
      app: ~/code/app
      api: { path: ~/code/api, land: patch, setup: npm ci }
      docs: { path: ~/code/docs, land: { merge: agents, push: origin } }
      web: { path: ~/code/web, land: { merge: agents }, check: { command: npm test } }
      handbook: { remote: true }
```

`supertag workspace add PATH` adds a local repository here for you, on the file's only local host
(or `--host NAME`), and applies the change as `supertag up` does.

`{ remote: true }` serves a remote Workspace: a `Workspace` resource on a git server, which the
Worklet reads and pushes itself with a credential the Control Plane grants for each operation. It
takes no `path`, `land`, `setup`, or `check`: the resource's own `land` applies. It may take
`mascc`, which coordinates its Sessions across Worker Hosts; see
[mascc across Worker Hosts](#mascc-across-worker-hosts). `supertag up` warns when its
Control Plane defines no such Workspace yet; create it with `supertag workspace put`. The rest of
this section is about local repositories.

Each Attempt runs in its own checkout of the repository, pinned to an exact commit; a
Session's next Attempt on the same host reuses its previous checkout when it starts from that
Attempt's delivery. `setup` runs in each new checkout, not a reused one, before the harness starts, on the host and outside any harness sandbox,
with a 10-minute limit. `land` says where a Session's changes go. The Worklet writes each Session branch into the repository
itself; `supertag up` runs `push` and `merge` only for a host of the file's own Control Plane.

| `land` | What `supertag up` does |
| --- | --- |
| `local` (default) | The Worklet writes each delivered Run into the repository as the branch `supertag/session/HASH` |
| `patch` | Leaves the repository alone (the Worklet's `--workspace-patch`) |
| `{ push: REMOTE }` | As `local`, then pushes each Session branch to `REMOTE`, one of the repository's git remotes |
| `{ merge: BRANCH }` | As `local`, then merges a Session into the local branch `BRANCH` once its work is reported done |
| `{ merge: BRANCH, push: REMOTE }` | Fast-forwards `BRANCH` to `REMOTE`'s when it is behind, merges as above, then pushes the Session branch and `BRANCH` to `REMOTE` |

It uses the machine's own git configuration and credentials. Branches move only forward: nothing is
force-pushed, and a branch that is checked out is never moved. A merge conflict gives the Session
a follow-up Run that resolves it. See
[Push or merge from your machine](../guides/workspaces.md#push-or-merge-from-your-machine).

`check` needs `land.merge`: `{ command: COMMAND, timeout-seconds: N }` runs `setup` and then
`COMMAND` on each merge before the branch moves, and a failure gives the Session a follow-up Run
instead. `timeout-seconds` is 1 through 14400, 1800 by default. `COMMAND` gets
`SUPERTAG_TAG_ID`, `SUPERTAG_SESSION_ID`, `SUPERTAG_SESSION_KEY`, `SUPERTAG_TARGET_BRANCH`,
`SUPERTAG_SESSION_COMMIT`, and `SUPERTAG_CANDIDATE_COMMIT` in its environment; write them as
`$$SUPERTAG_SESSION_KEY`, because this file [interpolates](#interpolation) a single `$`. See
[Check a merge before it lands](../guides/workspaces.md#check-a-merge-before-it-lands).

`mascc` turns on mascc, a separate tool that records what each agent reads and writes in a
repository and reports overlapping work. It is off unless set. `mascc: true` uses the mascc that
SuperTag's release archive installs beside `supertag`, the version the release pins; `supertag up`
refuses `true` when that file is missing, as in a build from source. `mascc: /ABSOLUTE/PATH` uses
another mascc executable instead. A relative path, or one that is no executable file, is refused.
With it:

- The Worklet attaches each Attempt's checkout of the Workspace to its Session's work in mascc
  (`mascc workspace attach CHECKOUT --repo PATH --base COMMIT --task TAG_ID/SESSION_ID --agent
  TAG_NAME --json`). `COMMIT` is the Workspace's base commit, or the commit of your branch that
  a merge follow-up Run starts with. A Workspace with `land.merge` also passes that branch as
  the target, and the commit the checkout starts from when the repository holds it. A
  Session's first Run also passes a title, which mascc keeps for the Session and
  uses to name its work in other Sessions' warnings: a Work Session's own title, `inbox` for a
  Tag's inbox, and for any other Session the start of that Run's prompt, up to 60 characters.
  Later Runs pass none, and a title is never the Session's ID. A Run someone asked for passes
  their name, never their email address; a Run the machine's own operator
  (`operator:local`) asked for passes no name. The Worklet's flags are `--workspace-mascc ID=PATH` and
  `--workspace-mascc-target ID=BRANCH`.
- A harness that runs in that checkout on the host reports what it does to `mascc hook`, with
  `MASCC_ANSWER=full` set. Claude Code sends its own hook payloads (`mascc hook --agent
  claude-code`); Codex, Cursor, and OpenCode send mascc's harness-neutral events (`mascc hook
  --agent generic`). mascc's
  answer may carry a warning about another Session's work. Nothing else in the answer is
  used: mascc cannot allow or deny a tool call or stop a turn, and a tool call the Tag's
  permissions deny never reaches it. A warning mascc marks as a conflict also lets the Session
  message the Session it names; see [Conflict warnings](coordination.md#conflict-warnings).
  What each harness reports, and when its Tag reads the answer, depends on what the harness
  shows SuperTag:

  | Harness | mascc hears | The Tag reads mascc's answer |
  | --- | --- | --- |
  | Claude Code | Each tool call before and after it runs, each batch of calls, the session's and the prompt's start | With the tool call, as it works |
  | Cursor | The turn's start and end; each file read, write, search, and command before and after it runs. Its web searches and SuperTag's own tools are not reported | With the prompt, and with each tool's result as it works |
  | Codex | The turn's start and end; each command and each file change when Codex starts it and when it ends. Codex reads files with commands, so a read is a command. A start is reported as Codex begins, not before | With the prompt, and as input to the running turn |
  | OpenCode | The turn's start and end; each tool call once it has ended, and each model step's calls together. Nothing is reported before a call runs, so mascc records a write as the whole file: it finds an OpenCode Session's line-level conflicts when `supertag up` has it check, and at landing, not at the tool call | With the prompt only. An answer to a later event reaches nobody; a conflict in it is still recorded, and the Session's next turn is told of it |

  Every tool that changes files is reported as a write of each file it names. For a tool that
  takes a patch, such as OpenCode's `apply_patch`, those are the files the patch adds, updates,
  deletes, or moves a file to. Codex's file changes name their files, a move's new path
  included, and a patch Codex applies through a shell command is reported the same way.

  If a call to mascc fails, the Worker Host's log gets a line for each of an Attempt's first five
  failing calls and counts the rest, and the Attempt runs as it would without mascc.

  Codex, Cursor, and OpenCode report as one mascc session per Session, the same in every turn,
  so a warning mascc holds when a turn ends reaches the Session's next turn. A harness in a sandbox
  reports nothing, and neither does one on a remote Workspace unless its Worker Hosts coordinate
  it ([mascc across Worker Hosts](#mascc-across-worker-hosts)). The Worker Host's log gets
  one line for each Attempt with the number of calls, how many failed, how many answers
  reached the Tag, how many warnings they listed, how many conflicts SuperTag recorded, and how
  long the calls took.
- Deny and ask rules in the repository's mascc policy do not apply to Tags. A Tag's Permission
  Sets decide each tool call, and SuperTag drops a decision in mascc's answer. The log line
  counts them as `decisions_ignored=N`, so a count above zero means the policy has such rules
  and they had no effect.
- `supertag up` tells mascc of each Session it merges (`mascc land --record COMMIT --task
  TAG_ID/SESSION_ID`). A check can name the same Session to mascc with `$$SUPERTAG_SESSION_KEY`.
- After `supertag up` moves the `land.merge` branch itself, by merging a Session or by catching
  the branch up with its remote, it runs `mascc check --all --warn --quiet --coalesce` in the
  repository. mascc then compares every open Session's work with the branch as it is now and
  queues what it finds as warnings. mascc's own git hooks do this after a merge you make; the
  way `supertag up` moves a branch runs no hook.
- About once a minute `supertag up` reads the warnings mascc holds for Sessions that are not
  running (`mascc findings --all --attached --since CURSOR --json`; reading marks nothing
  delivered). For each warning mascc marks as a conflict and would interrupt the agent with,
  SuperTag records the conflict and wakes that Session once; see
  [Conflict warnings](coordination.md#conflict-warnings). Other warnings wait for the Session's
  next turn, where mascc tells them itself. `supertag up` keeps its place in the feed in
  memory: after a restart it reads the feed from the start, and no Session is woken twice.
- When an Attempt ends with its Session waiting on a person, for an approval or for an
  answer to a question, the Worker Host runs `mascc workspace hold --task TAG_ID/SESSION_ID
  --reason "waiting on a person"`. The reason names the approver instead when exactly one
  operator may decide, by operator ID and never by email address. mascc keeps the Session's
  locks meanwhile and tells other Sessions that it is paused and why. The Session's next turn
  resumes it; SuperTag sends no resume. A Session mascc has no open work for is not held.

Each call gets 10 seconds and only the Worker Host's own `PATH` and `HOME` from the
environment, whichever harness the Tag runs on. A call that fails or runs out of time is logged
and changes nothing else: the Attempt runs and the merge stands.
mascc keeps its records in its own store and writes nothing into a checkout.

### mascc across Worker Hosts

Sessions of one remote Workspace often run on different Worker Hosts, the machines that run
Runs. mascc can still warn one Session about another's work there. Each host keeps its own
mascc store, and the hosts exchange their records through refs under `refs/mascc/` on the
Workspace's own git remote. It needs two settings:

- The Workspace resource opts in, with `mascc` in its manifest or `--mascc full|metadata` on
  `supertag workspace put`. Without it, the Control Plane grants no access for the exchange.
- Each Worker Host that should take part maps the Workspace with mascc:

  ```yaml
      workspaces:
        handbook: { remote: true, mascc: true }
  ```

  A host without `mascc` attaches nothing and exchanges nothing, so its Sessions are invisible
  to the others.

```yaml
kind: Workspace
metadata: { name: handbook }
spec:
  remote: https://github.com/acme/handbook.git
  credential: handbook-app
  land: { merge: main }
  mascc: { content: full }   # or metadata
```

`content` says what mascc may push to the remote about each Session's work:

| `content` | What other hosts read on the remote |
| --- | --- |
| `full` (default) | Paths and line ranges, prompts, commands, tool output, and each open Session's uncommitted changes as commits under `refs/mascc/wip/` |
| `metadata` | Paths, line ranges, blob IDs, and symbol names. No file content, prompts, commands, or output |

Anyone who can fetch the remote can fetch `refs/mascc/*`; a plain clone doesn't. On a public
repository, `full` publishes your Tags' prompts, commands, tool output, and unfinished work. Use
`metadata` there, or a private repository.

The Worklet, the program on each Worker Host that runs Runs, does the exchange. Workers and
harnesses never do:

- When a checkout is attached, it starts one exchange in the background, so the turn's first
  tool calls see the other hosts' work.
- Every 45 seconds while an Attempt attached to the store runs on the host.
- Once when an Attempt finishes, for up to 30 seconds, before the host reports it.

When the last Attempt finishes, the Worklet keeps checking for changes every 45 seconds
while it holds a current delivery with open work in mascc. Sessions on the same remote share
one poll per Worker Host. The Worklet fetches into its local mirror and runs
`mascc sync --once --refs-in DIR`. The idle poll pushes nothing and wakes no Session.
The next agent hook can deliver a warning that mascc queued while the Session was idle.

For each idle poll the Control Plane checks that the Worker Host still holds the Session's
latest accepted changes, still serves the Tag and still has access to the same Workspace
revision. It grants a read using the existing Workspace Credential. A token or SSH key may
have wider permissions. The Worklet uses it only to fetch. There is no additional Git setup
on the Worker Host.

The Worklet saves delivery identifiers and repository locations beside the store so it can
resume polling after restart. It saves no credential there. A lost binding, a superseding
delivery on another host or a completed merge ends that delivery's authorization. A failed
fetch leaves the previous view in place until a later exchange succeeds. After a binding is
restored, a new successful turn can start watching the Session again.

Each active exchange fetches the remote's `refs/mascc/hosts/*` and `refs/mascc/wip/*` with a credential
the Control Plane grants for a running Attempt of the Workspace. The host keeps that
credential in memory and reuses it until shortly before it expires. It then hands the refs to
mascc (`mascc sync --once --refs-in DIR --refs-out DIR`) and pushes what mascc wrote in one
atomic push. The host pushes only its own log, `refs/mascc/hosts/HOST/log`, and work in
progress, `refs/mascc/wip/ID`, whatever the credential allows. Nothing is force-pushed. A refused
push is tried again at the next exchange. mascc itself never reaches the network or sees a
credential.

Every mascc call for such a Workspace also gets `MASCC_STORE`, `MASCC_MACHINE`,
`MASCC_REMOTE_ID`, and `MASCC_SYNC_CONTENT`. The store lives under the Worklet's state directory,
one per remote, and `HOST` is `st-` and a hash of the Control Plane's address, then a hash of
the Worker Host's ID. Checkouts attach with the Workspace's own copy of the repository on the
host as `--repo`, and with the Workspace's `land.merge` branch as the target. When the host lands
a Session's merge, it tells mascc (`mascc land --record COMMIT --task TAG_ID/SESSION_ID --target
BRANCH`). A remote Workspace gets no mascc landing check.

At start, the Worklet runs `mascc version --json` once for each mascc a remote Workspace names,
whether `true` or a path. It does not use a mascc for them, and logs one line, when its git is
unusable or it lacks a feature SuperTag uses: `sync-remote-id`, `sync-refs-in-git-dir`, and
`land-record-unknown-commit`. The mascc that ships with SuperTag has all three.

The store holds this host's own records, and the other hosts know this host by them. Keep the
Worker Host's state directory on lasting storage. When the host runs in a container, put the
state directory on a Docker volume, such as `docker run -v supertag-host:/var/lib/supertag-host
...` with `--state-directory /var/lib/supertag-host`, so the store survives a restart or a new
container. Keep it off the container's own filesystem: overlayfs can reuse an inode at once, so
mascc can't tell a new directory from one it already knows.

## Secrets

```yaml
secrets:
  db-password: { environment: PGPASSWORD }
  laptop-key: { file: ~/laptop.key }
```

A secret is read from a variable in the environment or `env_file`, or from an owner-only file. A
service refers to it by name. SuperTag never writes a secret value into this file, a service
unit, or a log.

### Interpolation

`${VAR}` or `$VAR` in a value is replaced from the environment or `env_file`; `$$` is a literal
`$`. `supertag config` shows the resolved file with secrets still as references.

## Provision resources

`provision` creates resources the local Control Plane should start with. It lists manifest files
or directories, relative to this file, and inline manifests in the
[resource manifest format](../operations/resources.md):

```yaml
services:
  control-plane:
    type: control-plane
    provision:
      - ~/acme/org.yaml
      - apiVersion: supertag/v1
        kind: Tag
        metadata: { name: lead }
        spec: { roles: [lead] }
```

On every `supertag up`, SuperTag waits for the Control Plane to become healthy, then creates each
listed resource that is missing. It deletes nothing, and changes an existing resource in only two
ways, both additive:

- An existing Role gains each Permission Set, Context Set and [Resource Set](resource-sets.md) its manifest lists that it lacks.
  This is how a later `supertag init` gives an existing lead Role the `skills` Context Set. A Set
  you remove from the Role by hand comes back on the next `up` while the file still lists it, so
  remove it from the file too.
- An existing Tag gains each Role its manifest lists that the same `up` creates.

Neither removes a Set or a Role, and nothing else about an existing resource changes. So an
edit to a manifest listed here, such as a permission added to a Permission Set, does nothing to
a resource that already exists. `supertag up` says so in its log, which `supertag logs` shows:
it names each resource that differs from its manifest. Apply the edit with
`supertag apply -f FILE`; for an inline manifest, put it in a file of its own first. When
`apply` refuses because another manager owns a field, such as `cli` for a resource a command
last wrote, run `supertag apply -f FILE --force-conflicts` to take the field over. Runs already accepted keep the policy they were admitted with; later
Runs see the added Sets. Provisioned resources belong to the apply set `provision`.

## Service units

`restart: unless-stopped` makes `supertag up` install a per-user service unit, launchd on macOS
and systemd on Linux. The unit runs the supervisor and starts it again after a failure or a
login. `supertag down` stops it; `supertag down --remove-services` uninstalls it. On Linux, run
`loginctl enable-linger $USER` once to keep it running while you are logged out.

A unit does not inherit your shell's environment. Put provider keys and other variables it needs
in `~/.supertag/.env` or a secret file. When your shell holds a variable the unit cannot see,
`supertag up` prints a warning naming it instead of restarting the service.

## Where things live

All local state lives in `~/.supertag/`, or the directory `SUPERTAG_STATE_DIR` names:

```text
supertag.yaml          the services file
.env                   optional; loaded by the env_file default
runtime.sqlite3        the local Control Plane's SQLite database
credentials.json       the file credential vault: the local operator credential and surface secrets
logs/                  supervisor, control-plane, gateway, and hosts/ logs
hosts/NAME/            each host service's own state directory
```

Each host service keeps its credential, execution journal, checkouts, and the artifacts,
Workspace deliveries, and Session checkpoints its Runs produce in its own state directory,
`hosts/NAME/`. Its Worklet keeps one journal there, with a directory for each slot of its Worker
pool; see [The execution journal](worker.md#the-execution-journal). The Control Plane stores none of those bytes. See [Credential storage](credential-storage.md).

## Credentials

The local Control Plane accepts this machine's local operator credential, a random token stored
in `credentials.json`. Operator commands that name no other Control Plane use it. A host
service never connects with it: it only enrolls the host, which then connects with its own
credential. Neither credential is printed or logged.
