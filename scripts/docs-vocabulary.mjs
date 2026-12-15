import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// Parallel Projects own these pages. Remove exclusions when their vocabulary fixes land.
export const deferredVocabularyPages = new Set([
  "docs/guides/workers.md",
  "docs/guides/deploy-modal.md",
  "docs/guides/project-overview.md",
  "docs/reference/artifacts.md",
  "docs/reference/supertag-yaml.md",
]);

export function vocabularyFiles(root) {
  return execFileSync("git", ["ls-files", "-z"], { cwd: root, encoding: "utf8" })
    .split("\0")
    .filter(
      (name) =>
        (name === "README.md" ||
          name === "SECURITY.md" ||
          /^(docs|skills)\/.*\.md$/u.test(name) ||
          /^(harnesses|sdks)\/.*\/README\.md$/u.test(name)) &&
        !/(architecture|product-brief)[^/]*\.md$/u.test(name) &&
        !deferredVocabularyPages.has(name),
    );
}

// Preserve newlines for diagnostics. Code identifiers, examples, and link destinations
// keep their exact spelling; link labels and emphasized prose remain checked.
export function vocabularyProse(text) {
  const blank = (value) => value.replace(/[^\n]/gu, " ");
  return text
    .replace(/^\s*(`{3,}|~{3,})[^\n]*\n[\s\S]*?^\s*\1\s*$/gmu, blank)
    .replace(/(`+)[^`]*?\1/gu, blank)
    .replace(/\]\([^)]*\)/gu, blank)
    .replace(/<[^>]*>/gu, blank)
    .replace(/[*_]/gu, "");
}

export function checkVocabulary(name, text) {
  const prose = vocabularyProse(text);
  const problems = [];
  // A Task is an item of a Project's list; a Run's retry is an Attempt, never a Task Attempt.
  for (const match of prose.matchAll(/\b(?:Run|Task)\s+Attempts?\b|\bSurfaces?\b/gu)) {
    const before = prose.slice(0, match.index);
    const after = prose.slice(match.index + match[0].length);
    if (match[0].startsWith("Surface") && /^\s+Accounts?\b/u.test(after)) continue;
    const replacement = match[0].endsWith("s")
      ? match[0].includes("Attempt")
        ? "Attempts"
        : "collaboration surfaces"
      : match[0].includes("Attempt")
        ? "Attempt"
        : "collaboration surface";
    problems.push(
      `${name}:${before.split("\n").length}: use ${replacement}, not ${match[0].replace(/\s+/gu, " ")}`,
    );
  }
  // `/project <outcome>` creates a Project; `/goal` is gone, even in code and examples.
  for (const match of text.matchAll(/(?<![\w./-])\/goal\b/gu)) {
    problems.push(
      `${name}:${text.slice(0, match.index).split("\n").length}: use /project, not /goal`,
    );
  }
  return problems;
}

export function checkDocumentationVocabulary(root) {
  return vocabularyFiles(root).flatMap((name) =>
    checkVocabulary(name, readFileSync(join(root, name), "utf8")),
  );
}
