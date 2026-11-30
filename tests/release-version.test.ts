import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

const root = fileURLToPath(new URL("../", import.meta.url));
const read = (path: string) => readFileSync(`${root}/${path}`, "utf8");
// core/Cargo.toml's workspace version is the single source of truth for the release version.
const workspaceVersion = /^\[workspace\.package\]\n(?:[^[\n].*\n)*?version = "([^"]+)"/m.exec(
  read("core/Cargo.toml"),
)?.[1];
const newestVersion = /^## \[(\d+\.\d+\.\d+[^\]]*)\]/m.exec(read("CHANGELOG.md"))?.[1];

test("the newest changelog version is the Rust workspace version", () => {
  expect(workspaceVersion).toBeDefined();
  expect(newestVersion).toBe(workspaceVersion);
});

test("the newest release is the first heading below Unreleased", () => {
  expect(newestVersion).toBeDefined();
  expect(read("CHANGELOG.md")).toMatch(
    new RegExp(
      `^## \\[Unreleased\\]\\n(?:(?!## \\[)[\\s\\S])*## \\[${newestVersion?.replace(/\./g, "\\.")}\\]( - \\d{4}-\\d{2}-\\d{2})?\\n`,
      "m",
    ),
  );
});
