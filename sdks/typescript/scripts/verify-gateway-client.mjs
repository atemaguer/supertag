import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer as createHttp2Server } from "node:http2";
import { createServer, connect as tcpConnect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { createServer as createTlsServer } from "node:tls";
import { promisify } from "node:util";
import {
  Code,
  ConnectError,
  createGatewayClient,
  LEGACY_PROTOCOL_MINOR,
  LEGACY_PROTOCOL_VERSIONS,
  PROTOCOL,
  PrincipalRole,
  ProtocolMinorError,
  ProtocolMismatchError,
  ReachedControlPlaneError,
} from "supertag-ai/gateway-client";
import { openHarness, RunState } from "supertag-ai/harness";

const token = "fixture-operator-token";
const hostToken = `stcr_${"0123456789abcdef".repeat(4)}`;
const gatewayCredential = `stcr_${"fedcba9876543210".repeat(4)}`;
const execute = promisify(execFile);
const loopback = "http://127.0.0.1:3434";
for (const url of ["https://user:pass@gateway.invalid", `${loopback}\n`]) {
  assert.throws(() => createGatewayClient({ url, token }), /Gateway URL must be an HTTPS URL/);
}
assert.throws(() => createGatewayClient({ url: "http://gateway.invalid", token }), /loopback/);
assert.throws(() => createGatewayClient({ url: loopback, token: `${token}\n` }), /operator token/);
const closed = createGatewayClient({ url: loopback, token });
assert.equal(typeof closed.operator.listTags, "function");
assert.equal(typeof closed.events.watch, "function");
closed.close();
await assert.rejects(async () => closed.operator.listTags({}), /closed/);
await assert.rejects(openHarness((async function* () {})()), /bootstrap/);
console.log("Gateway client public package import passed.");

// URL, token and build rules, and connect timeouts, without a Gateway.
for (const url of [
  "http://127.0.0.1:9/supertag",
  "https://gateway.invalid/a/b",
  "https://[::1]:9",
  "http://[::1]:9/",
]) {
  createGatewayClient({ url, token }).close();
}
for (const url of [
  "http://user@127.0.0.1:9/tunnel",
  "https://gateway.invalid/tunnel?query",
  "https://gateway.invalid/tunnel#fragment",
  "https://gateway.invalid/a/../b",
  "https://gateway.invalid/%2e",
  "wss://gateway.invalid",
  "ws://127.0.0.1:9",
  "ftp://gateway.invalid",
]) {
  assert.throws(() => createGatewayClient({ url, token }), /Gateway URL must be an HTTPS URL/);
}
assert.throws(() => createGatewayClient({ url: "http://gateway.invalid/t", token }), /loopback/);
assert.throws(() => createGatewayClient({ url: "http://10.0.0.5:9", token }), /loopback/);
assert.throws(() => createGatewayClient({ url: "http://127.0.0.1:0/t", token }), /valid port/);
assert.throws(
  () => createGatewayClient({ url: "http://127.0.0.1:9", token, ca: "pem" }),
  /require an HTTPS URL/,
);
// The Rust clients' bearer rule: 1 to 8192 ASCII graphic characters.
for (const accepted of ["x".repeat(8192), `stak_${"ab".repeat(32)}`, "a:b;c,d=e!"]) {
  createGatewayClient({ url: loopback, token: accepted }).close();
}
for (const refused of ["", "x".repeat(8193), "two words", "töken", "tab\t"]) {
  assert.throws(() => createGatewayClient({ url: loopback, token: refused }), /operator token/);
}
assert.throws(
  () => createGatewayClient({ url: loopback, token, buildVersion: "x".repeat(65) }),
  /Build version/,
);
assert.match(PROTOCOL, /^[0-9]+\.[0-9]+\.[0-9]+$/u);
assert.deepEqual([...LEGACY_PROTOCOL_VERSIONS], [10]);
assert.ok(Object.isFrozen(LEGACY_PROTOCOL_VERSIONS));
assert.equal(LEGACY_PROTOCOL_MINOR, 8);
const [major, minor, patch] = PROTOCOL.split(".").map(Number);
/** This client's version with its minor, or before 1.0.0 its patch, raised: the same unit. */
const laterPatch = major === 0 ? `0.${minor}.${patch + 1}` : `${major}.${minor + 1}.0`;
/** The version a breaking change would bring: another unit. */
const nextUnit = major === 0 ? `0.${minor + 1}.0` : `${major + 1}.0.0`;

/** A loopback server that accepts connections and never answers them. */
async function silentServer() {
  const sockets = new Set();
  const server = createServer((socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return {
    port: server.address().port,
    close() {
      for (const socket of sockets) socket.destroy();
      server.close();
    },
  };
}
const silent = await silentServer();
try {
  for (const url of [
    `https://127.0.0.1:${silent.port}`,
    `http://127.0.0.1:${silent.port}/tunnel`,
  ]) {
    const started = Date.now();
    const client = createGatewayClient({ url, token, connectTimeoutMs: 300 });
    try {
      await assert.rejects(client.negotiate(), { code: Code.Unavailable });
    } finally {
      client.close();
    }
    assert.ok(Date.now() - started < 4000, `${url} waited past its connect timeout`);
  }
} finally {
  silent.close();
}

/** A non-negative integer as a protobuf varint. */
function varint(value) {
  const bytes = [];
  let rest = BigInt(value);
  do {
    const low = Number(rest & 0x7fn);
    rest >>= 7n;
    bytes.push(rest > 0n ? low | 0x80 : low);
  } while (rest > 0n);
  return bytes;
}

/**
 * A cleartext HTTP/2 server that answers protocol negotiation as another SuperTag release:
 * `answer` is a NegotiateProtocolResponse, or a refusal message. Without `minor`, the answer has
 * no `protocol_minor` field, as every release through 0.3.17 sends it; without `protocol` and
 * `status`, none of the fields releases before protocol versions lacked.
 */
async function negotiationServer(answer) {
  const server = createHttp2Server();
  // Every connection starts with a WebSocket upgrade, which an HTTP/2 server cannot answer,
  // so the client dials native gRPC on a second connection.
  let connections = 0;
  server.on("connection", () => connections++);
  server.on("stream", (stream) => {
    stream.on("error", () => {});
    stream.resume();
    stream.on("end", () => {
      if (typeof answer === "string") {
        stream.respond(
          {
            ":status": 200,
            "content-type": "application/grpc",
            "grpc-status": String(Code.FailedPrecondition),
            "grpc-message": encodeURIComponent(answer),
          },
          { endStream: true },
        );
        return;
      }
      const build = Buffer.from(answer.build);
      const text = (tag, value) =>
        value === undefined ? [] : [tag, Buffer.byteLength(value), ...Buffer.from(value)];
      const message = Buffer.from([
        0x08,
        answer.role ?? 2, // role: Gateway
        0x10,
        answer.version,
        0x1a,
        answer.versions.length,
        ...answer.versions,
        0x22,
        build.length,
        ...build,
        ...(answer.minor === undefined ? [] : [0x28, answer.minor]),
        ...text(0x32, answer.protocol),
        ...(answer.status === undefined ? [] : [0x38, answer.status]),
        ...(answer.sunsetAtMs === undefined ? [] : [0x40, ...varint(answer.sunsetAtMs)]),
        ...text(0x4a, answer.minimumVersion),
        ...text(0x52, answer.upgradeTo),
      ]);
      const frame = Buffer.alloc(5);
      frame.writeUInt32BE(message.length, 1);
      stream.respond(
        { ":status": 200, "content-type": "application/grpc" },
        { waitForTrailers: true },
      );
      stream.on("wantTrailers", () => stream.sendTrailers({ "grpc-status": "0" }));
      stream.end(Buffer.concat([frame, message]));
    });
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return {
    url: `http://127.0.0.1:${server.address().port}`,
    connections: () => connections,
    close: () => server.close(),
  };
}
for (const [answer, expected] of [
  [
    { version: 2, versions: [2], build: "0.3.1" },
    {
      peerBuild: "0.3.1",
      peerVersions: [2],
      text: "runs SuperTag 0.3.1 (legacy protocol 2). Upgrade the Gateway.",
    },
  ],
  [
    "incompatible SuperTag protocol: this Gateway (SuperTag 9.0.0) speaks protocol versions [11, 12], but the connecting operator client (SuperTag supertag-ai) offered [10]; upgrade the connecting operator client",
    {
      peerBuild: "9.0.0",
      peerVersions: [11, 12],
      text: "runs SuperTag 9.0.0 (legacy protocols 11, 12). Upgrade this client.",
    },
  ],
  [
    `incompatible SuperTag protocol: this Gateway (SuperTag 9.1.0) speaks protocol versions [11] (protocol ${nextUnit}), but the connecting operator client (SuperTag supertag-ai, protocol ${PROTOCOL}) offered [10]; upgrade the connecting operator client`,
    {
      peerBuild: "9.1.0",
      peerVersions: [11],
      peerProtocol: nextUnit,
      text: `runs SuperTag 9.1.0 (protocol ${nextUnit}). Upgrade this client.`,
    },
  ],
  // A Gateway in another unit that still shares the legacy major is refused all the same.
  [
    { version: 10, versions: [10], build: "9.2.0", minor: 8, protocol: nextUnit, status: 1 },
    {
      peerBuild: "9.2.0",
      peerVersions: [10],
      peerProtocol: nextUnit,
      text: `runs SuperTag 9.2.0 (protocol ${nextUnit}). Upgrade this client.`,
    },
  ],
  [
    "incompatible SuperTag protocol: no\u0007pe.",
    {
      peerBuild: undefined,
      peerVersions: undefined,
      text: "refused it: incompatible SuperTag protocol: nope.",
    },
  ],
]) {
  const fake = await negotiationServer(answer);
  const client = createGatewayClient({ url: fake.url, token, buildVersion: "0.4.0" });
  try {
    const error = await client.negotiate().then(
      () => assert.fail("a Gateway from another release was accepted"),
      (error) => error,
    );
    assert.ok(error instanceof ProtocolMismatchError, String(error));
    assert.ok(error instanceof ConnectError);
    assert.equal(error.code, Code.FailedPrecondition);
    assert.equal(error.peerBuild, expected.peerBuild);
    assert.deepEqual(error.peerVersions && [...error.peerVersions], expected.peerVersions);
    assert.equal(error.peerProtocol, expected.peerProtocol);
    assert.equal(error.ourProtocol, PROTOCOL);
    assert.equal(error.endpoint, fake.url);
    assert.ok(
      error.rawMessage.startsWith(
        `This client speaks SuperTag protocol ${PROTOCOL}, but the Gateway at ${fake.url} `,
      ),
      error.rawMessage,
    );
    assert.ok(error.rawMessage.includes(expected.text), error.rawMessage);
    // Calls report the same mismatch, before sending any credential.
    await assert.rejects(client.operator.listTags({}), ProtocolMismatchError);
    // The URL answered the upgrade without a tunnel, so the client used native gRPC.
    assert.ok(fake.connections() >= 2);
  } finally {
    client.close();
    fake.close();
  }
}
// A Gateway that answers without a legacy minor or a version: this client connects, and both
// may use legacy 10.0. A call that needs a newer legacy minor names both sides and which to
// upgrade.
const legacyAnswer = {
  protocol: undefined,
  gatewayProtocol: undefined,
  status: "current",
  sunsetAtMs: undefined,
  minimumVersion: undefined,
  upgradeTo: undefined,
};
for (const [answer, expected] of [
  [
    { version: 10, versions: [10], build: "0.3.17" },
    {
      agreed: 0,
      gateway: 0,
      text: (url) =>
        `This client (SuperTag 0.4.0) speaks SuperTag protocol ${PROTOCOL}, but the Gateway at ${url} runs SuperTag 0.3.17 (legacy protocol 10.0), and this command needs legacy protocol 10.1. Upgrade the Gateway.`,
      required: 1,
    },
  ],
  [
    { version: 10, versions: [10], build: "0.4.2", minor: 9 },
    {
      agreed: 8,
      gateway: 9,
      text: (url) =>
        `This client (SuperTag 0.4.0) speaks SuperTag protocol ${PROTOCOL}, but the Gateway at ${url} runs SuperTag 0.4.2 (legacy protocol 10.9), and this command needs legacy protocol 10.9. Upgrade this client.`,
      required: 9,
    },
  ],
]) {
  const fake = await negotiationServer(answer);
  const client = createGatewayClient({ url: fake.url, token, buildVersion: "0.4.0" });
  try {
    assert.equal(await client.negotiate(), undefined);
    assert.deepEqual(await client.negotiation(), {
      ...legacyAnswer,
      protocolVersion: 10,
      protocolMinor: expected.agreed,
      gatewayProtocolMinor: expected.gateway,
      gatewayBuild: answer.build,
    });
    assert.equal(
      (await client.requireProtocolMinor(expected.agreed, "this command")).protocolMinor,
      expected.agreed,
    );
    const error = await client.requireProtocolMinor(expected.required, "this command").then(
      () => assert.fail("a call that needs a newer minor was allowed"),
      (error) => error,
    );
    assert.ok(error instanceof ProtocolMinorError, String(error));
    assert.ok(!(error instanceof ProtocolMismatchError));
    assert.equal(error.code, Code.FailedPrecondition);
    assert.equal(error.required, expected.required);
    assert.equal(error.rawMessage, expected.text(fake.url));
  } finally {
    client.close();
    fake.close();
  }
}
// A Gateway on a later version of this unit connects, both use this client's version, and its
// deprecation reaches the caller.
{
  const fake = await negotiationServer({
    version: 10,
    versions: [10],
    build: "0.5.0",
    minor: 8,
    protocol: laterPatch,
    status: 2,
    sunsetAtMs: 1_800_000_000_000,
    minimumVersion: PROTOCOL,
    upgradeTo: "SuperTag 0.5.0\u0007",
  });
  const client = createGatewayClient({ url: fake.url, token, buildVersion: "0.4.0" });
  try {
    assert.equal(await client.negotiate(), PROTOCOL);
    assert.deepEqual(await client.negotiation(), {
      protocol: PROTOCOL,
      gatewayProtocol: laterPatch,
      status: "deprecated",
      sunsetAtMs: 1_800_000_000_000,
      minimumVersion: PROTOCOL,
      upgradeTo: "SuperTag 0.5.0",
      protocolVersion: 10,
      protocolMinor: 8,
      gatewayProtocolMinor: 8,
      gatewayBuild: "0.5.0",
    });
  } finally {
    client.close();
    fake.close();
  }
}
// A Gateway that no longer accepts this version refuses it, naming the minimum.
{
  const fake = await negotiationServer({
    version: 10,
    versions: [10],
    build: "0.5.0",
    minor: 8,
    protocol: laterPatch,
    status: 3,
    minimumVersion: laterPatch,
    upgradeTo: "SuperTag 0.5.0",
  });
  const client = createGatewayClient({ url: fake.url, token, buildVersion: "0.4.0" });
  try {
    await assert.rejects(client.negotiate(), {
      code: Code.FailedPrecondition,
      rawMessage: `The Gateway at ${fake.url} no longer accepts this client's protocol ${PROTOCOL}: it needs protocol ${laterPatch} or later. Upgrade this client: install SuperTag 0.5.0.`,
    });
  } finally {
    client.close();
    fake.close();
  }
}
// A Control Plane where a Gateway was expected names the Gateway's usual address.
{
  const fake = await negotiationServer({
    role: 1,
    version: 10,
    versions: [10],
    build: "0.5.0",
    minor: 8,
    protocol: PROTOCOL,
    status: 1,
  });
  const client = createGatewayClient({ url: fake.url, token, buildVersion: "0.4.0" });
  try {
    const error = await client.negotiate().then(
      () => assert.fail("a Control Plane was accepted as a Gateway"),
      (error) => error,
    );
    assert.ok(error instanceof ReachedControlPlaneError, String(error));
    assert.equal(error.gatewayUrl, `${fake.url}/gateway`);
    assert.equal(
      error.rawMessage,
      `${fake.url} is the SuperTag Control Plane's address, but this client needs a Gateway. Clients connect to the deployment's Gateway, typically the same URL plus /gateway: ${fake.url}/gateway`,
    );
  } finally {
    client.close();
    fake.close();
  }
}
console.log(
  "Gateway client URL, token, connect timeout, protocol mismatch, status, and minor checks passed.",
);

/**
 * A WebSocket listener that accepts the upgrade and then ends the tunnel as `ending` says: with a
 * close frame, or by dropping the connection once the client writes.
 */
async function endingTunnel(ending, subprotocol = "supertag.plain") {
  const server = createServer((socket) => {
    let head = Buffer.alloc(0);
    let upgraded = false;
    socket.on("error", () => {});
    socket.on("data", (chunk) => {
      if (upgraded) {
        if (ending === "drop") socket.destroy();
        return;
      }
      head = Buffer.concat([head, chunk]);
      const text = head.toString("latin1");
      if (!text.includes("\r\n\r\n")) return;
      const key = /sec-websocket-key: *(\S+)/iu.exec(text)?.[1] ?? "";
      const accept = createHash("sha1")
        .update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
        .digest("base64");
      upgraded = true;
      socket.write(
        `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n${subprotocol === null ? "" : `Sec-WebSocket-Protocol: ${subprotocol}\r\n`}\r\n`,
      );
      if (ending === "close") socket.write(Buffer.from([0x88, 0x02, 0x03, 0xe8]));
    });
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return { url: `http://127.0.0.1:${server.address().port}/t`, close: () => server.close() };
}
for (const ending of ["close", "drop"]) {
  const tunnel = await endingTunnel(ending);
  const client = createGatewayClient({ url: tunnel.url, token });
  try {
    await assert.rejects(client.negotiate(), {
      code: Code.Unavailable,
      rawMessage: /WebSocket tunnel/u,
    });
  } finally {
    client.close();
    tunnel.close();
  }
}
console.log("A tunnel the Gateway closes or drops fails its calls as Unavailable.");
// A tunnel without a SuperTag subprotocol is refused, not retried as native gRPC.
for (const [subprotocol, message] of [
  [null, /without a SuperTag subprotocol/u],
  ["supertag.other", /unknown tunnel subprotocol/u],
]) {
  const tunnel = await endingTunnel("open", subprotocol);
  const client = createGatewayClient({ url: tunnel.url, token, connectTimeoutMs: 2_000 });
  try {
    await assert.rejects(client.negotiate(), { code: Code.Unavailable, rawMessage: message });
  } finally {
    client.close();
    tunnel.close();
  }
}
console.log("A tunnel without a SuperTag subprotocol is refused.");

/** A private certificate authority and a certificate it issued for 127.0.0.1, or none. */
async function privateCertificates(directory) {
  const openssl = (args) => execute("openssl", args, { cwd: directory, timeout: 30_000 });
  try {
    await openssl([
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-keyout",
      "ca.key",
      "-out",
      "ca.pem",
      "-subj",
      "/CN=SuperTag SDK test CA",
      "-days",
      "2",
      "-addext",
      "basicConstraints=critical,CA:TRUE",
      "-addext",
      "keyUsage=critical,keyCertSign",
    ]);
    await openssl([
      "req",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-keyout",
      "server.key",
      "-out",
      "server.csr",
      "-subj",
      "/CN=127.0.0.1",
    ]);
    await writeFile(
      join(directory, "server.ext"),
      "subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n",
    );
    await openssl([
      "x509",
      "-req",
      "-in",
      "server.csr",
      "-CA",
      "ca.pem",
      "-CAkey",
      "ca.key",
      "-CAcreateserial",
      "-out",
      "server.pem",
      "-days",
      "2",
      "-extfile",
      "server.ext",
    ]);
  } catch (error) {
    if (error.code === "ENOENT") return undefined;
    throw error;
  }
  return {
    ca: await readFile(join(directory, "ca.pem")),
    cert: join(directory, "server.pem"),
    key: join(directory, "server.key"),
  };
}

/**
 * A platform-style edge: it terminates the outer TLS and forwards the plain WebSocket
 * connection, so the Gateway's own TLS runs inside the tunnel.
 */
async function tlsEdge(certificates, target) {
  const server = createTlsServer(
    {
      cert: await readFile(certificates.cert),
      key: await readFile(certificates.key),
      ALPNProtocols: ["http/1.1"],
    },
    (socket) => {
      const upstream = tcpConnect({ host: "127.0.0.1", port: target });
      socket.pipe(upstream).pipe(socket);
      socket.on("error", () => upstream.destroy());
      upstream.on("error", () => socket.destroy());
    },
  );
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return server;
}

/** Every service the SDK added for the desktop app, through `client`. */
async function verifyServices(client, runId) {
  const options = { timeoutMs: 10_000 };
  const me = await client.enrollments.whoAmI({}, options);
  assert.equal(me.role, PrincipalRole.OPERATOR);
  assert.match(me.principal, /^operator:/u);
  assert.ok(Array.isArray((await client.networkLogs.list({ tagId: "node-sdk" }, options)).logs));
  const located = await client.runFiles.locate({ runId, machineId: "" }, options);
  assert.ok(Array.isArray(located.locations));
  // SpendGrouping.DAY: the report SuperTag Cloud meters from.
  assert.ok(Array.isArray((await client.spend.getSpend({ by: 3 }, options)).groups));
  assert.ok(await client.metrics.getMetrics({}, options));
  const scheduleId = `sdk-${randomBytes(4).toString("hex")}`;
  const schedule = await client.schedules.put(
    { scheduleId, tagId: "node-sdk", note: "Summarize the week.", every: "@weekly" },
    options,
  );
  assert.equal(schedule.scheduleId, scheduleId);
  const listed = await client.schedules.list({ tagId: "node-sdk" }, options);
  assert.ok(listed.schedules.some((entry) => entry.scheduleId === scheduleId));
  const paused = await client.schedules.pause({ scheduleId }, options);
  assert.notEqual(paused.state, schedule.state);
  await client.schedules.delete({ scheduleId }, options);
  // What a `kind: Trigger` manifest declares, as SuperTag Cloud declares it.
  const triggerId = `sdk-${randomBytes(4).toString("hex")}`;
  const trigger = await client.triggers.put(
    {
      triggerId,
      tagId: "node-sdk",
      secret: `credential:trigger/${triggerId}`,
      prompt: "An event: {{event}}",
      enabled: true,
    },
    options,
  );
  assert.equal(trigger.triggerId, triggerId);
  assert.ok(
    (await client.triggers.list({ tagId: "node-sdk" }, options)).triggers.some(
      (entry) => entry.triggerId === triggerId,
    ),
  );
  await client.triggers.delete({ triggerId }, options);
  assert.ok(
    !(await client.triggers.list({}, options)).triggers.some(
      (entry) => entry.triggerId === triggerId,
    ),
  );
}

async function verifyTunnels(
  binary,
  root,
  start,
  children,
  controlPlane,
  nativeUrl,
  tunnelAddress,
  runId,
) {
  const tunnelUrl = `http://${tunnelAddress}/supertag/tunnel`;
  const tunnel = createGatewayClient({ url: tunnelUrl, token });
  try {
    assert.equal(await tunnel.negotiate(), PROTOCOL);
    const agreed = await tunnel.negotiation();
    assert.equal(agreed.protocolMinor, LEGACY_PROTOCOL_MINOR);
    assert.equal(agreed.gatewayProtocolMinor, LEGACY_PROTOCOL_MINOR);
    const watch = tunnel.events.watch({}, { timeoutMs: 10_000 })[Symbol.asyncIterator]();
    assert.equal((await watch.next()).value.update.case, "heartbeat");
    await watch.return?.();
    // Larger than one WebSocket message both ways. A request split into 256 KiB messages
    // reaches the Control Plane whole, which refuses instructions this long.
    await assert.rejects(
      tunnel.operator.putTag(
        { tagId: "tunnel-sdk", instructions: "x".repeat(600 * 1024) },
        { timeoutMs: 10_000 },
      ),
      { code: Code.InvalidArgument, rawMessage: /instructions exceeds its size limit/u },
    );
    // A reply of several messages arrives whole.
    const instructions = "Write release notes. ".repeat(3_000);
    for (let index = 0; index < 6; index++) {
      await tunnel.operator.putTag(
        { tagId: `tunnel-sdk-${index}`, instructions },
        { timeoutMs: 10_000 },
      );
    }
    const { tags } = await tunnel.operator.listTags({ limit: 100 }, { timeoutMs: 10_000 });
    const large = tags.filter((entry) => entry.tagId.startsWith("tunnel-sdk-"));
    assert.equal(large.length, 6);
    assert.ok(large.every((entry) => entry.instructions === instructions));
    await verifyServices(tunnel, runId);
  } finally {
    tunnel.close();
  }
  // The native listener answers no upgrade, so the client dials native gRPC on its origin.
  const native = createGatewayClient({ url: `${nativeUrl}/t`, token });
  try {
    assert.equal(await native.negotiate(), PROTOCOL);
  } finally {
    native.close();
  }

  // A User's invite key enrolls this device through the tunnel; the credential it chose works.
  const { stdout } = await execute(
    binary,
    [
      "user",
      "invite",
      "sdk-user",
      "--display-name",
      "SDK User",
      "--tag",
      "node-sdk",
      "--gateway",
      nativeUrl,
    ],
    {
      env: { SUPERTAG_OPERATOR_TOKEN: token, HOME: root, PATH: "/usr/bin:/bin" },
      timeout: 30_000,
    },
  );
  const key = JSON.parse(stdout).invite_key;
  assert.match(key, /^stak_/u);
  const credential = `stcr_${randomBytes(32).toString("hex")}`;
  const enrolling = createGatewayClient({ url: tunnelUrl, token: key });
  try {
    const enrollment = await enrolling.enrollments.enroll(
      {
        role: PrincipalRole.CLIENT,
        name: "sdk-device",
        operationId: randomBytes(16).toString("hex"),
        tokenDigest: createHash("sha256").update(credential).digest(),
      },
      { timeoutMs: 10_000 },
    );
    assert.equal(enrollment.principal, "client:sdk-device");
  } finally {
    enrolling.close();
  }
  const enrolled = createGatewayClient({ url: tunnelUrl, token: credential });
  try {
    const me = await enrolled.enrollments.whoAmI({}, { timeoutMs: 10_000 });
    assert.equal(me.principal, "client:sdk-device");
  } finally {
    enrolled.close();
  }
  console.log("Tunnel, native fallback, Auth Key enrollment, and every added service passed.");

  // A Gateway that stops mid-stream fails the stream through its tunnel as Unavailable.
  const [, stoppingTunnel] = await start(
    [
      "gateway",
      "--control-plane",
      controlPlane,
      "--listen",
      "127.0.0.1:0",
      "--websocket-listen",
      "127.0.0.1:0",
    ],
    { SUPERTAG_GATEWAY_CREDENTIAL: gatewayCredential },
    2,
  );
  const stopping = createGatewayClient({ url: `http://${stoppingTunnel}/t`, token });
  try {
    const watch = stopping.events.watch({}, { timeoutMs: 30_000 })[Symbol.asyncIterator]();
    assert.equal((await watch.next()).value.update.case, "heartbeat");
    children.at(-1).kill("SIGKILL");
    await assert.rejects(
      (async () => {
        while (!(await watch.next()).done) {}
      })(),
      { code: Code.Unavailable },
    );
  } finally {
    stopping.close();
  }
  console.log("A stream through a tunnel whose Gateway stopped failed as Unavailable.");

  const certificates = await privateCertificates(await mkdtemp(join(root, "tls-")));
  if (certificates === undefined) {
    console.log("Skipped the TLS tunnel: openssl is not installed.");
    return;
  }
  // A second Gateway serving TLS, natively and inside its tunnel, behind a TLS edge.
  const [secureNative, secureTunnel] = await start(
    [
      "gateway",
      "--control-plane",
      controlPlane,
      "--listen",
      "127.0.0.1:0",
      "--websocket-listen",
      "127.0.0.1:0",
    ],
    {
      SUPERTAG_GATEWAY_CREDENTIAL: gatewayCredential,
      SUPERTAG_TLS_CERT_FILE: certificates.cert,
      SUPERTAG_TLS_KEY_FILE: certificates.key,
    },
    2,
  );
  const edge = await tlsEdge(certificates, Number(secureTunnel.split(":")[1]));
  try {
    for (const url of [
      `https://${secureNative}`,
      `https://127.0.0.1:${edge.address().port}/edge/supertag`,
    ]) {
      // Without the private authority, neither the native TLS nor the tunnel's is trusted.
      const untrusted = createGatewayClient({ url, token, connectTimeoutMs: 5_000 });
      try {
        await assert.rejects(untrusted.negotiate(), { code: Code.Unavailable });
      } finally {
        untrusted.close();
      }
      const secure = createGatewayClient({ url, token, ca: certificates.ca });
      try {
        assert.equal(await secure.negotiate(), PROTOCOL);
        await verifyServices(secure, runId);
      } finally {
        secure.close();
      }
    }
  } finally {
    edge.close();
  }
  // A client with its own certificate authority refuses a tunnel without SuperTag's TLS.
  const plain = await endingTunnel("open", "supertag.plain");
  const plainEdge = await tlsEdge(certificates, Number(new URL(plain.url).port));
  try {
    const url = `https://127.0.0.1:${plainEdge.address().port}/t`;
    const strict = createGatewayClient({ url, token, ca: certificates.ca });
    try {
      await assert.rejects(strict.negotiate(), {
        code: Code.Unavailable,
        rawMessage: /requires SuperTag's TLS inside the tunnel/u,
      });
    } finally {
      strict.close();
    }
  } finally {
    plainEdge.close();
    plain.close();
  }
  console.log("TLS tunnel and native TLS with a private certificate authority passed.");
}

async function verifyRuntime(binary) {
  const root = await mkdtemp(join(tmpdir(), "supertag-gateway-client-"));
  const children = [];
  const env = {
    SUPERTAG_DATABASE_URL: `sqlite://${join(root, "control.sqlite")}?mode=rwc`,
    SUPERTAG_OPERATOR_TOKEN: token,
    SUPERTAG_BOOTSTRAP_HOST_TOKEN: hostToken,
    SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL: gatewayCredential,
  };
  const abort = new AbortController();
  let client;
  try {
    /** Starts a service and reads the `count` addresses it reports, in order. */
    async function start(args, environment = env, count = 1) {
      const child = spawn(binary, args, { env: environment, stdio: ["ignore", "pipe", "inherit"] });
      children.push(child);
      const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
      const addresses = [];
      while (addresses.length < count) {
        const { value: endpoint } = await Promise.race([
          lines.next(),
          delay(10_000, undefined, { ref: false }).then(() => {
            throw new Error(`${args[0]} did not report its addresses`);
          }),
        ]);
        assert.match(endpoint, /^127\.0\.0\.1:[1-9][0-9]*$/u);
        addresses.push(endpoint);
      }
      return count === 1 ? `http://${addresses[0]}` : addresses;
    }
    const controlPlane = await start(["control-plane"]);
    // Clients connect to the Gateway, which forwards their calls to the Control Plane, natively
    // or through its WebSocket tunnel listener.
    const [native, tunnelAddress] = await start(
      [
        "gateway",
        "--control-plane",
        controlPlane,
        "--listen",
        "127.0.0.1:0",
        "--websocket-listen",
        "127.0.0.1:0",
      ],
      { SUPERTAG_GATEWAY_CREDENTIAL: gatewayCredential },
      2,
    );
    const url = `http://${native}`;
    const wrong = createGatewayClient({ url, token: "invalid-fixture-token" });
    try {
      await assert.rejects(wrong.operator.listTags({}, { timeoutMs: 3000 }), {
        code: Code.Unauthenticated,
      });
    } finally {
      wrong.close();
    }

    client = createGatewayClient({ url, token });
    await assert.rejects(client.artifacts.get({ artifactId: "unknown" }, { timeoutMs: 3000 }), {
      code: Code.NotFound,
    });
    const watch = client.events
      .watch({}, { signal: abort.signal, timeoutMs: 10_000 })
      [Symbol.asyncIterator]();
    const first = (await watch.next()).value;
    assert.equal(first.update.case, "heartbeat");
    const tag = await client.operator.putTag(
      { tagId: "node-sdk", instructions: "Build release notes." },
      { timeoutMs: 3000 },
    );
    const change = (await watch.next()).value;
    assert.equal(change.update.value.id, tag.tagId);
    assert.notEqual(change.resumeToken, first.resumeToken);
    // A Tag holds a Permission Set itself, named by name and read back by ID.
    const search = await client.policy.putPermissionSet(
      {
        operationId: "sdk-search",
        permissionSet: { name: "sdk-search", permissions: [{ target: 1, action: "web:search" }] },
      },
      { timeoutMs: 3000 },
    );
    const holding = await client.operator.putTag(
      {
        tagId: tag.tagId,
        instructions: "Build release notes.",
        permissionSets: { ids: ["sdk-search"] },
      },
      { timeoutMs: 3000 },
    );
    assert.deepEqual(holding.permissionSetIds, [search.setId]);

    const submission = {
      tagId: tag.tagId,
      sessionId: "fixture",
      operationId: "sdk-conformance",
      prompt: "Verify the installed Gateway client.",
    };
    const accepted = await client.operator.submitRun(submission, { timeoutMs: 3000 });
    const replay = await client.operator.submitRun(submission, { timeoutMs: 3000 });
    assert.ok(accepted.runId);
    assert.equal(replay.runId, accepted.runId);
    console.log("Gateway authorization, Run replay, and streaming passed.");

    const adapter = join(root, "adapter.mjs");
    const harnessImport = import.meta.resolve("supertag-ai/harness");
    await writeFile(
      adapter,
      `import { EffectReceiptState, openHarness, receipt, RunEventKind } from ${JSON.stringify(harnessImport)};
const harness = await openHarness(process.stdin);
try {
  const harnessAttempt = await receipt(() => harness.client.attach({}));
  if (!harnessAttempt.run || process.env.SUPERTAG_HOST_TOKEN) throw new Error("invalid execution scope");
  // Worker-managed effect receipts: a completed effect replays, an unsettled one is in doubt.
  const effect = { idempotencyKey: "ticket/1", operation: "create_ticket", argumentsJson: '{"title":"Release"}' };
  const begun = await harness.effects.begin(effect);
  if (begun.state !== EffectReceiptState.ACQUIRED) throw new Error("effect was not acquired");
  await harness.effects.complete({ ...effect, resultJson: '{"ticket":"T-1"}' });
  const replay = await harness.effects.begin(effect);
  if (replay.state !== EffectReceiptState.COMPLETED || !replay.replayed || replay.resultJson !== '{"ticket":"T-1"}')
    throw new Error("completed effect did not replay");
  const unsettled = { ...effect, idempotencyKey: "ticket/2" };
  await harness.effects.begin(unsettled);
  if ((await harness.effects.begin(unsettled)).state !== EffectReceiptState.IN_DOUBT)
    throw new Error("unsettled effect was not in doubt");
  const result = "Installed Node harness for " + harnessAttempt.run.tagId;
  const event = { sequence: 1n, text: result, kind: RunEventKind.MESSAGE };
  await receipt(() => harness.client.publish(event));
  await receipt(() => harness.client.publish(event));
  await receipt(() => harness.client.complete({ succeeded: true, result }));
} finally {
  harness.close();
}`,
      { mode: 0o600 },
    );
    await execute(
      binary,
      [
        "worklet",
        "--control-plane",
        controlPlane,
        "--state-directory",
        join(root, "host"),
        "--adapter",
        process.execPath,
        "--adapter-arg",
        adapter,
        "--once",
      ],
      { env: { SUPERTAG_HOST_TOKEN: hostToken, PATH: "/usr/bin:/bin" }, timeout: 30_000 },
    );
    const run = await client.operator.getRun({ runId: accepted.runId }, { timeoutMs: 3000 });
    assert.equal(run.state, RunState.SUCCEEDED);
    assert.equal(run.result, "Installed Node harness for node-sdk");
    const events = await client.operator.listEvents({ runId: accepted.runId }, { timeoutMs: 3000 });
    assert.equal(events.events.filter((event) => event.text === run.result).length, 1);
    console.log(
      "Installed Node harness executed one Run with an exact event replay and effect receipts.",
    );
    await verifyTunnels(
      binary,
      root,
      start,
      children,
      controlPlane,
      url,
      tunnelAddress,
      accepted.runId,
    );
  } finally {
    abort.abort();
    client?.close();
    for (const child of children.reverse()) {
      if (child.exitCode !== null || child.signalCode !== null || child.pid === undefined) continue;
      const stopped = once(child, "exit");
      child.kill();
      await Promise.race([stopped, delay(5000, undefined, { ref: false })]);
      if (child.exitCode === null && child.signalCode === null) {
        child.kill("SIGKILL");
        await stopped;
      }
    }
    await rm(root, { recursive: true, force: true });
  }
}

if (process.env.SUPERTAG_RUST_TEST_CLI) await verifyRuntime(process.env.SUPERTAG_RUST_TEST_CLI);
