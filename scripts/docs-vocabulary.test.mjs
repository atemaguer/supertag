import assert from "node:assert/strict";
import { dirname, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { checkDocumentationVocabulary, checkVocabulary } from "./docs-vocabulary.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
test("user documentation follows the controlled vocabulary", () => {
  assert.deepEqual(checkDocumentationVocabulary(root), []);
});
test("rejects bare terms in prose, headings, and link labels", () => {
  assert.equal(
    checkVocabulary(
      "example.md",
      "# Task Attempts\nA **Surface**, a Project's Task, and [Run Attempt](run.md).\n",
    ).length,
    3,
  );
});
test("rejects /goal, even in code and examples", () => {
  assert.equal(
    checkVocabulary(
      "example.md",
      "Send `/goal Ship it`.\n```sh\n/goal Ship it\n```\nproject/goal\n",
    ).length,
    2,
  );
});
test("preserves resource names, wrapped terms, and code identifiers", () => {
  assert.deepEqual(
    checkVocabulary(
      "example.md",
      "Run and Attempt; **Attempt**; Surface\nAccounts. `Surface` `Task`\n```ts\ntype Task = Surface;\n```\n[Attempt](#Task)",
    ),
    [],
  );
});
