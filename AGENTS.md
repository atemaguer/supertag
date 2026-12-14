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
history. A **Session** is one Tag's thread of work and a **Run** is one
turn of it. **Context Sets** select reusable knowledge, and **Permission Sets** select allowed
actions. Each Run keeps the
policy recorded when SuperTag accepted it.

The runtime is the Rust workspace in `core/`, one `supertag` binary. The **Control Plane** stores
the organization, accepts and schedules work, recovers interrupted work, and preserves audit
history. It serves one gRPC API (`supertag.runtime.v2`), over native gRPC or a WebSocket
tunnel, both at an `https://` URL. The **Gateway** is the endpoint clients connect to (the CLI, the Electron desktop app in
`apps/desktop`, and SDK bindings): it forwards their calls to the Control Plane, and carries
collaboration surface traffic as a client of the Control Plane. A **Worker Host** is a machine
or sandbox that provides execution capacity. Its **Worklet** (`supertag worklet`) connects it to
the Control Plane, claims Runs, holds their leases, and keeps one journal; for each Attempt it starts a **Worker**, a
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

Apply these to every design and change. The order matters: don't optimize, speed up, or automate
something that should not exist.

1. **Question every requirement.** Each one has a named person behind it, not "the design note" or
   "security". Question hardest the ones from the people you trust most, the operator included.
2. **Delete any part or process you can.** If you don't have to add back at least a tenth of what
   you deleted, you didn't delete enough.
3. **Simplify and optimize** what survived.
4. **Shorten the cycle** from a change to a user's hands.
5. **Automate** last.

## Rules that are easy to violate

**`supertag-ai` is the only public npm package.** It is the TypeScript SDK in `sdks/typescript`.
The `@supertag/*` workspace packages are private and carry no compatibility promise; never tell
users to depend on them. The `supertag` PyPI package is the Python SDK in `sdks/python`.

**Two databases, always.** Every schema change adds a migration to both
`core/crates/control-plane/migrations/sqlite` and `core/crates/control-plane/migrations/postgresql`,
and its tests run on both databases (`::sqlite` and `::postgres` cases).

**Changing `proto/` means deciding the protocol version.** The protocol version is
`MAJOR.MINOR.PATCH`. Compatibility follows the protocol version, never the release.
`proto/protocol.lock` pairs it with its legacy major and a digest of `proto/`,
and `cargo test -p supertag-protocol --test protocol_lock` fails until you update it. The
constants live in `core/crates/protocol/src/negotiation.rs` (`PROTOCOL`, `LEGACY_PROTOCOL_MAJOR`,
`LEGACY_PROTOCOL_MINOR`) and in copies in `sdks/typescript/src/gateway-client.ts` and
`sdks/python/src/supertag/gateway_client.py`. Change all three and the lock together.

Before 1.0.0, `0.MINOR` is the unit of compatibility, as in Cargo:

- **Patch** (`0.1.0` to `0.1.1`): an addition that a peer which ignores it handles correctly,
  and is no less restricted by, or a behavior fix a peer may rely on. A new optional field or a
  new method usually qualifies. Peers in one unit connect, and both use the lower version.
- **Minor** (`0.1.4` to `0.2.0`): a breaking change, anything a peer from the last release would
  misread or refuse. That covers a removed, renamed or renumbered field, method or message, a
  changed type, and a new meaning for an old value. It also covers any addition that limits what
  a Run may do, such as a path scope, a network scope, or an approval requirement. An older
  Worker Host ignores the new field and executes the Run without the limit, so it must not connect
  at all. A build accepts only its own unit, and refuses others at connect with an error naming
  both releases.

From 1.0.0, MAJOR is the unit: a breaking change bumps MAJOR, an addition bumps MINOR, and a fix
bumps PATCH.

A breaking change also bumps `LEGACY_PROTOCOL_MAJOR` by one (`0.1` was 8, `0.2` was 9, `0.3` is
10) and writes it to the lock's `legacy` line. Releases before protocol versions (0.3.32 and earlier)
read only that legacy major and `LEGACY_PROTOCOL_MINOR`, which stays frozen, so they keep
connecting within the unit and are refused outside it.

Bump a version once per release: if no release speaks the locked version yet, it already
covers your change, and you update only the digest. The per-call `x-supertag-protocol` header
carries the legacy major only. Negotiation also returns a status for the connecting peer's
version (current, deprecated with a sunset, or unsupported below a minimum), which clients
show. A call that needs a legacy minor checks the negotiated version first
(`Negotiated::require_minor` in Rust, `requireProtocolMinor` in TypeScript, and
`Negotiation.require_minor` in Python).

**`docs/` is for users and integrators.** Explain how to use SuperTag and how it works.
Put contributor workflows, repository layout, testing, and simulation instructions in
`CONTRIBUTING.md`; do not add internal progress or validation reports to public docs.

**Record user-facing changes in `CHANGELOG.md` at integration.** Whoever integrates a change onto
`main` adds one concise bullet under `## [Unreleased]` in `Added`, `Changed`, `Fixed`, or `Removed`.
Topic and feature branches don't edit `CHANGELOG.md`, so parallel work doesn't conflict on it.

**Use progressive disclosure and accessible language.** Begin with a plain definition, a familiar
example, and when the concept is useful. Put commands after the concept and protocol or schema
details in reference sections or reference pages. Define controlled terms before using them. Prefer
"accept," "store," "allowed actions," and "source" until exact terms such as admission,
reconciliation, authorization snapshot, and origin are needed. Define every SuperTag term (Tag,
Project, Run, Worker Host, and so on) at its first use on each page, in plain words or with a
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
