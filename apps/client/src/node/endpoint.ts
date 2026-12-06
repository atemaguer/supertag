/**
 * Which Gateway URLs the app dials, and the form each is saved under: an `https://` URL, or an
 * `http://` URL on a loopback IP address, either with an optional path. The SDK client asks the
 * URL for a WebSocket tunnel first and dials native gRPC on its origin otherwise. The saved form
 * is the one the CLI's `gateway_origin` saves, so both read the same store.
 */
import { isIP } from "node:net";

const MAX_ORIGIN_BYTES = 2048;
const INVALID = "The Gateway URL must not contain credentials, a query, or a fragment.";

function loopbackHost(hostname: string): boolean {
  const host = hostname.replace(/^\[|\]$/gu, "");
  if (isIP(host) === 4) return host.split(".")[0] === "127";
  if (isIP(host) === 6) return host === "::1" || /^(0{1,4}:){7}0{0,3}1$/u.test(host);
  return false;
}

/** Whether the path of `value` has a `.` or `..` segment, which the URL parser would resolve. */
function dotSegment(value: string): boolean {
  const rest = value.split("://")[1] ?? "";
  const start = rest.indexOf("/");
  if (start < 0) return false;
  return rest
    .slice(start)
    .split("/")
    .some((segment) => /^(?:\.|%2e){1,2}$/iu.test(segment));
}

/** A checked Gateway URL: what the client dials. */
export interface Target {
  readonly url: string;
}

/** Checks a Gateway URL the way the app dials it, or throws the window's message. */
export function endpoint(value: string): Target {
  if (value.includes("#") || value.includes("\\")) throw INVALID;
  const gateway = value.trim();
  let url: URL;
  try {
    url = new URL(gateway);
  } catch {
    throw "Enter a valid Gateway URL.";
  }
  if (url.username !== "" || url.password !== "" || gateway.includes("?")) throw INVALID;
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    if (url.host === "") throw "Enter a Gateway host.";
    throw "The Gateway URL must use HTTPS.";
  }
  if (url.hostname === "") throw "Enter a Gateway host.";
  if (url.port === "0") throw "Enter a valid Gateway port.";
  if (dotSegment(gateway)) throw "The Gateway URL path must not contain . or .. segments.";
  if (url.protocol === "http:" && !loopbackHost(url.hostname)) {
    throw "HTTP requires a loopback IP address. Use HTTPS for a remote Gateway.";
  }
  return { url: gateway };
}

/**
 * The form a Gateway is saved under: lowercase scheme and host, no default port, and the URL's
 * path when it has one. Saved origins always contain `://`, so they never collide with the local
 * Gateway's `local`.
 */
export function gatewayOrigin(address: string): string {
  if (Buffer.byteLength(address) > MAX_ORIGIN_BYTES) {
    throw "Enter a Gateway URL of up to 2048 characters.";
  }
  const url = new URL(endpoint(address).url);
  const path = url.pathname === "/" ? "" : url.pathname;
  const origin = `${url.protocol}//${url.host}${path}`;
  endpoint(origin);
  return origin;
}
