<div align="center">

<h1>
  <img src="assets/images/supertag-mascot-round.png" alt="SuperTag's orange mascot waving" width="64" height="64">
  SuperTag
</h1>

**Open infrastructure for persistent, proactive, multiplayer AI actors.**

<p>
  <img src="assets/images/supertag-meet-the-tags.png" alt="Meet the Tags — nine SuperTag mascots with round and elongated builds, colorful jackets, hats, and glasses" width="900" height="360">
</p>

[Run your first Tag](#run-your-first-tag) · [Self-host](#run-it-yourself) · [Build an app](#build-your-own) · [Documentation](docs/README.md)

</div>

In SuperTag, an AI actor is called a **Tag**. It has a name, permissions, and a history that
last across conversations. You can run one Tag on your laptop, share a Tag with teammates,
or build an app where each person has a personal assistant.

## What a Tag can do

### Persistent

Imagine a personal assistant that helps you plan a trip. On Monday you ask it to compare
train routes. On Friday you return to the same conversation and ask which option leaves
time for dinner. The Tag and its conversation survive between turns, even after you restart
SuperTag. Each conversation is a **Session**. Each turn is a **Run**.

### Proactive

Your app can send the Tag an event when a train schedule changes. With access to the
itinerary, the Tag can flag a missed connection and suggest alternatives. You choose
which events reach the Tag, what it can read, and which actions require your approval.

A Tag can wait between events. To respond while your laptop is off, run the scheduling
service and a machine that can execute the work on [always-on infrastructure](docs/guides/self-hosting.md).
[Connect events](docs/guides/triggers.md) · [Set up an ongoing responsibility](docs/guides/ongoing-responsibilities.md)

<a name="next-add-your-teams-chat"></a>

### Multiplayer

People can work with the same Tag from the terminal, Slack, or GitHub. A shared reviewer
can answer a developer's question on a pull request and post findings for the team.
Private conversations stay separate. Tags can also message each other and share updates
in a **Workstream**, a thread for a **Team** of people and Tags.

![You, Alex, and Sam direct your respective Tags alongside shared Tags for a team or organization, including shared specialists. The Tags coordinate with one another, and their work sessions run across Worker Hosts including your machine, teammates' machines, and VMs. One shared Control Plane coordinates the team.](assets/images/supertag-shared-control-plane.png)

[How multiplayer works](docs/concepts/multiplayer.md) · [Self-host SuperTag](docs/guides/self-hosting.md)

## You stay in charge

For longer work, give a Tag a **Project**. Describe the outcome, the evidence you'll use to
decide when it's done, and constraints such as a budget or deadline. You can steer the Tag
as it works and reserve decisions for yourself. For example, ask it to reproduce a bug and
report its findings with a passing regression test. Require approval for API changes.

[Write a Project](docs/guides/write-a-project.md) · [How you direct work](docs/concepts/interaction-model.md)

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

Start with a single Tag in a repository on your own machine.

On a Mac or Linux, install Git and [Claude Code](https://code.claude.com/docs/en/setup)
or [Codex](https://developers.openai.com/codex/cli/), and sign in to it. For Claude Code, run
`claude` and log in. For Codex, sign in with `codex -c 'cli_auth_credentials_store="file"' login`,
which keeps the login in a file SuperTag's Runs can use; a plain `codex login` on macOS keeps it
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

Try using the same Tag as a personal assistant. Ask it to help you plan a short
reading session, then schedule a check-in in the same conversation.

```sh
supertag message lead "I have 30 minutes to learn this repository. Pick two files and explain what to look for."
supertag schedule create --tag lead --at 30m "Ask me what I learned and suggest one follow-up question."
```

Keep SuperTag running for the check-in. For longer work with a verifiable outcome,
start a Project.

```sh
supertag message lead "/project Add a test for an uncovered edge case. Done when the new test and its suite pass. Ask me before changing application code."
```

A Codex lead runs the tests. A Claude Code lead set up without Docker or the unsandboxed opt-in
reads and edits files but runs no commands, so it can't run the tests and reports the "Done when"
condition as not checked; see
[Let the lead run commands](docs/operations/cli.md#let-the-lead-run-commands).

`supertag get inbox-item` lists the questions the Tag asks you; answer one with
`supertag question answer RUN_ID "..."`. When the Project is ready, `supertag status` shows it
as `review`. Each delivered change arrives in your
repository as a `supertag/session/...` branch. Review it, then approve the Project or ask for a
revision:

```sh
supertag describe project PROJECT_ID
supertag project review PROJECT_ID approve
supertag project review PROJECT_ID request-changes --feedback "Also cover the empty case."
```

Prefer a window to the terminal? On a Mac (Apple silicon or Intel) or Linux, [install the desktop app](docs/operations/install.md#install-the-desktop-app):
it carries its own `supertag`, sets SuperTag up on first launch, and talks to the same Tags.

[Installation options](docs/operations/install.md) · [Talk to a Tag](docs/guides/talk-to-a-tag.md) · [Run your first Team](docs/guides/first-team.md) · [Direct SuperTag from your coding agent](docs/guides/coding-agent-operator.md)

## Run it yourself

SuperTag is open source under Apache 2.0. One machine can run the entire system.
You decide where the data lives and which machines can access your tools.

![Clients and collaboration tools reach the Control Plane through the Gateway. The Control Plane stores Tags and permissions in SQLite or PostgreSQL and schedules work. On each Worker Host, a Worklet claims Runs from the Control Plane and starts a Worker for each Attempt. The laptop runs Codex and the server runs Claude Code, each through a harness adapter.](assets/images/supertag-architecture.png)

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

Use SuperTag behind your own interface. For a personal assistant, connect your app's
messages and events to a Tag and show its questions and results in your UI. For a shared
engineering assistant, connect [GitHub](docs/surfaces/github.md) and give the Tag a
[Workspace](docs/guides/workspaces.md), a repository it can work in.

The Control Plane's gRPC API lets your application
create and direct Tags, send them work, and inspect their progress, with generated
TypeScript and Python bindings in the repository. [Explore the API](docs/reference/control-plane-api.md)
To run another agent system underneath, write a **harness adapter**; the built-in Python and
TypeScript adapters are working examples. The TypeScript SDK, `supertag-ai` on npm, and the
Python SDK, `supertag` on PyPI, connect your application or adapter to SuperTag:

```sh
npm install supertag-ai
python -m pip install 'supertag==0.4.0'
```

[Write a harness adapter](docs/guides/harness-adapters.md) · [Connect your own collaboration surface](docs/reference/connector-contract.md) · [Check API stability](docs/reference/api-stability.md)

## Works with

| | Options |
| --- | --- |
| **Coding agents** | Claude Code · Codex · Cursor · OpenCode · OpenAI Agents · [your own harness adapter](docs/guides/harness-adapters.md) |
| **Where you talk to Tags** | Terminal · [Slack](docs/surfaces/slack.md) · [GitHub](docs/surfaces/github.md) · [Linear](docs/surfaces/linear.md) · [Lark/Feishu](docs/surfaces/lark.md) · [Microsoft Teams](docs/surfaces/teams.md) |
| **Where work runs** | Laptops · servers · CI runners · cloud VMs · [Modal sandboxes](docs/guides/workers.md#run-a-harness-in-a-sandbox) for short jobs |

## Where SuperTag fits

SuperTag keeps track of who is acting, what they can access, and what happened across
Runs. A **harness** such as Codex or Claude Code executes each turn. Your application
decides how people interact with the actor and which events should start work.

You can [self-host the complete runtime](docs/guides/self-hosting.md) on a single
machine. SuperTag Cloud is the managed hosting option. Shared capacity planning
and evaluation across deployments are part of the Cloud layer.

[Explore the resources](docs/reference/resource-model.md) · [Build with multiple Tags](docs/guides/first-team.md) · [Browse examples](examples/)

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

**Do I need a Team?** No. A personal assistant can run as a single Tag. Add a Team when
several people or Tags need to coordinate. See the [engineering](docs/guides/engineering-organization.md)
and [marketing](docs/guides/build-your-own.md) examples.

## Contributing and license

See the [contributor guide](CONTRIBUTING.md) for repository setup and checks. SuperTag is licensed
under [Apache 2.0](LICENSE).
