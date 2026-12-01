import { Code, ConnectError } from "@connectrpc/connect";
import { expect, it } from "vitest";
import { ProcessInventoryUnavailableError } from "./src/process-inventory.js";
import { ExecutionCleanupError } from "./src/process-supervision.js";
import { failureCause } from "./src/rust-harness/failure-cause.js";

const secret = "sk-ant-secret-0123456789";

it("names each error in the chain and quotes only SuperTag's own messages", () => {
  const read = Object.assign(new Error(`EIO: i/o error, read ${secret}`), {
    code: "EIO",
    syscall: "read",
  });
  const inventory = new ProcessInventoryUnavailableError(
    "Process inventory could not read /proc/4242",
    { cause: read },
  );
  const cleanup = new ExecutionCleanupError("Claude process cleanup is unconfirmed", {
    cause: inventory,
  });
  expect(failureCause(cleanup)).toBe(
    "ExecutionCleanupError: Claude process cleanup is unconfirmed <- " +
      "ProcessInventoryUnavailableError: Process inventory could not read /proc/4242 <- " +
      "Error [EIO] (read)",
  );
});

it("never quotes an SDK's or a transport's message, a code that is not one, or a thrown value", () => {
  class ProviderError extends Error {
    override readonly name = "ProviderError";
  }
  const provider = Object.assign(new ProviderError(`401 for key ${secret}`), {
    code: `bad key ${secret}`,
    syscall: secret,
  });
  expect(failureCause(provider)).toBe("ProviderError");
  const call = new ConnectError(`upstream said ${secret}`, Code.DeadlineExceeded);
  expect(failureCause(call)).toBe("ConnectError [DeadlineExceeded]");
  const named = Object.assign(new Error("x"), { name: `Named ${secret}` });
  expect(failureCause(named)).toBe("Error");
  expect(failureCause(secret)).toBe("a thrown string");
  expect(failureCause(undefined)).toBe("nothing thrown");
  expect(failureCause(new Error("outer", { cause: secret }))).toBe("Error <- a thrown string");
  for (const value of [provider, call, named, secret, new Error("outer", { cause: secret })])
    expect(failureCause(value)).not.toContain(secret);
});

it("quotes a class the adapter says is its own, and stops at a cycle or six links", () => {
  class TreeError extends Error {
    override readonly name = "TreeError";
  }
  const tree = new TreeError("descendant termination is unconfirmed\nsecond line");
  expect(failureCause(tree)).toBe("TreeError");
  expect(failureCause(tree, [TreeError])).toBe(
    "TreeError: descendant termination is unconfirmed second line",
  );
  const loop = new Error("a");
  loop.cause = loop;
  expect(failureCause(loop)).toBe("Error");
  let deep: Error = new Error("0");
  for (let i = 1; i < 10; i++) deep = new Error(String(i), { cause: deep });
  expect(failureCause(deep).split(" <- ")).toHaveLength(6);
});
