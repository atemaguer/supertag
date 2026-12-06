import { createServer, type Server, type Socket } from "node:net";
import { afterEach, expect, it } from "vitest";
import { codeOf, rpcError, statusOf } from "./errors";
import { Code, ConnectError, createGatewayClient } from "./sdk";

const servers: Server[] = [];
afterEach(async () => {
  await Promise.all(
    servers.splice(0).map((server) => new Promise<void>((done) => server.close(() => done()))),
  );
});

/** A listener on a free loopback port that `accept` handles; resolves to its port. */
async function listen(accept: (socket: Socket) => void): Promise<number> {
  const server = createServer(accept);
  servers.push(server);
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return (server.address() as { port: number }).port;
}

/** How negotiating with `url` fails. */
async function negotiationFailure(url: string): Promise<unknown> {
  const client = createGatewayClient({ url, token: "test-token", buildVersion: "test" });
  try {
    await client.negotiate();
  } catch (error) {
    return error;
  } finally {
    client.close();
  }
  throw new Error("negotiated with a Gateway that is not there");
}

it("reports other codes as they are, and only InvalidArgument reasons verbatim", () => {
  expect(codeOf(new ConnectError("cancelled", Code.Aborted))).toBe(Code.Aborted);
  expect(rpcError(new ConnectError("cancelled", Code.Aborted))).toBe("The Gateway request failed.");
  expect(statusOf(new ConnectError("bad", Code.InvalidArgument))).toEqual({
    code: Code.InvalidArgument,
    message: "bad",
  });
});

it("reports a Gateway that resets the connection as Unavailable, as one that refuses it", async () => {
  const resetting = await listen((socket) => socket.resetAndDestroy());
  const resetFailure = await negotiationFailure(`http://127.0.0.1:${resetting}`);
  expect(codeOf(resetFailure)).toBe(Code.Unavailable);
  expect(rpcError(resetFailure)).toBe("The Gateway is unavailable. Try again once it is running.");

  const closed = await listen(() => {});
  const refusing = servers.pop() as Server;
  await new Promise<void>((done) => refusing.close(() => done()));
  const refused = await negotiationFailure(`http://127.0.0.1:${closed}`);
  expect(codeOf(refused)).toBe(Code.Unavailable);
});
