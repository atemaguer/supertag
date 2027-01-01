// A trusted, single-writer file Volume. The harness gets neither a mount nor a path on disk.
import { createHash, randomUUID } from "node:crypto";
import {
  closeSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { RuntimeError } from "supertag-ai/runtime-server";

const deny = () => {
  throw new RuntimeError(403, "Private Volume unavailable.");
};
const sha = (s) => createHash("sha256").update(s).digest("hex");
const privateDir = (dir) => {
  const st = lstatSync(dir);
  if (
    !st.isDirectory() ||
    st.mode & 0o077 ||
    st.uid !== process.getuid() ||
    realpathSync(dir) !== dir
  )
    deny();
};
const sync = (path) => {
  const fd = openSync(path, "r");
  try {
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
};
function fileAt(root, owner, path, create) {
  if (!/^[0-9a-f]{64}$/.test(owner) || !/^\/memory\/(?:[\w-]{1,64}\/)*[\w-]{1,64}\.md$/.test(path))
    deny();
  // Include a case-sensitive digest before the readable layout on case-folding filesystems.
  const parts = [sha(path), ...path.slice(8).split("/")];
  const file = parts.pop();
  let dir = root;
  privateDir(dir);
  for (const segment of [owner, ...parts]) {
    const parent = dir;
    dir = join(parent, segment);
    if (create) {
      try {
        mkdirSync(dir, { mode: 0o700 });
        sync(parent);
      } catch (e) {
        if (e.code !== "EEXIST") throw e;
      }
    }
    privateDir(dir);
  }
  return join(dir, file);
}
function validNote(text) {
  return (
    typeof text === "string" &&
    text.length <= 2000 &&
    text.trim().length > 0 &&
    text.isWellFormed() &&
    !/(?![\n\t])(?:\p{Cc}|\p{Bidi_Control})/u.test(text)
  );
}
function current(root, owner, path) {
  try {
    const file = fileAt(root, owner, path, false);
    const st = lstatSync(file);
    if (
      !st.isFile() ||
      st.nlink !== 1 ||
      st.size > 12000 ||
      st.mode & 0o077 ||
      st.uid !== process.getuid()
    )
      deny();
    const data = readFileSync(file, "utf8");
    const match = /^<!-- supertag-memory ([1-9]\d*) (deleted|active) ([\w-]+) -->\n/.exec(data);
    if (!match || !Number.isSafeInteger(+match[1])) deny();
    const deleted = match[2] === "deleted",
      text = data.slice(match[0].length);
    if (deleted ? text.length : !validNote(text)) deny();
    return {
      path,
      revision: +match[1],
      deleted,
      value: deleted ? null : text,
      lastWriterRunId: match[3] === "-" ? null : match[3],
    };
  } catch (e) {
    if (e.code !== "ENOENT") throw e;
    return { path, revision: 0, deleted: false, value: null, lastWriterRunId: null };
  }
}

// The operator resolves a registered Volume, never a directory supplied by an app.
// Use one adapter process per local Volume. All read/compare/rename sections are synchronous.
export async function volumeMemory(client, { volumeId, root, revision }, grants) {
  const volume = await client.volumes.get({ volumeId });
  if (
    volume.volumeId !== volumeId ||
    volume.revision !== BigInt(revision) ||
    volume.source !== pathToFileURL(root).href
  )
    deny();
  privateDir(root);
  const inode = lstatSync(root);
  const check = () => {
    privateDir(root);
    const st = lstatSync(root);
    if (st.ino !== inode.ino || st.dev !== inode.dev) deny();
  };
  function change(owner, path, expected, value, writer = "-") {
    check();
    if (current(root, owner, path).revision !== expected) return;
    if (
      !Number.isSafeInteger(expected + 1) ||
      !/^[\w-]{1,128}$/.test(writer) ||
      (value !== null && !validNote(value))
    )
      deny();
    const file = fileAt(root, owner, path, true),
      tmp = file + "." + randomUUID();
    try {
      const header =
        "<!-- supertag-memory " +
        (expected + 1) +
        " " +
        (value === null ? "deleted" : "active") +
        " " +
        writer +
        " -->\n";
      writeFileSync(tmp, header + (value ?? ""), { flag: "wx", mode: 0o600 });
      sync(tmp);
      renameSync(tmp, file);
      sync(dirname(file));
    } finally {
      rmSync(tmp, { force: true });
    }
    return current(root, owner, path);
  }
  return scopedMarkdown(client, grants, {
    change,
    snapshot(owner, keys) {
      check();
      return keys.map((path) => current(root, owner, path));
    },
  });
}

// Whitelist the public record. Backend metadata and secrets stay in the adapter.
function entry(row, path) {
  if (!row || row.path !== path) deny();
  const { revision, deleted, value, lastWriterRunId } = row;
  if (
    !Number.isSafeInteger(revision) ||
    revision < 0 ||
    (lastWriterRunId !== null &&
      (typeof lastWriterRunId !== "string" || !/^[\w-]{1,128}$/.test(lastWriterRunId))) ||
    (revision === 0
      ? deleted !== false || value !== null || lastWriterRunId !== null
      : deleted !== (value === null) || (value !== null && !validNote(value)))
  )
    deny();
  return { path, revision, deleted, value, lastWriterRunId };
}

// Keep the Run and grant checks identical for local and remote Volumes. An
// asynchronous backend checks canCommit again just before its conditional put.
export function scopedMarkdown(client, grants, store, active = () => true) {
  if (typeof store?.snapshot !== "function" || typeof store?.change !== "function") deny();
  const handles = new Map();
  async function change(owner, path, revision, value, writer, canCommit = active) {
    if (!canCommit() || (value !== null && !validNote(value))) deny();
    const row = await store.change(owner, path, revision, value, writer, canCommit);
    if (row === undefined) return;
    if (
      !canCommit() ||
      row?.path !== path ||
      row.revision !== revision + 1 ||
      row.deleted !== (value === null) ||
      row.value !== value ||
      row.lastWriterRunId !== (writer ?? null)
    )
      deny();
    return entry(row, path);
  }
  return {
    bind(grant) {
      const paths = grant.memoryPaths;
      if (
        !grants.includes(grant) ||
        grant.deployment ||
        !grant.tag ||
        !grant.projectTag ||
        grants.some(
          (g) =>
            g.projectTag === grant.tag ||
            (g !== grant &&
              ((g.tag ?? g.personalTag) === grant.tag ||
                g.id === grant.id ||
                g.digest === grant.digest)),
        ) ||
        !Array.isArray(paths) ||
        !paths.length ||
        paths.some(
          (path) =>
            typeof path !== "string" ||
            !/^\/memory\/(?:[\w-]{1,64}\/)*(?:[\w-]{1,64}|\{[a-zA-Z]\w*\})\.md$/.test(path),
        )
      )
        deny();
      return {
        memory: {
          paths: paths.slice(),
          change,
          async snapshot(owner, keys) {
            if (!active()) deny();
            const rows = await store.snapshot(owner, keys);
            if (!active() || !Array.isArray(rows) || rows.length !== keys.length) deny();
            return keys.map((key, i) => entry(rows[i], key));
          },
          allowWrites(run, owner, refs) {
            const now = Date.now();
            for (const [id, h] of handles) if (h.expires <= now) handles.delete(id);
            if (run.tagId !== grant.tag || !run.runId || handles.has(run.runId)) return;
            handles.set(run.runId, {
              expires: now + 300000,
              grant,
              owner,
              session: run.sessionId,
              refs,
            });
          },
        },
      };
    },
    retire(runId) {
      handles.delete(runId);
    },
    // The Worklet injects the real Run ID. Never trust one in the tool arguments.
    async write(grant, runId, args, stillActive = active) {
      const handle = handles.get(runId);
      if (
        !handle ||
        handle.expires <= Date.now() ||
        grant !== handle.grant ||
        !args ||
        Object.keys(args).sort().join() !== "path,value" ||
        typeof args.value !== "string"
      )
        deny();
      const ref = handle.refs.find((r) => r.path === args.path);
      if (!ref) deny();
      const run = await client.operator.getRun({ runId });
      if (
        !stillActive() ||
        handle.expires <= Date.now() ||
        run?.runId !== runId ||
        run.state !== 2 ||
        run.tagId !== grant.tag ||
        run.sessionId !== handle.session ||
        handles.get(runId) !== handle
      )
        deny();
      const row = await change(
        handle.owner,
        ref.path,
        ref.revision,
        args.value,
        runId,
        () =>
          active() && stillActive() && handles.get(runId) === handle && handle.expires > Date.now(),
      );
      if (!row) throw new RuntimeError(409, "Memory changed.");
      return { path: row.path, revision: row.revision, sha256: sha(row.value), saved: true };
    },
  };
}
