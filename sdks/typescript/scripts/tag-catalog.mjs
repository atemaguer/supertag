import { randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";

// Only use a dedicated, operator-owned catalog and PermissionSet per private Tag.
export function reconcileCatalog(file, relay, mounts, base, apply) {
  const dir = dirname(file);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const servers = [...base.servers],
    permissions = [...base.permissions];
  const write = (path, data) => {
    const temp = path + "." + randomUUID();
    writeFileSync(temp, data, { flag: "wx", mode: 0o600 });
    renameSync(temp, path);
  };
  for (const { alias, handle, allowedTools } of mounts) {
    if (!/^link-[a-f0-9]{20}$/.test(alias) || !/^([a-f0-9]{64})$/.test(handle))
      throw Error("Invalid MCP handle");
    const path = join(dir, alias + ".key");
    write(path, "Bearer " + handle);
    servers.push({ name: alias, url: relay, headerFile: { Authorization: path } });
    for (const name of allowedTools ?? ["*"])
      permissions.push({ target: "mcp", action: alias + "/" + name });
  }
  const record = file + ".handles";
  const old = existsSync(record) ? JSON.parse(readFileSync(record, "utf8")) : [];
  const aliases = mounts.map((m) => m.alias);
  const finish = () => {
    write(file, JSON.stringify({ version: 1, servers }));
    for (const name of old)
      if (/^link-[a-f0-9]{20}$/.test(name) && !aliases.includes(name)) {
        try {
          unlinkSync(join(dir, name + ".key"));
        } catch (e) {
          if (e.code !== "ENOENT") throw e;
        }
      }
    write(record, JSON.stringify(aliases));
  };
  return Promise.resolve(apply(permissions)).then(finish);
}
