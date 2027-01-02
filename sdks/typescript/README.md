# supertag-ai

**TypeScript SDK for SuperTag.**

SuperTag is open infrastructure for persistent, proactive, multiplayer AI actors. Each actor is a **Tag** with its own identity, permissions, and history.
The `supertag` CLI, the Control Plane, the Gateway, and the Worklet that
connects each Worker Host are native programs; see the
[installation guide](https://github.com/atemaguer/supertag/blob/main/docs/operations/install.md).

## Application Runtime API

Create a client on your backend with a scoped application key. SuperTag Cloud uses `https://supertag.sh`. Set `baseURL` to a self-hosted HTTPS origin or loopback development URL. The key determines which resources the caller can use. Authenticate your own users before choosing their keys.

```ts
import { createClient } from "supertag-ai"

const client = createClient({ apiKey: process.env.SUPERTAG_API_KEY! })
const { tags } = await client.tags.list()
const { sessionId } = await client.sessions.create({ requestId: sessionRequestId })
const turn = await client.sessions.sendMessage(sessionId, {
  requestId: messageRequestId, text: "Plan the next release"
})
const run = await client.runs.get({ sessionId, runId: turn.runId })
```

Generate each request ID once and reuse it across retries. A new Session gets a stable address and materializes on the first Run. `messages.send({ requestId, text })` uses the existing default Session. `tags.sendMessage(tagId, { requestId, text })` targets the grant’s conversation Tag. `projects.create({ requestId, outcome })` uses the Project Tag. Keep that request ID for `projects.get(requestId)`, `projects.sendMessage(requestId, message)` and `runs.get({ projectRequestId, runId })`.

Use the same Run reference for `runs.cancel`, `events.list` and `artifacts.list`. Events return sequence numbers and kinds. Artifacts return IDs and sizes. `teams.list()` returns Teams made up entirely of granted Tags. These calls do not grant operator access. Use a distinct Tag and isolated storage when private memory must be separate.

`createApplication({ keyFor }).asUser(subject)` resolves a key on your server. The subject stays in the application. Use a distinct key for each isolation boundary. Existing `url`, `user`, `taskId` and positional client calls remain compatible. A supplied legacy user must still match its grant.

### Provisioning Tags from a backend

Use a server-only deployment key for multiple actors. Your application owns its identity and authorization model. A queue, a department, a customer account or a process can all hold a reference to a Tag.

```ts
const app = createClient({ apiKey: process.env.SUPERTAG_DEPLOYMENT_KEY! })
const tag = await app.tags.create({
  requestId: durableProvisioningId,
  instructions: "Review each release candidate and report regressions."
})
// Persist tag.tagId against the authorized record in your own database.
const actor = app.forTag(tag.tagId)
const session = await actor.sessions.create({ requestId: releaseId })
const run = await actor.sessions.sendMessage(session.sessionId, {
  requestId: reviewId, text: releaseNotes
})
```

Use an opaque, durable provisioning request ID. A retry with the same settings resolves the original Tag and retries host binding. Different settings conflict. Read the current revision with `app.tags.get(tagId)` and use `app.tags.update(tagId, { expectedRevision: tag.revision, instructions })` for intentional changes. IDs survive renaming. The optional name must be unique among active Tags. Use the scoped client for subsequent Project and Run operations.

A deployment key can address every Tag in its grant. Authorize access in your backend and look up the Tag ID there on every request. Never use a client-supplied ID as proof of ownership. Use separate grants or deployments for mutually untrusted services. A Tag does not imply a dedicated machine.

With a managed host pool, pass `placement: { group: opaqueAccountId }` on Tag creation to keep different groups on separate Worker Hosts, or `placement: { isolation: "dedicated" }` to reserve a host for one Tag. Derive the group on your server. Reuse the same placement and request ID on retry. Omit placement for single-host deployments. The SDK forwards the request and the deployment enforces its policy.

### Self-hosting

The optional Node adapter in `scripts/runtime-http.mjs` runs beside the native Gateway. From this directory build with `pnpm build`, then run `node scripts/runtime-http.mjs /private/runtime.json`. It listens on loopback. For a remote service use TLS ingress, request limits and a private upstream. Never publish the operator configuration or the native administrative endpoint.

Store a mode-0600 JSON object with `port`, `gateway` (the native Gateway URL including its tunnel path), `operatorToken` and `grants`. Each grant has a stable random hexadecimal `id` (32 hex characters recommended), optional legacy `user` (retain it for existing grants), `tag`, optional `projectTag` and `digest` (lowercase SHA-256 hex of a random stapp_ key with 32 random bytes encoded as hex). Generate independent keys and IDs. Provision the referenced Tags and execution capacity before use. The server rereads grants on every operation. Remove a grant to revoke it, or replace only its digest to rotate its key. Restart for endpoint or port changes.

`supertag-ai/runtime-server` exports the shared handler for trusted server integrations. Keep it out of browser bundles. Run `node --test scripts/verify-runtime.mjs` after building.

### Private memory paths

A memory path names a value that a private Tag can recall across Sessions. For example, a writing
Tag could remember a preferred tone and a separate style for each publication. The application
decides which values to save and which paths a request may read. Paths are logical names. The harness has no memory mount. Ordinary chat and Projects receive no automatic memory injection.

In the self-hosted Node adapter, set `memoryFile` to a dedicated SQLite file in a private
directory on persistent storage. Add `memoryPaths` to each eligible application grant. An example
layout is `["/memory/style/tone", "/memory/publications/{publicationId}/style"]`. A placeholder
matches exactly one opaque segment of 1–64 ASCII letters, digits, underscores or hyphens. There
are no recursive matches or directory listings. Do not use names or contact details as IDs.

Use one private Tag per owner, a distinct `projectTag` and a stable grant ID. Keep the Tag's
harness memory disabled. Protect the database like other private application data. The adapter
partitions entries by grant ID, owner binding and Tag. Rotating the key digest leaves this
identity unchanged. Your backend must authorize each path, including opaque IDs, for the
authenticated caller. A grant can access every matching path in its own namespace.

```ts
const memory = client.tags.memory
const path = "/memory/style/tone"
const previous = await memory.read(path)
const saved = await memory.put({ path, value: "concise", expectedRevision: previous.revision })
const { runId, sessionId } = await memory.recall({
  requestId: crypto.randomUUID(),
  paths: [{ path, revision: saved.revision }],
  text: "Which tone should I use?"
})
const status = await client.runs.get({ runId, sessionId })
```

These methods POST to `/api/runtime/v1/tags/memory/{read,put,forget,recall}` with a private
application key. A missing entry has revision zero, a null value and `deleted: false`. Values
are nonblank strings up to 2,048 UTF-16 code units. To remove the value, call
`memory.forget({ path, expectedRevision: saved.revision })`. The entry advances to a tombstone
with `deleted: true` and a null value. Writes, deletions and recall requests with stale
revisions fail with HTTP 409. Read again and reconcile before making a new change.

Recall checks one to eight distinct revisions in a single snapshot. It submits a Run in a
fresh Session for each new request ID with only the live selected entries and the request.
Use the returned Run and Session IDs to check progress. The Session refuses normal follow-ups.
Missing entries and tombstones supply no values to the model. Forget affects future snapshots.
It does not cancel work already accepted, redact previous Run inputs or replies, or erase
backups. Configure retention of those records separately.

### Tag-editable Markdown on a Volume

Use `memoryVolumes` instead of `memoryFile` for Markdown. Create a private directory (0700)
outside the harness workspace. Register its canonical `file://` source as a SuperTag Volume.
Give the private grant a layout such as
`["/memory/STYLE.md", "/memory/publications/{id}.md"]`. Each mapping in the adapter's
`memoryVolumes` array specifies `grantId`, `volumeId`, absolute `root`, registered Volume
`revision`, and `toolDigest` (SHA-256 hex of a separate random Worklet bearer). Use one
adapter process per Volume. Restart after changing the layout or Volume registration.

An embedded Node host can supply a different storage backend. Import `startRuntime` from
the installed SDK's `scripts/runtime-listener.mjs` and pass `{ resolveVolume }` as its
second argument. Each mapping uses the exact registered `source` in place of `root`.
The adapter validates the Volume ID, revision and source with the Control Plane before
calling the resolver. Configure all mappings for that host with the same storage mode.
Missing or invalid bindings stop startup. The CLI continues to open local files.

The resolver receives the registered Volume and returns a store with two methods.

- `snapshot(owner, paths)` reads a consistent set of private notes in the requested order.
- `change(owner, path, expectedRevision, value, writerRunId, canCommit)` checks
  `canCommit()` immediately before an atomic conditional write. Return the committed
  entry, or `undefined` on a revision conflict. Throw on uncertain writes and check
  the stored revision and writer before considering any new edit.

The owner is opaque and comes from the authenticated grant. Include it in every storage
key. Keep provider keys in the trusted adapter. Both methods can return promises.

Bind only the private Worklet to the adapter's loopback `/_memory_tool` MCP endpoint.
Allow only `write_memory`, supply the bearer via a protected header and have the Worklet
attach the trusted Run ID. Never give the harness this bearer, filesystem access to the
Volume, or a way to override the header. Use a separate OS identity for untrusted workloads.

```ts
const path = "/memory/STYLE.md"
const { revision } = await client.tags.memory.read(path)
const run = await client.tags.memory.recall({
  requestId: crypto.randomUUID(),
  paths: [{ path, revision }],
  writePaths: [path],
  text: "Save my preference for concise headlines."
})
```

Omit `writePaths` for read-only recall. A running Tag can replace each selected file at its
pinned revision once, within five minutes. After the Run finishes, verify each file separately
with `await client.tags.memory.verifyWrite(run.runId, { path, revision })`. A successful Run alone
does not prove a save. Multiple edits are independent. Lost write authorization after a
restart requires a new request after checking the latest revisions. Never replay a write
to recover its status.

The adapter stores Markdown and revision metadata together by atomic rename. Use at most
2,000 UTF-16 code units. Tabs and line feeds are permitted. Other control characters and
bidirectional formatting controls are rejected. Forget replaces the active file with
a revisioned tombstone. Prior Run and backup retention still applies.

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


For dynamic provisioning, add a separate grant with `deployment: true`, a stable random 32-byte hex `id`, the SHA-256 `digest` of a new `stdep_` key, `harnesses` (allowed native harness enum numbers, default first), an optional enrolled `hostId` for binding at creation, and explicit `permissions`. A minimal example uses `[1]` for Codex and `["tags:create","tags:read","sessions:create","messages:send","runs:read"]`. Optional operations include `tags:update`, `runs:cancel`, `projects:create`, `projects:read`, `projects:send` and `artifacts:read`. Grant only the required subset. Keep the grant ID private and unchanged across rotation and migration, together with the control plane database. Rebind existing Tags separately when replacing a host. The deployment namespace excludes unrelated declarative Tags.

### Private Tag MCP connections

Use the server-side SDK after authenticating the application user. A deployment key must select a private Tag assigned by the operator. The application must derive that ID from its own account mapping. An application key can use its bound user instead.

```ts
import { createClient } from "supertag-ai";

const runtime = createClient({ apiKey, baseURL });
const connections = runtime.forTag(privateTagId).tags.mcp;
await connections.attach({ name: "calendar", url, bearer, allowedTools: ["list_events"] });
const { servers } = await connections.list();
await connections.detach("calendar");
```

The three POST paths under `/api/runtime/v1/tags/mcp/` are `attach`, `list` and `detach`. Supply the bound `user` for an existing subject grant or `tagId` for a deployment grant. Attach takes a name matching `^[a-z0-9_-]{1,48}$`, an approved HTTPS URL and a bearer. Omit `allowedTools` to grant the discovered set. Reattach the same name to refresh discovery or rotate the bearer. List returns the saved names, endpoints and granted tool names. Detach takes a name and is idempotent. It rejects subsequent calls through old handles. Already dispatched requests may finish. Revoke the upstream connection separately.

For the loopback server, add an optional `mcp` block to its private configuration.

```json
{
  "directory": "/var/lib/supertag/private-mcp",
  "keyFile": "/run/secrets/tag-mcp.key",
  "relay": "http://127.0.0.1:8000/_tag_mcp",
  "origins": ["https://tools.example.org"],
  "privateTags": [
    {"tag":"alice","permissionSet":"alice-integrations","grantId":"0123456789abcdef","user":"a"}
  ]
}
```

Use a random 32-byte binary key file (0600), a private directory (0700) and a single writer. The relay port must match the adapter. Use dedicated private Tags, distinct Project Tags, separate catalogs and a dedicated, preassigned MCP Permission Set per private Tag. The adapter replaces this set on reconciliation. For a deployment grant set `deployment: true` in the private binding and omit `user`. Start each private Worklet with `--mcp-catalog <directory>/<tag>/catalog.json`. Keep these files outside all harness workspaces. Use a separate OS identity for untrusted workloads.

Only approve public MCP origins you trust. Enforce outbound network restrictions at the host. The adapter rejects redirects and URL credentials, queries and fragments. It supports Streamable HTTP JSON and SSE replies, up to eight pages, 128 tool names per server and 12 connections per Tag. The encrypted registry is authoritative across restarts. If synchronization fails after an update, read the list and reconcile before retrying. Keep authorization headers and request bodies out of access logs.

### Private Tag onboarding

A server can opt in to the six POST routes under `/api/runtime/v1/tags/onboarding/` by installing an onboarding coordinator in the loopback runtime listener. The listener denies these calls by default. Use a separate server-side application key bound to one private installation. Omit the user and Tag selectors. Ordinary chat, Project and deployment keys have no enrollment authority.

```ts
const flow = runtimeClient({ baseURL, apiKey: enrollmentKey }).tags.onboarding;
const accepted = await flow.start({
  requestId: "setup-1",
  objective: "Learn which changes require independent review.",
  sources: ["handbook"],
  continuous: true,
});
// After the trusted source records a change, while the flow is watching
await flow.observe({ requestId: "handbook-v2", source: "handbook" });
const state = await flow.status();
```

A Run may still be in progress when a request returns. Read `status()` to check for a question or a proposal. Show the proposal to its authorized reviewer before calling `review({ requestId, proposalId, decision })` with `approve` or `reject`. A proposal's revision identifies the target note at selection time. The application owns consent and the meaning of each source. Send stable, opaque request IDs. Keep credentials and private text out of IDs.

The listener's `createOnboarding` hook receives `privateClient(binding)` and `active()`. Supply a coordinator with `invoke(keyDigest, action, input)` and `close()`. A binding pins the private grant ID as `installation`, its `owner` (the grant's user), `tag`, a separate enrollment key digest and literal source paths on a registered Volume. The scoped client can read or conditionally update private memory, submit a read-only recall and fetch its Run. Use a dedicated private Tag with harness memory disabled, an empty workspace, no attached tools and at most `files:read`. Keep the journal and Volume outside the workspace.

The runtime-server helpers `learningPrompt` and `selectEvidence` limit a Run to choosing an offered evidence ID or asking a short question. The coordinator controls publication. Call `stop()` to end learning. Use `forget({ requestId, path, expectedRevision })` separately to tombstone a managed note. This does not erase source records, prior Runs or backups.

### Receive private forwarded email

Use `bindPrivateEmail` on your server when a private assistant should read a forwarded
message without sending email. First authenticate the delivery provider, check sender
policy, and resolve exactly one active mailbox from the verified envelope. Get the
owner, Tag and host from your own account mapping. Never trust values in email headers
or content for routing. Pass opaque mailbox and delivery IDs, with plain text only.

```ts
import { bindPrivateEmail } from "supertag-ai/connectors";

const receive = bindPrivateEmail({
  connector: "private-email", id: installationId, owner, resource: mailboxId,
  grants: [{ tag, host, kind: "source", name: "email.received" }],
});
const { event, quoted } = receive(
  { owner, tag, host },
  { mailbox: envelopeMailboxId, deliveryId, subject, text },
);
```

The adapter returns an untrusted source event and a JSON string containing only
the subject and body. It performs no I/O. Atomically claim the event ID in your
durable inbox before starting work. Use a provider-assigned immutable delivery ID
that stays the same on retries. Reject changed content for a previously claimed ID.
On revocation, discard the binding and check access again before processing any queued mail.

If you pass `quoted` to a model, use a private isolated Session with no access to
secrets, other conversations or action tools. Quoting alone cannot prevent prompt injection.
Apply your retention policy to both the inbox and any Runs. Keep the response private.

## Deployment memory policy

When using the server-side `invokeDeployment` adapter, set `tagMemory: false`
on the trusted deployment grant to provision Tags without native memory. Omit
it to preserve the native default. A conflicting existing Tag fails with 409
instead of changing its memory policy or deleting stored data. Applications
cannot override this policy through the creation request.
