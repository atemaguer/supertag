// Private Runtime adapter state, independent of the harness's native notes.
import { closeSync, openSync, statSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { RuntimeError } from "supertag-ai/runtime-server";

export function localMemory(file) {
  // The deployment supplies a private directory, never a path from a request.
  closeSync(openSync(file, "a", 0o600));
  if (statSync(file).mode & 0o077) throw Error("Memory database must be private");
  const db = new DatabaseSync(file);
  db.exec(`PRAGMA secure_delete=ON;
    PRAGMA busy_timeout=3000;
    CREATE TABLE IF NOT EXISTS private_memory(
      owner TEXT NOT NULL, path TEXT NOT NULL, revision INTEGER NOT NULL,
      value TEXT, PRIMARY KEY(owner,path)
    ) STRICT;`);
  const read = db.prepare("SELECT revision,value FROM private_memory WHERE owner=? AND path=?");
  const insert = db.prepare(
    "INSERT INTO private_memory VALUES(?,?,1,?) ON CONFLICT DO NOTHING RETURNING revision",
  );
  const update = db.prepare(
    "UPDATE private_memory SET revision=revision+1, value=? WHERE owner=? AND path=? AND revision=? RETURNING revision",
  );
  function snapshot(owner, paths) {
    db.exec("BEGIN");
    try {
      const entries = paths.map((path) => {
        const row = read.get(owner, path);
        return {
          path,
          revision: row?.revision ?? 0,
          value: row?.value ?? null,
          deleted: row?.value === null,
        };
      });
      db.exec("COMMIT");
      return entries;
    } catch (error) {
      db.exec("ROLLBACK");
      throw error;
    }
  }
  function change(owner, path, expected, value) {
    const row =
      expected === 0 ? insert.get(owner, path, value) : update.get(value, owner, path, expected);
    if (row) return { path, revision: row.revision, value, deleted: value === null };
  }
  return {
    close: () => db.close(),
    bind(grant, grants) {
      const tag = grant.tag ?? grant.personalTag;
      const paths = grant.memoryPaths;
      if (!paths) return {};
      // Reject ambiguous private ownership, including live config changes.
      if (
        grant.deployment ||
        !tag ||
        !grant.projectTag ||
        !Array.isArray(paths) ||
        !paths.length ||
        paths.some(
          (p) =>
            typeof p !== "string" ||
            !/^\/memory(?:\/(?:[a-zA-Z0-9_-]{1,64}|\{[a-zA-Z][a-zA-Z0-9_]*\}))+$/u.test(p),
        ) ||
        !grants.includes(grant) ||
        grants.some(
          (other) =>
            other.projectTag === tag ||
            (other !== grant &&
              ((other.tag ?? other.personalTag) === tag ||
                other.id === grant.id ||
                other.digest === grant.digest)),
        )
      )
        throw new RuntimeError(403, "Private memory requires an exclusive grant.");
      return { memory: { paths: paths.slice(), snapshot, change } };
    },
  };
}
