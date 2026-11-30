# Working on SuperTag

Brief for coding agents **changing this codebase**. Humans should read
[CONTRIBUTING.md](CONTRIBUTING.md) first; this file records the conventions an agent cannot
infer from the code alone.

Helping someone *use, develop against, or deploy* SuperTag is a different job — read
[`skills/SKILLS.md`](skills/SKILLS.md) for that.

## What SuperTag is

Open infrastructure for building and running autonomous engineering teams or organizations made of
AI actors, on any model, harness, and environment. People set outcomes and direct the team from
Slack, GitHub, Lark/Feishu, Linear, Microsoft Teams, the CLI, or an API. A **Tag** is a persistent,
proactive, multiplayer AI actor with its own identity, responsibilities, permissions, and work
history. A **Session** is one Tag's thread of work and a **Task** is one
turn of it. **Context Sets** select reusable knowledge, and **Permission Sets** select allowed
actions. Each Task keeps the
policy recorded when SuperTag accepted it.

The runtime is the Rust workspace in `core/`, one `supertag` binary. The **Control Plane** stores
the organization, accepts and schedules work, recovers interrupted work, and preserves audit
history. It serves one gRPC API (`supertag.runtime.v2`), over native gRPC or a `wss://` WebSocket
tunnel. The **Gateway** is the endpoint clients connect to (the CLI, the Electron desktop app in
`apps/desktop`, and SDK bindings): it forwards their calls to the Control Plane, and carries
collaboration surface traffic as a client of the Control Plane. A **Worker Host** is a machine
or sandbox that provides execution capacity. Its **Worklet** (`supertag worklet`) connects it to
the Control Plane, claims Tasks, holds their leases, and keeps one journal; for each Task Attempt it starts a **Worker**, a
hidden `supertag __worker` process that runs a **harness adapter** and the **harness** it drives, such as Codex or Claude
Code. The Worker never receives the host credential: it talks to its Worklet over an inherited
socket pair (`core/crates/worker-host/src/local.rs`) and dies with it. Keep the four layers apart
in code and docs. Auth Keys enroll principals in one role: `host`, `gateway`, or `client`;
operators use Operator Tokens.

The services and CLI are Rust (`core/`), built from the protobuf contract in `proto/`. The
TypeScript that remains is the Node harness bridges and Workspace providers that Workers
start, with the Worker SDK they share (`harnesses/`), the `supertag-ai` SDK (`sdks/typescript`),
the desktop app (`apps/desktop`), the terminal UI (`apps/tui`, OpenTUI and React, run and compiled
by the Bun in `.bun-version` into the `supertag-tui` binary that plain `supertag` starts), and `@supertag/client` (`apps/client`), the private client code SuperTag's TypeScript front
ends share. `sdks/` holds one directory per language, each
with its hand-written SDK and generated bindings. The repo-orientation skill
(`.claude/skills/repo-orientation/SKILL.md`) maps each directory.

After a change to the desktop window, run `pnpm --filter @supertag/desktop shots` and look at the
images in `apps/desktop/.shots/` before you report it; `apps/desktop/DESIGN.md` says what it should
look like.

## Decide what to build: five steps, in order

Apply these steps to every design and every change, in this order. A later step done early is
wasted: don't simplify, speed up, or automate something that should not exist.

1. **Question the requirement.** Name the person who asked for it and the user problem it solves.
   A requirement with no named owner, or with no real user behind it, is a candidate for removal.
   That includes requirements in this file and in design notes, whoever wrote them.
2. **Delete.** Remove the part or the step: the flag, field, resource kind, command, service, doc
   page, or process. Prefer a change that removes code to one that adds it. If nothing deleted ever
   has to come back, we are not deleting enough.
3. **Simplify.** Simplify only what survived step 2: fewer parameters, fewer concepts, one way to
   do each thing.
4. **Shorten the cycle.** Make the loop from a change to a user's hands faster: test time, CI time,
   release time, and the time from install to a first reply.
5. **Automate.** Automate last, and only a step that was questioned, kept, simplified, and run by
   hand often enough to be understood.

When you report a change or write a design, say what it deletes, or why it deletes nothing.

## Rules that are easy to violate

**`supertag-ai` is the only public npm package.** It is the TypeScript SDK in `sdks/typescript`.
The `@supertag/*` workspace packages are private and carry no compatibility promise; never tell
users to depend on them. The `supertag` PyPI package is the Python SDK in `sdks/python`.

**Two databases, always.** Every schema change adds a migration to both
`core/crates/control-plane/migrations/sqlite` and `core/crates/control-plane/migrations/postgresql`,
and its tests run on both databases (`::sqlite` and `::postgres` cases).

**Changing `proto/` means deciding the protocol version.** `proto/protocol.lock` pairs the
protocol version with a digest of `proto/`, and `cargo test -p supertag-protocol --test
protocol_lock` fails until you update it. If a peer from the last release would misread or refuse
the change (a removed, renamed or renumbered field, method or message; a changed type; a new
meaning for an old value), bump `PROTOCOL_VERSIONS` in `core/crates/protocol/src/negotiation.rs`
and its copies in `sdks/typescript/src/gateway-client.ts` and
`sdks/python/src/supertag/gateway_client.py`, and write the new version to the lock. Before a
stable release a build speaks only the current version; peers from earlier releases are refused
at connect with an error naming both releases.

**`docs/` is for users and integrators.** Explain how to use SuperTag and how it works.
Put contributor workflows, repository layout, testing, and simulation instructions in
`CONTRIBUTING.md`; do not add internal progress or validation reports to public docs. The
exception is `docs/development/`, the Rust port's contributor records; user pages never link there.

**Record user-facing changes in `CHANGELOG.md` at integration.** Whoever integrates a change onto
`main` adds one concise bullet under `## [Unreleased]` in `Added`, `Changed`, `Fixed`, or `Removed`.
Task and feature branches don't edit `CHANGELOG.md`, so parallel work doesn't conflict on it.

**Use progressive disclosure and accessible language.** Begin with a plain definition, a familiar
example, and when the concept is useful. Put commands after the concept and protocol or schema
details in reference sections or reference pages. Define controlled terms before using them. Prefer
"accept," "store," "allowed actions," and "source" until exact terms such as admission,
reconciliation, authorization snapshot, and origin are needed. Define every SuperTag term (Tag,
Objective, Task, Worker Host, and so on) at its first use on each page, in plain words or with a
link to its definition, because readers often land on a page directly.
Do not assume a reader followed links in a particular order. A landing page must briefly define a
controlled term before using it in navigation or explanation, and a page that can be opened directly
must define its subject and any neighboring SuperTag concepts used in its introduction.

**Docs use `supertag`, not `pnpm supertag`.** Documentation is written for a reader who installed
the native release archive. The `pnpm supertag` form runs the checkout's Rust CLI through
`cargo run`, and belongs only in `CONTRIBUTING.md`.

**Capitalized terms are a controlled vocabulary.** `docs/reference/resource-model.md` is the
authority. Do not capitalize a noun just because it is a domain concept.

**Lasting credentials never pass through flags.** They come from masked prompts or provider
environment variables. Preserve this when touching setup or worker credential paths. One-time
bootstrap secrets, such as Auth Keys, may also be flags, following Tailscale's `--auth-key`; always
offer an environment variable and a `file:PATH` form beside the flag.

**Custom execution is a harness adapter.** A Worklet runs built-in harnesses or one adapter
executable (`--adapter`) that speaks the harness protocol. SDKs provide adapters and client
bindings, not Worklets.

**Docs describe SuperTag as it is now.** Design notes, experiment records, and planning stay in
the gitignored `contributing/`, `docs/**/*architecture*.md`, and `docs/**/*product-brief*.md`.
Never link to them from tracked files, and don't treat their commands or fields as shipped:
`supertag worker pair`, for example, appears there but is not implemented.

**`docs/reference/cli.md` is the command inventory.** It is generated from the Rust CLI's help and
checked by `core/crates/cli/tests/cli_help.rs`; regenerate it with
`SUPERTAG_UPDATE_CLI_REFERENCE=1` when a command changes. `pnpm docs:check` validates every
documented `supertag` command and flag against it.

## Verify before reporting done

```sh
pnpm check   # biome + typecheck + docs
pnpm test    # vitest
pnpm build   # tsc --build
cargo test --manifest-path core/Cargo.toml --locked --workspace --all-features
```

PostgreSQL and fixture-dependent Rust tests are ignored by default; CONTRIBUTING.md describes how
to include them.
