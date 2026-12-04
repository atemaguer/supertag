import { describe, expect, it } from "vitest";
import {
  CONTAINER_KEYS,
  CONTROL_PLANE_COMMAND,
  containerCommand,
  containerEnvironment,
  forwardable,
  PAIR_COMMAND,
} from "../deploy/cloudflare/src/routing.ts";

/** The Worker in front of the SuperTag container: it forwards only tunnels and the health check. */
describe("Cloudflare tunnel Worker", () => {
  it("forwards a WebSocket upgrade unchanged, Origin included, on any path", () => {
    const request = new Request("https://supertag.example.workers.dev/any/path", {
      headers: {
        Upgrade: "websocket",
        Connection: "Upgrade",
        "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
        "Sec-WebSocket-Version": "13",
        Origin: "https://evil.example",
      },
    });
    const forwarded = forwardable(request);
    expect(forwarded).toBeInstanceOf(Request);
    const out = forwarded as Request;
    expect(out.url).toBe(request.url);
    // The container refuses browsers; the Worker makes no authentication decision.
    expect(out.headers.get("Origin")).toBe("https://evil.example");
    expect(out.headers.get("Sec-WebSocket-Key")).toBe("dGhlIHNhbXBsZSBub25jZQ==");
  });

  it("forwards the Gateway's /gateway tunnel to the container's one listener", () => {
    const request = new Request("https://supertag.example.workers.dev/gateway", {
      headers: { Upgrade: "websocket", Connection: "Upgrade", "cf-container-target-port": "3437" },
    });
    const forwarded = forwardable(request);
    expect(forwarded).toBeInstanceOf(Request);
    const out = forwarded as Request;
    // The path survives, so the Control Plane splices it to the Gateway inside the container.
    expect(new URL(out.url).pathname).toBe("/gateway");
    expect(out.headers.has("cf-container-target-port")).toBe(false);
  });

  it("removes a client's container port selection", () => {
    const forwarded = forwardable(
      new Request("https://supertag.example.workers.dev/", {
        headers: { Upgrade: "websocket", "cf-container-target-port": "3434" },
      }),
    ) as Request;
    expect(forwarded.headers.has("cf-container-target-port")).toBe(false);
  });

  it("forwards the plain health check and refuses everything else", async () => {
    expect(forwardable(new Request("https://supertag.example.workers.dev/healthz"))).toBeInstanceOf(
      Request,
    );
    for (const request of [
      new Request("https://supertag.example.workers.dev/"),
      new Request("https://supertag.example.workers.dev/healthz", { method: "POST", body: "" }),
      new Request("https://supertag.example.workers.dev/supertag.runtime.v2.Operator/ListHosts", {
        method: "POST",
        headers: { "Content-Type": "application/grpc" },
        body: "",
      }),
    ]) {
      const response = forwardable(request);
      expect(response).toBeInstanceOf(Response);
      expect((response as Response).status).toBe(426);
    }
  });

  it("passes only deployment, TLS PEM, and outbound connector settings into the container", () => {
    const environment = containerEnvironment({
      SUPERTAG_DATABASE_URL: "postgresql://user:secret@db.example.com/supertag",
      SUPERTAG_TLS_CERT_PEM: "-----BEGIN CERTIFICATE-----",
      SUPERTAG_LARK_APP_ID: "cli_app",
      SUPERTAG_NOTIFY_SECRET_OPS: "hook-secret",
      SUPERTAG_LARK_: "no name",
      SUPERTAG_SLACK_APP_TOKEN: "xapp-socket-mode",
      SUPERTAG_LINEAR_WEBHOOK_SECRET: "no Linear ingress here",
      SUPERTAG_GATEWAY_CREDENTIALS: "parts:2",
      SUPERTAG_GATEWAY_CREDENTIALS_1: "c3VyZmFjZQ",
      SUPERTAG_GATEWAY_CREDENTIALS_2: "c2VjcmV0cw",
      SUPERTAG_GATEWAY_CREDENTIALS_9: "beyond the eight parts",
      SUPERTAG_GATEWAY_CREDENTIALS_EXTRA: "not a part",
      SUPERTAG_CONTROL_PLANE_CREDENTIALS: "d29ya3NwYWNl",
      SUPERTAG_GATEWAY: "on",
      SUPERTAG_GATEWAY_FLAGS: "--lark-state-directory /x",
      SUPERTAG: { binding: true },
      CLOUDFLARE_API_TOKEN: "not-for-the-container",
      VAULT_TOKEN: "",
    });
    expect(environment).toEqual({
      SUPERTAG_DATABASE_URL: "postgresql://user:secret@db.example.com/supertag",
      SUPERTAG_TLS_CERT_PEM: "-----BEGIN CERTIFICATE-----",
      SUPERTAG_LARK_APP_ID: "cli_app",
      SUPERTAG_SLACK_APP_TOKEN: "xapp-socket-mode",
      SUPERTAG_NOTIFY_SECRET_OPS: "hook-secret",
      SUPERTAG_GATEWAY_CREDENTIALS: "parts:2",
      SUPERTAG_GATEWAY_CREDENTIALS_1: "c3VyZmFjZQ",
      SUPERTAG_GATEWAY_CREDENTIALS_2: "c2VjcmV0cw",
      SUPERTAG_CONTROL_PLANE_CREDENTIALS: "d29ya3NwYWNl",
    });
    expect(CONTAINER_KEYS).not.toContain("SUPERTAG_TLS_CERT_FILE");
  });

  it("runs the Control Plane alone unless SUPERTAG_GATEWAY is on, then the Gateway's flags", () => {
    expect(containerCommand({})).toEqual(CONTROL_PLANE_COMMAND);
    expect(containerCommand({ SUPERTAG_GATEWAY: "off", SUPERTAG_GATEWAY_FLAGS: " " })).toEqual(
      CONTROL_PLANE_COMMAND,
    );
    expect(
      containerCommand({
        SUPERTAG_GATEWAY: "on",
        SUPERTAG_GATEWAY_FLAGS:
          " --lark-state-directory /var/lib/supertag/lark\n--notify webhook:https://h.example/x#ops ",
      }),
    ).toEqual([
      ...PAIR_COMMAND,
      "--lark-state-directory",
      "/var/lib/supertag/lark",
      "--notify",
      "webhook:https://h.example/x#ops",
    ]);
    // A Gateway with no connector serves clients at /gateway.
    expect(containerCommand({ SUPERTAG_GATEWAY: "on" })).toEqual(PAIR_COMMAND);
    expect(() =>
      containerCommand({ SUPERTAG_GATEWAY: "off", SUPERTAG_GATEWAY_FLAGS: "--notify desktop" }),
    ).toThrow(/needs SUPERTAG_GATEWAY/u);
    expect(() => containerCommand({ SUPERTAG_GATEWAY: "yes" })).toThrow(/on or off/u);
    expect(CONTROL_PLANE_COMMAND).toContain("--websocket-listen");
    expect(CONTROL_PLANE_COMMAND[CONTROL_PLANE_COMMAND.indexOf("--listen") + 1]).toBe(
      "127.0.0.1:3434",
    );
  });
});
