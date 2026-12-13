# SuperTag documentation

SuperTag is open infrastructure for autonomous organizations: you build and run persistent,
proactive, multiplayer AI actors, and give them jobs, not tasks. A **Tag** is a persistent, proactive, multiplayer AI actor with its
own identity, responsibilities, permissions, and work history. It exists independently of the
model or harness executing its work. Talk to it in your terminal, in Slack, or on a GitHub issue.
It runs work on your coding agents, asks when a decision is yours, and returns a git branch to
review. For bigger work, give it a **Project** with a result to verify, a budget, and a
deadline. The Tag plans the work and hands pieces to other Tags on its Team. Give it an ongoing
responsibility, and it acts on new reports and alerts without being asked. Your teammates direct
Tags on the same Control Plane, and Tags on different machines and coding agents work together.

Run three kinds of work on it. Engineering works out of the box: one command puts a Tag to work
in your repository, and the same setup grows into an
[engineering organization](guides/engineering-organization.md)
([example](../examples/engineering-org/)). Marketing, sales, support, or any other function runs
on the same infrastructure once you choose its Roles, tools, and events; see
[Build your own organization](guides/build-your-own.md) and the
[marketing example](../examples/marketing-org/). You can also build your own product, such as
your own alternative to Devin Bots, OpenAI dots, or Grok Bot, on SuperTag's API. See
[Applications built on SuperTag](concepts/supertag-and-other-agent-systems.md#applications-built-on-supertag).

A **Team** is a flat list of member Tags. Together, your Teams of Tags make up an **autonomous
organization**: Teams may pursue different Projects but share one Control Plane, its rules, and
its record of the work. The **Control Plane** stores the organization and schedules work.
A **Worker Host** is a machine or sandbox that runs that work. A **collaboration surface** connects
an external work tool, such as Slack or GitHub.

## Start here

Follow this order on your first visit:

1. [Install SuperTag](operations/install.md).
2. [Talk to your first Tag](../README.md#run-your-first-tag) from the terminal.
   [Talk to a Tag](guides/talk-to-a-tag.md) shows how to review a branch or create a Project.
   [Write a Project](guides/write-a-project.md) explains how to state outcomes a Tag can verify.
3. [Add a builder](guides/first-team.md) and put two Tags in a [Team](guides/teams.md).
   To direct SuperTag from Claude Code, Codex, or another coding agent, set up the
   [operator skill guide](guides/coding-agent-operator.md).
4. [Connect a collaboration surface](surfaces/README.md) when you want to work from chat or issues.
5. [Run Worker Hosts](guides/workers.md) when you need more execution capacity.
   The first-run setup already connects your own computer.
6. [Deploy an always-on Control Plane](guides/self-hosting.md).

## Choose your path

| I want to… | Start here |
| --- | --- |
| Check system tools, harness sign-in, and telemetry | [Requirements](operations/requirements.md) |
| Install the version described here | [Installation and version matching](operations/install.md) |
| Add a builder to your first Team | [First Team walkthrough](guides/first-team.md) |
| Set up SuperTag in a repository | [Start in a repository](operations/cli.md#start-in-a-repository) |
| Run SuperTag from your coding agent | [Run SuperTag from your coding agent](guides/coding-agent-operator.md) |
| Run and inspect work from the terminal | [CLI operator walkthrough](operations/cli.md) |
| Understand the main ideas | [Core concepts](concepts/README.md) |
| See SuperTag's structure in management terms: roles, accountability, authority | [The organizational model](concepts/organization.md) |
| Choose how to direct your Tags | [The interaction model](concepts/interaction-model.md) |
| Ask a Tag a question from your terminal | [Talk to a Tag from your terminal](guides/talk-to-a-tag.md) |
| Give several Tags a shared outcome | [Define and complete a Project](guides/projects.md) |
| Keep a Tag responsible as conditions change | [Maintain an ongoing responsibility](guides/ongoing-responsibilities.md) |
| Understand progress, blockers, and results | [Check a Project's progress](guides/project-overview.md) |
| Answer a question, decide an approval, or review a result | [Respond to a Project](guides/project-decisions.md) |
| Wake a Tag from CI, monitoring, or another system | [Wake a Tag from another system](guides/triggers.md) |
| Get alerts for inbox decisions | [Set up operator notifications](guides/notifications.md) |
| Start from a ready-made proactive Tag, teammates' Tags, or review team | [Example organizations](../examples/README.md) |
| Connect Slack, GitHub, Lark/Feishu, Linear, Teams, or a mailbox | [Connection guides](surfaces/README.md) |
| Run Codex, Claude Code, Cursor, OpenCode, or OpenAI Agents | [Run Worker Hosts](guides/workers.md) |
| Run Tags on open-weight models such as GLM, Kimi, and DeepSeek | [Run SuperTag on open-weight models](guides/open-models.md) |
| Let Tags change a repository on their own branches | [Work in a repository with Workspaces](guides/workspaces.md) |
| Add another agent system | [Write a harness adapter](guides/harness-adapters.md) |
| Look up a command or flag | [CLI reference](reference/cli.md) |
| Run an always-on deployment | [Self-host SuperTag](guides/self-hosting.md) |
| Keep a Worker Host on a Linux server | [Run a Worker Host on a persistent machine](guides/persistent-worker-host.md) |
| Host the Control Plane on Modal | [Deploy on Modal](guides/deploy-modal.md) |
| Compare SuperTag with other agent systems | [SuperTag and other agent systems](concepts/supertag-and-other-agent-systems.md) |
| Look up a term | [Glossary](reference/glossary.md) |

## Learn the core concepts

Read these in order when you want the complete mental model:

1. A [Tag](concepts/tags.md) is a persistent, proactive, multiplayer AI actor that holds Roles, owns Projects, and
   performs work under delegated authority.
2. A [Role](concepts/roles.md) describes a job a Tag holds: its purpose, responsibilities, how it works, and what it may do.
3. A [Project](guides/projects.md) is a desired outcome with a budget, a deadline, and a
   status. A Session is one Tag's thread of work, and a [Task](concepts/tasks.md) is one turn of
   it.
4. A [Team](guides/teams.md) groups Tags and people and may sit under another Team.
5. A Team's [Workstream](guides/workstreams.md) is its shared record of posts; every member can
   read it, and a post wakes nobody. A Tag's [Mailbox](guides/tag-messaging.md) is its inbox for
   messages from other Tags; Tags in one Team message each other without a grant.

A [Context Set](concepts/context-and-permissions.md) selects reusable knowledge that may be added to a
Task. A [Permission Set](concepts/context-and-permissions.md) selects actions that the Task may
perform. A [Resource Set](reference/resource-sets.md) caps how much work can run at once or
how much its Tags can consume from a shared budget.

Once those ideas are clear, learn where the organization and its work run:

- The [Control Plane](concepts/how-it-works.md) stores the organization, applies policy, and schedules work.
- A [Worker Host](concepts/workers.md) is a machine or sandbox that provides execution capacity.
  Its **Worklet**, the `supertag worklet` program, connects it to the Control Plane and
  claims Tasks.
- A **Worker** runs each Task Attempt: a harness adapter and the agent system it drives, such as
  Codex, Claude Code, or Cursor. The [execution overview](concepts/workers.md) explains how the
  layers fit together.
- [Multiplayer](concepts/multiplayer.md) explains how teammates and their Tags work together and share completed work safely.
- [Persistence](concepts/persistence.md) explains what survives when a sandbox or host dies.

The **Gateway** is the service the CLI, the desktop app, and SDK applications
connect to. It forwards their calls to the Control Plane, and it receives and sends collaboration
surface traffic. Worker Hosts connect to the Control Plane directly.

Concept pages explain what each part means and when to use it. They link to commands and technical
reference only when you need to configure or extend that part.

## Connect a collaboration surface

Choose the tool your team already uses:

- [Connection guide overview](surfaces/README.md)
- [Slack](surfaces/slack.md), with the [Slack app manifest](surfaces/slack-app-manifest.yaml)
- [GitHub](surfaces/github.md)
- [Lark / Feishu](surfaces/lark.md)
- [Linear](surfaces/linear.md)
- [Microsoft Teams](surfaces/teams.md)
- [Email](surfaces/email.md) — a mailbox for one Tag, read over IMAP

## Operate SuperTag

- [Self-host SuperTag](guides/self-hosting.md) — choose Docker Compose, Cloudflare, or Modal
- [Run a Worker Host on a persistent machine](guides/persistent-worker-host.md) — a Linux server that stays on, with sandboxes on the same machine
- [Configure a deployment](guides/deployment-setup.md) — `setup`, `check`, and `verify deployment` for every platform
- [Modal](guides/deploy-modal.md) — always-on Control Plane behind a web endpoint, deployed from one file with `supertag deploy`, with external PostgreSQL
- [supertag-deploy.yaml](reference/supertag-deploy-yaml.md) — the configuration `supertag deploy` reads: target, release, Gateway, settings, and TLS
- [Cloudflare](guides/deploy-cloudflare.md) — Control Plane in a Container behind a Worker, with external PostgreSQL and Vault
- [Control Plane operations](operations/control-plane.md) — health, persistence, deployment, and databases
- [Operator notifications](guides/notifications.md) — alert the operator about inbox items
- [Manage resources](operations/resources.md) — get, describe, diff, apply, delete, watch, and cancel
- [supertag.yaml and local state](reference/supertag-yaml.md) — the services `supertag up` runs (a local Control Plane, a Gateway, and a Worklet that connects this machine as a Worker Host), their settings, and what lives in `~/.supertag/`
- [Troubleshoot the first reply](guides/troubleshooting.md) — trace a request from its source to its Worker Host
- [Credential storage](reference/credential-storage.md) — where secrets live and which process can read them
- [MCP tools for GitHub, Slack, Linear, Teams, and Lark](surfaces/worker-tools.md) — preset tools and resource grants

## Coordinate work

- [Write a Project](guides/write-a-project.md) — outcomes, evidence, constraints, and limits

- [Define and complete a Project](guides/projects.md)
- [Organize Tags into Teams](guides/teams.md)
- [Set up an autonomous engineering organization](guides/engineering-organization.md) — twelve Tags in a lead, platform and product teams, shared reviewers, reliability, and release, from one example
- [Share a Team's Workstream](guides/workstreams.md)
- [Talk to a Tag from your terminal](guides/talk-to-a-tag.md)
- [Send messages between Tags](guides/tag-messaging.md)
- [Maintain an ongoing responsibility](guides/ongoing-responsibilities.md)
- [Wake a Tag from another system](guides/triggers.md) — a signed event from CI, monitoring, or any other system queues a turn
- [Check a Project's progress](guides/project-overview.md)
- [Respond to a Project](guides/project-decisions.md)
- [Work in a repository with Workspaces](guides/workspaces.md)

## Build and extend SuperTag

- [Build your own organization: marketing](guides/build-your-own.md) — the same machinery for another function: six marketing Tags, brand-voice Roles, content as branches, releases and analytics as events, and approvals before anything is published
- [Write a harness adapter](guides/harness-adapters.md)
- [Run SuperTag on open-weight models](guides/open-models.md) — GLM, Kimi, and DeepSeek through OpenCode
- [Connect your own collaboration surface](reference/connector-contract.md)
- [Call the Control Plane API](reference/control-plane-api.md)

## Implementation reference

Use these pages when you are implementing an integration, protocol, or Control Plane component:

- [Resource model](reference/resource-model.md) — public resources and their common shape
- [Resource Sets](reference/resource-sets.md) — shared limits on starts, concurrent work, tokens and spend
- [Identity and policy resolution](reference/iam.md) — identity, admission, permissions, and security rules
- [Context resolution](reference/context-resolution.md) — how declared knowledge becomes harness input
- [Project coordination reference](reference/coordination.md) — Project, Team, Mailbox, Workstream, budget, and completion rules
- [CLI reference](reference/cli.md) — every command and flag, generated from the CLI's help
- [Worker Host reference](reference/worker.md) — placement, leases, the journal, harnesses, Workspaces, and delivery
- [Harness capabilities](reference/harnesses.md) — what each harness supports, and the gaps a Tag reports
- [Connector contract](reference/connector-contract.md) — how a connector in its own process admits surface events and delivers replies
- [Devcontainer settings for remote workspaces](reference/devcontainer-subset.md) — supported repository toolchain settings and refusals
- [Sandbox provider contract](reference/sandbox-providers.md) — what a split-execution sandbox provider implements, its security rules, and the conformance suite
- [Scheduling and interrupted execution](reference/scheduling-and-recovery.md) — Worker Host selection, unknown outcomes, redelivery, and reclaiming capacity
- [Artifacts](reference/artifacts.md) — storage, limits, and handoff between Projects
- [Control Plane model](reference/control-plane.md) — service responsibilities and controllers
- [Control Plane API](reference/control-plane-api.md) — connecting, negotiation, authentication, services, and streams
- [Reliable external actions](reference/action-effects.md) — retries, receipts, and uncertain outcomes
- [API stability](reference/api-stability.md) — compatibility levels and change policy
- [Protocol definitions](../proto/supertag/runtime/v2/runtime.proto) — the `supertag.runtime.v2` protobuf package

The [contribution guide](../CONTRIBUTING.md) and [security policy](../SECURITY.md) live at the
repository root.
