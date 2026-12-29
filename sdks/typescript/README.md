# supertag-ai

**TypeScript SDK for SuperTag.**

SuperTag is open infrastructure for persistent, proactive, multiplayer AI actors. Each actor is a **Tag** with its own identity, permissions, and history.
The `supertag` CLI, the Control Plane, the Gateway, and the Worklet that
connects each Worker Host are native programs; see the
[installation guide](https://github.com/atemaguer/supertag/blob/main/docs/operations/install.md).

## Application Runtime API

The package root is a fetch client for an application's trusted backend. It uses https://supertag.sh by default. For self-hosting, pass `baseURL` with your HTTPS origin or loopback development URL. The legacy `url` option still works. Use a scoped application key. Keep the user identity stable across migrations.

```ts
import { createClient } from "supertag-ai"

const app = createClient({
  apiKey: process.env.SUPERTAG_API_KEY!,
  user: authenticatedSubject,
})
const turn = await app.send(requestId, "Plan my week")
for await (const status of app.follow(turn.taskId)) console.log(status.state)
```

For multiple users, `createApplication({ keyFor, baseURL }).asUser(subject)` resolves a scoped credential through your server's asynchronous lookup. Derive the subject from a verified session. Each key maps to a subject and a Tag. Applications may select a different Tag for Projects when issuing the grant. Give different users separate Tags and isolated execution state for private data.

The HTTP contract under `/api/runtime/v1/` uses JSON POSTs. Use stable request IDs for retries. Use `task`, `cancel`, `createProject`, `project`, `sendProjectMessage`, `projectTask` and `cancelProjectTask` on the same client. Keep the first Project request ID for subsequent messages. A completed turn does not close its Project. The hosted client follows tasks by polling. Self-hosted clients use SSE with reconnects. Both return task status updates. Cancellation requires a deployment that exposes cancellation routes.

### Self-hosting

The optional Node adapter in `scripts/runtime-http.mjs` runs beside the native Gateway. From this directory build with `pnpm build`, then run `node scripts/runtime-http.mjs /private/runtime.json`. It listens on loopback. For a remote service use TLS ingress, request limits and a private upstream. Never publish the operator configuration or the native administrative endpoint.

Store a mode-0600 JSON object with `port`, `gateway` (the native Gateway URL including its tunnel path), `operatorToken` and `grants`. Each grant has a stable random hexadecimal `id` (32 hex characters recommended), `user`, `tag`, optional `projectTag` and `digest` (lowercase SHA-256 hex of a random stapp_ key with 32 random bytes encoded as hex). Generate independent keys and IDs. Provision the referenced Tags and execution capacity before use. The server rereads grants on every operation. Remove a grant to revoke it, or replace only its digest to rotate its key. Restart for endpoint or port changes.

`supertag-ai/runtime-server` exports the shared handler for trusted server integrations. Keep it out of browser bundles. Run `node --test scripts/verify-runtime.mjs` after building.

## Lower-level SDK entry points

- `supertag-ai/gateway-client`: `createGatewayClient` connects an operator application
  to a SuperTag Gateway over gRPC. It negotiates the SuperTag protocol version before its
  first call and names it on every call.
- `supertag-ai/harness`: `openHarness` reads the execution bootstrap a Worklet writes to a
  harness adapter's standard input and connects to the Worklet's private harness service for
  that one Run, including Worker-managed effect receipts. Each event an adapter publishes names
  its `RunEventKind`: a whole message, an activity line, or a plan.

```sh
npm install supertag-ai
```

```ts
import { createGatewayClient } from "supertag-ai/gateway-client";

const client = createGatewayClient({
  url: "https://gateway.example.com",
  token: process.env.SUPERTAG_OPERATOR_TOKEN!,
});
try {
  const { tags } = await client.operator.listTags({});
  console.log(tags.map((tag) => tag.tagId));
} finally {
  client.close();
}
```

The URL is an `https://` URL, or an `http://` URL on a loopback IP address, with an optional
path. Each connection first asks that URL for a WebSocket tunnel, which carries the same gRPC
connection through platforms whose proxy forwards only HTTP/1.1; when the URL answers anything
else, the client dials native gRPC on the URL's origin. Inside a tunnel the Gateway picks either
its own TLS, end to end, or plain gRPC behind the platform's TLS. A client given `ca` refuses a
tunnel without the Gateway's own TLS. The token is an operator token, Operator Token, enrolled credential, or Auth Key. Where
Node.js can read them (`tls.getCACertificates`), the client trusts the operating system's
certificate authorities as well as Node.js's own; pass `ca` for a Gateway with a private
certificate. Connecting times out after 30 seconds for an `https://` URL, or 5 for a loopback
`http://` one; `connectTimeoutMs` changes it.

Besides the operator services, the client has `enrollments` (`whoAmI`, and `enroll` with an
Auth Key), for operators `users` (`inviteUser`, `listUsers`, `removeUser`, and the rest of
User management), `memories`, `networkLogs`, `schedules`, `runFiles`, and, for operators, `spend`
(`getSpend`, recorded spend by Project, Tag, Team, or day), `metrics` (`getMetrics`), and `triggers`
(`put`, `get`, `list`, `delete`, and `listDeliveries`: what `kind: Trigger` manifests declare). A Gateway whose
protocol version is incompatible with this client's (`PROTOCOL`) rejects every call with
`ProtocolMismatchError`, whose `peerProtocol` and `peerBuild` name the Gateway's version and
release when it gave them. Compatibility follows the protocol version, never the release. A
Control Plane's address rejects with `ReachedControlPlaneError`: clients connect to the
deployment's Gateway, typically the same URL plus `/gateway`, and a client given an `https://`
URL with no path tries that address once by itself. `client.negotiate()` checks all of this
without sending the token. `client.negotiation()` also returns the version both sides use
(`protocol`), the Gateway's version and release (`gatewayProtocol`, `gatewayBuild`), and what
the Gateway says about this client's version: `status` is `current` or `deprecated`, with
`sunsetAtMs`, `minimumVersion`, and `upgradeTo`. A Gateway that no longer accepts this version
rejects negotiation with an error naming the minimum. Before a call that needs a newer legacy
minor, which only a Gateway before protocol versions lacks,
`client.requireProtocolMinor(minor, "this command")` rejects with `ProtocolMinorError`, which
names both versions and which side to upgrade. `buildVersion` names your application's release
to the Gateway.

Use Node.js 22.13.0 or newer. SuperTag is below version 1.0; the
[API stability policy](https://github.com/atemaguer/supertag/blob/main/docs/reference/api-stability.md)
describes compatibility.

[Documentation](https://github.com/atemaguer/supertag/blob/main/docs/README.md) ·
[Repository](https://github.com/atemaguer/supertag) ·
[Changelog](https://github.com/atemaguer/supertag/blob/main/CHANGELOG.md)

## Connectors

Bind one resource and grant only the capabilities a Tag needs.

```ts
import { bindConnector } from "supertag-ai/connectors";

const repo = bindConnector(
  { id: "forge", capabilities: [{ kind: "source", name: "issue.opened" }] },
  {
    id: "project", owner: "acme", connector: "forge", resource: "repo:42",
    grants: [{ tag: "triage", host: "gateway", kind: "source", name: "issue.opened" }],
  },
);
const streams = repo.sources();
```

Enroll the streams through the Gateway and sign each routed source body with its own
secret. Derive the principal and address from authenticated context. Keep credentials
outside the installation. See the [Connector contract](https://github.com/atemaguer/supertag/blob/main/docs/reference/connector-contract.md).
