import type { ClientHttp2Stream, ClientSessionOptions, Http2Session } from "node:http2";
import { isIP, connect as tcpConnect } from "node:net";
import type { Duplex } from "node:stream";
import * as tls from "node:tls";
import { Code, ConnectError, createClient, type Interceptor } from "@connectrpc/connect";
import { createGrpcTransport, Http2SessionManager } from "@connectrpc/connect-node";
import {
  ArtifactCatalog,
  ArtifactVolumes,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/artifact_pb.js";
import { Memories } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/memories_pb.js";
import { Metrics } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/metrics_pb.js";
import {
  ProtocolNegotiation,
  ProtocolStatus,
  ServiceRole,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/negotiation_pb.js";
import {
  Enrollments,
  Users,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/placement_pb.js";
import {
  PolicyCatalog,
  SurfacePolicyCatalog,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/policy_pb.js";
import { ProjectOverviews } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/project_overview_pb.js";
import {
  Conversations,
  Inbox,
  LiveInputs,
  Mailbox,
  ManifestRelationships,
  NetworkLogs,
  Operator,
  OperatorEvents,
  Projects,
  RunFiles,
  Teams,
  WorkSessions,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb.js";
import { Schedules } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/schedules_pb.js";
import { Spend } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/spend_pb.js";
import { Triggers } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/triggers_pb.js";
import { WorkspaceLandings } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/workspace_landings_pb.js";
import {
  WorkspaceCredentials,
  Workspaces,
} from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/workspaces_pb.js";
import { abortable, PendingSocket, portOf, TUNNEL_FAILURE, upgrade } from "./tunnel.js";

export { Code, ConnectError } from "@connectrpc/connect";
export { PrincipalRole } from "../../../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb.js";

export interface GatewayClientOptions {
  /**
   * An `https://` URL, or an `http://` URL on a loopback IP address, which may have a path. Each
   * connection first asks the URL for a WebSocket tunnel, which carries the same gRPC connection
   * through platforms that forward only HTTP/1.1, and dials native gRPC on the URL's origin when
   * the URL does not answer with one.
   */
  readonly url: string;
  /** An operator token, Operator Token, enrolled credential, or Auth Key: ASCII, no spaces. */
  readonly token: string;
  /**
   * PEM certificate authority for a Gateway with a private TLS certificate. It replaces the
   * trusted roots for the Gateway's own TLS, and a platform's TLS in front of a tunnel trusts it
   * beside them. With it, the client requires the Gateway's own TLS inside every tunnel.
   */
  readonly ca?: string | Buffer;
  /** PEM client identity for a Gateway that requires mutual TLS. */
  readonly identity?: { readonly cert: string | Buffer; readonly key: string | Buffer };
  /** The release this client names while negotiating, up to 64 ASCII characters. */
  readonly buildVersion?: string;
  /**
   * How long opening a connection may take: TCP, the WebSocket upgrade, and TLS. Defaults to 30
   * seconds for an `https://` URL, whose platform proxy may hold the upgrade while it starts a
   * Gateway that scaled to zero, and 5 for a loopback `http://` URL.
   */
  readonly connectTimeoutMs?: number;
}

/** Names, on every call, the legacy protocol major this client negotiated with the Gateway. */
const PROTOCOL_HEADER = "x-supertag-protocol";
/**
 * The SuperTag protocol version this client speaks, `MAJOR.MINOR.PATCH`. Before 1.0.0, 0.MINOR
 * is the unit of compatibility; from 1.0.0, MAJOR is.
 */
const PROTOCOL = "0.4.0";
/**
 * The legacy major of this version's compatibility unit, which Gateways before protocol versions
 * read. It changes only when the unit does.
 */
const LEGACY_PROTOCOL_MAJOR = 11;
/** The legacy minor this client sends, frozen at the last legacy minor. */
const LEGACY_PROTOCOL_MINOR = 8;
const legacyProtocolVersions: readonly number[] = Object.freeze([LEGACY_PROTOCOL_MAJOR]);

export { LEGACY_PROTOCOL_MINOR, legacyProtocolVersions as LEGACY_PROTOCOL_VERSIONS, PROTOCOL };

/** HTTP/2 keepalive, as the Rust transport's KEEPALIVE_INTERVAL and KEEPALIVE_TIMEOUT. */
const KEEPALIVE_INTERVAL_MS = 10_000;
const KEEPALIVE_TIMEOUT_MS = 10_000;
const MAX_MESSAGE_BYTES = 1024 * 1024;
const MAX_BUILD_VERSION = 64;
const MAX_OFFERED_VERSIONS = 32;

interface Endpoint {
  /** The URL as given, without a trailing slash: it names the Gateway in errors. */
  readonly name: string;
  /** The URL the WebSocket upgrade goes to. */
  readonly url: URL;
  /** The native gRPC origin calls go to. */
  readonly origin: URL;
  readonly tls: boolean;
}

function loopback(url: URL): boolean {
  const host = url.hostname.replace(/^\[|\]$/gu, "");
  return (isIP(host) === 4 && host.startsWith("127.")) || host === "::1";
}

function gatewayEndpoint(value: string): Endpoint {
  if (/[\s\\#?]/u.test(value) || !/^https?:\/\/[^/@]+(?:\/.*)?$/u.test(value)) {
    throw new Error(invalidUrl);
  }
  // The URL parser would resolve dot segments, so the upgrade could go elsewhere than written.
  const path = value.replace(/^https?:\/\/[^/]+/u, "");
  if (path.split("/").some((part) => /^(?:\.|%2e){1,2}$/iu.test(part))) {
    throw new Error(invalidUrl);
  }
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    throw new Error(invalidUrl);
  }
  if (url.hostname === "" || url.port === "0") throw new Error("Gateway URL must use a valid port");
  const tls = url.protocol === "https:";
  if (!tls && !loopback(url)) {
    throw new Error("Cleartext Gateway URL must use a loopback IP address");
  }
  return {
    name: value.replace(/\/+$/u, ""),
    url,
    origin: new URL(`${url.protocol}//${url.host}`),
    tls,
  };
}

const invalidUrl =
  "Gateway URL must be an HTTPS URL, or HTTP on a loopback IP address, without credentials, query, fragment, or dot segments";

/**
 * The roots the OS trusts beside Node's bundled ones, read once per process: reading them can
 * block for a while (the macOS keychain). Node releases without `tls.getCACertificates` keep
 * their bundled roots.
 */
let roots: readonly string[] | undefined;
function trustedRoots(): readonly string[] {
  if (roots === undefined) {
    const read = (tls as { getCACertificates?: (type: string) => string[] }).getCACertificates;
    roots =
      typeof read === "function"
        ? [...new Set([...read("default"), ...read("system")])]
        : tls.rootCertificates;
  }
  return roots;
}

/**
 * Opens each HTTP/2 connection within the connect timeout: through the tunnel the URL
 * `upgradeUrl` names at that moment answers the upgrade with, or natively to its origin.
 */
function connector(
  endpoint: Endpoint,
  options: GatewayClientOptions,
  timeoutMs: number,
  upgradeUrl: () => URL,
): NonNullable<ClientSessionOptions["createConnection"]> {
  const host = endpoint.origin.hostname.replace(/^\[|\]$/gu, "");
  const inner: tls.ConnectionOptions = {
    host,
    servername: isIP(host) === 0 ? host : undefined,
    ALPNProtocols: ["h2"],
    ca: options.ca ?? [...trustedRoots()],
    cert: options.identity?.cert,
    key: options.identity?.key,
    minVersion: "TLSv1.2",
    rejectUnauthorized: true,
  };
  const secure = async (socket: Duplex | undefined, signal: AbortSignal): Promise<Duplex> => {
    const port = portOf(endpoint.origin);
    const secured = abortable(
      socket === undefined ? tls.connect({ ...inner, port }) : tls.connect({ ...inner, socket }),
      signal,
    );
    await ready(secured, "secureConnect");
    return secured;
  };
  const open = async (signal: AbortSignal): Promise<Duplex> => {
    const tunnel = await upgrade({
      url: upgradeUrl(),
      ca: [...trustedRoots(), ...(options.ca === undefined ? [] : [options.ca])],
      plain: options.ca === undefined,
      signal,
    });
    if (tunnel !== undefined) {
      abortable(tunnel.socket, signal);
      return tunnel.subprotocol === "supertag.tls" ? secure(tunnel.socket, signal) : tunnel.socket;
    }
    if (endpoint.tls) return secure(undefined, signal);
    const socket = abortable(tcpConnect({ host, port: portOf(endpoint.origin) }), signal);
    socket.setNoDelay(true);
    await ready(socket, "connect");
    return socket;
  };
  return () => {
    const socket = new PendingSocket(open);
    const timer = setTimeout(() => {
      socket.destroy(
        Object.assign(new Error(`Could not connect to the Gateway within ${timeoutMs} ms`), {
          code: "ETIMEDOUT",
        }),
      );
    }, timeoutMs);
    timer.unref();
    socket.once("ready", () => clearTimeout(timer));
    socket.once("close", () => clearTimeout(timer));
    return socket;
  };
}

/** Waits for `event`, or fails with the socket's error; the socket is destroyed on failure. */
function ready(socket: Duplex, event: string): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    const fail = (error: Error) => {
      socket.off(event, done);
      socket.off("close", closed);
      socket.destroy();
      reject(error);
    };
    const closed = () => fail(new Error("the connection closed"));
    const done = () => {
      socket.off("error", fail);
      socket.off("close", closed);
      resolve();
    };
    socket.once(event, done);
    socket.once("error", fail);
    socket.once("close", closed);
  });
}

/**
 * Starts reading a response stream as soon as it exists. Node.js 24 fails an async iterator
 * created on an HTTP/2 stream that has already closed with ERR_STREAM_PREMATURE_CLOSE, even when
 * the stream ended cleanly, and connect-node creates its iterator only once a promise for the
 * response headers settles. Over a native socket Node runs microtasks between the HTTP/2 frames
 * of one read, so the iterator exists before the trailers close the stream. This client's bytes
 * reach HTTP/2 from JavaScript instead (Node's JSStreamSocket), which handles every frame of one
 * chunk before any microtask runs, so a small reply closes its stream first. The iterator made
 * here holds at most the one message it has read until connect-node asks for it.
 */
function readFromTheStart(stream: ClientHttp2Stream) {
  const iterator = stream[Symbol.asyncIterator]();
  const first = iterator.next();
  // The caller sees a failure when it reads; an unread one must not be unhandled.
  first.catch(() => {});
  stream[Symbol.asyncIterator] = async function* (): AsyncGenerator<unknown, undefined> {
    try {
      for (let read = await first; !read.done; read = await iterator.next()) yield read.value;
      return undefined;
    } finally {
      await iterator.return?.();
    }
  };
}

/**
 * The session manager every call goes through. Besides reading each response from the start, it
 * keeps an error listener on every session that carried a call: connect-node stops listening for
 * a session's errors once it leaves the session, as `close()` after a failed call does, and Node
 * emits a failed session's error as it closes, after the calls on it already reported it.
 */
class SessionManager extends Http2SessionManager {
  readonly #watched = new WeakSet<Http2Session>();

  override async request(...args: Parameters<Http2SessionManager["request"]>) {
    const stream = await super.request(...args);
    readFromTheStart(stream);
    const session = stream.session;
    if (session !== undefined && !this.#watched.has(session)) {
      this.#watched.add(session);
      session.on("error", () => {});
    }
    return stream;
  }
}

/** Whether `error` or any error it was caused by is a connection failure. */
function tunnelFailure(error: unknown): boolean {
  for (let cause = error, depth = 0; cause instanceof Error && depth < 8; depth++) {
    if ((cause as { code?: unknown }).code === TUNNEL_FAILURE) return true;
    cause = cause.cause;
  }
  return false;
}

/** A call that failed because its connection failed is Unavailable. */
function unavailable(error: unknown): unknown {
  if (!tunnelFailure(error)) return error;
  const status = ConnectError.from(error);
  return new ConnectError(status.rawMessage, Code.Unavailable, status.metadata, undefined, error);
}

const tunnelFailures: Interceptor = (next) => async (request) => {
  let response: Awaited<ReturnType<typeof next>>;
  try {
    response = await next(request);
  } catch (error) {
    throw unavailable(error);
  }
  if (!response.stream) return response;
  const messages = response.message;
  return {
    ...response,
    message: (async function* () {
      try {
        yield* messages;
      } catch (error) {
        throw unavailable(error);
      }
    })(),
  };
};

/** Up to 64 visible ASCII characters of a peer's release, as the Rust client keeps them. */
function printable(build: string): string {
  const kept = [...build].filter((c) => c > " " && c < "\x7f").slice(0, MAX_BUILD_VERSION);
  return kept.length === 0 ? "unknown" : kept.join("");
}

/** A protocol version, `MAJOR.MINOR.PATCH` without leading zeros, as numbers. */
function parseVersion(text: string): [number, number, number] | undefined {
  if (!/^(?:0|[1-9][0-9]{0,8})\.(?:0|[1-9][0-9]{0,8})\.(?:0|[1-9][0-9]{0,8})$/u.test(text)) {
    return undefined;
  }
  const [major, minor, patch] = text.split(".").map(Number) as [number, number, number];
  return [major, minor, patch];
}

/** The unit of compatibility: 0.MINOR before 1.0.0, and MAJOR from then on. */
function unitOf(version: readonly [number, number, number]): [number, number] {
  return version[0] === 0 ? [0, version[1]] : [version[0], 0];
}

function compareVersions(a: readonly number[], b: readonly number[]): number {
  for (let index = 0; index < Math.max(a.length, b.length); index++) {
    const difference = (a[index] ?? 0) - (b[index] ?? 0);
    if (difference !== 0) return difference;
  }
  return 0;
}

const ours = parseVersion(PROTOCOL) as [number, number, number];

/**
 * "protocol 0.1.0"; for a release before protocol versions "legacy protocol 8.1", or "legacy
 * protocols 2, 3", where a known `minor` belongs to the newest legacy major.
 */
function spoken(peer: { protocol?: string; versions: readonly number[]; minor?: number }): string {
  if (peer.protocol !== undefined) return `protocol ${peer.protocol}`;
  const items = peer.versions.map(String);
  if (peer.minor !== undefined && items.length > 0) items[items.length - 1] += `.${peer.minor}`;
  return items.length === 1
    ? `legacy protocol ${items[0]}`
    : `legacy protocols ${items.join(", ")}`;
}

/** The release and versions in a negotiation refusal, if it names them. */
function parseRefusal(
  message: string,
): { build: string; versions: number[]; protocol?: string } | undefined {
  const match =
    /\(SuperTag ([^)]*)\) speaks protocol versions \[([^\]]*)\](?: \(protocol ([0-9.]+)\))?/u.exec(
      message,
    );
  if (!match) return undefined;
  const versions = (match[2] as string).split(",").map((item) => item.trim());
  if (versions.length === 0 || versions.length > MAX_OFFERED_VERSIONS) return undefined;
  if (!versions.every((item) => /^[0-9]{1,10}$/u.test(item))) return undefined;
  const protocol = match[3] !== undefined && parseVersion(match[3]) ? match[3] : undefined;
  return {
    build: printable(match[1] as string),
    versions: versions.map(Number),
    ...(protocol === undefined ? {} : { protocol }),
  };
}

/**
 * The Gateway is a SuperTag release that speaks no protocol version compatible with this
 * client's. Retrying cannot help: one side must be upgraded. The message names both releases,
 * where the Gateway runs, and which side to upgrade.
 */
export class ProtocolMismatchError extends ConnectError {
  /** The protocol version this client speaks, such as `0.1.0`. */
  readonly ourProtocol: string;
  /** The Gateway's protocol version, when it named one; a release before them names none. */
  readonly peerProtocol: string | undefined;
  /** The legacy protocol majors the Gateway speaks, when it named them. */
  readonly peerVersions: readonly number[] | undefined;
  /** The Gateway's release, when it named it. */
  readonly peerBuild: string | undefined;
  /** The Gateway URL this client was configured with. */
  readonly endpoint: string;

  /** ConnectError's own check accepts any ConnectError; this one follows the prototype chain. */
  static override [Symbol.hasInstance](value: unknown): boolean {
    return Function.prototype[Symbol.hasInstance].call(ProtocolMismatchError, value);
  }

  constructor(
    endpoint: string,
    peer: { build: string; versions: readonly number[]; protocol?: string } | undefined,
    refusal?: string,
  ) {
    let message = `This client speaks SuperTag protocol ${PROTOCOL}, but the Gateway at ${endpoint} `;
    if (peer === undefined) {
      const reason = (refusal ?? "")
        .replace(/\p{Cc}/gu, "")
        .slice(0, 512)
        .replace(/[. ]+$/u, "");
      message += `refused it: ${reason || "no reason given"}. Run the same SuperTag release on both.`;
    } else {
      message += `runs SuperTag ${peer.build} (${spoken(peer)}). `;
      const theirs = peer.protocol === undefined ? undefined : parseVersion(peer.protocol);
      // By unit when the Gateway names a version, and otherwise by legacy major.
      const order =
        theirs === undefined
          ? Math.max(...peer.versions) < LEGACY_PROTOCOL_MAJOR
            ? -1
            : Math.min(...peer.versions) > LEGACY_PROTOCOL_MAJOR
              ? 1
              : 0
          : compareVersions(unitOf(theirs), unitOf(ours));
      if (order < 0) message += "Upgrade the Gateway.";
      else if (order > 0) message += "Upgrade this client.";
      else message += "Run the same SuperTag release on both.";
    }
    super(message, Code.FailedPrecondition);
    // The name stays "ConnectError": connect recognizes its errors by name, and would otherwise
    // wrap this one in a plain ConnectError on its way to the caller.
    this.ourProtocol = PROTOCOL;
    this.peerProtocol = peer?.protocol;
    this.peerVersions = peer === undefined ? undefined : Object.freeze([...peer.versions]);
    this.peerBuild = peer?.build;
    this.endpoint = endpoint;
  }
}

/**
 * The URL is a SuperTag Control Plane's address, not a Gateway's. Retrying cannot help: clients
 * connect to the deployment's Gateway, typically the same URL plus `/gateway`.
 */
export class ReachedControlPlaneError extends ConnectError {
  /** The URL this client was configured with. */
  readonly endpoint: string;
  /** Where the deployment's Gateway typically answers: the same URL plus `/gateway`. */
  readonly gatewayUrl: string;

  /** ConnectError's own check accepts any ConnectError; this one follows the prototype chain. */
  static override [Symbol.hasInstance](value: unknown): boolean {
    return Function.prototype[Symbol.hasInstance].call(ReachedControlPlaneError, value);
  }

  constructor(endpoint: string) {
    const gatewayUrl = `${endpoint}/gateway`;
    super(
      `${endpoint} is the SuperTag Control Plane's address, but this client needs a Gateway. Clients connect to the deployment's Gateway, typically the same URL plus /gateway: ${gatewayUrl}`,
      Code.FailedPrecondition,
    );
    this.endpoint = endpoint;
    this.gatewayUrl = gatewayUrl;
  }
}

function refusedByGateway(error: unknown, endpoint: string): ConnectError {
  const status = ConnectError.from(error);
  if (status.code === Code.Unimplemented) {
    return new ConnectError(
      "incompatible SuperTag protocol: the Gateway does not offer SuperTag protocol negotiation",
      Code.FailedPrecondition,
    );
  }
  if (
    status.code === Code.FailedPrecondition &&
    status.rawMessage.startsWith("incompatible SuperTag protocol")
  ) {
    const peer = parseRefusal(status.rawMessage);
    return new ProtocolMismatchError(endpoint, peer, peer ? undefined : status.rawMessage);
  }
  if (
    status.code === Code.FailedPrecondition ||
    status.code === Code.PermissionDenied ||
    status.code === Code.InvalidArgument
  ) {
    return new ConnectError(
      `the SuperTag Gateway refused this operator client: ${status.rawMessage}`,
      Code.FailedPrecondition,
    );
  }
  return status;
}

function protocolRefusal(error: unknown): boolean {
  const status = ConnectError.from(error);
  return (
    status.code === Code.FailedPrecondition &&
    (status.rawMessage.startsWith("incompatible SuperTag protocol") ||
      status.rawMessage.includes("did not negotiate a protocol version"))
  );
}

/** 1 to `limit` ASCII graphic characters: the Rust bearer rule's alphabet. */
function graphic(value: string, limit: number): boolean {
  return value.length > 0 && value.length <= limit && /^[\x21-\x7e]+$/u.test(value);
}

/** Up to 128 characters of a Gateway's text, without control characters; undefined when empty. */
function policyText(value: string): string | undefined {
  const text = [...value.replace(/\p{Cc}/gu, "")].slice(0, 128).join("").trim();
  return text === "" ? undefined : text;
}

/** What the Gateway agreed to while negotiating. */
export interface Negotiation {
  /**
   * The protocol version both sides may use, such as `0.1.0`: the lower of this client's and
   * the Gateway's. Undefined for a Gateway from a release before protocol versions.
   */
  readonly protocol: string | undefined;
  /** The Gateway's own protocol version; undefined for a release before protocol versions. */
  readonly gatewayProtocol: string | undefined;
  /**
   * What the Gateway says about this client's version. `deprecated` still works until
   * `sunsetAtMs`; install `upgradeTo`. A Gateway before statuses says nothing, which reads as
   * `current`. An unsupported version rejects negotiation instead.
   */
  readonly status: "current" | "deprecated";
  /** When a deprecated version stops working, in milliseconds since the Unix epoch. */
  readonly sunsetAtMs: number | undefined;
  /** The lowest protocol version the Gateway accepts from clients, when it sets one. */
  readonly minimumVersion: string | undefined;
  /** The release the Gateway says to install, when it names one. */
  readonly upgradeTo: string | undefined;
  /** The legacy protocol major every call names. */
  readonly protocolVersion: number;
  /** The legacy minor both sides may use: the lower of this client's and the Gateway's. */
  readonly protocolMinor: number;
  /** The Gateway's own legacy minor; 0 for a release before minors existed. */
  readonly gatewayProtocolMinor: number;
  /** The Gateway's SuperTag release, such as `0.3.4`; `unknown` when it named none. */
  readonly gatewayBuild: string;
}

/**
 * A call needs a newer legacy protocol minor than the Gateway and this client agreed, which
 * only a Gateway from a release before protocol versions lacks. Retrying cannot help: the
 * message names both versions, both releases, and which side to upgrade.
 */
export class ProtocolMinorError extends ConnectError {
  /** The legacy minor the call needs. */
  readonly required: number;
  /** What this client and the Gateway agreed. */
  readonly negotiation: Negotiation;

  /** ConnectError's own check accepts any ConnectError; this one follows the prototype chain. */
  static override [Symbol.hasInstance](value: unknown): boolean {
    return Function.prototype[Symbol.hasInstance].call(ProtocolMinorError, value);
  }

  constructor(
    endpoint: string,
    buildVersion: string,
    negotiation: Negotiation,
    required: number,
    what: string,
  ) {
    const major = negotiation.protocolVersion;
    const oldClient = LEGACY_PROTOCOL_MINOR < required;
    const oldGateway = negotiation.gatewayProtocolMinor < required;
    const fix =
      oldClient && oldGateway
        ? "Upgrade both."
        : oldClient
          ? "Upgrade this client."
          : "Upgrade the Gateway.";
    const gateway = spoken({
      ...(negotiation.gatewayProtocol === undefined
        ? {}
        : { protocol: negotiation.gatewayProtocol }),
      versions: [major],
      minor: negotiation.gatewayProtocolMinor,
    });
    super(
      `This client (${release(buildVersion)}) speaks SuperTag protocol ${PROTOCOL}, but the Gateway at ${endpoint} runs SuperTag ${negotiation.gatewayBuild} (${gateway}), and ${what} needs legacy protocol ${major}.${required}. ${fix}`,
      Code.FailedPrecondition,
    );
    this.required = required;
    this.negotiation = negotiation;
  }
}

/** `SuperTag 0.3.18` for a release number; any other build name as it is, such as `supertag-ai`. */
function release(build: string): string {
  return /^[0-9]/u.test(build) ? `SuperTag ${build}` : build;
}

/**
 * Connect operator applications to the SuperTag Gateway over gRPC. The first call negotiates the
 * SuperTag protocol version, which every call then names; the Gateway refuses calls without it.
 */
export function createGatewayClient(options: GatewayClientOptions) {
  const endpoint = gatewayEndpoint(options.url);
  // As the Rust clients' bearer rule: 1 to 8192 ASCII graphic characters.
  if (!graphic(options.token, 8192)) throw new Error("Invalid operator token");
  const buildVersion = options.buildVersion ?? "supertag-ai";
  if (!graphic(buildVersion, MAX_BUILD_VERSION)) {
    throw new Error("Build version must be 1 to 64 ASCII characters without spaces");
  }
  if (!endpoint.tls && (options.ca !== undefined || options.identity !== undefined)) {
    throw new Error("Gateway TLS options require an HTTPS URL");
  }
  const connectTimeoutMs = options.connectTimeoutMs ?? (endpoint.tls ? 30_000 : 5_000);
  if (!Number.isInteger(connectTimeoutMs) || connectTimeoutMs <= 0) {
    throw new Error("Connect timeout must be a positive whole number of milliseconds");
  }

  // Where the tunnel upgrade goes, and the URL errors name: the URL as given, or the same URL
  // plus `/gateway` once a deployment's root address answered as its Control Plane.
  let upgradeUrl = endpoint.url;
  let name = endpoint.name;
  const root = endpoint.tls && endpoint.url.pathname === "/";
  const session = new SessionManager(
    endpoint.origin,
    {
      idleConnectionTimeoutMs: 1_000,
      pingIntervalMs: KEEPALIVE_INTERVAL_MS,
      pingTimeoutMs: KEEPALIVE_TIMEOUT_MS,
    },
    { createConnection: connector(endpoint, options, connectTimeoutMs, () => upgradeUrl) },
  );
  const authorization = `Bearer ${options.token}`;
  let closed = false;
  // The exchange carries no credentials.
  const negotiator = createClient(
    ProtocolNegotiation,
    createGrpcTransport({
      baseUrl: endpoint.origin.origin,
      sessionManager: session,
      readMaxBytes: 4096,
      writeMaxBytes: 4096,
      interceptors: [tunnelFailures],
    }),
  );
  const ask = async () => {
    try {
      return await negotiator.negotiate(
        {
          role: ServiceRole.CLIENT,
          protocolVersions: [...legacyProtocolVersions],
          buildVersion,
          protocolMinor: LEGACY_PROTOCOL_MINOR,
          protocol: PROTOCOL,
        },
        { timeoutMs: 5_000 + connectTimeoutMs },
      );
    } catch (error) {
      throw refusedByGateway(error, name);
    }
  };
  let negotiated: Promise<Negotiation> | undefined;
  const negotiateOnce = () => {
    if (closed) return Promise.reject(new Error("Gateway client is closed"));
    negotiated ??= (async () => {
      let answer = await ask();
      if (answer.role === ServiceRole.CONTROL_PLANE && root && upgradeUrl === endpoint.url) {
        // A deployment's root address answers as its Control Plane: try its Gateway beside it,
        // at the same URL plus `/gateway`, once.
        upgradeUrl = new URL("/gateway", endpoint.url);
        name = `${endpoint.name}/gateway`;
        session.abort();
        const beside = await ask().catch(() => undefined);
        if (beside?.role === ServiceRole.GATEWAY) {
          answer = beside;
        } else {
          upgradeUrl = endpoint.url;
          name = endpoint.name;
          session.abort();
        }
      }
      if (answer.role === ServiceRole.CONTROL_PLANE) throw new ReachedControlPlaneError(name);
      if (answer.role !== ServiceRole.GATEWAY) {
        throw new ConnectError(
          "this operator client expected a SuperTag Gateway but reached another service",
          Code.FailedPrecondition,
        );
      }
      const theirs = parseVersion(answer.protocol);
      const gatewayProtocol = theirs === undefined ? undefined : answer.protocol;
      if (
        (theirs !== undefined && compareVersions(unitOf(theirs), unitOf(ours)) !== 0) ||
        !legacyProtocolVersions.includes(answer.protocolVersion) ||
        !answer.protocolVersions.includes(answer.protocolVersion)
      ) {
        const versions = answer.protocolVersions.slice(0, MAX_OFFERED_VERSIONS);
        throw new ProtocolMismatchError(name, {
          build: printable(answer.buildVersion),
          versions: versions.length > 0 ? versions : [answer.protocolVersion],
          ...(gatewayProtocol === undefined ? {} : { protocol: gatewayProtocol }),
        });
      }
      const minimumVersion = policyText(answer.minimumVersion);
      const upgradeTo = policyText(answer.upgradeTo);
      if (answer.status === ProtocolStatus.UNSUPPORTED) {
        throw new ConnectError(
          `The Gateway at ${name} no longer accepts this client's protocol ${PROTOCOL}: it needs protocol ${minimumVersion ?? "unknown"} or later. Upgrade this client${upgradeTo === undefined ? "" : `: install ${upgradeTo}`}.`,
          Code.FailedPrecondition,
        );
      }
      const deprecated = answer.status === ProtocolStatus.DEPRECATED;
      // A Gateway from a release before minors existed omits its legacy minor, which reads as 0;
      // one before protocol versions omits its version and status, which reads as current.
      return {
        protocol:
          theirs === undefined
            ? undefined
            : compareVersions(theirs, ours) < 0
              ? gatewayProtocol
              : PROTOCOL,
        gatewayProtocol,
        status: deprecated ? "deprecated" : "current",
        sunsetAtMs:
          deprecated && answer.sunsetAtMs !== undefined ? Number(answer.sunsetAtMs) : undefined,
        minimumVersion,
        upgradeTo: deprecated ? upgradeTo : undefined,
        protocolVersion: answer.protocolVersion,
        protocolMinor: Math.min(LEGACY_PROTOCOL_MINOR, answer.protocolMinor),
        gatewayProtocolMinor: answer.protocolMinor,
        gatewayBuild: printable(answer.buildVersion),
      } satisfies Negotiation;
    })().catch((error: unknown) => {
      negotiated = undefined;
      throw error;
    });
    return negotiated;
  };
  const transport = createGrpcTransport({
    baseUrl: endpoint.origin.origin,
    sessionManager: session,
    readMaxBytes: MAX_MESSAGE_BYTES,
    writeMaxBytes: MAX_MESSAGE_BYTES,
    interceptors: [
      (next) => async (request) => {
        if (closed) throw new Error("Gateway client is closed");
        request.header.set("authorization", authorization);
        request.header.set(PROTOCOL_HEADER, String((await negotiateOnce()).protocolVersion));
        try {
          return await next(request);
        } catch (error) {
          // A Gateway replaced by another release refuses the held version; negotiate again.
          if (protocolRefusal(error)) negotiated = undefined;
          throw error;
        }
      },
      tunnelFailures,
    ],
  });
  return {
    operator: createClient(Operator, transport),
    conversations: createClient(Conversations, transport),
    events: createClient(OperatorEvents, transport),
    projectOverviews: createClient(ProjectOverviews, transport),
    projects: createClient(Projects, transport),
    inbox: createClient(Inbox, transport),
    workSessions: createClient(WorkSessions, transport),
    teams: createClient(Teams, transport),
    mailbox: createClient(Mailbox, transport),
    liveInputs: createClient(LiveInputs, transport),
    policy: createClient(PolicyCatalog, transport),
    manifestRelationships: createClient(ManifestRelationships, transport),
    surfaces: createClient(SurfacePolicyCatalog, transport),
    workspaces: createClient(Workspaces, transport),
    workspaceCredentials: createClient(WorkspaceCredentials, transport),
    workspaceLandings: createClient(WorkspaceLandings, transport),
    artifacts: createClient(ArtifactCatalog, transport),
    volumes: createClient(ArtifactVolumes, transport),
    enrollments: createClient(Enrollments, transport),
    users: createClient(Users, transport),
    memories: createClient(Memories, transport),
    networkLogs: createClient(NetworkLogs, transport),
    schedules: createClient(Schedules, transport),
    runFiles: createClient(RunFiles, transport),
    spend: createClient(Spend, transport),
    metrics: createClient(Metrics, transport),
    triggers: createClient(Triggers, transport),
    /**
     * Negotiates the protocol version now, without credentials, and returns the version both
     * sides may use, such as `0.1.0`; undefined for a Gateway from a release before protocol
     * versions. Calls negotiate on their own; this tells whether the Gateway is reachable and
     * compatible before any is made. A Gateway from another release rejects it with
     * {@link ProtocolMismatchError}, and a Control Plane's address with
     * {@link ReachedControlPlaneError}.
     */
    async negotiate(): Promise<string | undefined> {
      return (await negotiateOnce()).protocol;
    },
    /**
     * Negotiates as {@link negotiate} does, and also returns the Gateway's version, release, and
     * what it says about this client's version: `status`, `sunsetAtMs`, `minimumVersion`, and
     * `upgradeTo`.
     */
    negotiation(): Promise<Negotiation> {
      return negotiateOnce();
    },
    /**
     * Negotiates, then rejects with {@link ProtocolMinorError} unless both this client and the
     * Gateway speak legacy `minor` of the negotiated legacy major. Only a Gateway from a release
     * before protocol versions can lack one. `what` names the caller in the error, such as
     * `this command`. Check it before a call an older Gateway would answer `UNIMPLEMENTED`, or
     * before relying on a field it would ignore.
     */
    async requireProtocolMinor(minor: number, what = "this call"): Promise<Negotiation> {
      const agreed = await negotiateOnce();
      if (agreed.protocolMinor >= minor) return agreed;
      throw new ProtocolMinorError(name, buildVersion, agreed, minor, what);
    },
    close() {
      closed = true;
      session.abort();
    },
  };
}

export type GatewayClient = ReturnType<typeof createGatewayClient>;
