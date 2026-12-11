<div align="center">

<h1>
  <img src="assets/images/supertag-mascot-round.png" alt="SuperTag's orange mascot waving" width="64" height="64">
  SuperTag
</h1>

**Open infrastructure for autonomous organizations.**

Build and run persistent, proactive, multiplayer AI actors for engineering, marketing, sales, or
any team. Self-hosted, on the harnesses (Codex, Claude Code, OpenCode, Cursor) and models you
already use.

<p>
  <img src="assets/images/supertag-meet-the-tags.png" alt="Meet the Tags — nine SuperTag mascots with round and elongated builds, colorful jackets, hats, and glasses" width="900" height="360">
</p>

**Give them jobs, not tasks.**

[An autonomous engineering organization](#an-autonomous-engineering-organization) · [The primitives](#the-primitives) · [Jobs, not tasks](#give-them-jobs-not-tasks) · [Persistent](#persistent) · [Proactive](#proactive) · [Multiplayer](#multiplayer) · [You stay in charge](#you-stay-in-charge) · [Run your first Tag](#run-your-first-tag) · [Run it yourself](#run-it-yourself) · [Build your own](#build-your-own) · [Documentation](docs/README.md)

</div>

An autonomous organization is one where AI actors hold the jobs: they keep up responsibilities,
deliver outcomes, and work with each other, while people set the direction and keep the decisions
that matter. SuperTag is the open infrastructure for building and running one. You declare
the organization in manifests, a Control Plane stores it and schedules its work, and the machines
you connect run that work on the coding agents and models you choose.

SuperTag calls each actor a **Tag**: a persistent, proactive, multiplayer AI actor with its own
identity, responsibilities, permissions, and work history. It keeps the work going between
sessions, acts without being asked, and works with your team and with other Tags. You give a Tag
a job, and Claude Code, Codex, Cursor, or OpenCode does the work one piece at a time. The Tag is
what lasts between the pieces. Tags form Teams, and your Teams of Tags are your organization.

What you can run on it:

- **An engineering organization, out of the box.** One command puts a Tag to work in your
  repository, and the same setup grows into a whole engineering organization.
  [Run your first Tag](#run-your-first-tag) · [Engineering organization example](examples/engineering-org/)
- **Marketing, sales, support, or any other function.** Choose the Roles, tools, and events for
  the function, and the same infrastructure runs it.
  [Build a marketing organization](docs/guides/build-your-own.md) · [Marketing example](examples/marketing-org/)
- **Your own product.** Build your own alternative to Devin Bots, OpenAI dots, or Grok Bot on
  SuperTag's API. [Build your own](#build-your-own)

This page follows one example, engineering: what the organization looks like, the primitives you
build it from, the jobs it is made of, what the infrastructure gives each job, how you stay in
charge, and how to start with one Tag. It ends with how to build your own.

## An autonomous engineering organization

Start with the whole picture. One self-hosted SuperTag runs an autonomous engineering
organization, with its own functions, teams, and responsibilities, that you direct like its head.

You describe the organization in configuration, the way you'd draw an org chart:

```text
you
 └─ lead                     takes your outcomes, splits them across teams, reports with evidence
     ├─ platform team        platform-lead, infra-builder              on Codex, on a server
     ├─ product team         product-lead, web-builder, api-builder     on Claude Code, on laptops
     ├─ reliability          reliability, support                      always on
     ├─ release              release-manager                            ships when you approve
     └─ shared specialists   reviewer, security-reviewer, verifier
```

- **A Role for each function.** Each Role carries its instructions, standards, models, and
  permissions. Builders edit code and run commands, reviewers only read, and the release manager
  can't ship without your approval.
- **Teams for each sub-function.** Each team has its own Workstream. Team leads message each
  other and settle the details without you.
- **Outcomes that flow down.** Give the lead an outcome with a budget and a deadline. It splits
  the work across the teams, each team delivers its part with review and a full test run, and
  the lead brings you the evidence.
- **Responsibilities that never end.** Reliability acts on every new error and red build on its
  own, security reviews every change that touches credentials, and the release manager prepares
  a release every week.
- **You decide where people stay in the loop.** Approvals for merges, releases, budgets, and any
  action you choose. Everything else, the organization handles.

SuperTag keeps every Tag running, enforces each Role's limits, records who did what and why, and
gives you one inbox for the decisions that are yours. The rest of this page takes that apart: the
primitives you build it from, the jobs it is made of, what the infrastructure does to make a job
possible, and how you stay in charge.
[Set up an autonomous engineering organization](docs/guides/engineering-organization.md) · [The organizational model, in management terms](docs/concepts/organization.md)

## The primitives

SuperTag gives you a small set of resources to build an organization from. You declare them in
manifests and apply them, and the Control Plane keeps the organization running to match.

```yaml
apiVersion: supertag/v1
kind: Role
metadata: { name: engineering-lead }
spec:
  purpose: Own the outcomes you are given. Split each across the teams and report with evidence.
  instructions: Accept work only on passing checks and a clean review. Never merge or release.
---
apiVersion: supertag/v1
kind: Tag
metadata: { name: lead }
spec:
  roles: [engineering-lead]
  workspace: { id: app, ref: main }
  runsOn: [product]
---
apiVersion: supertag/v1
kind: Team
metadata: { name: platform }
spec:
  name: Platform
  members: [platform-lead, infra-builder, reviewer]
---
apiVersion: supertag/v1
kind: Objective
metadata: { name: account-data-export }
spec:
  ownerTagId: lead
  outcome: Customers can export their account data as one archive. Done when the tests pass.
  budgetLimitMinor: 60000
  budgetCurrency: USD
```

```sh
supertag apply -f organization.yaml
```

| An organization needs | SuperTag gives you |
| --- | --- |
| Workers with a lasting identity | **Tag**: a persistent, proactive, multiplayer AI actor |
| Job descriptions | **Role**: purpose, responsibilities, instructions, and what success looks like |
| Limits on what each may do, and who must approve | **Permission Set**, with approvals on the actions you name |
| Knowledge and skills for the job | **Context Set**: the knowledge and Skills that may enter its work |
| Teams, and a shared record of what they agreed | **Team** and its **Workstream** |
| A way for workers to reach each other | **Mailbox**: Tags message each other directly |
| Goals with evidence, a budget, and a deadline | **Objective**, one-off or ongoing |
| A calendar, and events that start work | **Schedule**, and events sent through the API or a work tool |
| What was learned to carry forward | **Memory**, reviewed by the Tag itself every day |
| Somewhere to work | **Workspace** (a repository) on a **Worker Host** (a machine you connect) |
| A record of what was done and why | **Task**, **Session**, and each turn's trace |
| Decisions that stay with people | One inbox for questions and approvals |

The CLI, the desktop app, and the chat tools all use one gRPC API, and so can your own product.
[Resource model](docs/reference/resource-model.md) · [Explore the API](docs/reference/control-plane-api.md) · [Examples](examples/)

## Give them jobs, not tasks

An organization is made of jobs, so SuperTag starts from one idea: an AI actor should hold a
job, not just take tasks.

Today you give a coding agent a task: a prompt, a diff, a review, then the next prompt. It can
investigate a bug, write a fix, and run tests. But you remember what happened last time, notice the
next failure, and decide what happens next. When the work is bigger than one task, you become its
project manager: you split the work, start a coding agent on each piece, and carry context between
them.

A Tag has a job instead. A job is made of the responsibilities a Tag keeps up, such as keeping
main green, and the outcomes it delivers, such as moving 12 services to short-lived credentials.

| A task | A job |
| --- | --- |
| "Fix this flaky test" | "Keep main green", and deliver the outcomes you give it |
| Starts when you prompt it | Acts when CI fails, an alert fires, or a teammate asks |
| Ends when the diff merges | Continues, and remembers what it learned |
| You check whether it worked | It brings the evidence: the checks it ran and what it verified |
| Any coding agent session can take it | Has its own identity, permissions, and history |

Each outcome is an **Objective**. It records the evidence you'll use to decide when it's done,
and any constraints, budget, or deadline you set. The owning Tag decides what work to start,
hands pieces to the other Tags on its **Team**, reviews what comes back, and brings you findings,
branches, and the decisions that need your approval. You steer the owning Tag; you don't manage
its coding agents.

To move 12 services to short-lived credentials, give `lead` the rollout Objective. It coordinates
Tags that update trust policy and service code, review tests and telemetry, and rehearse the
cutover. You approve production cutovers and decide when to retire the shared keys.

Give each Tag its own job and permissions. You could let `lead` coordinate, give a builder
permission to edit the repository, and give a reviewer read-only access.

[Write an Objective](docs/guides/write-an-objective.md) · [How you direct work](docs/concepts/interaction-model.md)

## What a job needs

Holding a job asks three things of whatever runs the Tag. A job outlasts any one session,
includes work nobody asked for yet, and involves other people. These are what SuperTag's
infrastructure provides, whatever the job is.

### Persistent

A job outlasts the session that started it. Your coding agents do a Tag's work one piece at a
time, and the Tag is what persists between the pieces. The same Tag can investigate today's issue, review the results tomorrow, and answer
questions about both next week, even when the next piece of work runs on another coding agent or
machine. It can recall its earlier work and Objectives on its own.

<a name="next-add-your-teams-chat"></a>

Reach the same Tag from the tools you use. Talk to it in the terminal, or add a Slack channel,
GitHub repository, or Linear team to its locations. Each conversation has its own thread, and the
same Tag keeps the responsibilities you assigned it. [Connect a work tool](docs/surfaces/README.md)

### Proactive

Part of every job is noticing what needs doing. Give a Tag an ongoing responsibility, and it
works to fulfill it without waiting to be asked.
Each responsibility is an ongoing Objective, and related responsibilities belong to the same Tag.
Say `reliability` keeps your service healthy. It owns four ongoing Objectives:

| Ongoing Objective | Wakes on | Does | Leaves to you |
| --- | --- | --- | --- |
| Triage production errors | A new or regressed Sentry issue | Reproduces it, finds the change that caused it, and prepares a fix with a failing test | Merging and rolling back |
| Watch the service | A PagerDuty, Datadog, or health-check alert | Builds a timeline from logs, recent deploys, and the error spike, and prepares a revert branch | Rolling back or escalating |
| Keep main green | A failed CI run on main | Finds the breaking commit, tells a flaky test from a real failure, and prepares a fix or revert | Merging and quarantining tests |
| Keep dependencies safe | A Dependabot or Snyk advisory | Checks whether the project is affected and prepares the upgrade with test results | Major upgrades and merging |

When Sentry reports a new error, `reliability` takes it up under the first Objective. It decides
whether the error matters, starts work to reproduce and fix it, and brings you the branch, the
test, and any decision that's yours. Because one Tag holds all four, it can recall what it learned
under the others, such as the failing deploy it looked at an hour earlier. When nothing needs
doing, it rests until the next report, message, or result. Run it on an always-on host, and it
keeps its responsibilities while your laptop is off.

Give a different kind of responsibility to another Tag when it needs different permissions. A
`support` Tag that triages bug reports can read the repository and talk to reporters without
being able to prepare reverts.

You choose which events reach a Tag and what it may do in response. Forward alerts and reports
to an Objective through the Control Plane API, or mention the Tag in Slack, GitHub, or Linear.
[Set up an ongoing responsibility](docs/guides/ongoing-responsibilities.md)

### Multiplayer

Jobs on a team overlap. Self-host one shared Control Plane, and your team works with Tags
together. Each teammate directs
Tags from their own terminal or connected tools, and private terminal conversations stay private
to each person. One person can ask `reliability` about an error in Slack, and another can follow up on
the same findings on GitHub.

Your teammates' Tags coordinate with each other without involving you. When your Tag needs
something from a teammate's Tag, it messages that Tag directly. They work out the details between
themselves and record what they agreed in their Team's shared Workstream. You hear about it when a
decision is yours. The Tags can run on different coding agents and machines, so
a Tag on your laptop running Claude Code can work with one on a teammate's machine running Codex
toward the same Objective.

![You, Alex, and Sam direct your respective Tags alongside shared Tags for a team or organization, including shared specialists. The Tags coordinate with one another, and their work sessions run across Worker Hosts including your machine, teammates' machines, and VMs. One shared Control Plane coordinates the team.](assets/images/supertag-shared-control-plane.png)

[How multiplayer works](docs/concepts/multiplayer.md) · [Self-host SuperTag](docs/guides/self-hosting.md)

## You stay in charge

An organization that acts on its own is only useful if you can trust it. SuperTag puts the limits
in the infrastructure, not in a prompt.

- **Permissions.** A Tag can do only what its Role and permissions allow: which files it may
  edit, which commands it may run, and which network addresses it may reach.
- **Approvals.** You choose which actions wait for a person: merges, releases, budgets, or any
  action you name. Repository changes always come back as branches, and merging stays with you.
- **One inbox.** Questions and decisions from every Tag arrive in one place, in the terminal, the
  desktop app, or the tools your team already uses.
- **A record.** SuperTag records who did what and why. It can store each turn's trace, what
  the coding agent reasoned, ran, and said, for you to read and search later.

[Set permissions and approvals](docs/concepts/context-and-permissions.md) · [The organizational model, in management terms](docs/concepts/organization.md)

<a name="get-started"></a>

## Run your first Tag

An organization starts with one Tag. The fastest way to see the infrastructure work
is to run one in your own repository, on your own machine.

On a Mac or Linux, install Git and [Claude Code](https://code.claude.com/docs/en/setup)
or [Codex](https://developers.openai.com/codex/cli/), and sign in to it. For Claude Code, run
`claude` and log in. For Codex, sign in with `codex -c 'cli_auth_credentials_store="file"' login`,
which keeps the login in a file SuperTag's Tasks can use; a plain `codex login` on macOS keeps it
in the Keychain, which they can't. Claude Code also needs Node.js; see
[requirements and sign-in](docs/operations/requirements.md) for versions.

[Install SuperTag](docs/operations/install.md), then run this from an existing Git repository with
at least one commit.

```sh
curl -fsSL https://supertag.sh/install | sh
export PATH="$HOME/.local/bin:$PATH"
supertag init
supertag message lead "Read this repository and tell me what you would improve first."
```

`supertag init` checks your coding agent's sign-in, asks a few questions, and starts SuperTag in
the background. Keep the default Tag name, `lead`. It works in this repository, starting from the
latest commit of the branch you have checked out. `supertag message` sends your message to
`lead` and prints the reply as it arrives.

Follow up in the same conversation with another `supertag message lead`. When you’re ready to give
it part of a job, start an Objective like this.

```sh
supertag message lead "/goal Add a test for an uncovered edge case. Done when the new test and its suite pass. Ask me before changing application code."
```

A Codex lead runs the tests. A Claude Code lead set up without Docker or the unsandboxed opt-in
reads and edits files but runs no commands, so it can't run the tests and reports the "Done when"
condition as not checked; see
[Let the lead run commands](docs/operations/cli.md#let-the-lead-run-commands).

`supertag get inbox-item` lists the questions the Tag asks you; answer one with
`supertag question answer TASK_ID "..."`. When the Objective is ready, `supertag status` shows it
as `review`. Each delivered change arrives in your
repository as a `supertag/session/...` branch. Review it, then approve the Objective or ask for a
revision:

```sh
supertag describe objective OBJECTIVE_ID
supertag objective review OBJECTIVE_ID approve
supertag objective review OBJECTIVE_ID request-changes --feedback "Also cover the empty case."
```

Prefer a window to the terminal? On a Mac (Apple silicon or Intel) or Linux, [install the desktop app](docs/operations/install.md#install-the-desktop-app):
it carries its own `supertag`, sets SuperTag up on first launch, and talks to the same Tags.

[Installation options](docs/operations/install.md) · [Talk to a Tag](docs/guides/talk-to-a-tag.md) · [Run your first Team](docs/guides/first-team.md) · [Direct SuperTag from your coding agent](docs/guides/coding-agent-operator.md)

## Run it yourself

`supertag init` just started the whole infrastructure on your machine. It is open source under
Apache 2.0, and every part of it runs where you choose. A job needs access to your code, your
services, and your accounts, so you decide where that access lives. Start alone on one machine,
then share one Control Plane with your team; the parts are the same.

![Clients and collaboration tools reach the Control Plane through the Gateway. The Control Plane stores Tags and permissions in SQLite or PostgreSQL and schedules work. On each Worker Host, a Worklet claims Tasks from the Control Plane and starts a Worker for each Task Attempt. The laptop runs Codex and the server runs Claude Code, each through a harness adapter.](assets/images/supertag-architecture.png)

- **Your machines.** `supertag init` starts a local **Control Plane**, the service that stores
  your Tags and schedules their work, and connects your computer as a **Worker Host**, a machine
  or sandbox that runs the work. When your team joins, deploy the Control Plane where everyone can
  reach it, and connect laptops, servers, CI runners, or cloud VMs as Worker Hosts.
  Keep a Tag with an ongoing responsibility, such as `reliability`, on an always-on host.
- **Your coding agents and models.** Each Tag runs on the coding agent and model you choose,
  signed in with your own account or key. Open-weight models such as GLM, Kimi, and DeepSeek
  [run through OpenCode](docs/guides/open-models.md).
- **Your limits.** Each Tag can do only what its permissions allow, and you choose which actions
  wait for your approval. Codex runs commands in its own sandbox, and Claude Code, Cursor, and
  OpenCode can run theirs in local containers. A Tag reaches only the network addresses you
  allow. On Codex and in containers, its host adds credentials such as a Sentry token to allowed
  requests, so the Tag's commands never see them.

[Self-host SuperTag](docs/guides/self-hosting.md) · [Connect a Worker Host](docs/guides/workers.md) · [Set permissions and approvals](docs/concepts/context-and-permissions.md) · [See how the parts fit together](docs/concepts/how-it-works.md)

## Build your own

Nothing above is specific to engineering. An autonomous organization has more than one function,
and the same Control Plane and Worker Hosts, and the same Tags, Roles, Teams, Objectives,
permissions, memory, schedules, and approvals, work for any of them. Choose the Roles, the
tools, and the events for the function, and the same infrastructure runs it: a marketing
organization that turns each release into launch copy and reports on the numbers every week, or
sales, customer support, finance operations, recruiting, or research.
[Build your own organization: marketing](docs/guides/build-your-own.md) · [Marketing example](examples/marketing-org/)

SuperTag is also the base for a product of your own, such as your own alternative to Devin Bots,
OpenAI dots, or Grok Bot. Put your own interface on top: the Control Plane's gRPC API lets your application
create and direct Tags, send them work, and inspect their progress, with generated
TypeScript and Python bindings in the repository. [Explore the API](docs/reference/control-plane-api.md)
To run another agent system underneath, write a **harness adapter**; the built-in Python and
TypeScript adapters are working examples. The TypeScript SDK, `supertag-ai` on npm, and the
Python SDK, `supertag` on PyPI, connect your application or adapter to SuperTag:

```sh
npm install supertag-ai
python -m pip install 'supertag==0.3.38'
```

[Write a harness adapter](docs/guides/harness-adapters.md) · [Connect your own collaboration surface](docs/reference/connector-contract.md) · [Check API stability](docs/reference/api-stability.md)

## Works with

| | Options |
| --- | --- |
| **Coding agents** | Claude Code · Codex · Cursor · OpenCode · OpenAI Agents · [your own harness adapter](docs/guides/harness-adapters.md) |
| **Where you talk to Tags** | Terminal · [Slack](docs/surfaces/slack.md) · [GitHub](docs/surfaces/github.md) · [Linear](docs/surfaces/linear.md) · [Lark/Feishu](docs/surfaces/lark.md) · [Microsoft Teams](docs/surfaces/teams.md) |
| **Where work runs** | Laptops · servers · CI runners · cloud VMs · [Modal sandboxes](docs/guides/workers.md#run-a-harness-in-a-sandbox) for short jobs |

## Where SuperTag fits

SuperTag is a layer in your stack. It sits above the coding agents that do the work and below
the organization, or the product, you build on it.

```text
your organization or product    the Tags, Roles, Teams, and Objectives you declare; your own interface
SuperTag                        identity, memory, scheduling, events, permissions, approvals, the record
coding agents and models        Claude Code, Codex, Cursor, OpenCode, or your own harness adapter
your machines                   laptops, servers, CI runners, cloud VMs
```

- **It runs your coding agents; it doesn't replace them.** They still write the code. SuperTag
  is what keeps the job going when a session ends.
- **It is what a hosted AI teammate is built on.** Devin Bots, OpenAI dots, and Grok Bot are
  products on one company's models and cloud. SuperTag is the open layer for running the same
  kind of actor yourself, or for building your own product.
- **It is above any one vendor.** One organization can mix coding agents, models, and machines.

[How SuperTag compares with other agent systems](docs/concepts/supertag-and-other-agent-systems.md)

## FAQ

**What can a Tag do without asking me?** Only what its permissions allow. You decide which
actions need your approval first. Repository changes always come back as branches for you to
review, and merging stays with you.
[Set permissions and approvals](docs/concepts/context-and-permissions.md)

**How do I control changes to my repository?** Set what each Tag is allowed to do. Repository
work happens in a separate pinned checkout and comes back as a branch you can review.
[Work with repository branches](docs/guides/workspaces.md)

**Do I need a server?** You can start the Control Plane and run work on your laptop. For shared
access or work that should stay available when your laptop is off, deploy the Control Plane and
connect a Worker Host that stays online. [Self-host SuperTag](docs/guides/self-hosting.md)

**What is an autonomous organization?** Your Teams of Tags taken together. Teams pursue different
outcomes but share one Control Plane, its rules, and its record of who did what. It is autonomous
because the Tags decide what work to start and coordinate among themselves; it is still yours
because you set the jobs, the limits, and the approvals.
[The organizational model, in management terms](docs/concepts/organization.md)

**Does it run without people?** No, and it isn't meant to. You choose where people stay in the
loop: merges, releases, budgets, and any action you name wait for your approval.

**Is SuperTag only for engineering work?** No. The Tags it comes with, its examples, and delivery
by git branch start with engineering work, but the infrastructure works for any function. You
can run marketing, sales, or support on it, as in [Build your own](#build-your-own).

## Contributing and license

See the [contributor guide](CONTRIBUTING.md) for repository setup and checks. SuperTag is licensed
under [Apache 2.0](LICENSE).
