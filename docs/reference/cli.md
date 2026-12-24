# CLI reference

The help of `supertag` and of every visible command. For a run-oriented tour, see
[Use the CLI](../operations/cli.md).

Generated from the CLI's help and checked by `core/crates/cli/tests/cli_help.rs`. Do not
edit by hand: change the command's help, then rerun that test with
`SUPERTAG_UPDATE_CLI_REFERENCE=1`.

## `supertag`

```text
Usage: supertag [OPTIONS] [COMMAND]

Commands:
  init               Set up SuperTag on this machine, or add what an existing setup is missing; in a git repository, also add it as a Workspace with a lead Tag
  up                 Start local services or configured Worker Hosts in the background and return when ready
  tui                Open the terminal UI; plain supertag opens it too
  message            Send a message to your conversation with a Tag and print its reply
  status             Show Worker Hosts, Tags, unfinished Projects, and the operator inbox
  ps                 List this machine's SuperTag services and the Workers each Worklet runs
  logs               Print this machine's service logs
  down               Stop this machine's SuperTag services, draining local Worker Hosts first
  health             Check a public or private gRPC service using the configured TLS trust
  setup              Prepare a deployment of the Control Plane and Gateway, or connect a collaboration surface account
  check              Validate a deployment's configuration without connecting
  verify             Check a running deployment through its public Control Plane endpoint
  deploy             Deploy the Control Plane and its optional Gateway from supertag-deploy.yaml, wait until it is healthy, and print its URL
  diff               Preview an organization manifest through the Control Plane
  apply              Apply an organization manifest through the Control Plane
  workspace          Add local git repositories as Workspaces, declare remote Workspaces on any git server and their Workspace Credentials, and check them
  reply              Resolve uncertain connector replies from provider evidence
  role               Define reusable Roles: purpose, responsibilities, instructions, success, Permission Sets, and Context Sets
  role-assignment    Assign Roles to Tags and deactivate assignments
  permission-set     Define reusable Permission Sets and apply them at surface locations
  context-set        Define reusable Context Sets and apply them at surface locations
  resource-set       Define shared resource limits and inspect usage
  surface-account    Record verified connector accounts for surface policy
  surface-location   Bind a connector account's locations to a Tag and its policy
  host               Enroll, drain, resume, bind, and revoke Worker Hosts, and rotate their credentials
  placement          Choose which labelled Worker Hosts run a Tag, and explain waiting Runs
  question           Answer questions a Tag sends to your inbox
  approval           Approve or deny actions waiting on an operator, or on you for your own personal Tag
  mcp                List this host's catalog MCP servers and log in to OAuth servers
  mailbox-grant      Manage permission to send direct messages between Tags
  operator-token     Issue, rotate, and revoke named Operator Tokens. Admin operator token only
  audit              List recorded operator changes, newest first, with actor, action, target, and outcome
  team               Manage Teams and read their Workstream posts
  sign-in            Check that a harness's Worker Host credentials work, and say how to sign in when not
  export             Write every row of the Control Plane's database to a file, read in one snapshot while it runs
  import             Load a file that supertag export wrote into an empty database, creating its schema first
  version            Print this CLI's version and the version of the running local services
  update             Install the latest SuperTag release, or the one --version names, and restart the local services on it
  config             Print the resolved supertag.yaml that supertag up runs
  control-plane      Run the Control Plane: the public API for operator clients, Worker Hosts, and Gateways, and the service that stores work and schedules execution
  messaging-service  Run messages between Tags as a service of its own, beside a Control Plane and over the same database (SUPERTAG_DATABASE_URL). A Control Plane serves them itself, so most deployments need none. Set SUPERTAG_MESSAGING_ENDPOINT on the Control Plane to this service's URL to send Attempts here
  gateway            Run a Gateway: the endpoint clients and operators connect to, which forwards their calls to the Control Plane, and collaboration surface webhooks and connections, reply delivery, and operator notifications as gateway:NAME. Or enroll, revoke, and rotate the credentials of Gateways
  worklet            Run this Worker Host's Worklet, which connects the host and runs accepted Runs
  client             Revoke client devices and rotate their credentials
  auth-key           Create and revoke Auth Keys that enroll Worker Hosts and Gateways
  user               Admit people as Users: one invite key joins all of a User's devices and Worker Hosts
  connect            Save a Gateway under a name for `--gateway NAME`. Reads one secret from SUPERTAG_OPERATOR_TOKEN, or from standard input when that is not set, with a masked prompt in a terminal: an operator token is checked and saved; a User's invite key (stak_...) enrolls this device as client:NAME and saves only the resulting credential. With --keep-credential it reads no secret and points a saved Gateway at a new URL
  disconnect         Forget a Gateway saved with `supertag connect`: remove it and its credential from this device. Its enrolled client stays until an operator revokes it. A Gateway saved in the desktop app is removed there
  tag                Set up and retire Tags
  run                Submit, cancel, and steer Runs, and read their events, usage, and published results
  volume             Register Volumes and copy immutable artifact files into explicitly mapped storage
  workspace-volume   Register a Volume whose files Runs receive as Workspace copies
  session            Close a Work Session, or move a Session to another provider account
  schedule           Wake a Tag later in your conversation with it, or pause and resume a Schedule
  trigger            Manage signed event sources, test a Trigger, or inspect deliveries
  input              Resolve a message whose delivery to a running Run is uncertain
  test               Check operator settings by sending a sample
  spend              Report recorded spend by Project, Tag, day, or Team
  metrics            Read an operational snapshot: resource and Run counts, usage, Worker Host capacity, Mailbox and reply backlogs, and how Tags' memory is used on this machine's Worker Hosts
  get                Read one resource by kind and ID, or list a kind, as JSON
  describe           Describe one resource in readable text
  delete             Delete one resource by kind and ID
  watch              Stream change notices, reconnecting from the last resume token
  outcome            Set a measurable goal, record observations and check the result
  project            Manage a Project and inspect its owner's work
  help               Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>  Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app, for the operator command that follows, or for the terminal UI when no command follows
  -h, --help                Print help
  -V, --version             Print version
```

## `supertag init`

```text
Set up SuperTag on this machine, or add what an existing setup is missing; in a git repository, also add it as a Workspace with a lead Tag

Usage: supertag init [OPTIONS]

Options:
  -y, --yes
          Accept every default without asking
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
      --directory <PATH>
          The git repository to add as a Workspace, instead of the current directory
      --harness <HARNESS>
          The harness the lead Tag runs on, instead of the first signed-in one. Applies to a new setup only: another repository's Tag uses the lead's harness. With --check, check only this harness [possible values: codex, claude-code, opencode]
      --model <PROVIDER/MODEL>
          The lead's model with --harness opencode, as OpenCode writes it: provider/model, such as opencode-go/glm-5.3. Without it, init offers the models opencode models lists
      --check
          Check this machine and folder without changing anything: whether the folder is a git repository, which harnesses are installed and signed in, and whether SuperTag is set up. Prints a readable report, or one JSON object with --json
      --json
          Print the result as one JSON object, and progress on standard error. Use it with --check or --yes
  -h, --help
          Print help
```

## `supertag up`

```text
Start local services or configured Worker Hosts in the background and return when ready.

With --foreground, supervise them in this terminal until interrupted. A service with restart: unless-stopped makes up install a per-user service unit (launchd on macOS, systemd on Linux) that runs the supervisor and starts it again after a failure or login.

Running services are left alone when nothing changed. When only hosts changed, up starts the new ones, stops the removed ones, and restarts each changed one after its running Attempts finish; the other services keep running. A changed Control Plane, Gateway or file-wide setting restarts every service once no Attempt runs; so does another build of SuperTag, such as the release before an upgrade, which up stops and starts again with this CLI's executable. A state directory has one supervisor: `supertag up --foreground`, as a service unit runs it, refuses to start while another supervisor runs on the same state directory and says to run `supertag up` or `supertag down` instead. After a supervisor stops without stopping its services, such as when it crashed, the next one starts once those services have exited.

~/.supertag always runs a local Control Plane and Gateway: when its supertag.yaml has no local Control Plane, up adds the one supertag init writes and prints that it did. A file with comments or variables is left alone, and up names the entry to add.

Usage: supertag up [OPTIONS]

Options:
  -f, --file <FILE>
          Service configuration, otherwise STATE_DIRECTORY/supertag.yaml when present

      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)

      --foreground
          Run in this terminal with each service's logs here until interrupted

      --force
          Stop and restart changed services at once, without waiting for running Attempts

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag tui`

```text
Open the terminal UI; plain supertag opens it too.

Starts supertag-tui from the directory this command is installed in, after checking that it is from the same release. The terminal UI connects on its own: to the Gateway named here, else to the one it used last, else to this machine's local services.

Usage: supertag tui [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a saved Gateway. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN

      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory

      --binary <BINARY>
          Terminal UI executable, instead of supertag-tui beside this command. Also reads SUPERTAG_TUI_BINARY

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag message`

```text
Send a message to your conversation with a Tag and print its reply.

The conversation is the one the terminal UI and the desktop app show, so a message sent here appears there, and a message sent there continues here. The command waits for the reply, printing the Tag's messages as they arrive, and fails when the turn fails.

Usage: supertag message [OPTIONS] <TAG> [TEXT]

Arguments:
  <TAG>
          Tag to message, by ID

  [TEXT]
          What to say. Without it, the message is read from standard input

Options:
      --no-wait
          Return once the message is accepted, without waiting for the reply

      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN

      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag status`

```text
Show Worker Hosts, Tags, unfinished Projects, and the operator inbox

Usage: supertag status [OPTIONS]

Options:
      --gateway <GATEWAY>
          Remote Gateway URL or saved name; a URL reads SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag ps`

```text
List this machine's SuperTag services and the Workers each Worklet runs

Usage: supertag ps [OPTIONS]

Options:
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
  -f, --file <FILE>
          supertag.yaml, or a directory that holds one
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag logs`

```text
Print this machine's service logs

Usage: supertag logs [OPTIONS] [SERVICES]...

Arguments:
  [SERVICES]...  Services to show: supervisor, control-plane, gateway, or a host (default: all)

Options:
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
  -f, --follow
          Keep printing new lines until interrupted
      --file <FILE>
          supertag.yaml, or a directory that holds one
  -h, --help
          Print help
```

## `supertag down`

```text
Stop this machine's SuperTag services, draining local Worker Hosts first.

When the Control Plane cannot be reached or speaks another protocol, as after an upgrade, down stops the services without draining. Worklets still stop gracefully, and their running Attempts follow the recovery rules.

Usage: supertag down [OPTIONS]

Options:
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)

  -f, --file <FILE>
          supertag.yaml, or a directory that holds one, naming the service unit to remove

      --remove-services
          Also uninstall the per-user service unit

      --force
          Do not wait for running Attempts

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag health`

```text
Check a public or private gRPC service using the configured TLS trust

Usage: supertag health [OPTIONS] --endpoint <ENDPOINT>

Options:
      --endpoint <ENDPOINT>
          Control Plane or Gateway endpoint
      --service <SERVICE>
          Fully qualified gRPC service name; an empty string checks overall server status [default: supertag.runtime.v2.Operator]
      --timeout-seconds <TIMEOUT_SECONDS>
          Bound the entire connection and health request [default: 5]
  -h, --help
          Print help
```

## `supertag setup`

```text
Prepare a deployment of the Control Plane and Gateway, or connect a collaboration surface account

Usage: supertag setup <COMMAND>

Commands:
  deployment  Write private per-role environment files for a hosted deployment
  surface     Connect a Slack, GitHub, Lark, Linear, or Microsoft Teams account, or a mailbox
  help        Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag setup deployment`

```text
Write private per-role environment files for a hosted deployment

Usage: supertag setup deployment [OPTIONS] <PLATFORM>

Arguments:
  <PLATFORM>
          Possible values:
          - compose:    Docker Compose on your own server: deploy/compose.native.yaml
          - cloudflare: A Cloudflare Worker in front of one Container that runs the Control Plane and the optional Gateway: deploy/cloudflare
          - modal:      A Modal app whose web endpoint carries the tunnel to one container that runs the Control Plane and the optional Gateway: deploy/modal

Options:
      --credential-vault <CREDENTIAL_VAULT>
          Where the services read collaboration surface, Workspace, and Volume credentials: `file` on the service's disk, `env` from the platform's own secrets, or `vault` from HashiCorp Vault. Defaults to env on Cloudflare and Modal, and to file elsewhere

          Possible values:
          - file:  A private file on the service's persistent disk
          - env:   The platform's own secrets: environment variables that `supertag gateway credential export` writes into the service files. Read-only for the services, so a credential change needs the secret updated and a redeploy
          - vault: HashiCorp Vault KV v2, from VAULT_ADDR and VAULT_TOKEN

      --output <OUTPUT>
          New private directory for the environment files
          
          [default: supertag-deployment]

      --non-interactive
          Fail instead of prompting when a required value is missing

  -h, --help
          Print help (see a summary with '-h')

Setup reads SUPERTAG_DATABASE_URL, SUPERTAG_GATEWAY_CREDENTIAL, SUPERTAG_OPERATOR_TOKEN, SUPERTAG_OPERATOR_PRINCIPAL, and, with --credential-vault vault, VAULT_* from the environment and prompts for missing required values (secrets are masked). Tokens that are not supplied are generated. Secrets are never accepted as flags or printed. Compose generates its own PostgreSQL password when SUPERTAG_DATABASE_URL is not set. Cloudflare and Modal have no disk for the file credential vault, so they default to env. Setup never replaces an existing directory. Upload the files through your provider's secret controls; do not shell-source them.
```

## `supertag setup surface`

```text
Connect a Slack, GitHub, Lark, Linear, or Microsoft Teams account, or a mailbox

Usage: supertag setup surface <COMMAND>

Commands:
  slack   Enroll a Slack app: its bot token, and its app-level token for Socket Mode (default) or its signing secret for HTTP events
  github  Enroll a GitHub fine-grained token (default) or, with --auth app, a GitHub App
  linear  Enroll a Linear workspace API key and webhook signing secret
  lark    Enroll a Lark or Feishu app for long-connection events and thread replies
  teams   Enroll the Microsoft Entra application and tenant of a Teams bot
  email   Give a Tag a mailbox: log in over IMAP and SMTP, then save it for the local Gateway
  help    Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag setup surface slack`

```text
Enroll a Slack app: its bot token, and its app-level token for Socket Mode (default) or its signing secret for HTTP events

Usage: supertag setup surface slack [OPTIONS]

Options:
      --name <NAME>
          The Surface Account name, used in supertag.yaml and the credential vault. Defaults to the provider name
      --serving-gateway <NAME>
          The enrolled Gateway that serves the account, by the NAME of gateway:NAME. The local services' Gateway is local [default: local]
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
      --listen <LISTEN>
          Loopback address of the Slack webhook listener on the local Gateway (http only)
      --transport <TRANSPORT>
          Event transport: an outbound Socket Mode connection, or signed webhooks over HTTP [default: socket] [possible values: socket, http]
  -h, --help
          Print help

Guide: docs/surfaces/slack.md (app manifest: docs/surfaces/slack-app-manifest.yaml)

Optional environment variables:
  SLACK_BOT_TOKEN
  SLACK_APP_TOKEN (socket)
  SLACK_SIGNING_SECRET (http)
```

## `supertag setup surface github`

```text
Enroll a GitHub fine-grained token (default) or, with --auth app, a GitHub App

Usage: supertag setup surface github [OPTIONS]

Options:
      --name <NAME>
          The Surface Account name, used in supertag.yaml and the credential vault. Defaults to the provider name
      --serving-gateway <NAME>
          The enrolled Gateway that serves the account, by the NAME of gateway:NAME. The local services' Gateway is local [default: local]
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
      --listen <LISTEN>
          Loopback address of this account's webhook listener on the local Gateway
      --auth <AUTH>
          How SuperTag authenticates to GitHub: a personal access token or a GitHub App [default: token] [possible values: token, app]
      --webhook
          With token authentication, also enroll a repository webhook secret
  -h, --help
          Print help

With token authentication, --webhook also enrolls a repository webhook secret.
Guide: docs/surfaces/github.md

Optional environment variables:
  SUPERTAG_GITHUB_TOKEN
  GITHUB_APP_ID
  GITHUB_INSTALLATION_ID
  GITHUB_PRIVATE_KEY_PATH
  GITHUB_WEBHOOK_SECRET
```

## `supertag setup surface linear`

```text
Enroll a Linear workspace API key and webhook signing secret

Usage: supertag setup surface linear [OPTIONS]

Options:
      --name <NAME>
          The Surface Account name, used in supertag.yaml and the credential vault. Defaults to the provider name
      --serving-gateway <NAME>
          The enrolled Gateway that serves the account, by the NAME of gateway:NAME. The local services' Gateway is local [default: local]
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
      --listen <LISTEN>
          Loopback address of this account's webhook listener on the local Gateway
  -h, --help
          Print help

Team locations and webhooks are configured separately.
Guide: docs/surfaces/linear.md

Optional environment variables:
  LINEAR_API_KEY
  LINEAR_WEBHOOK_SECRET
```

## `supertag setup surface lark`

```text
Enroll a Lark or Feishu app for long-connection events and thread replies

Usage: supertag setup surface lark [OPTIONS]

Options:
      --name <NAME>
          The Surface Account name, used in supertag.yaml and the credential vault. Defaults to the provider name
      --serving-gateway <NAME>
          The enrolled Gateway that serves the account, by the NAME of gateway:NAME. The local services' Gateway is local [default: local]
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
      --domain <DOMAIN>
          The app's platform: Lark, or Feishu in mainland China [default: lark] [possible values: lark, feishu]
  -h, --help
          Print help

Create and publish the app separately. Guide: docs/surfaces/lark.md

Optional environment variables:
  LARK_APP_ID
  LARK_APP_SECRET
  LARK_TENANT_KEY
```

## `supertag setup surface teams`

```text
Enroll the Microsoft Entra application and tenant of a Teams bot

Usage: supertag setup surface teams [OPTIONS]

Options:
      --name <NAME>
          The Surface Account name, used in supertag.yaml and the credential vault. Defaults to the provider name
      --serving-gateway <NAME>
          The enrolled Gateway that serves the account, by the NAME of gateway:NAME. The local services' Gateway is local [default: local]
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
      --listen <LISTEN>
          Loopback address of this account's webhook listener on the local Gateway
  -h, --help
          Print help

Create and install the Teams app separately. Guide: docs/surfaces/teams.md

Optional environment variables:
  TEAMS_APP_ID
  TEAMS_APP_SECRET
  TEAMS_TENANT_ID
  TEAMS_TENANT_NAME
```

## `supertag setup surface email`

```text
Give a Tag a mailbox: log in over IMAP and SMTP, then save it for the local Gateway

Usage: supertag setup surface email [OPTIONS] --tag <TAG> --address <ADDRESS> --imap <HOST:PORT> --smtp <HOST:PORT> --authentication-results <AUTHSERV_ID> --allowed-sender <ADDRESS|@DOMAIN>

Options:
      --name <NAME>
          The surface's name in supertag.yaml and the credential vault [default: email]
      --tag <TAG>
          The Tag the mailbox belongs to
      --address <ADDRESS>
          The mailbox's address, which is also its IMAP and SMTP user name
      --imap <HOST:PORT>
          IMAP server as HOST:PORT. It must speak TLS from the first byte (usually port 993)
      --smtp <HOST:PORT>
          SMTP submission server as HOST:PORT: TLS from the first byte on port 465, STARTTLS on any other port (usually 587)
      --authentication-results <AUTHSERV_ID>
          The name the mailbox provider writes Authentication-Results headers under, such as mx.google.com. Mail is admitted only when a header under this name reports dmarc=pass
      --allowed-sender <ADDRESS|@DOMAIN>
          An address, or @DOMAIN, that may write to the Tag. Repeat for more
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
  -h, --help
          Print help

The password is prompted for, and stored in the credential vault only.
Guide: docs/surfaces/email.md

Optional environment variables:
  EMAIL_PASSWORD
```

## `supertag check`

```text
Validate a deployment's configuration without connecting

Usage: supertag check <COMMAND>

Commands:
  deployment  Validate a deployment's environment files without connecting
  help        Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag check deployment`

```text
Validate a deployment's environment files without connecting

Usage: supertag check deployment [OPTIONS] <PLATFORM>

Arguments:
  <PLATFORM>
          Possible values:
          - compose:    Docker Compose on your own server: deploy/compose.native.yaml
          - cloudflare: A Cloudflare Worker in front of one Container that runs the Control Plane and the optional Gateway: deploy/cloudflare
          - modal:      A Modal app whose web endpoint carries the tunnel to one container that runs the Control Plane and the optional Gateway: deploy/modal

Options:
      --directory <DIRECTORY>
          Directory written by `supertag setup deployment`
          
          [default: supertag-deployment]

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag verify`

```text
Check a running deployment through its public Control Plane endpoint

Usage: supertag verify <COMMAND>

Commands:
  deployment  Check a deployed Control Plane: health, authentication, and readiness
  help        Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag verify deployment`

```text
Check a deployed Control Plane: health, authentication, and readiness

Usage: supertag verify deployment [OPTIONS] <URL>

Arguments:
  <URL>  The Control Plane's public https:// URL, with a path when a platform edge serves it under one

Options:
      --env-file <ENV_FILE>  Private env file that holds SUPERTAG_OPERATOR_TOKEN
      --require-ready        Fail unless at least one Worker Host is ready
  -h, --help                 Print help

The operator token comes from SUPERTAG_OPERATOR_TOKEN or --env-file (the operator.env setup wrote). Use SUPERTAG_SERVER_CA_FILE when the Control Plane's certificate comes from a private CA, and SUPERTAG_CLIENT_CERT_FILE and SUPERTAG_CLIENT_KEY_FILE when the Control Plane requires client certificates. Verification registers no Worker Host and runs no Run.
```

## `supertag deploy`

```text
Deploy the Control Plane and its optional Gateway from supertag-deploy.yaml, wait until it is healthy, and print its URL.

Running it again with nothing changed only rolls the same deployment out again: it creates no secret that exists and never replaces one.

Usage: supertag deploy [OPTIONS]
       supertag deploy <COMMAND>

Commands:
  init    Write a starting supertag-deploy.yaml for a deployment target
  check   Check that this machine can deploy, without changing anything
  status  Report what the target runs now: whether it is deployed, its endpoint and health, the running SuperTag release, the names of its secrets, and its TLS mode; with a CA file, whether that file belongs to the deployed certificate
  down    Stop the deployment, and with --delete-data delete what it keeps
  secret  Set, list, and remove the deployment's secrets in the target's secret store
  help    Print this message or the help of the given subcommand(s)

Options:
      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

      --non-interactive
          Fail instead of prompting when a required secret is not stored yet

      --renew-certificate
          Self-hosted targets only: issue a new certificate authority and certificate (or publish the provided files again), replacing the stored ones. Every client and Worker Host then needs the new CA file

      --dry-run
          Print what a deploy would do and stop: the image by digest, the endpoint, each secret it would create or keep, what happens to the certificate, and what would roll out. Creates nothing

      --wait-seconds <WAIT_SECONDS>
          How long to wait for the deployment to become healthy
          
          [default: 300]

  -h, --help
          Print help (see a summary with '-h')

Reads supertag-deploy.yaml from the current directory; `supertag deploy init TARGET` writes one. The file holds no secret. The first deploy generates the admin Operator Token and the Gateway's credential straight into the target's secret store. Hosted targets (Modal) end TLS at the platform's edge with its public certificate, so clients use the printed https:// URL with no CA file. It asks for SUPERTAG_DATABASE_URL, or reads it from the environment, when the store does not hold it yet. Later deploys change no secret. In CI, give the target's own credentials (Modal: MODAL_TOKEN_ID and MODAL_TOKEN_SECRET) and optionally SUPERTAG_OPERATOR_TOKEN, without which only the checks that need no credential run.
```

## `supertag deploy init`

```text
Write a starting supertag-deploy.yaml for a deployment target

Usage: supertag deploy init [OPTIONS] <TARGET>

Arguments:
  <TARGET>  The deployment target: modal

Options:
      --config <FILE>  The deployment configuration (default: supertag-deploy.yaml in the current directory)
  -h, --help           Print help
```

## `supertag deploy check`

```text
Check that this machine can deploy, without changing anything.

Checks that the target's tooling is present and signed in to the account the configuration names, that the configuration is valid, and which secrets the target holds: for each missing one, whether deploy would generate it or how to supply it. Every deploy runs the same checks first. Prints one line per problem and fails when there is one.

Usage: supertag deploy check [OPTIONS]

Options:
      --non-interactive
          Treat a secret deploy would ask for at a terminal as missing

      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag deploy status`

```text
Report what the target runs now: whether it is deployed, its endpoint and health, the running SuperTag release, the names of its secrets, and its TLS mode; with a CA file, whether that file belongs to the deployed certificate.

The target is asked each time; this machine's files are only compared with it. Prints JSON, and fails only when the target cannot be asked.

Usage: supertag deploy status [OPTIONS]

Options:
      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag deploy down`

```text
Stop the deployment, and with --delete-data delete what it keeps.

Stops the services deploy rolled out and removes the Gateway deploy saved for this CLI. The secrets, the volume the services keep their state on, and this machine's private files for the deployment stay, so `supertag deploy` starts it again as it was. The database is yours: it is never touched.

Usage: supertag deploy down [OPTIONS]

Options:
      --delete-data
          Also delete the deployment's secrets (the admin Operator Token, the Gateway's credential, SUPERTAG_DATABASE_URL, the pushed credentials, and every one set with `supertag deploy secret set`), its volume, and this machine's private files for it. A later deploy starts a new deployment

      --dry-run
          Print what would be stopped, deleted, and kept, and stop. Changes nothing

      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag deploy secret`

```text
Set, list, and remove the deployment's secrets in the target's secret store

Usage: supertag deploy secret [OPTIONS] <COMMAND>

Commands:
  set    Store one secret the services read from their environment, from standard input
  list   Print the names of the deployment's secrets, never a value
  unset  Remove one secret
  push   Upload the surface, Workspace, and Volume credentials stored on this machine
  help   Print this message or the help of the given subcommand(s)

Options:
      --config <FILE>  The deployment configuration (default: supertag-deploy.yaml in the current directory)
  -h, --help           Print help
```

## `supertag deploy secret set`

```text
Store one secret the services read from their environment, from standard input.

For example SUPERTAG_DATABASE_URL, or a connector's token. The value comes from standard input (a masked prompt in a terminal) and is never printed or accepted as an argument. Run `supertag deploy` afterwards: the services read secrets only when they start.

Usage: supertag deploy secret set [OPTIONS] <NAME>

Arguments:
  <NAME>
          The environment variable's name

Options:
      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag deploy secret list`

```text
Print the names of the deployment's secrets, never a value

Usage: supertag deploy secret list [OPTIONS]

Options:
      --config <FILE>  The deployment configuration (default: supertag-deploy.yaml in the current directory)
  -h, --help           Print help
```

## `supertag deploy secret unset`

```text
Remove one secret.

Run `supertag deploy` afterwards. It generates the Operator Token or the Gateway's credential again when that was the one removed, which is how to rotate either.

Usage: supertag deploy secret unset [OPTIONS] <NAME>

Arguments:
  <NAME>
          The environment variable's name

Options:
      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag deploy secret push`

```text
Upload the surface, Workspace, and Volume credentials stored on this machine.

For services that read credentials from their environment (credential-vault: env). Store them first with `supertag setup surface`, `supertag workspace credential add`, or `supertag volume credential set` while SUPERTAG_CREDENTIAL_FILE names the file. Push replaces what was uploaded before with the file's contents and prints credential IDs, never values. Run `supertag deploy` afterwards.

Usage: supertag deploy secret push [OPTIONS]

Options:
      --credential-file <CREDENTIAL_FILE>
          The credential file (default: SUPERTAG_CREDENTIAL_FILE, else this deployment's private file on this machine)

      --config <FILE>
          The deployment configuration (default: supertag-deploy.yaml in the current directory)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag diff`

```text
Preview an organization manifest through the Control Plane

Usage: supertag diff [OPTIONS] --file <FILES>

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -f, --file <FILES>
          YAML documents, a JSON array, a directory of manifests, or - for stdin
      --set <MANAGER>
          Apply as this apply set: it owns the Tag relationships it declares and the resources it creates
      --prune
          Remove the apply set's resources that the input no longer declares
      --force-conflicts
          Take ownership of fields another apply set, or a change outside apply, set to a different value
  -h, --help
          Print help
```

## `supertag apply`

```text
Apply an organization manifest through the Control Plane

Usage: supertag apply [OPTIONS] --file <FILES>

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -f, --file <FILES>
          YAML documents, a JSON array, a directory of manifests, or - for stdin
      --set <MANAGER>
          Apply as this apply set: it owns the Tag relationships it declares and the resources it creates
      --prune
          Remove the apply set's resources that the input no longer declares
      --force-conflicts
          Take ownership of fields another apply set, or a change outside apply, set to a different value
  -h, --help
          Print help
```

## `supertag workspace`

```text
Add local git repositories as Workspaces, declare remote Workspaces on any git server and their Workspace Credentials, and check them

Usage: supertag workspace [OPTIONS] <COMMAND>

Commands:
  add         Add a git repository on this machine as a Workspace of its local Worker Host, in supertag.yaml, and apply it to the running services as supertag up does
  put         Create or replace a remote Workspace: a git remote, the branch Sessions start from, the Workspace Credentials that read and push it, and where Session changes land
  check       Read the remote and check pushing with the Workspace's credentials, without changing it
  credential  Store, list, and remove the Workspace Credentials git delivery uses
  help        Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag workspace add`

```text
Add a git repository on this machine as a Workspace of its local Worker Host, in supertag.yaml, and apply it to the running services as supertag up does

Usage: supertag workspace add [OPTIONS] [PATH]

Arguments:
  [PATH]  The git repository to add, or a folder inside it. Default: the current directory

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --name <NAME>
          The Workspace's name. Default: the repository folder's name, in lowercase letters, digits, and hyphens
      --host <HOST>
          The local host service in supertag.yaml to add it to, when there is more than one
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --json
          Print the result as one JSON object, and progress on standard error
  -h, --help
          Print help
```

## `supertag workspace put`

```text
Create or replace a remote Workspace: a git remote, the branch Sessions start from, the Workspace Credentials that read and push it, and where Session changes land

Usage: supertag workspace put [OPTIONS] --remote <REMOTE> <WORKSPACE_ID>

Arguments:
  <WORKSPACE_ID>
          

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN

      --remote <REMOTE>
          The git remote: https://..., ssh://..., user@host:path, or file:///path/to/bare.git

      --ref <REFERENCE>
          The branch each new Session starts from. Default: the remote's default branch

      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag

      --credential <CREDENTIAL>
          The Workspace Credential that both reads and pushes

      --read-credential <READ_CREDENTIAL>
          The Workspace Credential that reads the remote

      --push-credential <PUSH_CREDENTIAL>
          The Workspace Credential that pushes to the remote

      --land <LAND>
          Where Session changes land beyond the Session's branch supertag/session/ID, which every delivered Run updates on the remote

          Possible values:
          - merge:  Finished Sessions merge into --target, which is pushed
          - review: Each delivered Run updates its Session's branch and a draft pull request against --base. Needs a GitHub remote

      --target <TARGET>
          The branch finished Sessions merge into, with --land merge

      --base <BASE>
          The branch pull requests target, with --land review

      --forge <FORGE>
          The forge that reviews changes, for a self-hosted forge. A github.com remote is GitHub

          Possible values:
          - github: GitHub or GitHub Enterprise Server

      --mascc <MASCC>
          Coordinate Sessions across Worker Hosts through mascc's refs on the remote, sharing full content or metadata only

          Possible values:
          - full:     Tool calls, command output and uncommitted file content
          - metadata: Paths, line ranges, blob ids and symbol names; no file content

      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since

      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag workspace check`

```text
Read the remote and check pushing with the Workspace's credentials, without changing it

Usage: supertag workspace check [OPTIONS] <WORKSPACE_ID>

Arguments:
  <WORKSPACE_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag workspace credential`

```text
Store, list, and remove the Workspace Credentials git delivery uses

Usage: supertag workspace credential [OPTIONS] <COMMAND>

Commands:
  add     Store a Workspace Credential in this machine's credential vault and name it on the Control Plane. Run it on the machine that runs the Control Plane, or with its vault
  list    List Workspace Credentials, without their secrets
  remove  Remove a Workspace Credential no Workspace names, here and on the Control Plane
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag workspace credential add`

```text
Store a Workspace Credential in this machine's credential vault and name it on the Control Plane. Run it on the machine that runs the Control Plane, or with its vault

Usage: supertag workspace credential add [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --ssh-key <PATH>
          An SSH private key file, such as a deploy key without a passphrase
      --known-hosts <PATH>
          A known_hosts file with the server's host keys. Without it, the first key seen is trusted and remembered
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --https-token
          An HTTPS token or password, read from SUPERTAG_WORKSPACE_TOKEN or a hidden prompt
      --username <USERNAME>
          The HTTPS user name sent with the token [default: supertag]
      --credential-helper <HELPER>
          A git credential helper, as git's credential.helper setting names it, such as `!/usr/local/bin/mint-token`
      --github-app
          A GitHub App installation: git delivery mints a token for one repository, narrowed to each operation, from the App's private key
      --app-id <ID>
          The GitHub App's ID, with --github-app
      --installation-id <ID>
          The ID of the App's installation on the repositories' owner, with --github-app
      --private-key <PATH>
          The GitHub App's private key file (.pem), with --github-app. Stored in this machine's credential vault, apart from any copy the GitHub surface keeps
  -h, --help
          Print help
```

## `supertag workspace credential list`

```text
List Workspace Credentials, without their secrets

Usage: supertag workspace credential list [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag workspace credential remove`

```text
Remove a Workspace Credential no Workspace names, here and on the Control Plane

Usage: supertag workspace credential remove [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag reply`

```text
Resolve uncertain connector replies from provider evidence

Usage: supertag reply [OPTIONS] <COMMAND>

Commands:
  resolve  Record verified delivery or failure for an uncertain reply. This never resends it
  help     Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag reply resolve`

```text
Record verified delivery or failure for an uncertain reply. This never resends it

Usage: supertag reply resolve [OPTIONS] --decision <DECISION> --evidence <EVIDENCE> <REPLY_ID>

Arguments:
  <REPLY_ID>  

Options:
      --decision <DECISION>
          What the provider shows happened to the reply [possible values: delivered, failed]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --evidence <EVIDENCE>
          What you checked at the provider that shows the outcome
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --provider-receipt <PROVIDER_RECEIPT>
          Required for a delivered decision; identifies the observed provider response
      --operation-id <OPERATION_ID>
          Reuse this ID when retrying after a lost response
  -h, --help
          Print help
```

## `supertag role`

```text
Define reusable Roles: purpose, responsibilities, instructions, success, Permission Sets, and Context Sets

Usage: supertag role [OPTIONS] <COMMAND>

Commands:
  put   Create or replace a Role from a JSON specification. Retire one by putting it with status retired
  help  Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag role put`

```text
Create or replace a Role from a JSON specification. Retire one by putting it with status retired

Usage: supertag role put [OPTIONS] <FILE>

Arguments:
  <FILE>  JSON specification to read

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag role-assignment`

```text
Assign Roles to Tags and deactivate assignments

Usage: supertag role-assignment [OPTIONS] <COMMAND>

Commands:
  create      Assign an active Role to a Tag
  deactivate  Deactivate a Role assignment
  help        Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag role-assignment create`

```text
Assign an active Role to a Tag

Usage: supertag role-assignment create [OPTIONS] <ROLE> <TAG_ID>

Arguments:
  <ROLE>    
  <TAG_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag role-assignment deactivate`

```text
Deactivate a Role assignment

Usage: supertag role-assignment deactivate [OPTIONS] --expected-revision <EXPECTED_REVISION> <ASSIGNMENT_ID>

Arguments:
  <ASSIGNMENT_ID>  

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag permission-set`

```text
Define reusable Permission Sets and apply them at surface locations

Usage: supertag permission-set [OPTIONS] <COMMAND>

Commands:
  put         Create or replace the set from a JSON specification
  activate    Apply the set to a Tag's work at a surface location
  deactivate  Stop applying the set at a surface location
  help        Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag permission-set put`

```text
Create or replace the set from a JSON specification

Usage: supertag permission-set put [OPTIONS] <FILE>

Arguments:
  <FILE>  JSON specification to read

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag permission-set activate`

```text
Apply the set to a Tag's work at a surface location

Usage: supertag permission-set activate [OPTIONS] --tag <TAG> --provider <PROVIDER> <SET>

Arguments:
  <SET>  The set's ID or name

Options:
      --tag <TAG>
          The Tag whose surface location the set applies to
      --provider <PROVIDER>
          The surface the location belongs to [possible values: slack, github, linear, lark, teams, email]
      --account <ACCOUNT>
          Surface Account name from `supertag setup surface`. Needed when several accounts of the provider exist
      --channel-id <CHANNEL_ID>
          Slack or Teams channel ID
      --team-id <TEAM_ID>
          Linear team ID or Microsoft Teams team ID
      --chat-id <CHAT_ID>
          Lark chat ID
      --repo <REPOSITORY>
          GitHub repository as OWNER/NAME
      --repo-id <REPOSITORY_ID>
          GitHub numeric repository ID
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
  -h, --help
          Print help
```

## `supertag permission-set deactivate`

```text
Stop applying the set at a surface location

Usage: supertag permission-set deactivate [OPTIONS] --tag <TAG> --provider <PROVIDER> <SET>

Arguments:
  <SET>  The set's ID or name

Options:
      --tag <TAG>
          The Tag whose surface location the set applies to
      --provider <PROVIDER>
          The surface the location belongs to [possible values: slack, github, linear, lark, teams, email]
      --account <ACCOUNT>
          Surface Account name from `supertag setup surface`. Needed when several accounts of the provider exist
      --channel-id <CHANNEL_ID>
          Slack or Teams channel ID
      --team-id <TEAM_ID>
          Linear team ID or Microsoft Teams team ID
      --chat-id <CHAT_ID>
          Lark chat ID
      --repo <REPOSITORY>
          GitHub repository as OWNER/NAME
      --repo-id <REPOSITORY_ID>
          GitHub numeric repository ID
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
  -h, --help
          Print help
```

## `supertag context-set`

```text
Define reusable Context Sets and apply them at surface locations

Usage: supertag context-set [OPTIONS] <COMMAND>

Commands:
  put         Create or replace the set from a JSON specification
  activate    Apply the set to a Tag's work at a surface location
  deactivate  Stop applying the set at a surface location
  help        Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag context-set put`

```text
Create or replace the set from a JSON specification

Usage: supertag context-set put [OPTIONS] <FILE>

Arguments:
  <FILE>  JSON specification to read

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag context-set activate`

```text
Apply the set to a Tag's work at a surface location

Usage: supertag context-set activate [OPTIONS] --tag <TAG> --provider <PROVIDER> <SET>

Arguments:
  <SET>  The set's ID or name

Options:
      --tag <TAG>
          The Tag whose surface location the set applies to
      --provider <PROVIDER>
          The surface the location belongs to [possible values: slack, github, linear, lark, teams, email]
      --account <ACCOUNT>
          Surface Account name from `supertag setup surface`. Needed when several accounts of the provider exist
      --channel-id <CHANNEL_ID>
          Slack or Teams channel ID
      --team-id <TEAM_ID>
          Linear team ID or Microsoft Teams team ID
      --chat-id <CHAT_ID>
          Lark chat ID
      --repo <REPOSITORY>
          GitHub repository as OWNER/NAME
      --repo-id <REPOSITORY_ID>
          GitHub numeric repository ID
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
  -h, --help
          Print help
```

## `supertag context-set deactivate`

```text
Stop applying the set at a surface location

Usage: supertag context-set deactivate [OPTIONS] --tag <TAG> --provider <PROVIDER> <SET>

Arguments:
  <SET>  The set's ID or name

Options:
      --tag <TAG>
          The Tag whose surface location the set applies to
      --provider <PROVIDER>
          The surface the location belongs to [possible values: slack, github, linear, lark, teams, email]
      --account <ACCOUNT>
          Surface Account name from `supertag setup surface`. Needed when several accounts of the provider exist
      --channel-id <CHANNEL_ID>
          Slack or Teams channel ID
      --team-id <TEAM_ID>
          Linear team ID or Microsoft Teams team ID
      --chat-id <CHAT_ID>
          Lark chat ID
      --repo <REPOSITORY>
          GitHub repository as OWNER/NAME
      --repo-id <REPOSITORY_ID>
          GitHub numeric repository ID
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
  -h, --help
          Print help
```

## `supertag resource-set`

```text
Define shared resource limits and inspect usage

Usage: supertag resource-set [OPTIONS] <COMMAND>

Commands:
  put    Create or replace one shared Resource Set from a JSON specification
  usage  Inspect current balances and the history of reservations and charges
  help   Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag resource-set put`

```text
Create or replace one shared Resource Set from a JSON specification

Usage: supertag resource-set put [OPTIONS] <FILE>

Arguments:
  <FILE>  JSON specification to read

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag resource-set usage`

```text
Inspect current balances and the history of reservations and charges

Usage: supertag resource-set usage [OPTIONS] <SET_ID>

Arguments:
  <SET_ID>  Stable Resource Set ID, including a deleted set

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most ledger entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag surface-account`

```text
Record verified connector accounts for surface policy

Usage: supertag surface-account [OPTIONS] <COMMAND>

Commands:
  put   Create or update a verified connector account from a JSON specification
  help  Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag surface-account put`

```text
Create or update a verified connector account from a JSON specification

Usage: supertag surface-account put [OPTIONS] <FILE>

Arguments:
  <FILE>  

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag surface-location`

```text
Bind a connector account's locations to a Tag and its policy

Usage: supertag surface-location [OPTIONS] <COMMAND>

Commands:
  put   Create or update a location's Tag and policy from a JSON specification
  help  Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help

A location applies to its exact configured Gateway connector account alias. Other aliases use their own policy. Configure a separate alias for each location. The Gateway owns provider credentials.
```

## `supertag surface-location put`

```text
Create or update a location's Tag and policy from a JSON specification

Usage: supertag surface-location put [OPTIONS] <FILE>

Arguments:
  <FILE>  

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag host`

```text
Enroll, drain, resume, bind, and revoke Worker Hosts, and rotate their credentials

Usage: supertag host [OPTIONS] <COMMAND>

Commands:
  drain              Stop assigning new Runs while the Worker Host finishes current work
  resume             Assign new Runs to the Worker Host again
  bind               Bind an enrolled Worker Host to more Tags without enrolling it again. A personal Tag runs only on hosts bound to it, even a host for every Tag
  unbind             Remove Tags from a Worker Host's bindings. It claims no new Run of them; Attempts it already holds run to the end
  enroll             Enroll this installation with a host Auth Key. Its own --control-plane and --state-directory name the Control Plane to enroll with and the new Worker Host's state
  revoke             Revoke a Worker Host and its execution authority
  rotate-credential  Replace a Worker Host's credential: this machine's own stopped host with --host-state-directory, or any host as an operator with HOST and --out. The previous one stops working at once
  help               Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag host drain`

```text
Stop assigning new Runs while the Worker Host finishes current work

Usage: supertag host drain [OPTIONS] <HOST_ID>

Arguments:
  <HOST_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag host resume`

```text
Assign new Runs to the Worker Host again

Usage: supertag host resume [OPTIONS] <HOST_ID>

Arguments:
  <HOST_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag host bind`

```text
Bind an enrolled Worker Host to more Tags without enrolling it again. A personal Tag runs only on hosts bound to it, even a host for every Tag

Usage: supertag host bind [OPTIONS] <--tag <TAG>|--work-sessions-of <TAG>> <HOST_ID>

Arguments:
  <HOST_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          A Tag the host runs. Repeat for more Tags
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --work-sessions-of <TAG>
          A Tag whose Work Sessions the host runs, and nothing else of that Tag: not its conversations, inbox, or Projects. Repeat for more Tags
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag host unbind`

```text
Remove Tags from a Worker Host's bindings. It claims no new Run of them; Attempts it already holds run to the end

Usage: supertag host unbind [OPTIONS] --tag <TAG> <HOST_ID>

Arguments:
  <HOST_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          A Tag to unbind. Repeat for more Tags
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag host enroll`

```text
Enroll this installation with a host Auth Key. Its own --control-plane and --state-directory name the Control Plane to enroll with and the new Worker Host's state

Usage: supertag host enroll [OPTIONS] --control-plane <CONTROL_PLANE> --state-directory <STATE_DIRECTORY> <HOST_ID>

Arguments:
  <HOST_ID>  The host's ID: it acts as host:ID. IDs are never reused

Options:
      --control-plane <CONTROL_PLANE>
          Control Plane URL to enroll with
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Private directory for this Worker Host's enrollment and execution journal
      --auth-key <AUTH_KEY>
          Auth Key or file:PATH. Also reads SUPERTAG_AUTH_KEY
  -h, --help
          Print help
```

## `supertag host revoke`

```text
Revoke a Worker Host and its execution authority

Usage: supertag host revoke [OPTIONS] <HOST_ID>

Arguments:
  <HOST_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag host rotate-credential`

```text
Replace a Worker Host's credential: this machine's own stopped host with --host-state-directory, or any host as an operator with HOST and --out. The previous one stops working at once

Usage: supertag host rotate-credential [OPTIONS] [HOST_ID]

Arguments:
  [HOST_ID]  The host to rotate as an operator

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --out <OUT>
          Write the new credential to this new owner-only file, for a host that reads SUPERTAG_HOST_TOKEN from its own secret manager
      --host-state-directory <HOST_STATE_DIRECTORY>
          Rotate the credential in the state directory of this machine's stopped, enrolled Worker Host, presenting its current one. It uses the new one when it next starts
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag placement`

```text
Choose which labelled Worker Hosts run a Tag, and explain waiting Runs

Usage: supertag placement [OPTIONS] <COMMAND>

Commands:
  runs-on  Replace the labels a bound Worker Host must carry to run a Tag's Runs
  explain  Explain which bound Worker Hosts can take a Run, and why others cannot
  help     Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag placement runs-on`

```text
Replace the labels a bound Worker Host must carry to run a Tag's Runs

Usage: supertag placement runs-on [OPTIONS] <TAG_ID> [LABELS]...

Arguments:
  <TAG_ID>     
  [LABELS]...  Required labels. Omit every label to allow any bound host

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag placement explain`

```text
Explain which bound Worker Hosts can take a Run, and why others cannot

Usage: supertag placement explain [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag question`

```text
Answer questions a Tag sends to your inbox

Usage: supertag question [OPTIONS] <COMMAND>

Commands:
  answer  Answer a question in the Session that asked it
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag question answer`

```text
Answer a question in the Session that asked it

Usage: supertag question answer [OPTIONS] <RUN_ID> <TEXT>

Arguments:
  <RUN_ID>  The Run that asked
  <TEXT>    The answer, or `-` to read it from standard input and keep it out of the process list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Supply the same ID to retry an answer after a lost response
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag approval`

```text
Approve or deny actions waiting on an operator, or on you for your own personal Tag

Usage: supertag approval [OPTIONS] <COMMAND>

Commands:
  approve  Approve the exact requested action once or for its Project
  deny     Deny a pending approval request
  help     Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag approval approve`

```text
Approve the exact requested action once or for its Project

Usage: supertag approval approve [OPTIONS] <APPROVAL_ID>

Arguments:
  <APPROVAL_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --project-scope
          Also allow this Tag's later requests for the same action and resource in this Project. Not for GitHub publications
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --valid-until-ms <VALID_UNTIL_MS>
          End of the approval, in milliseconds since the Unix epoch. Omit for no end
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag approval deny`

```text
Deny a pending approval request

Usage: supertag approval deny [OPTIONS] --reason <REASON> <APPROVAL_ID>

Arguments:
  <APPROVAL_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --reason <REASON>
          Why the request is denied; the Tag sees this reason
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag mcp`

```text
List this host's catalog MCP servers and log in to OAuth servers

Usage: supertag mcp <COMMAND>

Commands:
  list   Show each catalog server, its auth form, and whether its credentials are ready. Never prints a credential
  login  Log in to an "oauth": true server in the browser (OAuth with PKCE). SuperTag stores the tokens in this host's MCP login store and the Worker Host refreshes them
  help   Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag mcp list`

```text
Show each catalog server, its auth form, and whether its credentials are ready. Never prints a credential

Usage: supertag mcp list --mcp-catalog <MCP_CATALOG>

Options:
      --mcp-catalog <MCP_CATALOG>  The Worker Host's owner-only MCP catalog
  -h, --help                       Print help
```

## `supertag mcp login`

```text
Log in to an "oauth": true server in the browser (OAuth with PKCE). SuperTag stores the tokens in this host's MCP login store and the Worker Host refreshes them

Usage: supertag mcp login [OPTIONS] --mcp-catalog <MCP_CATALOG> <NAME>

Arguments:
  <NAME>  

Options:
      --export
          Run the same browser login, store nothing, and print the refresh token once, for "oauth": {"refreshTokenEnv": VAR} or {"refreshTokenFile": PATH} on a remote Worker Host
      --mcp-catalog <MCP_CATALOG>
          The Worker Host's owner-only MCP catalog
      --no-browser
          Print the authorization URL without opening the system browser
      --timeout-seconds <TIMEOUT_SECONDS>
          Seconds to wait for the browser to come back [default: 300]
  -h, --help
          Print help
```

## `supertag mailbox-grant`

```text
Manage permission to send direct messages between Tags

Usage: supertag mailbox-grant [OPTIONS] <COMMAND>

Commands:
  allow   Allow one Tag to send direct messages to another Tag
  revoke  Remove a directional grant; shared Team membership still permits messages
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag mailbox-grant allow`

```text
Allow one Tag to send direct messages to another Tag

Usage: supertag mailbox-grant allow [OPTIONS] <SENDER_TAG_ID> <RECIPIENT_TAG_ID>

Arguments:
  <SENDER_TAG_ID>     
  <RECIPIENT_TAG_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag mailbox-grant revoke`

```text
Remove a directional grant; shared Team membership still permits messages

Usage: supertag mailbox-grant revoke [OPTIONS] <SENDER_TAG_ID> <RECIPIENT_TAG_ID>

Arguments:
  <SENDER_TAG_ID>     
  <RECIPIENT_TAG_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag operator-token`

```text
Issue, rotate, and revoke named Operator Tokens. Admin operator token only

Usage: supertag operator-token [OPTIONS] <COMMAND>

Commands:
  create  Issue a named Operator Token and print its secret once
  rotate  Replace the secret, print the new one once, and refuse the old one from now on
  revoke  Refuse the token from now on, including in calls and streams already open
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag operator-token create`

```text
Issue a named Operator Token and print its secret once.

Calls made with it act as the operator token:NAME. It expires 90 days after it is created or rotated. Names are never reused: creating a name that exists prints the token without its secret, and a revoked name is refused. Only the admin operator token manages Operator Tokens.

Usage: supertag operator-token create [OPTIONS] <NAME>

Arguments:
  <NAME>
          

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN

      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag operator-token rotate`

```text
Replace the secret, print the new one once, and refuse the old one from now on

Usage: supertag operator-token rotate [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag operator-token revoke`

```text
Refuse the token from now on, including in calls and streams already open

Usage: supertag operator-token revoke [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag audit`

```text
List recorded operator changes, newest first, with actor, action, target, and outcome

Usage: supertag audit [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --since <SINCE>
          Only changes at or after this time, such as 2026-10-01T09:00:00Z or 2026-10-01
      --actor <ACTOR>
          Only changes by this operator, such as token:laptop-2
      --limit <LIMIT>
          At most N entries, 1 through 500 [default: 50]
      --cursor <CURSOR>
          Continue from the cursor a previous JSON page returned [default: ""]
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag team`

```text
Manage Teams and read their Workstream posts

Usage: supertag team [OPTIONS] <COMMAND>

Commands:
  create  Create a Team of existing Tags and Users
  update  Replace the selected fields of a Team
  halt    Halt a Team: its Tags start no Attempt, their running Attempts stop and run again after resume, and their open Projects pause
  resume  Resume a halted Team, unpausing only the Projects its halt paused
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag team create`

```text
Create a Team of existing Tags and Users

Usage: supertag team create [OPTIONS] <TEAM_ID>

Arguments:
  <TEAM_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --name <NAME>
          Display name. Defaults to the Team ID
      --member <MEMBER>
          Member Tag ID. Repeat for each member
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --member-user <USER>
          Member User, by name. Repeat for each. Membership lists the User with the Team and grants nothing else
      --resource-set <SET>
          Resource Set shared by this Team and the Teams below it. Repeat for each or use none to clear
      --lead <LEAD>
          The Team's lead: user:NAME, or tag:ID for one of its member Tags. The lead coordinates and holds no authority over the other members; a User who leads answers for the member Tags that name no other Sponsor
      --parent <TEAM>
          The Team above this one, by ID or name. Teams nest at most three levels deep
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag team update`

```text
Replace the selected fields of a Team

Usage: supertag team update [OPTIONS] <TEAM>

Arguments:
  <TEAM>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --name <NAME>
          New display name
      --member <MEMBER>
          Replace the member Tags with these Tag IDs. Repeat for each member; none leaves the Team with no member Tags
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --member-user <USER>
          Replace the member Users with these, by name. Repeat for each; none leaves the Team with no member Users
      --resource-set <SET>
          Resource Set shared by this Team and the Teams below it. Repeat for each or use none to clear
      --lead <LEAD>
          Name the lead: user:NAME, or tag:ID for one of the member Tags. none removes it
      --parent <TEAM>
          Move the Team under this one, by ID or name. none moves it to the top
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag team halt`

```text
Halt a Team: its Tags start no Attempt, their running Attempts stop and run again after resume, and their open Projects pause

Usage: supertag team halt [OPTIONS] <TEAM>

Arguments:
  <TEAM>  The Team, by ID or name

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag team resume`

```text
Resume a halted Team, unpausing only the Projects its halt paused

Usage: supertag team resume [OPTIONS] <TEAM>

Arguments:
  <TEAM>  The Team, by ID or name

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag sign-in`

```text
Check that a harness's Worker Host credentials work, and say how to sign in when not

Usage: supertag sign-in [OPTIONS] <HARNESS>

Arguments:
  <HARNESS>  The harness to check: claude-code, codex, cursor or opencode [possible values: claude-code, codex, cursor, opencode]

Options:
      --model <MODEL>
          Model to check with. OpenCode requires one, as provider/model
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
  -f, --file <FILE>
          Service configuration whose env_file supplies credentials; otherwise STATE_DIRECTORY/supertag.yaml when present
  -h, --help
          Print help
```

## `supertag export`

```text
Write every row of the Control Plane's database to a file, read in one snapshot while it runs.

Reads SUPERTAG_DATABASE_URL, otherwise the local state directory's database. The file loads into SQLite or PostgreSQL with supertag import, on a release with the same schema version.

Usage: supertag export [OPTIONS] <FILE>

Arguments:
  <FILE>
          File to write, created owner-only. It must not exist

Options:
      --state-directory <STATE_DIRECTORY>
          Local state directory whose database to read when SUPERTAG_DATABASE_URL is not set (default: ~/.supertag or SUPERTAG_STATE_DIR)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag import`

```text
Load a file that supertag export wrote into an empty database, creating its schema first.

Writes SUPERTAG_DATABASE_URL, otherwise a new database in the local state directory, which supertag up then runs. The database must hold no tables.

Usage: supertag import [OPTIONS] <FILE>

Arguments:
  <FILE>
          File that supertag export wrote

Options:
      --state-directory <STATE_DIRECTORY>
          Local state directory whose database to create when SUPERTAG_DATABASE_URL is not set (default: ~/.supertag or SUPERTAG_STATE_DIR)

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag version`

```text
Print this CLI's version and the version of the running local services

Usage: supertag version [OPTIONS]

Options:
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag update`

```text
Install the latest SuperTag release, or the one --version names, and restart the local services on it.

Downloads the release the install script would, checks it against the release's SHA256SUMS, installs it beside the running one, and switches the supertag link once its supertag and supertag-tui report the release's version. When the local services run an older release from supertag.yaml and no Attempt is running, they restart on the new one; otherwise update says what to run later. The desktop app and a supertag built from source update another way, which update names.

Usage: supertag update [OPTIONS]

Options:
      --check
          Only print this CLI's version and the latest release's

      --version <VERSION>
          Install this release instead of the latest, such as 0.3.5. An older release goes back to it

      --state-directory <STATE_DIRECTORY>
          Local state directory whose services restart on the new release (default: ~/.supertag or SUPERTAG_STATE_DIR)

      --verify <COMMAND>
          Before switching to the new release, run this shell command with SUPERTAG_UPDATE_BINARY naming the new release's supertag, such as an end-to-end test against a throwaway instance. If it fails, nothing changes

      --wait
          When Attempts are running, wait for them to finish and then restart the local services, instead of leaving them on the previous release

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag config`

```text
Print the resolved supertag.yaml that supertag up runs

Usage: supertag config [OPTIONS]

Options:
  -f, --file <FILE>
          Service configuration, otherwise STATE_DIRECTORY/supertag.yaml when present
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
      --services
          List the service names only
  -h, --help
          Print help
```

## `supertag control-plane`

```text
Run the Control Plane: the public API for operator clients, Worker Hosts, and Gateways, and the service that stores work and schedules execution

Usage: supertag control-plane [OPTIONS]

Options:
      --listen <LISTEN>
          Address this service listens on. Port 0 picks a free port [default: 127.0.0.1:0]
      --websocket-listen <WEBSOCKET_LISTEN>
          Also accept gRPC carried in a WebSocket on this address, for hosts that only forward HTTP/1.1. This service's TLS runs inside the tunnel, or none with SUPERTAG_TLS_MODE=platform. Its bound address is reported after the gRPC address
      --websocket-forward <PATH=ADDRESS>
          Splice tunnel-listener connections whose request path is exactly PATH, byte for byte, to ADDRESS, such as `/gateway=127.0.0.1:3437` for a Gateway's --websocket-listen. TLS inside them ends at ADDRESS. Repeatable
      --git-delivery-directory <GIT_DELIVERY_DIRECTORY>
          Private directory of git delivery, which reads remote Workspaces and opens review pull requests: scratch for each operation and remembered SSH host keys. Default: git-delivery in SUPERTAG_STATE_DIR or ~/.supertag. Workspace Credentials come from the credential vault there (SUPERTAG_CREDENTIAL_VAULT)
      --audit-log <stderr|PATH>
          Also write each committed audit entry as one JSON line to `stderr` or to this absolute file path, created owner-only. The database keeps every entry either way
      --traces <database|host|volume=NAME>
          Where the organization keeps the traces of its Attempts: `database` (this Control Plane's own database), `host` (the artifact storage of the Worker Host that ran the Attempt), or `volume=NAME` (a registered Volume) [default: database]
  -h, --help
          Print help
```

## `supertag messaging-service`

```text
Run messages between Tags as a service of its own, beside a Control Plane and over the same database (SUPERTAG_DATABASE_URL). A Control Plane serves them itself, so most deployments need none. Set SUPERTAG_MESSAGING_ENDPOINT on the Control Plane to this service's URL to send Attempts here

Usage: supertag messaging-service [OPTIONS]

Options:
      --listen <LISTEN>
          Address this service listens on. Port 0 picks a free port. Outside loopback it requires TLS, configured as the Control Plane's [default: 127.0.0.1:0]
      --websocket-listen <WEBSOCKET_LISTEN>
          Also accept gRPC carried in a WebSocket on this address. Its bound address is reported after the gRPC address
  -h, --help
          Print help
```

## `supertag gateway`

```text
Run a Gateway: the endpoint clients and operators connect to, which forwards their calls to the Control Plane, and collaboration surface webhooks and connections, reply delivery, and operator notifications as gateway:NAME. Or enroll, revoke, and rotate the credentials of Gateways

Usage: supertag gateway [OPTIONS] --control-plane <CONTROL_PLANE>
       supertag gateway <COMMAND>

Commands:
  credential         Store or delete credentials in the configured credential vault, or export a deployment directory's credentials into its service files
  enroll             Enroll this Gateway with a gateway Auth Key. Its own --control-plane and --state-directory name the Control Plane to enroll with and the Gateway's private state, which `supertag gateway --state-directory` then reads
  revoke             Revoke a Gateway. Its credential is refused at once, and the connector accounts it served alone pass to the next Gateway that serves them
  rotate-credential  Replace a Gateway's credential: this machine's own stopped Gateway with --gateway-state-directory, or any Gateway as an operator with NAME and --out
  help               Print this message or the help of the given subcommand(s)

Options:
      --listen <LISTEN>
          Address clients connect to. Port 0 picks a free port. Outside loopback it requires TLS
          
          [default: 127.0.0.1:0]

      --websocket-listen <WEBSOCKET_LISTEN>
          Also accept gRPC carried in a WebSocket on this address, for hosts that only forward HTTP/1.1. This service's TLS runs inside the tunnel, or none with SUPERTAG_TLS_MODE=platform. Its bound address is reported after the gRPC address

      --control-plane <CONTROL_PLANE>
          Control Plane URL this Gateway connects to: https://, or http:// on a loopback or private network address

      --state-directory <STATE_DIRECTORY>
          Private directory holding the credential from `supertag gateway enroll`. Without it the Gateway reads SUPERTAG_GATEWAY_CREDENTIAL

      --slack-listen <SLACK_LISTEN>
          Address for Slack HTTP event webhooks. Requires the Slack state directory

      --slack-socket-mode
          Receive Slack events over an outbound Socket Mode connection instead of webhooks. Requires the Slack state directory and SUPERTAG_SLACK_APP_TOKEN or a vault appToken

      --slack-state-directory <SLACK_STATE_DIRECTORY>
          Private directory for Slack connector state and reply receipts. Requires --slack-listen or --slack-socket-mode

      --github-listen <GITHUB_LISTEN>
          Address for GitHub webhooks. Requires the GitHub state directory

      --github-state-directory <GITHUB_STATE_DIRECTORY>
          Private directory for GitHub connector state and reply receipts

      --linear-listen <LINEAR_LISTEN>
          Address for Linear webhooks. Requires the Linear state directory

      --linear-state-directory <LINEAR_STATE_DIRECTORY>
          Private directory for Linear connector state and reply receipts

      --lark-state-directory <LARK_STATE_DIRECTORY>
          Enable the outbound Lark or Feishu connection and store reply receipts here

      --email-state-directory <EMAIL_STATE_DIRECTORY>
          Enable the email connector, which reads one mailbox over IMAP and replies over SMTP, and store its thread records and reply receipts here

      --microsoft-teams-listen <MICROSOFT_TEAMS_LISTEN>
          Address for Microsoft Teams webhooks. Requires the Microsoft Teams state directory

      --microsoft-teams-state-directory <MICROSOFT_TEAMS_STATE_DIRECTORY>
          Private directory for Microsoft Teams connector state and reply receipts

      --notify <NOTIFY>
          Tell the operator about Inbox items here: webhook:HTTPS_URL[#SECRET_NAME], slack:CHANNEL_OR_USER_ID, or slack:WORKSPACE_ID/CHANNEL_OR_USER_ID. Repeatable. A webhook's SECRET_NAME is read from SUPERTAG_NOTIFY_SECRET_<NAME> (uppercase, - as _) and sent as a bearer token. Slack destinations post with this Gateway's Slack connector or, without one, as the Slack workspace in SUPERTAG_NOTIFY_SLACK_TEAM_ID, whose bot token is read from SUPERTAG_NOTIFY_SLACK_BOT_TOKEN or the credential vault entry SUPERTAG_NOTIFY_SLACK_CREDENTIAL_ID.

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag gateway credential`

```text
Store or delete credentials in the configured credential vault, or export a deployment directory's credentials into its service files

Usage: supertag gateway credential <COMMAND>

Commands:
  store   Store or replace a credential from a JSON object of strings on standard input, such as `{"botToken":"...","signingSecret":"..."}` for `surface/slack/<account>`
  delete  Delete a credential. Deleting a missing credential succeeds
  export  Write a deployment directory's credentials into its gateway.env and control-plane.env, for services that read credentials from their environment (SUPERTAG_CREDENTIAL_VAULT=env). Reads gateway-credentials.json in the directory, which operator commands write when SUPERTAG_CREDENTIAL_FILE names it. Each file gets only its own service's credentials. Run it after every credential change, then upload both files to the platform's secrets again and redeploy. Prints credential IDs, never values
  help    Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag gateway credential store`

```text
Store or replace a credential from a JSON object of strings on standard input, such as `{"botToken":"...","signingSecret":"..."}` for `surface/slack/<account>`

Usage: supertag gateway credential store [OPTIONS] <CREDENTIAL_ID>

Arguments:
  <CREDENTIAL_ID>  

Options:
      --config <FILE>  Use the private credential file of the deployment this supertag-deploy.yaml describes, which `supertag deploy secret push` uploads, instead of the configured vault
  -h, --help           Print help
```

## `supertag gateway credential delete`

```text
Delete a credential. Deleting a missing credential succeeds

Usage: supertag gateway credential delete [OPTIONS] <CREDENTIAL_ID>

Arguments:
  <CREDENTIAL_ID>  

Options:
      --config <FILE>  Use the private credential file of the deployment this supertag-deploy.yaml describes, which `supertag deploy secret push` uploads, instead of the configured vault
  -h, --help           Print help
```

## `supertag gateway credential export`

```text
Write a deployment directory's credentials into its gateway.env and control-plane.env, for services that read credentials from their environment (SUPERTAG_CREDENTIAL_VAULT=env). Reads gateway-credentials.json in the directory, which operator commands write when SUPERTAG_CREDENTIAL_FILE names it. Each file gets only its own service's credentials. Run it after every credential change, then upload both files to the platform's secrets again and redeploy. Prints credential IDs, never values

Usage: supertag gateway credential export [OPTIONS]

Options:
      --directory <DIRECTORY>  Directory written by `supertag setup deployment` [default: supertag-deployment]
  -h, --help                   Print help
```

## `supertag gateway enroll`

```text
Enroll this Gateway with a gateway Auth Key. Its own --control-plane and --state-directory name the Control Plane to enroll with and the Gateway's private state, which `supertag gateway --state-directory` then reads

Usage: supertag gateway enroll [OPTIONS] --control-plane <CONTROL_PLANE> --state-directory <STATE_DIRECTORY> <NAME>

Arguments:
  <NAME>  The Gateway's name: it acts as gateway:NAME. Names are never reused

Options:
      --control-plane <CONTROL_PLANE>      Control Plane URL to enroll with
      --state-directory <STATE_DIRECTORY>  Private directory for this Gateway's enrolled credential
      --auth-key <AUTH_KEY>                Auth Key or file:PATH. Also reads SUPERTAG_AUTH_KEY
  -h, --help                               Print help
```

## `supertag gateway revoke`

```text
Revoke a Gateway. Its credential is refused at once, and the connector accounts it served alone pass to the next Gateway that serves them

Usage: supertag gateway revoke [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag gateway rotate-credential`

```text
Replace a Gateway's credential: this machine's own stopped Gateway with --gateway-state-directory, or any Gateway as an operator with NAME and --out

Usage: supertag gateway rotate-credential [OPTIONS] [NAME]

Arguments:
  [NAME]  The Gateway to rotate as an operator

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --out <OUT>
          Write the new credential to this new owner-only file, for a Gateway that reads SUPERTAG_GATEWAY_CREDENTIAL from its own secret manager
      --gateway-state-directory <GATEWAY_STATE_DIRECTORY>
          Install the new credential in the state directory of this machine's stopped, enrolled Gateway. It uses the credential when it next starts
  -h, --help
          Print help
```

## `supertag worklet`

```text
Run this Worker Host's Worklet, which connects the host and runs accepted Runs.

The Worklet registers the host, claims Runs, and runs each Attempt in a Worker process of its own, which runs the harness adapter.

Usage: supertag worklet [OPTIONS] --control-plane <CONTROL_PLANE> --state-directory <STATE_DIRECTORY>

Options:
      --control-plane <CONTROL_PLANE>
          Control Plane URL this Worker Host connects to

      --state-directory <STATE_DIRECTORY>
          Private directory for this Worker Host's enrollment and execution journal

      --label <LABELS>
          Placement label for this host, such as gpu. Repeat for more labels

      --adapter <ADAPTER>
          Executable that implements the SuperTag harness protocol

      --adapter-arg <ADAPTER_ARG>
          Argument passed to the --adapter executable. Repeat for more arguments

      --adapter-capability <NAME>
          A function or convenience capability the --adapter executable supports, such as live-input. Repeat for more. SuperTag shows them and routes by them; security and limits are confirmed when each Run starts

      --harness <HARNESS>
          Built-in harness to use for Runs on this host
          
          [possible values: codex, claude-code, openai-agents, opencode, cursor]

      --harness-runtime <HARNESS_RUNTIME>
          Node or Python interpreter used by a language adapter

      --harness-entrypoint <HARNESS_ENTRYPOINT>
          Override the JavaScript or Python application entrypoint

      --harness-model <HARNESS_MODEL>
          Default model ID for the built-in harness

      --harness-models <HARNESS_MODELS>
          Additional model IDs this Worker Host can run

      --opencode-path <OPENCODE_PATH>
          Absolute OpenCode executable path. Otherwise resolve opencode on PATH

      --opencode-auth-file <OPENCODE_AUTH_FILE>
          OpenCode's auth file (its auth.json): owner-only, absolute, API-key sign-ins only. Each Run reads only its own provider's entry; a provider without one uses its environment key

      --allow-unsandboxed-commands
          Allow Claude Code, OpenCode, or Cursor commands without an operating-system sandbox

      --sandbox-commands
          Run Claude Code's commands under Claude Code's own operating-system sandbox, confined to the Run's Workspace and permissions, with no network unless the Run has web:fetch

      --network-credential <NAME=VARIABLE>
          NAME=VARIABLE: a network credential the egress proxy injects for Runs whose network scope names NAME. The sandbox sees VARIABLE holding a placeholder; the value comes from this host's SUPERTAG_NETWORK_CREDENTIAL_NAME variable. Repeat for more credentials

      --credential-profiles <FILE>
          A private file naming the credential profiles this Claude Code host offers: other provider accounts that `supertag session route` may move a Session to. Only their names leave the host. See the Worker Host reference for its format

      --claude-path <CLAUDE_PATH>
          Claude executable used by the Agent SDK

      --codex-path <CODEX_PATH>
          Codex executable. Otherwise resolve codex on PATH

      --workspace-id <WORKSPACE_ID>
          Local Workspace that this host can prepare for accepted Runs. Repeat it, each followed by its --workspace-source, to map several Workspaces

      --workspace-source <WORKSPACE_SOURCE>
          Trusted local Git source for the preceding --workspace-id; Runs use separate pinned checkouts. Several Workspace IDs may name the same source

      --workspace-setup <ID=COMMAND>
          ID=COMMAND: a shell command, such as `npm ci`, that prepares each new Run checkout of a local Workspace. It runs on this host, outside any harness sandbox, in the checkout on the Workspace's base commit, with a 10-minute limit

      --workspace-mascc <ID=PATH>
          ID=PATH: the absolute path of a mascc executable on this host. Each Run checkout of the Workspace is attached to it (`mascc workspace attach`), and the harness reports its tool calls there, so mascc can tell where Sessions' work overlaps. For a remote Workspace whose Workspace resource sets `mascc`, this host also exchanges mascc's records with the other Worker Hosts through the remote

      --workspace-mascc-target <ID=BRANCH>
          ID=BRANCH: the branch the local Workspace's Sessions merge into on this machine, which its --workspace-mascc is told with each Run checkout

      --workspace-patch <ID>
          ID: deliver a local Workspace as patches only; this host writes no Session branch into its repository

      --remote-workspace <ID>
          ID of a remote Workspace this host serves, read from and pushed to its git server with a credential the Control Plane grants for each operation. Repeat it for several; it may be combined with local Workspaces

      --workspace-mount-mappings <WORKSPACE_MOUNT_MAPPINGS>
          Owner-controlled JSON mappings for Workspace Volume copies: each maps a Volume to a destination root, and an S3 Volume's credential name to an endpoint, region, and key variables

      --volume <VOLUME_ID=DIRECTORY>
          A file Volume this host maps, as VOLUME_ID=/absolute/private/directory. A Tag that keeps its work on it runs only on hosts that map it, and they write there directly

      --artifact-transfer-listen <ARTIFACT_TRANSFER_LISTEN>
          Listen for authorized artifact reads from other Worker Hosts

      --artifact-directory <ARTIFACT_DIRECTORY>
          Owner-only absolute directory holding the artifacts and Workspace deliveries this host produces (default: STATE_DIRECTORY/artifacts). The Control Plane stores neither

      --artifact-transfer-tls-cert <ARTIFACT_TRANSFER_TLS_CERT>
          TLS certificate for the artifact transfer listener

      --artifact-transfer-tls-key <ARTIFACT_TRANSFER_TLS_KEY>
          TLS private key for the artifact transfer listener

      --artifact-peer <HOST_ID=ORIGIN>
          Pin a producing Worker Host to an HTTPS origin or literal loopback HTTP

      --artifact-peer-ca-file <ARTIFACT_PEER_CA_FILE>
          CA certificate for the configured artifact peer endpoints

      --provider-credentials-file <PATH>
          Private JSON file of the harness's provider keys and tokens, read and deleted at start, so they stay out of this process's environment. `supertag up` writes it

      --modal-workspace-provider <MODAL_WORKSPACE_PROVIDER>
          Executable for a private Modal Workspace provider used by Cursor

      --modal-workspace-provider-arg <MODAL_WORKSPACE_PROVIDER_ARG>
          Argument to the Modal provider, such as the compiled helper entrypoint

      --workspace-provider <WORKSPACE_PROVIDER>
          Executable for your own sandbox provider, which must pass the conformance suite in docs/reference/sandbox-providers.md

      --workspace-provider-arg <WORKSPACE_PROVIDER_ARG>
          Argument to your own sandbox provider, such as its entrypoint

      --workspace-provider-env <NAME>
          A Worker Host variable passed to your own sandbox provider, such as its API key. Repeat for more; no other variable reaches it

      --local-vm
          Run each Run's commands and file tools in a container on this machine's Docker, through the installed local-vm provider

      --local-vm-workspace-provider <LOCAL_VM_WORKSPACE_PROVIDER>
          Executable for the local-vm provider instead of the installed one, such as Node from a source checkout

      --local-vm-workspace-provider-arg <LOCAL_VM_WORKSPACE_PROVIDER_ARG>
          Argument to the local-vm provider executable, such as its entrypoint

      --mcp-catalog <MCP_CATALOG>
          Owner-only JSON catalog of HTTP and stdio MCP tools for Claude Code Runs.
          
          Use {"version":1,"servers":[{"name":"catalog","url":"https://example.com/mcp","headerEnv":{"Authorization":"CATALOG_AUTH"}}]}. Set CATALOG_AUTH to the full header value in the Worker Host environment, or use "headerFile":{"Authorization":"/PATH"} to read it from a file. An HTTP server with "oauth":true instead uses the login `supertag mcp login NAME --mcp-catalog PATH` stores on this host.
          
          An HTTP server may instead mint its credentials for each Attempt, with exactly one of: "oauth":{"refreshTokenEnv":"VAR"} (a refresh token, or the JSON `supertag mcp login NAME --export` prints); "clientCredentials":{"clientId":"ID","clientSecretEnv":"VAR"} or {"clientId":"ID","assertionKeyEnv":"VAR"} (a client secret, or an RSA or EC private key for a signed JWT client assertion; also "clientIdEnv", "scope", and "tokenUrl"); "githubApp":{"appId":1,"installationId":2,"privateKeyEnv":"VAR"} (a GitHub App installation token); or "helper":["/path/to/command","arg"] (a host command that prints a JSON object of header names to values). Each VAR names a Worker Host variable; each *Env field may instead be the matching *File field naming a file, such as "clientSecretFile" or "privateKeyFile". Without "tokenUrl", the token endpoint comes from the server's OAuth metadata and must share the server's origin.
          
          A stdio server has a command instead of a url, such as {"name":"db","command":["npx","-y","@acme/db-mcp"],"env":{"DB_TOKEN":"ACME_DB_TOKEN"}}. The Worker Host launches it once, when it starts, with only its env, each value read from the named Worker Host variable or, for {"file":"/PATH"}, from that file, plus HOME, PATH, and a few locale variables. It keeps it running for every Tag on the host, starts it again when it stops answering or one of its files changes, and stops its process group when the host stops.
          
          The optional resources.tools object maps each tool name to a list of rules, for example [{"prefix":"repository:","separator":"/","components":[{"arguments":["owner"]},{"arguments":["repo"]}]}].
          
          A preset names an official HTTP server instead of a url, with its URL and resource mapping: {"name":"github","preset":"github","headerEnv":{"Authorization":"GITHUB_MCP_AUTH"}}. Presets are github, slack, linear, and teams; teams also needs "tenantId", the Microsoft Entra tenant ID or domain. The lark preset is a stdio server that runs lark-mcp, from the @larksuiteoapi/lark-mcp npm package, on the Worker Host's PATH: {"name":"lark","preset":"lark","env":{"APP_ID":"LARK_APP_ID","APP_SECRET":"LARK_APP_SECRET"}}.
          
          A file path is absolute or starts with ~/. The file must be a regular file, not a symbolic link, owned by the Worker Host's user and not readable or writable by group or others, holding one value (a private key or refresh token JSON may span lines). The Worklet reads it at start, so a missing file leaves its server out, and the Worker reads it again at each use, so a replaced file takes effect without a restart.
          
          Edits take effect without a restart: the Worklet reads the catalog again when it changes, and SIGHUP forces a reload. It starts added servers, stops removed ones, starts changed ones again, and uses the catalog for the Attempts that start afterwards.
          
          A server that fails its checks, such as one that names a SUPERTAG_* variable, is left out, at start and at each reload, and the Worklet prints a warning naming it and why; the other servers are offered. A file that cannot be read as a catalog starts the host without MCP servers, and at a reload leaves the servers in use.
          
          Catalog entries expose tools only when the Run's accepted Permission Sets grant them. Calls requiring approval appear in the operator Inbox. Endpoints must use HTTPS or literal loopback HTTP.

      --skill-catalog <SKILL_CATALOG>
          Private host allowlist of Skill packages.
          
          A directory holds one directory per Skill. A JSON file lists them: {"version":1,"skills":[{"id":"review","path":"skills/review","version":"1"}]}. Its "github" list names Skills in a GitHub repository, fetched at an exact commit when a Run needs one: {"repository":"acme/skills","path":"catalog","revision":"main","skills":["review"]}. A new Run pins the revision's current commit and its retries keep it, on this host or another. Git on this host must be able to read the repository.
          
          Edits take effect for the Attempts that start afterwards: the Worklet reads the catalog again when it changes, and SIGHUP forces a reload. A catalog that fails its checks leaves the one in use.

      --attempt-timeout-seconds <ATTEMPT_TIMEOUT_SECONDS>
          Seconds an Attempt may run before this host stops it, from 1 through 86400
          
          [default: 3600]

      --concurrency <CONCURRENCY>
          Attempts this host runs at once across all its harnesses: the slots of its Worker pool, from 1 through 16
          
          [default: 1]

      --harness-limit <HARNESS_LIMIT>
          At most this many of this harness's Attempts at once, within --concurrency, from 1 through 16. Without it, the harness may use every slot

      --once
          Exit after running one Attempt

      --wait-for-recovery
          Stay connected while an interrupted Attempt waits for an operator decision, instead of exiting

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag client`

```text
Revoke client devices and rotate their credentials

Usage: supertag client <COMMAND>

Commands:
  revoke             Revoke a client device. Its credential is refused at once. Its history stays under its name, which is never reused
  rotate-credential  Replace a client credential: this device's own, saved under --gateway NAME, or any client's as an operator with NAME and --out
  help               Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag client revoke`

```text
Revoke a client device. Its credential is refused at once. Its history stays under its name, which is never reused

Usage: supertag client revoke [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag client rotate-credential`

```text
Replace a client credential: this device's own, saved under --gateway NAME, or any client's as an operator with NAME and --out

Usage: supertag client rotate-credential [OPTIONS] [NAME]

Arguments:
  [NAME]  The client to rotate as an operator. Omit to rotate this device's saved credential

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --out <OUT>
          Write the new credential to this new owner-only file
  -h, --help
          Print help
```

## `supertag auth-key`

```text
Create and revoke Auth Keys that enroll Worker Hosts and Gateways

Usage: supertag auth-key [OPTIONS] <COMMAND>

Commands:
  create  Create a named Auth Key for one role: one-time for a single enrollee, or reusable. Every enrollee chooses its own name
  revoke  Stop an Auth Key from enrolling anyone else. Principals that joined stay enrolled
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag auth-key create`

```text
Create a named Auth Key for one role: one-time for a single enrollee, or reusable. Every enrollee chooses its own name

Usage: supertag auth-key create [OPTIONS] --role <ROLE> <NAME>

Arguments:
  <NAME>
          The key's name: 1-63 lowercase letters, digits, and hyphens, starting and ending with a letter or digit. Never reused

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN

      --role <ROLE>
          The role every enrollee takes. It never changes

          Possible values:
          - host:    Worker Hosts, with `supertag host enroll`
          - gateway: Gateways, with `supertag gateway enroll`

      --reusable
          Enroll any number of principals instead of one. A host name already taken enrolls as NAME-2, NAME-3, and so on

      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag

      --ephemeral
          Host keys only: remove hosts that join with this key once they go offline

      --label <LABELS>
          Host keys only: a label granted to every host that joins. Repeat for more labels

      --expires-in-seconds <EXPIRES_IN_SECONDS>
          Shorter lifetime. Defaults to the maximum: one hour, or 90 days with --reusable

      --tag <TAG>
          Host keys: a Tag the host may run. Repeat for more Tags

      --work-sessions-of <TAG>
          Host keys: a Tag whose Work Sessions the host runs, and nothing else of that Tag: not its conversations, inbox, or Projects. For a machine that helps a lead Tag without running the lead. Repeat for more Tags

      --all-tags
          Every Tag. On a gateway key, it lets the Gateway serve connector accounts that no Surface Account names, which admit work on any Tag, and deliver the admin operator's notifications

  -h, --help
          Print help (see a summary with '-h')
```

## `supertag auth-key revoke`

```text
Stop an Auth Key from enrolling anyone else. Principals that joined stay enrolled

Usage: supertag auth-key revoke [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag user`

```text
Admit people as Users: one invite key joins all of a User's devices and Worker Hosts

Usage: supertag user [OPTIONS] <COMMAND>

Commands:
  invite    Admit a person as a User and print an invite key that joins all their devices and Worker Hosts. Invite an existing User again, with only their name, for another key
  set-tags  Replace the shared Tags a User's devices may talk to. Their personal Tags and the Tags they sponsor stay theirs. With neither --tag nor --all-tags, they reach no shared Tag
  remove    Remove a User: revoke every device, Worker Host, and invite key of theirs at once, and move their personal Tags, the Tags they sponsor, and unfinished Projects to another User. Refused while they own anything and --transfer-to names no one; a Tag they only sponsor then has no Sponsor. Their name is never reused
  help      Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag user invite`

```text
Admit a person as a User and print an invite key that joins all their devices and Worker Hosts. Invite an existing User again, with only their name, for another key

Usage: supertag user invite [OPTIONS] <NAME>

Arguments:
  <NAME>  The User's name, such as alice: 1-50 lowercase letters, digits, and hyphens

Options:
      --display-name <DISPLAY_NAME>
          The person's name as people read it, such as "Alice Ng". Required for a new User
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --role <ROLE>
          The Role the User's personal Tag takes. Default: the Control Plane's `personal` Role
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --tag <TAG>
          A shared Tag the User's devices may talk to. Repeat for more Tags
      --all-tags
          Let the User's devices talk to every shared Tag, including Tags created later
      --expires-in-seconds <EXPIRES_IN_SECONDS>
          Shorter or longer key lifetime. Default: 7 days; at most 90 days
  -h, --help
          Print help
```

## `supertag user set-tags`

```text
Replace the shared Tags a User's devices may talk to. Their personal Tags and the Tags they sponsor stay theirs. With neither --tag nor --all-tags, they reach no shared Tag

Usage: supertag user set-tags [OPTIONS] <NAME>

Arguments:
  <NAME>  The User whose Tags change

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          A shared Tag the User's devices may talk to. Repeat for more Tags
      --all-tags
          Let the User's devices talk to every shared Tag, including Tags created later
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag user remove`

```text
Remove a User: revoke every device, Worker Host, and invite key of theirs at once, and move their personal Tags, the Tags they sponsor, and unfinished Projects to another User. Refused while they own anything and --transfer-to names no one; a Tag they only sponsor then has no Sponsor. Their name is never reused

Usage: supertag user remove [OPTIONS] <NAME>

Arguments:
  <NAME>  The User to remove

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --transfer-to <TRANSFER_TO>
          The User who takes over their personal Tags, the Tags they sponsor, and unfinished Projects
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag connect`

```text
Save a Gateway under a name for `--gateway NAME`. Reads one secret from SUPERTAG_OPERATOR_TOKEN, or from standard input when that is not set, with a masked prompt in a terminal: an operator token is checked and saved; a User's invite key (stak_...) enrolls this device as client:NAME and saves only the resulting credential. With --keep-credential it reads no secret and points a saved Gateway at a new URL

Usage: supertag connect [OPTIONS] --name <NAME> <URL>

Arguments:
  <URL>  The Gateway URL, such as https://supertag.example.com, with a path when it sits under one

Options:
      --name <NAME>
          The name to save it under
      --client-name <CLIENT_NAME>
          The client name this device enrolls as with an Auth Key. Defaults to its host name
      --replace
          Replace a Gateway already saved under this name for the same origin
      --keep-credential
          Point the Gateway saved under this name at URL and keep its saved credential, as after the Gateway moves. The credential is checked at URL first. TLS files come from the flags and variables below, as for a new connection, not from the saved Gateway
      --server-ca-file <SERVER_CA_FILE>
          PEM file of the certificate authority that signed the Gateway's TLS certificate. Default: SUPERTAG_SERVER_CA_FILE
      --client-cert-file <CLIENT_CERT_FILE>
          PEM client certificate for a Gateway that requires mutual TLS. Default, with the key: SUPERTAG_CLIENT_CERT_FILE and SUPERTAG_CLIENT_KEY_FILE
      --client-key-file <CLIENT_KEY_FILE>
          PEM private key of the client certificate
  -h, --help
          Print help
```

## `supertag disconnect`

```text
Forget a Gateway saved with `supertag connect`: remove it and its credential from this device. Its enrolled client stays until an operator revokes it. A Gateway saved in the desktop app is removed there

Usage: supertag disconnect <NAME>

Arguments:
  <NAME>  The name the Gateway is saved under

Options:
  -h, --help  Print help
```

## `supertag tag`

```text
Set up and retire Tags

Usage: supertag tag [OPTIONS] <COMMAND>

Commands:
  context  Inspect portable Tag knowledge and published Skills, or manage an onboarding mandate
  put      Set the instructions and allowed actions for a Tag
  retire   Retire a Tag by ID while preserving its work history
  update   Change where a Tag works: add or remove its location on a connected surface. Its own --control-plane, --state-directory, and --file name the local configuration it edits
  help     Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag tag context`

```text
Inspect portable Tag knowledge and published Skills, or manage an onboarding mandate

Usage: supertag tag context [OPTIONS] --source <SOURCE> <TAG_ID>

Arguments:
  <TAG_ID>  Tag ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --source <SOURCE>
          Enrolled event source whose fresh Runs may use this knowledge
      --action <ACTION>
          Use configure for the owner alone or configure-workers to include its Work Sessions. Changes require the current revision [default: inspect] [possible values: inspect, configure, configure-workers, approve, reject, disable, restore]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --project <PROJECT>
          Shared owner Project allowed to propose changes [default: ""]
      --auto-publish
          Publish successful proposals from authorized Sessions automatically for this scope
      --revision <REVISION>
          Expected revision, zero on first configuration [default: 0]
      --candidate <CANDIDATE>
          Proposal ID for review or rollback [default: ""]
      --read-from <READ_FROM>
          Read the selected proposal or current snapshot on this local file Volume
  -h, --help
          Print help
```

## `supertag tag put`

```text
Set the instructions and allowed actions for a Tag

Usage: supertag tag put [OPTIONS] --instructions <INSTRUCTIONS> <TAG_ID>

Arguments:
  <TAG_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --name <DISPLAY_NAME>
          Display name. Defaults to the Tag ID for a new Tag
      --instructions <INSTRUCTIONS>
          Standing instructions the Tag follows in every Run
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --allow <ALLOW>
          Action the Tag may take, such as files:read. Repeat for each action
      --permission-set <SET>
          A Permission Set the Tag holds itself, by ID or name: it applies to all the Tag's work, as if a Role it holds named it. Repeat for each; the list replaces the Tag's own Permission Sets, and none removes them. Omit to keep them as they are
      --context-set <SET>
          A Context Set the Tag holds itself, by ID or name, as --permission-set describes
      --resource-set <SET>
          A shared Resource Set, by ID or name. Repeat to replace all direct bindings or use none to clear
      --require-workstream-approval
          Require approval before this Tag posts to a Team Workstream
      --workstream-approver <WORKSTREAM_APPROVER>
          Bare operator ID eligible to approve. Omit to allow any eligible operator
      --require-mailbox-approval
          Require approval before this Tag sends a direct message
      --mailbox-approver <MAILBOX_APPROVER>
          Bare operator ID eligible to approve a direct message
      --workspace <WORKSPACE|PATH>
          The Workspace to work in, or a folder such as . or ../site: the local services add its git repository as a Workspace first when they don't have it, and the Tag follows the branch checked out there unless --workspace-ref or --workspace-base says otherwise
      --workspace-base <WORKSPACE_BASE>
          Full local Git base commit every Session starts from. Omit for a remote Workspace
      --workspace-ref <WORKSPACE_REF>
          Local Git branch whose current commit each new Session starts from, such as main
      --workspace-mounts <WORKSPACE_MOUNTS>
          JSON array of {volumeId,destination,maxBytes,access} for Workspace Volume copies; maxBytes defaults to 1 GiB (at most 20 GiB); access is read-only (default) or read-write
      --workspace-mcp <WORKSPACE_MCP>
          A server the Workspace's `.mcp.json` declares that this Tag's Runs may use, read from the Run's base commit. May be repeated
      --workspace-reference <WORKSPACE>
          Another Workspace this Tag's Runs read, checked out read-only beside its own and never delivered: a Workspace a Worker Host maps, read at the branch its repository has checked out, or a remote Workspace, at the commit each Session pins. May be repeated
      --harness <HARNESS>
          Required harness for Runs accepted from this Tag [possible values: codex, claude-code, openai-agents, opencode, cursor]
      --model <MODELS>
          Allowed model IDs, with the default first. May be repeated
      --effort <EFFORTS>
          Allowed reasoning efforts, with the default first. May be repeated
      --lead [<LEAD>]
          Make this the Control Plane's lead Tag, or with false, stop it being the lead. Omit to keep it as it is. At most one Tag is the lead [possible values: true, false]
      --max-work-sessions <MAX_WORK_SESSIONS>
          How many Work Sessions the Tag may have open at once, across all its conversations, from 1 to 1,024. Omit to keep it as it is; a new Tag gets 8
      --work-session-harness <WORK_SESSION_HARNESS>
          Harness for Work Sessions started without one: any, or empty to use the Tag harness [possible values: any, ""]
      --memory [<MEMORY>]
          Keep memory: notes the Tag writes and a daily review of its work. With false, the Tag keeps no notes and does not review. Omit to keep it as it is; a new Tag keeps memory [possible values: true, false]
      --start-rate <START_RATE>
          At most how many of the Tag's Attempts start per period, as STARTS/PERIOD such as 10/1h (periods in m, h, or d, from 1m to 7d), or none to remove it. A Run over it waits; a person's message always starts. Omit to keep it as it is; a new Tag has none
      --volume <VOLUME>
          The Volume that keeps the Tag's work beyond any one Worker Host: a copy of every capture, written by the capturing host directly. none removes it. A capture fails when its copy cannot be written. Omit to keep it as it is; a new Tag has none
      --sponsor <USER>
          The Tag's Sponsor: the User accountable for it, who may decide its approval requests and receives the questions it asks. none removes it. Refused for a personal Tag, whose owner is its Sponsor. Omit to keep it as it is; a new Tag has none
      --home-team <TEAM>
          The Tag's home Team, by ID or name: the one of its Teams whose Workstream it posts to and whose lead answers for it. A Tag in one Team needs none named. none removes the name. Omit to keep it as it is
  -h, --help
          Print help
```

## `supertag tag retire`

```text
Retire a Tag by ID while preserving its work history

Usage: supertag tag retire [OPTIONS] <TAG_ID>

Arguments:
  <TAG_ID>  

Options:
      --dry-run
          Show blockers and what retirement would detach
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag tag update`

```text
Change where a Tag works: add or remove its location on a connected surface. Its own --control-plane, --state-directory, and --file name the local configuration it edits

Usage: supertag tag update [OPTIONS] <TAG>

Arguments:
  <TAG>  

Options:
      --add-location <PROVIDER>
          Admit work for the Tag at a location of a connected surface account [possible values: slack, github, linear, lark, teams, email]
      --remove-location <PROVIDER>
          Stop admitting work for the Tag at the location [possible values: slack, github, linear, lark, teams, email]
      --account <ACCOUNT>
          Surface Account name from `supertag setup surface`. Needed when several accounts of the provider exist
      --channel-id <CHANNEL_ID>
          Slack or Teams channel ID
      --team-id <TEAM_ID>
          Linear team ID or Microsoft Teams team ID
      --chat-id <CHAT_ID>
          Lark chat ID
      --repo <REPOSITORY>
          GitHub repository as OWNER/NAME
      --repo-id <REPOSITORY_ID>
          GitHub numeric repository ID
      --allowed-user <ALLOWED_USERS>
          Provider user ID allowed to ask the Tag for work there (numeric on GitHub). Repeat for more users
      --gateway <URL|NAME>
          Gateway URL or saved Gateway name. Defaults to this machine's running local services
      --state-directory <STATE_DIRECTORY>
          State directory with supertag.yaml and the file credential vault. Defaults to SUPERTAG_STATE_DIR, then ~/.supertag
  -f, --file <FILE>
          Services file to record the surface in. Defaults to STATE_DIRECTORY/supertag.yaml
  -h, --help
          Print help

The local Gateway serves one location per Surface Account and one per provider; remove a location before adding another.
```

## `supertag run`

```text
Submit, cancel, and steer Runs, and read their events, usage, and published results

Usage: supertag run [OPTIONS] <COMMAND>

Commands:
  submit           Accept one turn of work in a Tag's Session
  cancel           Cancel a Run
  events           Read a page of recorded Run events
  trace            Print the trace of an Attempt: what its harness reasoned, each tool call with its input and output, and what it said, as one ATIF document. Operators only
  search           Search the stored traces for steps that hold every word: what a harness reasoned, its tool calls, the start of each tool output, and what it said. Prints pointers, newest first, each with a snippet; `run trace` prints the trace a hit names. Operators only
  usage            Read native token usage recorded for an Attempt
  input            Send a message to a running Run, with a queued fallback if it cannot take it
  resolve-attempt  Record an audited decision for a stopped, uncertain Attempt
  help             Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag run submit`

```text
Accept one turn of work in a Tag's Session

Usage: supertag run submit [OPTIONS] --tag <TAG> --session <SESSION> <PROMPT>

Arguments:
  <PROMPT>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Tag that does the work
      --session <SESSION>
          Session that the turn belongs to; a new name starts a new Session
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --max-reported-tokens <MAX_REPORTED_TOKENS>
          Stop the turn when its reported token count reaches this limit
      --max-reported-cost-minor <MAX_REPORTED_COST_MINOR>
          Apply a provider-reported spending limit in minor currency units
      --reported-cost-currency <REPORTED_COST_CURRENCY>
          Three-letter currency for the reported cost limit
      --max-native-agents <MAX_NATIVE_AGENTS>
          Limit native agents and Work Sessions started by this turn
      --outputs <OUTPUTS>
          Read declared output requirements from a JSON file
      --artifact-input <ARTIFACT_ID:PATH>
          Include one submitted artifact file from the same Project. Repeat for more files
  -h, --help
          Print help
```

## `supertag run cancel`

```text
Cancel a Run

Usage: supertag run cancel [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag run events`

```text
Read a page of recorded Run events

Usage: supertag run events [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>  

Options:
      --after <AFTER>
          Only entries after this sequence number [default: 0]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag run trace`

```text
Print the trace of an Attempt: what its harness reasoned, each tool call with its input and output, and what it said, as one ATIF document. Operators only

Usage: supertag run trace [OPTIONS] <RUN_ID>

Arguments:
  <RUN_ID>  

Options:
      --attempt <ATTEMPT>
          The Attempt whose trace to print. Default: the Run's latest that stored one
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --raw
          Print the harness's own session records, as JSON lines, instead of the ATIF document
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --host-storage <DIRECTORY>
          With traces kept on Worker Hosts: the artifact directory of the Worker Host that holds this one, on this machine. Default: the local services' host of that name
  -h, --help
          Print help
```

## `supertag run search`

```text
Search the stored traces for steps that hold every word: what a harness reasoned, its tool calls, the start of each tool output, and what it said. Prints pointers, newest first, each with a snippet; `run trace` prints the trace a hit names. Operators only

Usage: supertag run search [OPTIONS] <QUERY>

Arguments:
  <QUERY>  Words to find, matched whole in any case. Words joined by punctuation, or inside double quotes, must be side by side

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Only this Tag's traces
      --session <SESSION>
          Only this Session's traces
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --harness <HARNESS>
          Only traces of this harness, such as claude-code
      --since <SINCE>
          Only steps indexed at or after this RFC 3339 time or UTC date
      --until <UNTIL>
          Only steps indexed before this RFC 3339 time or UTC date
      --limit <LIMIT>
          Most hits to return, up to 50 [default: 20]
      --before <BEFORE>
          Continue from the next_before the previous page returned
  -h, --help
          Print help
```

## `supertag run usage`

```text
Read native token usage recorded for an Attempt

Usage: supertag run usage [OPTIONS] <RUN_ID> <ATTEMPT_ID>

Arguments:
  <RUN_ID>      
  <ATTEMPT_ID>  

Options:
      --after <AFTER>
          Only entries after this sequence number [default: 0]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag run input`

```text
Send a message to a running Run, with a queued fallback if it cannot take it

Usage: supertag run input [OPTIONS] <RUN_ID> <TEXT>

Arguments:
  <RUN_ID>  
  <TEXT>    

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag run resolve-attempt`

```text
Record an audited decision for a stopped, uncertain Attempt

Usage: supertag run resolve-attempt [OPTIONS] --decision <DECISION> --evidence <EVIDENCE> <RUN_ID> <ATTEMPT_ID>

Arguments:
  <RUN_ID>      
  <ATTEMPT_ID>  

Options:
      --decision <DECISION>
          Mark the Attempt failed, or run the Run again [possible values: failed, retry]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --evidence <EVIDENCE>
          What you checked that shows the Attempt stopped and what it did
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --confirmed-stopped
          Confirm that no process of this Attempt is still running
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag volume`

```text
Register Volumes and copy immutable artifact files into explicitly mapped storage

Usage: supertag volume [OPTIONS] <COMMAND>

Commands:
  put         Register a file or S3-compatible Volume. Existing metadata requires its exact revision
  credential  Store or remove an S3 Volume's signing credential in this machine's credential vault. Run it on the machine that runs the Control Plane, or with its vault
  help        Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag volume put`

```text
Register a file or S3-compatible Volume. Existing metadata requires its exact revision

Usage: supertag volume put [OPTIONS] --source <SOURCE> --operation-id <OPERATION_ID> <VOLUME_ID>

Arguments:
  <VOLUME_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --source <SOURCE>
          Canonical file:///absolute/path or s3://bucket/prefix. The Control Plane supplies storage endpoints and credentials
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --expected-revision <EXPECTED_REVISION>
          The revision you last read, or 0 to create. The change is refused when it no longer matches [default: 0]
  -h, --help
          Print help
```

## `supertag volume credential`

```text
Store or remove an S3 Volume's signing credential in this machine's credential vault. Run it on the machine that runs the Control Plane, or with its vault

Usage: supertag volume credential [OPTIONS] <COMMAND>

Commands:
  set     Store the credential the Control Plane signs an S3 Volume's object URLs with. The access key comes from SUPERTAG_VOLUME_ACCESS_KEY_ID, the secret from SUPERTAG_VOLUME_SECRET_ACCESS_KEY, and an optional session token from SUPERTAG_VOLUME_SESSION_TOKEN. Worker Hosts never receive it
  remove  Remove an S3 Volume's signing credential from this machine's credential vault
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag volume credential set`

```text
Store the credential the Control Plane signs an S3 Volume's object URLs with. The access key comes from SUPERTAG_VOLUME_ACCESS_KEY_ID, the secret from SUPERTAG_VOLUME_SECRET_ACCESS_KEY, and an optional session token from SUPERTAG_VOLUME_SESSION_TOKEN. Worker Hosts never receive it

Usage: supertag volume credential set [OPTIONS] --endpoint <ENDPOINT> --region <REGION> <VOLUME_ID>

Arguments:
  <VOLUME_ID>  

Options:
      --endpoint <ENDPOINT>
          The S3-compatible service's HTTPS origin, such as https://s3.us-east-1.amazonaws.com
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --region <REGION>
          The service's region, such as us-east-1, or auto
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag volume credential remove`

```text
Remove an S3 Volume's signing credential from this machine's credential vault

Usage: supertag volume credential remove [OPTIONS] <VOLUME_ID>

Arguments:
  <VOLUME_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag workspace-volume`

```text
Register a Volume whose files Runs receive as Workspace copies

Usage: supertag workspace-volume [OPTIONS] <COMMAND>

Commands:
  put   Register a Volume for Workspace data: a host directory or an S3 bucket and prefix
  help  Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag workspace-volume put`

```text
Register a Volume for Workspace data: a host directory or an S3 bucket and prefix

Usage: supertag workspace-volume put [OPTIONS] --source <SOURCE> <VOLUME_ID>

Arguments:
  <VOLUME_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --source <SOURCE>
          Canonical file:///absolute/path of the data directory, or s3://bucket/prefix
      --credential <CREDENTIAL>
          For an s3:// source, the credential name each serving Worker Host maps; never a secret
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --expected-revision <EXPECTED_REVISION>
          The revision you last read, or 0 to create. The change is refused when it no longer matches [default: 0]
  -h, --help
          Print help
```

## `supertag session`

```text
Close a Work Session, or move a Session to another provider account

Usage: supertag session [OPTIONS] <COMMAND>

Commands:
  close  Close a Work Session, so it no longer counts toward its Tag's open Work Sessions. A closed Work Session cannot be continued
  route  Move a Session to another provider account, a credential profile its Worker Host offers, by starting one Run there in a new conversation
  help   Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag session close`

```text
Close a Work Session, so it no longer counts toward its Tag's open Work Sessions. A closed Work Session cannot be continued

Usage: supertag session close [OPTIONS] <WORK_SESSION_ID>

Arguments:
  <WORK_SESSION_ID>  Work Session ID

Options:
      --discard
          Close it without landing its changes, where its Workspace would merge them
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag session route`

```text
Move a Session to another provider account, a credential profile its Worker Host offers, by starting one Run there in a new conversation

Usage: supertag session route [OPTIONS] <COMMAND>

Commands:
  start  Start one Run of the Session under a credential profile, and keep the Session on it. Starts only while the expected Run is still the Session's latest and ended cleanly, and at most once for an operation ID. Prints the receipt
  get    Show what an operation ID did: started, absent, or unknown while a start could still be on its way
  help   Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag session route start`

```text
Start one Run of the Session under a credential profile, and keep the Session on it. Starts only while the expected Run is still the Session's latest and ended cleanly, and at most once for an operation ID. Prints the receipt

Usage: supertag session route start [OPTIONS] --operation-id <OPERATION_ID> --session <SESSION> --expected-run <EXPECTED_RUN> --profile <PROFILE> --new-conversation [PROMPT]

Arguments:
  [PROMPT]  What to ask. Leave it out to run the expected Run's own request again, if that Run failed

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a repeat of the same request returns the first receipt, and any other request with the key is refused
      --session <SESSION>
          Session to move: a Work Session, or one you submit Runs to
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --expected-run <EXPECTED_RUN>
          The Session's latest Run, as you last saw it
      --profile <PROFILE>
          Credential profile to run it under
      --new-conversation
          Authorize a new conversation. A provider account cannot resume another's, so what only the old conversation held is not carried over
  -h, --help
          Print help
```

## `supertag session route get`

```text
Show what an operation ID did: started, absent, or unknown while a start could still be on its way

Usage: supertag session route get [OPTIONS] <OPERATION_ID>

Arguments:
  <OPERATION_ID>  The operation ID supplied to session route start

Options:
      --fence
          If nothing started, retire the ID so that nothing can, and answer absent. A later start needs a new ID
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag schedule`

```text
Wake a Tag later in your conversation with it, or pause and resume a Schedule

Usage: supertag schedule [OPTIONS] <COMMAND>

Commands:
  create    Wake a Tag later in your conversation with it, once (--at) or on a recurrence (--every). The note is what the Tag is asked to do when it wakes
  pause     Stop a Schedule firing until it is resumed
  resume    Let a paused Schedule fire again. A recurrence continues at its next occurrence; a one-off whose time passed fires at once
  backfill  Replay a recurring Schedule's occurrences that queued no turn, such as those missed while SuperTag was down, one turn each, at most 24
  help      Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag schedule create`

```text
Wake a Tag later in your conversation with it, once (--at) or on a recurrence (--every). The note is what the Tag is asked to do when it wakes

Usage: supertag schedule create [OPTIONS] <NOTE>

Arguments:
  <NOTE>  What the Tag should do when it wakes

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          The Tag to wake, in your conversation with it
      --project <PROJECT>
          The Project to wake instead: the Schedule fires in its conversation, counts against its budget, and is cancelled when it closes
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --role <ROLE>
          Role whose duty receives the wake-up
      --responsibility <RESPONSIBILITY>
          Standing responsibility ID within the Role
      --at <AT>
          Once: a duration ahead such as 90m, 2h, or 3d, or a time such as 2026-11-17T09:00
      --every <EVERY>
          Recurring: a five-field cron expression such as "0 9 * * MON", or @hourly, @daily, or @weekly, at least an hour apart
      --time-zone <TIME_ZONE>
          The IANA time zone that times and recurrences are read in, such as Europe/Berlin. Defaults to the Control Plane's
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag schedule pause`

```text
Stop a Schedule firing until it is resumed

Usage: supertag schedule pause [OPTIONS] <SCHEDULE_ID>

Arguments:
  <SCHEDULE_ID>  Schedule ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag schedule resume`

```text
Let a paused Schedule fire again. A recurrence continues at its next occurrence; a one-off whose time passed fires at once

Usage: supertag schedule resume [OPTIONS] <SCHEDULE_ID>

Arguments:
  <SCHEDULE_ID>  Schedule ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag schedule backfill`

```text
Replay a recurring Schedule's occurrences that queued no turn, such as those missed while SuperTag was down, one turn each, at most 24

Usage: supertag schedule backfill [OPTIONS] --from <FROM> <SCHEDULE_ID>

Arguments:
  <SCHEDULE_ID>  Schedule ID

Options:
      --from <FROM>
          The earliest occurrence to replay: an RFC 3339 time such as 2026-11-10T09:00:00Z, or a duration ago such as 3d or 12h
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger`

```text
Manage signed event sources, test a Trigger, or inspect deliveries

Usage: supertag trigger [OPTIONS] <COMMAND>

Commands:
  configure-source  Enroll a signed event source or replace its full set of eligible Tags
  import-examples   Import recent historical examples without delivering events or waking Tags
  subscription      Inspect a Tag's active rule, recent changes, preview evidence and deliveries
  source            Inspect event grants, active subscribers and the latest receipts
  publish           Send a signed event to an enrolled source with the local secret reference
  test              Post an event to a Trigger as another system would: sign the body with the Trigger's secret and send it to the Gateway's Trigger endpoint. An accepted event wakes the Tag. The secret is read on this machine: its secret file, or its credential in the credential store this machine's environment selects, as the Gateway's own
  deliveries        List a Trigger's recent deliveries, newest first: accepted, filtered, duplicate, refused by its Project with the reason, or with a bad signature, from the last 7 days
  help              Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger configure-source`

```text
Enroll a signed event source or replace its full set of eligible Tags

Usage: supertag trigger configure-source [OPTIONS] --event-type <EVENT_TYPE> --resource <RESOURCE> --secret-ref <SECRET_REF> <ID>

Arguments:
  <ID>  Event source ID

Options:
      --event-type <EVENT_TYPE>
          Exact type accepted in signed events
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --resource <RESOURCE>
          Exact upstream resource accepted in signed events
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --secret-ref <SECRET_REF>
          Absolute Gateway file path or credential:NAME. Never pass a secret value
      --tag <TAG>
          Repeat for each Tag allowed to subscribe. Omit to revoke all
      --schema <SCHEMA>
          JSON field definitions for event data. Omit to preserve the existing schema
      --example-tag <EXAMPLE_TAG>
          Allow this eligible Tag to inspect projected examples and test filters. Repeat for each
      --revision <REVISION>
          Current revision when replacing grants or rotating the credential reference [default: 0]
  -h, --help
          Print help
```

## `supertag trigger import-examples`

```text
Import recent historical examples without delivering events or waking Tags

Usage: supertag trigger import-examples [OPTIONS] --revision <REVISION> --file <FILE> <ID>

Arguments:
  <ID>  Event source ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --revision <REVISION>
          Expected source revision
      --file <FILE>
          JSON array of 1 to 10 objects with id, occurred_at_ms and data
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger subscription`

```text
Inspect a Tag's active rule, recent changes, preview evidence and deliveries

Usage: supertag trigger subscription [OPTIONS] --tag <TAG> <ID>

Arguments:
  <ID>  Event source ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Tag ID
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger source`

```text
Inspect event grants, active subscribers and the latest receipts

Usage: supertag trigger source [OPTIONS] <ID>

Arguments:
  <ID>  Event source ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger publish`

```text
Send a signed event to an enrolled source with the local secret reference

Usage: supertag trigger publish [OPTIONS] --body <BODY> <ID>

Arguments:
  <ID>  Event source ID

Options:
      --body <BODY>
          File containing the signed event input as JSON, at most 64 KB
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --config <FILE>
          Use the private credential file of the deployment this supertag-deploy.yaml describes, which `supertag deploy secret push` uploads, instead of the configured vault
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger test`

```text
Post an event to a Trigger as another system would: sign the body with the Trigger's secret and send it to the Gateway's Trigger endpoint. An accepted event wakes the Tag. The secret is read on this machine: its secret file, or its credential in the credential store this machine's environment selects, as the Gateway's own

Usage: supertag trigger test [OPTIONS] --body <FILE> <TRIGGER_ID>

Arguments:
  <TRIGGER_ID>  Trigger ID

Options:
      --body <FILE>
          A file holding the JSON event to post, at most 64 KB
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --config <FILE>
          Use the private credential file of the deployment this supertag-deploy.yaml describes, which `supertag deploy secret push` uploads, instead of the configured vault
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag trigger deliveries`

```text
List a Trigger's recent deliveries, newest first: accepted, filtered, duplicate, refused by its Project with the reason, or with a bad signature, from the last 7 days

Usage: supertag trigger deliveries [OPTIONS] <TRIGGER_ID>

Arguments:
  <TRIGGER_ID>  Trigger ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag input`

```text
Resolve a message whose delivery to a running Run is uncertain

Usage: supertag input [OPTIONS] <COMMAND>

Commands:
  resolve  Record a decision and evidence for a message whose delivery is uncertain
  help     Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag input resolve`

```text
Record a decision and evidence for a message whose delivery is uncertain

Usage: supertag input resolve [OPTIONS] --evidence <EVIDENCE> <INPUT_ID> <DECISION>

Arguments:
  <INPUT_ID>  
  <DECISION>  [possible values: fail, retry]

Options:
      --evidence <EVIDENCE>
          What you checked that shows whether the message arrived
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag test`

```text
Check operator settings by sending a sample

Usage: supertag test <COMMAND>

Commands:
  notification  Send a sample notification through every destination a Gateway notifies
  help          Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## `supertag test notification`

```text
Send a sample notification through every destination a Gateway notifies

Usage: supertag test notification [OPTIONS]

Options:
      --gateway <GATEWAY>
          Gateway URL; reads SUPERTAG_OPERATOR_TOKEN. Without it, the local Gateway
      --state-directory <STATE_DIRECTORY>
          Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR)
      --project <PROJECT>
          Link the sample to this Project [default: ""]
  -h, --help
          Print help
```

## `supertag spend`

```text
Report recorded spend by Project, Tag, day, or Team

Usage: supertag spend [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --by <BY>
          Group Attempts by Project (default), Tag, UTC day claimed, or the Tag's home Team as membership stands now [default: project] [possible values: project, tag, day, team]
      --since <SINCE>
          Only Attempts claimed at or after this RFC 3339 time
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag metrics`

```text
Read an operational snapshot: resource and Run counts, usage, Worker Host capacity, Mailbox and reply backlogs, and how Tags' memory is used on this machine's Worker Hosts

Usage: supertag metrics [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag get`

```text
Read one resource by kind and ID, or list a kind, as JSON

Usage: supertag get [OPTIONS] <COMMAND>

Commands:
  tag               Read a Tag by its permanent ID, including after retirement, or list active Tags [alias: tags]
  run               Read a Run, or list recent Runs, newest first [alias: runs]
  project           Read one Project, or list Projects [alias: projects]
  team              Read one Team by ID or name, or list Teams, optionally for one member Tag [alias: teams]
  host              Read one Worker Host, or list Worker Hosts and their readiness [alias: hosts]
  gateway           Read one enrolled Gateway, or list them, revoked ones included [alias: gateways]
  client            Read one enrolled client device, or list them, revoked ones included [alias: clients]
  session           Read one Work Session, its latest Run, and its report, or list the Work Sessions started from a parent Session [alias: sessions]
  role              Read a Role by ID or name, or list Roles [alias: roles]
  permission-set    Read a Permission Set by ID or name, or list Permission Sets [alias: permission-sets]
  context-set       Read a Context Set by ID or name, or list Context Sets [alias: context-sets]
  resource-set      Read a Resource Set by ID or name, or list Resource Sets [alias: resource-sets]
  volume            Read one Volume, or list registered Volumes [alias: volumes]
  volume-copy       Read one recorded artifact copy, or list them newest first, optionally for one Volume [alias: volume-copies]
  workspace-volume  Read one Workspace data Volume [alias: workspace-volumes]
  workspace         Read one remote Workspace, or list them [alias: workspaces]
  auth-key          Read one Auth Key without its secret, or list Auth Keys, revoked, expired and used ones included [alias: auth-keys]
  user              Read one User, or list Users: the people admitted to the Control Plane [alias: users]
  operator-token    Read one Operator Token without its secret, or list them. Admin operator token only [alias: operator-tokens]
  artifact          Read an artifact's provenance and exact file manifest, or list the artifacts a Run captured [alias: artifacts]
  landing           Read where one Session's changes landed on a remote Workspace, or list landings [alias: landings]
  reply             Read a connector reply, its delivery status, and its audit history, or list replies [alias: replies]
  input             Read the delivery status and fallback Run of a message sent to a running Run [alias: inputs]
  surface-account   Read one verified connector account, or list them [alias: surface-accounts]
  surface-location  Read one surface location's Tag and policy, or list locations [alias: surface-locations]
  role-assignment   List Role assignments [alias: role-assignments]
  mailbox-grant     List the incoming and outgoing direct message grants of a Tag [alias: mailbox-grants]
  message           List the messages sent to or from a Tag [alias: messages]
  workstream-post   List a Team's newest Workstream posts, or those after a sequence [alias: workstream-posts]
  approval          Read the action, resource, and exact arguments an approval requests, or list approval history [alias: approvals]
  outcome           Read a measured result and up to 50 recent observations [alias: outcomes]
  question          Read the full question a Run asked [alias: questions]
  inbox-item        List the questions and work waiting for an operator [alias: inbox-items]
  schedule          Read one Schedule: its next time, recurrence, missed occurrences, and latest turn, or list the Schedules that have not finished [alias: schedules]
  trigger           Read one Trigger: the Tag it wakes, its prompt, filter, and deduplication, or list them [alias: triggers]
  memory            Read one of a Tag's memories, or list them: what its harness keeps itself (such as Claude Code's auto-memory), read from the Worker Hosts on this machine, and what Work Sessions proposed for its daily review. Each is shared or private to one person's conversation [alias: memories]
  org               Print the organization as a tree: the operators, each User with their personal Tag and the Tags they sponsor, the Tags with no Sponsor, and the tree of Teams, each with its lead, its member Users, its member Tags, and the Teams under it. Each Tag shows its Roles and, in a Team, its Sponsor and the rule that named them. A User sees themself and the Tags and Teams they may see [alias: orgs]
  server            Print what the Control Plane is: its release, protocol, database schema and kind, and the named capabilities it serves [alias: servers]
  help              Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get tag`

```text
Read a Tag by its permanent ID, including after retirement, or list active Tags

Usage: supertag get tag [OPTIONS] [ID]

Arguments:
  [ID]  Tag ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --include-retired
          Also list retired Tags
      --limit <LIMIT>
          Most entries to return on one page [default: 100]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get run`

```text
Read a Run, or list recent Runs, newest first

Usage: supertag get run [OPTIONS] [ID]

Arguments:
  [ID]  Run ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Only this Tag's Runs
      --session <SESSION>
          Only this Session's Runs
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --limit <LIMIT>
          Most Runs to return on one page, up to 100 [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get project`

```text
Read one Project, or list Projects

Usage: supertag get project [OPTIONS] [ID]

Arguments:
  [ID]  Project ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most Projects to return on one page, up to 100. A page holds fewer when more would not fit in one response [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get team`

```text
Read one Team by ID or name, or list Teams, optionally for one member Tag

Usage: supertag get team [OPTIONS] [ID]

Arguments:
  [ID]  Team ID or name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --member <MEMBER>
          Only Teams this Tag belongs to [default: ""]
      --limit <LIMIT>
          Most entries to return on one page [default: 32]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get host`

```text
Read one Worker Host, or list Worker Hosts and their readiness

Usage: supertag get host [OPTIONS] [ID]

Arguments:
  [ID]  Worker Host ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 32]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get gateway`

```text
Read one enrolled Gateway, or list them, revoked ones included

Usage: supertag get gateway [OPTIONS] [ID]

Arguments:
  [ID]  Gateway name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 100]
      --cursor <CURSOR>
          The next_cursor of the previous page [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get client`

```text
Read one enrolled client device, or list them, revoked ones included

Usage: supertag get client [OPTIONS] [ID]

Arguments:
  [ID]  Client name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 100]
      --cursor <CURSOR>
          The next_cursor of the previous page [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get session`

```text
Read one Work Session, its latest Run, and its report, or list the Work Sessions started from a parent Session

Usage: supertag get session [OPTIONS] [ID]

Arguments:
  [ID]  Work Session ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --report-run <REPORT_RUN>
          Show the child Run associated with this report
      --parent-tag <PARENT_TAG>
          Tag that started the Work Sessions
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --parent-session <PARENT_SESSION>
          Session that started the Work Sessions
      --starter-run <STARTER_RUN>
          Only Work Sessions started by this Run
      --limit <LIMIT>
          Most entries to return on one page [default: 32]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get role`

```text
Read a Role by ID or name, or list Roles

Usage: supertag get role [OPTIONS] [ID]

Arguments:
  [ID]  Role ID or name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get permission-set`

```text
Read a Permission Set by ID or name, or list Permission Sets

Usage: supertag get permission-set [OPTIONS] [ID]

Arguments:
  [ID]  Permission Set ID or name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get context-set`

```text
Read a Context Set by ID or name, or list Context Sets

Usage: supertag get context-set [OPTIONS] [ID]

Arguments:
  [ID]  Context Set ID or name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get resource-set`

```text
Read a Resource Set by ID or name, or list Resource Sets

Usage: supertag get resource-set [OPTIONS] [ID]

Arguments:
  [ID]  Resource Set ID or name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get volume`

```text
Read one Volume, or list registered Volumes

Usage: supertag get volume [OPTIONS] [ID]

Arguments:
  [ID]  Volume ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 30]
      --after-id <AFTER_ID>
          Continue after the last ID the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get volume-copy`

```text
Read one recorded artifact copy, or list them newest first, optionally for one Volume

Usage: supertag get volume-copy [OPTIONS] [ID]

Arguments:
  [ID]  Copy ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --volume-id <VOLUME_ID>
          Only copies made into this Volume [default: ""]
      --limit <LIMIT>
          Most entries to return on one page [default: 30]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --before-order <BEFORE_ORDER>
          Continue from the next_before_order the previous page returned [default: 0]
  -h, --help
          Print help
```

## `supertag get workspace-volume`

```text
Read one Workspace data Volume

Usage: supertag get workspace-volume [OPTIONS] <ID>

Arguments:
  <ID>  Workspace Volume ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get workspace`

```text
Read one remote Workspace, or list them

Usage: supertag get workspace [OPTIONS] [ID]

Arguments:
  [ID]  Workspace ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --after-id <AFTER_ID>
          Continue after the last ID the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get auth-key`

```text
Read one Auth Key without its secret, or list Auth Keys, revoked, expired and used ones included

Usage: supertag get auth-key [OPTIONS] [ID]

Arguments:
  [ID]  Auth Key name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 100]
      --cursor <CURSOR>
          The next_cursor of the previous page [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get user`

```text
Read one User, or list Users: the people admitted to the Control Plane

Usage: supertag get user [OPTIONS] [ID]

Arguments:
  [ID]  User name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 100]
      --cursor <CURSOR>
          The next_cursor of the previous page [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get operator-token`

```text
Read one Operator Token without its secret, or list them. Admin operator token only

Usage: supertag get operator-token [OPTIONS] [ID]

Arguments:
  [ID]  Operator Token name. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get artifact`

```text
Read an artifact's provenance and exact file manifest, or list the artifacts a Run captured

Usage: supertag get artifact [OPTIONS] [ID]

Arguments:
  [ID]  Artifact ID. Omit to list with --run

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --run <RUN>
          Run whose artifacts to list
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --before-order <BEFORE_ORDER>
          Continue from the next_before_order the previous page returned [default: 0]
  -h, --help
          Print help
```

## `supertag get landing`

```text
Read where one Session's changes landed on a remote Workspace, or list landings

Usage: supertag get landing [OPTIONS] [ID]

Arguments:
  [ID]  Landing ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --run-id <RUN_ID>
          Only landings of this Run's delivery [default: ""]
      --session-id <SESSION_ID>
          Only landings of this Session [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --before-order <BEFORE_ORDER>
          Continue from the next_before_order the previous page returned [default: 0]
  -h, --help
          Print help
```

## `supertag get reply`

```text
Read a connector reply, its delivery status, and its audit history, or list replies

Usage: supertag get reply [OPTIONS] [ID]

Arguments:
  [ID]  Reply ID. Omit to list

Options:
      --account <ACCOUNT>
          Only replies sent through this connector account [default: ""]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state <STATE>
          Only replies in this delivery state [possible values: pending, claimed, delivered, failed, uncertain]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --before-order <BEFORE_ORDER>
          Continue with next_before_order from the previous page [default: 0]
  -h, --help
          Print help
```

## `supertag get input`

```text
Read the delivery status and fallback Run of a message sent to a running Run

Usage: supertag get input [OPTIONS] <ID>

Arguments:
  <ID>  Input ID, as `run input` printed it

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get surface-account`

```text
Read one verified connector account, or list them

Usage: supertag get surface-account [OPTIONS] [ID]

Arguments:
  [ID]  Surface Account ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get surface-location`

```text
Read one surface location's Tag and policy, or list locations

Usage: supertag get surface-location [OPTIONS] [ID]

Arguments:
  [ID]  Surface Location ID. Omit to list

Options:
      --account <ACCOUNT>
          Only locations of this account [default: ""]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get role-assignment`

```text
List Role assignments

Usage: supertag get role-assignment [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --role <ROLE>
          Only assignments of this Role [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --tag <TAG>
          Only assignments to this Tag [default: ""]
      --active
          Only assignments in effect now
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get mailbox-grant`

```text
List the incoming and outgoing direct message grants of a Tag

Usage: supertag get mailbox-grant [OPTIONS] --tag <TAG>

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          The Tag whose incoming and outgoing grants to list
      --limit <LIMIT>
          Most entries to return on one page [default: 32]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get message`

```text
List the messages sent to or from a Tag

Usage: supertag get message [OPTIONS] --mailbox <MAILBOX>

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --mailbox <MAILBOX>
          The Tag whose sent and received messages to list
      --limit <LIMIT>
          Most entries to return on one page [default: 32]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get workstream-post`

```text
List a Team's newest Workstream posts, or those after a sequence

Usage: supertag get workstream-post [OPTIONS] --team <TEAM>

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --team <TEAM>
          The Team whose Workstream to read, by ID or name
      --after-sequence <AFTER_SEQUENCE>
          Continue after this post sequence instead of reading the newest posts
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --limit <LIMIT>
          Most entries to return on one page [default: 16]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get approval`

```text
Read the action, resource, and exact arguments an approval requests, or list approval history

Usage: supertag get approval [OPTIONS] [ID]

Arguments:
  [ID]  Approval ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --project <PROJECT>
          Only approvals for this Project [default: ""]
      --run <RUN>
          Only approvals requested by this Run [default: ""]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --pending
          Only requests that still wait for a decision
      --limit <LIMIT>
          Most entries to return on one page [default: 20]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get outcome`

```text
Read a measured result and up to 50 recent observations

Usage: supertag get outcome [OPTIONS] <ID>

Arguments:
  <ID>  Use project:ID or duty:ROLE:RESPONSIBILITY

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get question`

```text
Read the full question a Run asked

Usage: supertag get question [OPTIONS] <ID>

Arguments:
  <ID>  The ID of the Run that asked

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get inbox-item`

```text
List the questions and work waiting for an operator

Usage: supertag get inbox-item [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --project <PROJECT>
          Only items for this Project [default: ""]
      --kind <KIND>
          Only items of this kind [possible values: question, budget, limit, run-attention, approval, mcp-login, wake-limit, team-halt, credential-expiry]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --cursor <CURSOR>
          Continue from the cursor the previous page returned [default: ""]
  -h, --help
          Print help
```

## `supertag get schedule`

```text
Read one Schedule: its next time, recurrence, missed occurrences, and latest turn, or list the Schedules that have not finished

Usage: supertag get schedule [OPTIONS] [ID]

Arguments:
  [ID]  Schedule ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Only this Tag's Schedules
      --all
          Include Schedules that are done or cancelled
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get trigger`

```text
Read one Trigger: the Tag it wakes, its prompt, filter, and deduplication, or list them

Usage: supertag get trigger [OPTIONS] [ID]

Arguments:
  [ID]  Trigger ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Only this Tag's Triggers
      --project <PROJECT>
          Only the Triggers that name this Project
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get memory`

```text
Read one of a Tag's memories, or list them: what its harness keeps itself (such as Claude Code's auto-memory), read from the Worker Hosts on this machine, and what Work Sessions proposed for its daily review. Each is shared or private to one person's conversation

Usage: supertag get memory [OPTIONS] [ID]

Arguments:
  [ID]  Memory ID. Omit to list

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Only this Tag's memory
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get org`

```text
Print the organization as a tree: the operators, each User with their personal Tag and the Tags they sponsor, the Tags with no Sponsor, and the tree of Teams, each with its lead, its member Users, its member Tags, and the Teams under it. Each Tag shows its Roles and, in a Team, its Sponsor and the rule that named them. A User sees themself and the Tags and Teams they may see

Usage: supertag get org [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --output <OUTPUT>
          Print the tree as text, or one JSON object [default: text] [possible values: text, json]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag get server`

```text
Print what the Control Plane is: its release, protocol, database schema and kind, and the named capabilities it serves

Usage: supertag get server [OPTIONS]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag describe`

```text
Describe one resource in readable text

Usage: supertag describe [OPTIONS] <KIND> <ID>

Arguments:
  <KIND>  The kind of resource. Only kinds read by ID can be described [possible values: tag, run, project, team, host, gateway, client, session, role, permission-set, context-set, resource-set, volume, volume-copy, workspace-volume, workspace, auth-key, user, operator-token, artifact, landing, reply, input, surface-account, surface-location, approval, outcome, question, schedule, trigger, memory]
  <ID>    The resource's ID or name

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag delete`

```text
Delete one resource by kind and ID

Usage: supertag delete [OPTIONS] <COMMAND>

Commands:
  team              Delete a Team and its Workstream after its Projects close [alias: teams]
  permission-set    Delete an unused Permission Set [alias: permission-sets]
  context-set       Delete an unused Context Set [alias: context-sets]
  resource-set      Delete an unused Resource Set [alias: resource-sets]
  volume            Remove a Volume's metadata when no reserved or verified copies depend on it [alias: volumes]
  workspace         Delete a remote Workspace at its exact revision [alias: workspaces]
  surface-location  Remove a location's policy and stop new work on its connector alias [alias: surface-locations]
  schedule          Cancel a Schedule. A turn it already queued stays queued [alias: schedules]
  trigger           Delete a Trigger and its deliveries. A turn it already queued stays queued [alias: triggers]
  memory            Delete one of a Tag's memories or proposals, or with --tag, all of a Tag's memory. To change a memory, tell the Tag [alias: memories]
  help              Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag delete team`

```text
Delete a Team and its Workstream after its Projects close

Usage: supertag delete team [OPTIONS] <ID>

Arguments:
  <ID>  Team ID or name

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag delete permission-set`

```text
Delete an unused Permission Set

Usage: supertag delete permission-set [OPTIONS] --expected-revision <EXPECTED_REVISION> <ID>

Arguments:
  <ID>  Permission Set ID or name

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
  -h, --help
          Print help
```

## `supertag delete context-set`

```text
Delete an unused Context Set

Usage: supertag delete context-set [OPTIONS] --expected-revision <EXPECTED_REVISION> <ID>

Arguments:
  <ID>  Context Set ID or name

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
  -h, --help
          Print help
```

## `supertag delete resource-set`

```text
Delete an unused Resource Set

Usage: supertag delete resource-set [OPTIONS] --expected-revision <EXPECTED_REVISION> <ID>

Arguments:
  <ID>  Resource Set ID or name

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
  -h, --help
          Print help
```

## `supertag delete volume`

```text
Remove a Volume's metadata when no reserved or verified copies depend on it

Usage: supertag delete volume [OPTIONS] --expected-revision <EXPECTED_REVISION> <ID>

Arguments:
  <ID>  Volume ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
  -h, --help
          Print help
```

## `supertag delete workspace`

```text
Delete a remote Workspace at its exact revision

Usage: supertag delete workspace [OPTIONS] --expected-revision <EXPECTED_REVISION> <ID>

Arguments:
  <ID>  Workspace ID

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
  -h, --help
          Print help
```

## `supertag delete surface-location`

```text
Remove a location's policy and stop new work on its connector alias

Usage: supertag delete surface-location [OPTIONS] --expected-revision <EXPECTED_REVISION> <ID>

Arguments:
  <ID>  Surface Location ID

Options:
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. The change is refused when the resource has changed since
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --dry-run
          Check the deletion and show what it would remove, without deleting anything
  -h, --help
          Print help
```

## `supertag delete schedule`

```text
Cancel a Schedule. A turn it already queued stays queued

Usage: supertag delete schedule [OPTIONS] <ID>

Arguments:
  <ID>  Schedule ID

Options:
      --dry-run
          Check that the Schedule exists and show what would be deleted, without deleting it
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag delete trigger`

```text
Delete a Trigger and its deliveries. A turn it already queued stays queued

Usage: supertag delete trigger [OPTIONS] <ID>

Arguments:
  <ID>  Trigger ID

Options:
      --dry-run
          Check that the Trigger exists and show what would be deleted, without deleting it
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag delete memory`

```text
Delete one of a Tag's memories or proposals, or with --tag, all of a Tag's memory. To change a memory, tell the Tag

Usage: supertag delete memory [OPTIONS] [ID]

Arguments:
  [ID]  Memory ID

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --tag <TAG>
          Instead of one memory, drop all of this Tag's memory: each Worker Host deletes its copies before it next runs one of the Tag's Runs, and those on this machine at once. Operators only
      --dry-run
          Check that the memory exists and show what would be deleted, without deleting it
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag watch`

```text
Stream change notices, reconnecting from the last resume token

Usage: supertag watch [OPTIONS] [KIND]...

Arguments:
  [KIND]...  Only these kinds of change; omit for every kind. `watch project ID` follows one Project's progress as a timeline until it closes. `watch inbox-item` prints each item waiting on a person once, as it appears [possible values: tag, run, conversation-message, project, team, message, workstream-post, inbox-item, schedule]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --project <PROJECT>
          With `watch inbox-item`: only items for this Project
      --kind <KIND>
          With `watch inbox-item`: only items of this kind [possible values: question, budget, limit, run-attention, approval, mcp-login, wake-limit, team-halt, credential-expiry]
      --settle-seconds <SETTLE_SECONDS>
          With `watch project ID`: seconds to wait after the Project closes for its running Sessions to record their turns [default: 10]
      --resume-token <RESUME_TOKEN>
          Continue after the last notice a previous watch printed
      --limit <LIMIT>
          Stop after this many change notices, or inbox items with `watch inbox-item`
      --reconnect-seconds <RECONNECT_SECONDS>
          Seconds to keep reconnecting with the last resume token after the connection drops. Zero exits on the first disconnect [default: 60]
      --output <OUTPUT>
          Print readable text, or JSON for scripts [default: text] [possible values: text, json]
  -h, --help
          Print help
```

## `supertag outcome`

```text
Set a measurable goal, record observations and check the result

Usage: supertag outcome [OPTIONS] <COMMAND>

Commands:
  set      Define a measurable goal
  observe  Submit a measurement
  help     Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag outcome set`

```text
Define a measurable goal

Usage: supertag outcome set [OPTIONS] --measure <MEASURE> --source <SOURCE> --baseline <BASELINE> --target <TARGET> --max-age-ms <MAX_AGE_MS> <SUBJECT>

Arguments:
  <SUBJECT>  Use project:ID or duty:ROLE:RESPONSIBILITY

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --measure <MEASURE>
          Measurement name and units
      --source <SOURCE>
          Label identifying the collector
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --baseline <BASELINE>
          Starting value for comparison
      --target <TARGET>
          Threshold that counts as success
      --at-most
          Meet the goal at or below the target. By default higher is better
      --max-age-ms <MAX_AGE_MS>
          How long a measurement stays current, in milliseconds
      --consecutive <CONSECUTIVE>
          Consecutive misses before alerting on ongoing work [default: 1]
      --wake-limit <WAKE_LIMIT>
          Maximum wake-ups for this revision. Zero only records measurements [default: 0]
      --expected-revision <EXPECTED_REVISION>
          Current revision, required when replacing an existing goal [default: 0]
  -h, --help
          Print help
```

## `supertag outcome observe`

```text
Submit a measurement

Usage: supertag outcome observe [OPTIONS] --source <SOURCE> --revision <REVISION> --event-id <EVENT_ID> --observed-at-ms <OBSERVED_AT_MS> <SUBJECT>

Arguments:
  <SUBJECT>  Use project:ID or duty:ROLE:RESPONSIBILITY

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --source <SOURCE>
          Collector label matching the goal
      --revision <REVISION>
          Revision returned when setting the goal
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --event-id <EVENT_ID>
          Stable identifier for retries of the same measurement
      --observed-at-ms <OBSERVED_AT_MS>
          Time measured, in Unix milliseconds
      --value <VALUE>
          Observed value in the units of the goal
      --missing
          Report that no value was available
  -h, --help
          Print help
```

## `supertag project`

```text
Manage a Project and inspect its owner's work

Usage: supertag project [OPTIONS] <COMMAND>

Commands:
  delegations          List requests for another Tag to own sustained work, optionally filtered by Project
  decide-delegation    Approve or deny a request to fund another Tag's Project
  create               Record a Project and queue the owner's first Run
  commit-reviews       List commit review requests and recorded verdicts for a Project
  set-limits           Change the deadline or monetary limit
  set-instructions     Replace the Project's instructions. The change reaches the next turn of its conversation and Work Sessions started after it
  context              List the files of the Project's context, or print one. Reads them from the Worker Host on this machine that keeps them; they never pass through the Control Plane
  set-runtime-actions  Replace the runtime-action ceiling for future Project turns
  pause                Pause the Project. Resuming it later queues an owner turn that reports what happened
  resume               Resume a paused Project
  cancel               Cancel the Project and its open Runs
  review               Approve the owner's assessment of a Project ready for review, or request changes with feedback the owner works from
  task                 List, add, change, reorder, or cancel the Tasks of a Project's list
  complete             Complete an open Project, ongoing or not, with an assessment of its outcome and the results that support it. Its open Runs are cancelled
  help                 Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project delegations`

```text
List requests for another Tag to own sustained work, optionally filtered by Project

Usage: supertag project delegations [OPTIONS] [PROJECT_ID]

Arguments:
  [PROJECT_ID]  Restrict the list to requests from this Project

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project decide-delegation`

```text
Approve or deny a request to fund another Tag's Project

Usage: supertag project decide-delegation [OPTIONS] --reason <REASON> <DELEGATION_ID> <DECISION>

Arguments:
  <DELEGATION_ID>  Request ID from the list of delegations
  <DECISION>       [possible values: approve, deny]

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --reason <REASON>
          Explain the decision to the requester
      --preauthorize-minor <PREAUTHORIZE_MINOR>
          Additional amount for future requests to this Tag, in minor currency units [default: 0]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --operation-id <OPERATION_ID>
          Reuse the same key when retrying this decision
  -h, --help
          Print help
```

## `supertag project create`

```text
Record a Project and queue the owner's first Run

Usage: supertag project create [OPTIONS] --owner <OWNER> <PROJECT_ID> <OUTCOME>

Arguments:
  <PROJECT_ID>  
  <OUTCOME>     

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --owner <OWNER>
          Tag that owns the Project until it is met
      --ongoing
          An ongoing responsibility with no finish, instead of an outcome that completes
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --deadline <DEADLINE>
          RFC 3339 time with a time zone by which the outcome is due
      --budget-minor <BUDGET_MINOR>
          Spending limit in minor currency units, such as cents. Requires --currency
      --currency <CURRENCY>
          Three-letter currency of the spending limit
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --runtime-action <RUNTIME_ACTIONS>
          Narrow runtime actions to this list; repeat for each allowed action
      --no-runtime-actions
          Create the Project with no runtime actions
      --notification-run <NOTIFICATION_RUN>
          Post the Project's limit notices and completion report in the thread of this surface Run, in place of its start thread
      --instructions <INSTRUCTIONS>
          Standing instructions for the Project's work, up to 16,000 characters. Unlike the outcome, they can change later with `project set-instructions`
      --instructions-file <PATH>
          File holding the instructions; `-` reads standard input
      --workspace <WORKSPACE>
          The Workspace the Project's turns and Work Sessions work in, in place of its owner Tag's. A Worker Host bound to the owner must serve it. Fixed once the Project exists
      --workspace-base <WORKSPACE_BASE>
          Full local Git base commit every Session starts from. Omit for a remote Workspace
      --workspace-ref <WORKSPACE_REF>
          Local Git branch whose current commit each new Session starts from, such as main
      --workspace-reference <WORKSPACE>
          Another Workspace the Project's Runs read, checked out read-only beside its own and never delivered. May be repeated
  -h, --help
          Print help
```

## `supertag project commit-reviews`

```text
List commit review requests and recorded verdicts for a Project

Usage: supertag project commit-reviews [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --limit <LIMIT>
          Most entries to return on one page [default: 50]
      --before-order <BEFORE_ORDER>
          Continue from the next_before_order the previous page returned [default: 0]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project set-limits`

```text
Change the deadline or monetary limit

Usage: supertag project set-limits [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --deadline <DEADLINE>
          New RFC 3339 deadline with a time zone
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --clear-deadline
          Remove the deadline
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --budget-minor <BUDGET_MINOR>
          New spending limit in minor currency units, such as cents
      --currency <CURRENCY>
          Three-letter currency of the spending limit
      --clear-budget
          Remove the spending limit
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag project set-instructions`

```text
Replace the Project's instructions. The change reaches the next turn of its conversation and Work Sessions started after it

Usage: supertag project set-instructions [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --instructions <INSTRUCTIONS>
          The new instructions, up to 16,000 characters
      --instructions-file <PATH>
          File holding the new instructions; `-` reads standard input
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --clear
          Remove the instructions
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag project context`

```text
List the files of the Project's context, or print one. Reads them from the Worker Host on this machine that keeps them; they never pass through the Control Plane

Usage: supertag project context [OPTIONS] <PROJECT_ID> [FILE]

Arguments:
  <PROJECT_ID>  
  [FILE]        A file to print, as the listing names it, such as CONTEXT.md

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project set-runtime-actions`

```text
Replace the runtime-action ceiling for future Project turns

Usage: supertag project set-runtime-actions [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --runtime-action <RUNTIME_ACTIONS>
          Runtime action future turns may use. Repeat for each action
      --no-runtime-actions
          Allow no runtime actions in future turns
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --expected-revision <EXPECTED_REVISION>
          The revision you last read. If given, the change is refused when the resource has changed since
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```

## `supertag project pause`

```text
Pause the Project. Resuming it later queues an owner turn that reports what happened

Usage: supertag project pause [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --reason <REASON>
          Why, recorded in the Project history [default: ""]
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project resume`

```text
Resume a paused Project

Usage: supertag project resume [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --reason <REASON>
          Why, recorded in the Project history [default: ""]
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project cancel`

```text
Cancel the Project and its open Runs

Usage: supertag project cancel [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --reason <REASON>
          Why, recorded in the Project history [default: ""]
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project review`

```text
Approve the owner's assessment of a Project ready for review, or request changes with feedback the owner works from

Usage: supertag project review [OPTIONS] <PROJECT_ID> <DECISION>

Arguments:
  <PROJECT_ID>  
  <DECISION>    [possible values: approve, request-changes]

Options:
      --feedback <FEEDBACK>
          What to change; required to request changes, refused on approval [default: ""]
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project task`

```text
List, add, change, reorder, or cancel the Tasks of a Project's list

Usage: supertag project task [OPTIONS] <COMMAND>

Commands:
  list    List active Tasks in order and count completed Tasks
  create  Add a Task to the Project's list. A title that matches an active Task returns that Task
  update  Change a Task's title, state, note, or place, or cancel it. Moving it to open releases the Work Session that claimed it; moving it to blocked notifies the Project's conversation
  help    Print this message or the help of the given subcommand(s)

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project task list`

```text
List active Tasks in order and count completed Tasks

Usage: supertag project task list [OPTIONS] <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --all
          Include completed and cancelled Tasks
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project task create`

```text
Add a Task to the Project's list. A title that matches an active Task returns that Task

Usage: supertag project task create [OPTIONS] <PROJECT_ID> <TITLE>

Arguments:
  <PROJECT_ID>  
  <TITLE>       Up to 200 characters on one line

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --note <NOTE>
          A note of up to 500 characters [default: ""]
      --position <POSITION>
          Its place in the list, from 1. Defaults to last
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
  -h, --help
          Print help
```

## `supertag project task update`

```text
Change a Task's title, state, note, or place, or cancel it. Moving it to open releases the Work Session that claimed it; moving it to blocked notifies the Project's conversation

Usage: supertag project task update [OPTIONS] --expected-revision <EXPECTED_REVISION> <PROJECT_ID> <NUMBER>

Arguments:
  <PROJECT_ID>  
  <NUMBER>      The Task's number, as the list names it

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --title <TITLE>
          A new title, up to 200 characters on one line
      --state <STATE>
          A new state [possible values: open, in-progress, blocked, done, cancelled]
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --note <NOTE>
          A note of up to 500 characters; empty removes it
      --position <POSITION>
          A new place in the list, from 1
      --expected-revision <EXPECTED_REVISION>
          The revision returned by the last list, create, or update
  -h, --help
          Print help
```

## `supertag project complete`

```text
Complete an open Project, ongoing or not, with an assessment of its outcome and the results that support it. Its open Runs are cancelled

Usage: supertag project complete [OPTIONS] --summary-file <SUMMARY_FILE> <PROJECT_ID>

Arguments:
  <PROJECT_ID>  

Options:
      --gateway <URL|NAME>
          Gateway URL or the name of a Gateway saved with `supertag connect` or in the desktop app. A URL reads the operator token from SUPERTAG_OPERATOR_TOKEN
      --summary-file <SUMMARY_FILE>
          File holding the assessment; `-` reads standard input
      --override-reason <OVERRIDE_REASON>
          Operator only. Record why the Project can end with unresolved work. Shares the reason and assessment with the Project's home thread
      --state-directory <STATE_DIRECTORY>
          Use the local services `supertag up` runs from this state directory. Without either option, SUPERTAG_GATEWAY_URL, else the local services in SUPERTAG_STATE_DIR or ~/.supertag
      --expected-revision <EXPECTED_REVISION>
          Refuse when the Project changed since this revision
      --operation-id <OPERATION_ID>
          Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key
  -h, --help
          Print help
```
