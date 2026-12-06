import { createHash, randomBytes } from "node:crypto";
import { isIP, type Socket, connect as tcpConnect } from "node:net";
import { Duplex } from "node:stream";
import { connect as tlsConnect } from "node:tls";

// Every connection to a Gateway URL (`https://`, or `http://` on loopback) begins with one
// HTTP/1.1 WebSocket upgrade to that URL, offering two subprotocols: `supertag.tls`, where
// SuperTag's own TLS, with any client certificate, runs end to end inside the tunnel, so a
// platform proxy that terminates the outer TLS sees only ciphertext; and `supertag.plain`, where
// gRPC runs directly inside it, protected by the platform's public TLS. A `101` answer makes the
// connection a tunnel with the subprotocol the server picked; any other answer means the URL
// serves gRPC itself, and the client opens a native connection to the same origin instead. A
// client with its own certificate authority refuses `supertag.plain`, so a proxy cannot downgrade
// it. This matches the Rust transport (core/crates/transport).

/** The largest WebSocket message either side sends or accepts. */
export const TUNNEL_MAX_MESSAGE = 256 * 1024;
/** How often the client pings the Gateway; a peer silent for three intervals is gone. */
export const TUNNEL_PING_MS = 20_000;
/** The largest upgrade response head read before the upgrade counts as unanswered. */
const MAX_RESPONSE_HEAD = 16 * 1024;
const WEBSOCKET_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const OP_CONTINUATION = 0x0;
const OP_TEXT = 0x1;
const OP_BINARY = 0x2;
const OP_CLOSE = 0x8;
const OP_PING = 0x9;
const OP_PONG = 0xa;

/**
 * The code of every error a connection fails with. connect-node knows only Node's own socket
 * codes, so the Gateway client reports a call whose cause carries this code as Unavailable, as
 * gRPC does for a broken connection.
 */
export const TUNNEL_FAILURE = "ERR_SUPERTAG_TUNNEL";

function failure(message: string, code = TUNNEL_FAILURE): Error {
  return Object.assign(new Error(message), { code });
}

function headerHasToken(value: string | undefined, token: string): boolean {
  return (value ?? "").split(",").some((part) => part.trim().toLowerCase() === token);
}

/** What runs inside a tunnel: SuperTag's TLS, or gRPC itself. */
export type TunnelSubprotocol = "supertag.tls" | "supertag.plain";

/** How to attempt the upgrade. */
export interface Upgrade {
  /** The Gateway URL; `https:` runs the upgrade over the platform's TLS. */
  readonly url: URL;
  /** The roots the platform's TLS is checked against. */
  readonly ca: ReadonlyArray<string | Buffer>;
  /** Whether this client accepts `supertag.plain`. */
  readonly plain: boolean;
  /** The keepalive interval of the tunnel; tests shorten it. */
  readonly ping?: number;
  /** Aborting it destroys the connection. */
  readonly signal: AbortSignal;
}

/** A tunnel the server agreed to. */
export interface Tunnel {
  readonly socket: TunnelSocket;
  readonly subprotocol: TunnelSubprotocol;
}

/** Why an upgrade gave no tunnel and the client should dial native gRPC: not a refusal. */
class NoTunnel extends Error {}

function host(url: URL): string {
  return url.hostname.replace(/^\[|\]$/gu, "");
}

/** The port `url` names, or its scheme's default. */
export function portOf(url: URL): number {
  return Number(url.port || (url.protocol === "https:" ? 443 : 80));
}

/** Destroys `socket` when `signal` aborts. */
export function abortable<T extends Duplex>(socket: T, signal: AbortSignal): T {
  if (signal.aborted) socket.destroy();
  else signal.addEventListener("abort", () => socket.destroy(), { once: true });
  return socket;
}

/** A TCP connection, failing as the socket does. */
async function tcp(url: URL, signal: AbortSignal): Promise<Socket> {
  const socket = abortable(tcpConnect({ host: host(url), port: portOf(url) }), signal);
  socket.setNoDelay(true);
  try {
    await settled(socket, "connect");
  } catch (error) {
    socket.destroy();
    throw error;
  }
  return socket;
}

/** Waits for `event`, or rejects on the socket's error or close. */
function settled(socket: Duplex, event: string): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    const ready = () => {
      socket.off("error", reject);
      socket.off("close", closed);
      resolve();
    };
    const closed = () => {
      socket.off(event, ready);
      socket.off("error", reject);
      reject(failure("the connection closed"));
    };
    socket.once(event, ready);
    socket.once("error", reject);
    socket.once("close", closed);
  });
}

/**
 * The WebSocket upgrade: the tunnel the server picked, or `undefined` when the URL serves gRPC
 * itself. It fails when TCP does, or when the server picks a tunnel this client must not use.
 */
export async function upgrade(options: Upgrade): Promise<Tunnel | undefined> {
  const raw = await tcp(options.url, options.signal);
  let socket: Socket = raw;
  try {
    if (options.url.protocol === "https:") {
      const name = host(options.url);
      const secured = tlsConnect({
        socket: raw,
        host: name,
        servername: isIP(name) === 0 ? name : undefined,
        ALPNProtocols: ["http/1.1"],
        ca: options.ca as (string | Buffer)[],
        minVersion: "TLSv1.2",
        rejectUnauthorized: true,
      });
      socket = secured;
      await settled(secured, "secureConnect").catch(() => {
        throw new NoTunnel();
      });
    }
    return await handshake(socket, options);
  } catch (error) {
    socket.destroy();
    raw.destroy();
    if (error instanceof NoTunnel) return undefined;
    throw error;
  }
}

async function handshake(socket: Socket, options: Upgrade): Promise<Tunnel> {
  const url = options.url;
  const key = randomBytes(16).toString("base64");
  // No Origin header: SuperTag listeners refuse upgrades that carry one, so a web page cannot
  // open a tunnel.
  socket.write(
    `GET ${url.pathname || "/"} HTTP/1.1\r\nHost: ${url.host}\r\nUpgrade: websocket\r\n` +
      `Connection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n` +
      "Sec-WebSocket-Protocol: supertag.tls, supertag.plain\r\n\r\n",
  );
  const { head, rest } = await new Promise<{ head: string; rest: Buffer }>((resolve, reject) => {
    let read = Buffer.alloc(0);
    const done = (error?: Error) => {
      socket.off("data", data);
      socket.off("error", done);
      socket.off("close", closed);
      socket.pause();
      if (error) reject(error);
    };
    const closed = () => done(new NoTunnel());
    const data = (chunk: Buffer) => {
      read = Buffer.concat([read, chunk]);
      const end = read.indexOf("\r\n\r\n");
      if (end >= 0) {
        done();
        resolve({ head: read.subarray(0, end).toString("latin1"), rest: read.subarray(end + 4) });
      } else if (read.length > MAX_RESPONSE_HEAD) {
        done(new NoTunnel());
      }
    };
    socket.on("data", data);
    socket.once("error", () => done(new NoTunnel()));
    socket.once("close", closed);
  });
  const [status = "", ...lines] = head.split("\r\n");
  const headers = new Map<string, string>();
  for (const line of lines) {
    const colon = line.indexOf(":");
    if (colon <= 0) continue;
    const name = line.slice(0, colon).trim().toLowerCase();
    const value = line.slice(colon + 1).trim();
    headers.set(name, headers.has(name) ? `${headers.get(name)}, ${value}` : value);
  }
  const accept = createHash("sha1")
    .update(key + WEBSOCKET_GUID)
    .digest("base64");
  if (
    !/^HTTP\/1\.1 101(?: |$)/u.test(status) ||
    headers.get("upgrade")?.toLowerCase() !== "websocket" ||
    !headerHasToken(headers.get("connection"), "upgrade") ||
    headers.get("sec-websocket-accept") !== accept
  ) {
    throw new NoTunnel();
  }
  const picked = headers.get("sec-websocket-protocol");
  if (picked !== "supertag.tls" && picked !== "supertag.plain") {
    throw failure(
      picked === undefined
        ? "the server answered the tunnel upgrade without a SuperTag subprotocol"
        : "the server picked an unknown tunnel subprotocol",
    );
  }
  if (picked === "supertag.plain" && !options.plain) {
    throw failure(
      "the server picked supertag.plain, but this client has a certificate authority and requires SuperTag's TLS inside the tunnel",
    );
  }
  return { socket: new TunnelSocket(socket, rest, options.ping), subprotocol: picked };
}

/**
 * One WebSocket tunnel as a byte stream: binary messages in both directions, masked frames out,
 * at most {@link TUNNEL_MAX_MESSAGE} bytes each. It pings on an interval, which keeps proxies from
 * closing an idle tunnel, and fails when the peer has sent nothing, not even a pong, for three
 * intervals.
 */
export class TunnelSocket extends Duplex {
  readonly #ping: number;
  readonly #socket: Socket;
  #pending: Buffer = Buffer.alloc(0);
  #fragmented = false;
  #message = 0;
  #last = Date.now();
  #timer: NodeJS.Timeout | undefined;
  #closing = false;

  constructor(socket: Socket, rest: Buffer, ping = TUNNEL_PING_MS) {
    super({ allowHalfOpen: false });
    this.#socket = socket;
    this.#ping = ping;
    socket.on("data", (chunk: Buffer) => this.#receive(chunk));
    socket.on("error", (error) =>
      this.destroy(failure(`the WebSocket tunnel connection failed: ${error.message}`)),
    );
    socket.on("close", () => {
      if (!this.destroyed) this.destroy(failure("the WebSocket tunnel connection closed"));
    });
    this.#timer = setInterval(() => this.#keepalive(), this.#ping);
    this.#timer.unref();
    if (rest.length > 0) this.#receive(rest);
    socket.resume();
  }

  #keepalive() {
    const socket = this.#socket;
    if (this.destroyed) return;
    // A paused read side is this end's backpressure, not the peer's silence.
    if (!socket.isPaused() && Date.now() - this.#last >= 3 * this.#ping) {
      this.destroy(failure("the WebSocket tunnel peer stopped answering"));
      return;
    }
    this.#send(OP_PING, Buffer.alloc(0));
  }

  /** Reads every complete frame in the received bytes. */
  #receive(chunk: Buffer) {
    this.#pending = this.#pending.length === 0 ? chunk : Buffer.concat([this.#pending, chunk]);
    try {
      while (!this.destroyed) {
        const frame = this.#frame();
        if (frame === undefined) return;
        this.#handle(frame.fin, frame.opcode, frame.payload);
      }
    } catch (error) {
      this.destroy(error as Error);
    }
  }

  #frame(): { fin: boolean; opcode: number; payload: Buffer } | undefined {
    const buffer = this.#pending;
    if (buffer.length < 2) return undefined;
    const first = buffer[0] as number;
    const second = buffer[1] as number;
    if ((first & 0x70) !== 0 || (second & 0x80) !== 0) {
      throw failure("the WebSocket tunnel peer sent an invalid frame");
    }
    let length = second & 0x7f;
    let offset = 2;
    if (length === 126) {
      if (buffer.length < 4) return undefined;
      length = buffer.readUInt16BE(2);
      offset = 4;
    } else if (length === 127) {
      if (buffer.length < 10) return undefined;
      const extended = buffer.readBigUInt64BE(2);
      if (extended > BigInt(TUNNEL_MAX_MESSAGE)) {
        throw failure("the WebSocket tunnel message is too large");
      }
      length = Number(extended);
      offset = 10;
    }
    if (length > TUNNEL_MAX_MESSAGE) throw failure("the WebSocket tunnel message is too large");
    const fin = (first & 0x80) !== 0;
    const opcode = first & 0x0f;
    if (opcode >= OP_CLOSE && (!fin || length > 125)) {
      throw failure("the WebSocket tunnel peer sent an invalid control frame");
    }
    if (buffer.length < offset + length) return undefined;
    const payload = buffer.subarray(offset, offset + length);
    this.#pending = buffer.subarray(offset + length);
    return { fin, opcode, payload };
  }

  #handle(fin: boolean, opcode: number, payload: Buffer) {
    this.#last = Date.now();
    switch (opcode) {
      case OP_BINARY:
      case OP_CONTINUATION: {
        if ((opcode === OP_BINARY) === this.#fragmented) {
          throw failure("the WebSocket tunnel peer sent an invalid fragment");
        }
        if (opcode === OP_BINARY) this.#message = 0;
        this.#message += payload.length;
        if (this.#message > TUNNEL_MAX_MESSAGE) {
          throw failure("the WebSocket tunnel message is too large");
        }
        this.#fragmented = !fin;
        // Copy: the payload is a view of the receive buffer, which later chunks replace.
        if (payload.length > 0 && !this.push(Buffer.from(payload))) this.#socket.pause();
        return;
      }
      case OP_PING:
        this.#send(OP_PONG, payload);
        return;
      case OP_PONG:
        return;
      case OP_CLOSE: {
        // The Gateway never ends a tunnel this side still uses: its close is a failure, which
        // the calls on the tunnel report, not an end of stream HTTP/2 would take as clean.
        const unexpected = !this.#closing;
        this.#closing = true;
        this.#send(OP_CLOSE, payload.subarray(0, Math.min(payload.length, 2)));
        if (unexpected) throw failure("the Gateway closed the WebSocket tunnel");
        this.push(null);
        this.#socket.end();
        return;
      }
      case OP_TEXT:
        throw failure("the WebSocket tunnel carries only binary messages");
      default:
        throw failure("the WebSocket tunnel peer sent an unknown frame");
    }
  }

  /** Writes one final, masked frame. */
  #send(opcode: number, payload: Buffer, callback?: (error?: Error | null) => void) {
    const socket = this.#socket;
    if (socket.destroyed || !socket.writable) {
      callback?.(failure("the WebSocket tunnel is closed"));
      return;
    }
    const length = payload.length;
    const extended = length < 126 ? 0 : length <= 0xffff ? 2 : 8;
    const frame = Buffer.allocUnsafe(2 + extended + 4 + length);
    frame[0] = 0x80 | opcode;
    if (extended === 0) frame[1] = 0x80 | length;
    else if (extended === 2) {
      frame[1] = 0x80 | 126;
      frame.writeUInt16BE(length, 2);
    } else {
      frame[1] = 0x80 | 127;
      frame.writeBigUInt64BE(BigInt(length), 2);
    }
    const start = 2 + extended + 4;
    const mask = randomBytes(4);
    mask.copy(frame, 2 + extended);
    for (let i = 0; i < length; i++) {
      frame[start + i] = (payload[i] as number) ^ (mask[i & 3] as number);
    }
    socket.write(frame, callback);
  }

  override _write(
    chunk: Buffer,
    _encoding: BufferEncoding,
    callback: (error?: Error | null) => void,
  ) {
    {
      for (let offset = 0; offset < chunk.length; offset += TUNNEL_MAX_MESSAGE) {
        const end = Math.min(chunk.length, offset + TUNNEL_MAX_MESSAGE);
        this.#send(
          OP_BINARY,
          chunk.subarray(offset, end),
          end === chunk.length ? callback : undefined,
        );
      }
      if (chunk.length === 0) callback();
    }
  }

  override _read() {
    this.#socket.resume();
  }

  override _final(callback: (error?: Error | null) => void) {
    if (!this.#closing) {
      this.#closing = true;
      this.#send(OP_CLOSE, Buffer.from([0x03, 0xe8]));
    }
    this.#socket.end();
    callback();
  }

  override _destroy(error: Error | null, callback: (error?: Error | null) => void) {
    clearInterval(this.#timer);
    const socket = this.#socket;
    if (!socket.destroyed) {
      if (!this.#closing) {
        this.#closing = true;
        this.#send(OP_CLOSE, Buffer.from([0x03, 0xe8]));
      }
      socket.destroy();
    }
    callback(error);
  }

  /** Lets the process exit while only this tunnel is open, as a TCP socket would. */
  unref(): this {
    this.#socket.unref();
    return this;
  }

  ref(): this {
    this.#socket.ref();
    return this;
  }
}

/**
 * A connection whose stream is still being opened, as `createConnection` must return one at once:
 * writes wait for it, and it emits `ready` once the stream is. Every failure of the stream carries
 * {@link TUNNEL_FAILURE}.
 */
export class PendingSocket extends Duplex {
  #inner: Duplex | undefined;
  readonly #opened: Promise<Duplex>;
  #unref = false;

  readonly #abort = new AbortController();

  constructor(open: (signal: AbortSignal) => Promise<Duplex>) {
    super({ allowHalfOpen: false });
    this.#opened = open(this.#abort.signal).catch((error: unknown) => {
      // No cause is attached: connect-node reads codes along the cause chain, and would report
      // a reset socket's ECONNRESET as Aborted.
      const message = error instanceof Error ? error.message : String(error);
      throw failure(`could not connect: ${message}`);
    });
    this.#opened.then(
      (inner) => {
        if (this.destroyed) {
          inner.destroy();
          return;
        }
        this.#inner = inner;
        if (this.#unref) (inner as { unref?: () => void }).unref?.();
        inner.on("data", (chunk: Buffer) => {
          if (!this.push(chunk)) inner.pause();
        });
        inner.on("end", () => this.push(null));
        inner.on("error", (error: Error) =>
          this.destroy(
            (error as { code?: unknown }).code === TUNNEL_FAILURE
              ? error
              : failure(`the connection failed: ${error.message}`),
          ),
        );
        inner.on("close", () => {
          if (!this.destroyed) this.destroy(failure("the connection closed"));
        });
        this.emit("ready");
      },
      (error: Error) => this.destroy(error),
    );
  }

  override _write(
    chunk: Buffer,
    encoding: BufferEncoding,
    callback: (error?: Error | null) => void,
  ) {
    const inner = this.#inner;
    if (inner !== undefined) inner.write(chunk, encoding, callback);
    else this.#opened.then((opened) => opened.write(chunk, encoding, callback), callback);
  }

  override _read() {
    this.#inner?.resume();
  }

  override _final(callback: (error?: Error | null) => void) {
    this.#inner?.end();
    callback();
  }

  override _destroy(error: Error | null, callback: (error?: Error | null) => void) {
    this.#abort.abort();
    this.#inner?.destroy();
    callback(error);
  }

  /** Lets the process exit while only this connection is open, as a TCP socket would. */
  unref(): this {
    this.#unref = true;
    (this.#inner as { unref?: () => void } | undefined)?.unref?.();
    return this;
  }

  ref(): this {
    this.#unref = false;
    (this.#inner as { ref?: () => void } | undefined)?.ref?.();
    return this;
  }
}
