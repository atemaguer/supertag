# API stability

SuperTag is still below version 1.0. This page explains which contracts applications, harness
adapters, and connectors can rely on, and how changes are communicated. Terms are defined in the
[glossary](glossary.md).

## What counts as a public contract

A contract is public only when this page lists it. Database tables, files in a state directory,
the internals of the Rust crates in `core/`, and undocumented fields are internal: depending on them may
require changes at any time.

## Stability levels

| Level | Meaning |
| --- | --- |
| Stable | Intended for long-term use. Breaking changes follow the release and deprecation rules below. |
| Beta | Ready for real use, but feedback may require breaking changes in a minor pre-1.0 release. |
| Experimental | An early design that may change or disappear without a deprecation period. |
| Internal | An implementation detail with no compatibility promise. |

## Current stability by area

| Area | Level | Compatibility boundary |
| --- | --- | --- |
| The `supertag` command grammar: `get`, `describe`, `delete`, `watch`, `apply`, and `diff` with a kind, and `RESOURCE VERB` commands, as listed in the [CLI reference](cli.md) | Beta | Command and flag names. Readable text output may change; `get` JSON and `--output json` follow the API's field names |
| Manifests (`apiVersion: supertag/v1`) read by `apply` and `diff` | Beta | The kinds and fields in [Manage Control Plane resources](../operations/resources.md) |
| `supertag.yaml` (`version: 1`) | Beta | The keys in [supertag.yaml and local state](supertag-yaml.md) |
| The Control Plane API, protobuf package `supertag.runtime.v2`: operator services | Beta | [Control Plane API](control-plane-api.md). Field numbers are not reused. Peers whose protocol versions share a unit of compatibility interoperate, and `GetServerInfo` names the capabilities a client may rely on |
| Protocol negotiation and the `x-supertag-protocol` header | Beta | A client and a Control Plane that share a protocol version interoperate |
| The harness protocol: `AdapterBootstrap` and the `Harness` services | Beta | [Write a harness adapter](../guides/harness-adapters.md) |
| The connector protocol: `supertag.runtime.v2.Connector` | Experimental | [Connector contract](connector-contract.md) |
| The sandbox provider protocol: `RemoteWorkspaceProvider`, `HarnessWorkspace`, and the SDK's `SandboxWorkspaceProvider` | Experimental | [Sandbox provider contract](sandbox-providers.md) and its conformance suite |
| Generated TypeScript and Python bindings (`harnesses/sdk/src/rust-harness/gen`, `sdks/python/src/supertag/_runtime_v2`) | Experimental | Regenerated from the protos; not published as packages of their own |
| Workspace Volumes (`workspace-volume put`, `get workspace-volume`), Tag `--workspace-mounts` copies, and Worker Host `--workspace-mount-mappings` | Experimental | `file://` and `s3://` sources; an `s3://` Volume holds a credential label, never a value, and each Worker Host pins its endpoint, region, and key variables. Copies only; read-only provider-native Modal Volume mounts are on the backlog |
| `deploy/` definitions and the `hosted` image's environment | Beta | The role contract in [Configure a deployment](../guides/deployment-setup.md) |

## Package entry points

`supertag-ai` is the TypeScript SDK on npm. Each import path has its own stability level:

| Import | Level | Main exports |
| --- | --- | --- |
| `supertag-ai/gateway-client` | Beta | `createGatewayClient` (an `https://` URL, by WebSocket tunnel or native gRPC), operator service clients (`triggers` among them), and their `supertag.runtime.v2` protobuf requests, responses, and streams; `Negotiation`, `ProtocolMismatchError`, `ProtocolMinorError`, `ReachedControlPlaneError`, `PROTOCOL`, `LEGACY_PROTOCOL_VERSIONS`, `LEGACY_PROTOCOL_MINOR`, `PrincipalRole` |
| `supertag-ai/harness` | Beta | `openHarness`, exact-request receipt retries, Worker-managed effect receipts (`effects`, `EffectReceiptState`), Task event kinds (`TaskEventKind`), and execution-scoped `supertag.runtime.v2` clients |

The Python SDK (`supertag` on PyPI) has two Beta modules, both installed with the `runtime`
extra. `supertag.gateway_client` provides `GatewayClient` and `GatewayClientSync`,
which connect to a Gateway's `https://` URL (or `http://` on loopback), over native gRPC or
a WebSocket tunnel, and expose the operator services it forwards to the Control
Plane. A client picks direct gRPC or the tunnel once, when it is created, so creating one
waits on the network (about 5 seconds, up to 30 if the platform holds the upgrade). A client
created while the Gateway was unreachable keeps using direct gRPC; create a new client after
the Gateway comes back. `supertag.harness_adapter` provides `open_harness`, which opens a Worklet's
execution-scoped services for a custom harness adapter from its standard input. The OpenAI Agents
harness adapter, `python -m supertag.openai_agents_adapter`, is Experimental. Other Python
modules are internal.

## Release policy

SuperTag uses semantic version numbers, with these pre-1.0 rules:

- patch releases should contain compatible fixes and documentation changes;
- minor releases may change Beta contracts and may remove Experimental ones;
- known breaking changes are called out in the changelog and release notes;
- security or data-integrity fixes may require an immediate incompatible change.

Before 1.0, there is no guaranteed deprecation window. When practical, a Beta contract is marked
deprecated for at least one published minor release before it is removed.

After 1.0, removing or incompatibly changing a Stable contract requires a major release, with a
documented migration and at least one minor release or 60 days of deprecation, whichever is
longer, unless keeping the behavior would create a security or data-integrity risk.

## CLI and Control Plane versions

Every client and service negotiates a protocol version when it connects: the CLI, the terminal
UI, the desktop app, applications, Worklets, and Gateways. Compatibility follows the protocol
version, never the release. A release that does not change the protocol connects to every
release that speaks the same version, so upgrading a client never requires a Control Plane or
Gateway redeploy.

A protocol version is `MAJOR.MINOR.PATCH`, such as `0.1.0`. Before 1.0.0, `0.MINOR` is the unit
of compatibility: `0.1.x` and `0.2.x` do not connect. PATCH counts additions a peer can ignore
and fixes it may rely on. From 1.0.0, MAJOR is the unit, MINOR counts additions, and PATCH counts
fixes. Two peers in one unit connect, and both use the lower version. A pair in different units
is refused before any other call, with both sides' releases and protocol versions in the error
and which one to upgrade. `supertag version` prints this CLI's version and protocol and those of
the running local services.

The answering service also says what it thinks of the connecting peer's version:

| Status | Meaning |
| --- | --- |
| Current | Nothing to do. |
| Deprecated | It works until a sunset date. Clients show the date and the release to install: the CLI prints a warning, and the SDKs return it from `negotiation()`. |
| Unsupported | Below the minimum version the service accepts. It is refused at connect with an error naming the minimum. |

Releases before protocol versions, SuperTag 0.3.32 and earlier, numbered the protocol with a
legacy major and minor, 8.8 at the end. Protocol `0.1.x` still spoke legacy major 8, so those
releases connected to it and it to them. The legacy major changes only when the unit does:
protocol `0.2.x` speaks legacy major 9, and no earlier release connects to it. Before
then, SuperTag 0.3.0 spoke legacy protocol 2, 0.3.1 spoke 5, 0.3.2 spoke 6, 0.3.3 through 0.3.16
spoke 7, and 0.3.17 through 0.3.32 spoke 8. Releases on different legacy majors do not connect.

## Contract changes

A proposal is required before changing a lasting public contract. The process is described in
[CONTRIBUTING.md](../../CONTRIBUTING.md#propose-a-contract-change). A proposal should answer:

- Which stability level does the contract have?
- Can old and new implementations communicate safely?
- What happens to persisted data and in-flight Tasks?
- Can callers detect that a capability is unsupported?
- What migration and conformance tests are needed?

Bug fixes that make an implementation match its documented contract are not normally breaking
changes, even when someone relied on the bug.

## Deprecation notices

Deprecations should identify the replacement, the first deprecated version, and the earliest
possible removal version. Notices belong in runtime warnings where useful, the changelog, release
notes, and the relevant reference documentation.
