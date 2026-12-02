#!/usr/bin/env node
// Runs one shard of the Core workspace's test binaries.
//
//   node scripts/core-test-shard.mjs SHARD TOTAL [-- TEST-ARGS...]
//
// Builds every test binary once (`cargo test --workspace --all-features --no-run`), assigns the
// binaries to TOTAL shards by their recorded run time, and runs this shard's binaries one after
// another, as `cargo test` would: from the package directory, with TEST-ARGS passed to each.
// Shard 1 also runs the doc tests. Run from the repository root or core/.
//
// SUPERTAG_CORE_SHARD_HEAD_START gives shard 1 a head start in seconds, for work the job runs
// besides tests (lint, package checks), so the assignment leaves it fewer tests.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// Seconds per test binary in Core run 46805118107 (SQLite and PostgreSQL cases together),
// measured from each shard's log. Binaries not listed count as DEFAULT_SECONDS. Each run prints
// every binary's time ("took Ns"), so refresh this when a shard runs much longer than the others.
// crash_durability is an estimate: its PostgreSQL cases moved to the durable crash lane.
const RECORDED_SECONDS = {
  cursor_runtime: 285,
  transport_runtime: 253,
  crash_durability: 100,
  language_runtime: 99,
  placement_runtime: 81,
  memory_eval_runtime: 73,
  split_runtime: 66,
  tag_sessions_contract: 62,
  local_services: 57,
  large_repositories: 54,
  replicas_runtime: 51,
  supertag_worker_host: 40,
  workspace_mount_runtime: 40,
  native_codex: 39,
  supertag_control_plane: 35,
  uncertain_turn_runtime: 33,
  host_readiness_runtime: 33,
  opencode_runtime: 28,
  deploy_runtime: 24,
  placement_contract: 23,
  tunnel_runtime: 21,
  slack_threads: 20,
  workspace_runtime: 18,
  operator_runtime: 16,
  host_workspaces_runtime: 15,
  session_branch_runtime: 13,
  example_organizations: 13,
  artifact_volume_runtime: 13,
  data_endpoint_runtime: 12,
  git_delivery_runtime: 11,
  microsoft_teams_runtime: 11,
  lifecycle_runtime: 11,
  work_sessions_runtime: 10,
  supertag_gateway: 10,
  lark_runtime: 9,
  slack_socket_runtime: 9,
  linear_runtime: 9,
  claim_wait_contract: 9,
  message_runtime: 9,
  teams_runtime: 9,
};
// Cases a binary skips here because another job runs them: the durable crash lane
// (scripts/durable-postgres-crash-lane.sh) runs crash_durability's PostgreSQL cases against a
// PostgreSQL with production durability settings.
const SKIPPED = { crash_durability: ["postgres::"] };
const DEFAULT_SECONDS = 2;

const separator = process.argv.indexOf("--");
const positional = process.argv.slice(2, separator === -1 ? undefined : separator);
const testArgs = separator === -1 ? [] : process.argv.slice(separator + 1);
const shard = Number(positional[0]);
const total = Number(positional[1]);
if (
  positional.length !== 2 ||
  !Number.isInteger(shard) ||
  !Number.isInteger(total) ||
  shard < 1 ||
  shard > total
) {
  console.error("usage: node scripts/core-test-shard.mjs SHARD TOTAL [-- TEST-ARGS...]");
  process.exit(2);
}
const headStart = Number(process.env.SUPERTAG_CORE_SHARD_HEAD_START ?? 0);

const core = resolve(dirname(fileURLToPath(import.meta.url)), "..", "core");
const cargo = process.env.CARGO ?? "cargo";

// Cargo gives the processes it runs the `[env]` table of each .cargo/config.toml from core/ up
// (the nearer file wins; the environment wins over both). Only plain `KEY = "value"` entries are
// supported; anything else stops the run rather than silently dropping a setting.
const cargoEnv = {};
for (let directory = core; ; directory = dirname(directory)) {
  const file = join(directory, ".cargo", "config.toml");
  if (existsSync(file)) {
    let inEnv = false;
    for (const raw of readFileSync(file, "utf8").split("\n")) {
      const line = raw.trim();
      if (line === "" || line.startsWith("#")) continue;
      if (line.startsWith("[")) {
        inEnv = line === "[env]";
        continue;
      }
      if (!inEnv) continue;
      const entry = /^([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"([^"\\]*)"$/.exec(line);
      if (!entry) {
        console.error(`unsupported [env] entry in ${file}: ${line}`);
        process.exit(2);
      }
      if (!(entry[1] in cargoEnv)) cargoEnv[entry[1]] = entry[2];
    }
  }
  if (dirname(directory) === directory) break;
}
const workspace = ["--locked", "--workspace", "--all-features"];

const build = spawnSync(
  cargo,
  ["test", ...workspace, "--no-run", "--message-format=json-render-diagnostics"],
  {
    cwd: core,
    stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 256 * 1024 * 1024,
    encoding: "utf8",
  },
);
if (build.status !== 0) process.exit(build.status ?? 1);

const binaries = [];
for (const line of build.stdout.split("\n")) {
  if (!line.startsWith("{")) continue;
  const message = JSON.parse(line);
  if (message.reason !== "compiler-artifact" || !message.profile?.test || !message.executable)
    continue;
  const name = message.target.name.replaceAll("-", "_");
  binaries.push({
    name,
    label: `${message.target.kind.join(",")} ${message.target.name} (${message.manifest_path})`,
    executable: message.executable,
    directory: dirname(message.manifest_path),
    seconds: RECORDED_SECONDS[name] ?? DEFAULT_SECONDS,
  });
}
if (binaries.length === 0) {
  console.error("cargo built no test binaries");
  process.exit(1);
}

// Longest first onto the least-loaded shard; ties keep a stable order so every shard computes
// the same assignment.
binaries.sort((a, b) => b.seconds - a.seconds || a.label.localeCompare(b.label));
const loads = Array.from({ length: total }, (_, index) => (index === 0 ? headStart : 0));
const mine = [];
for (const binary of binaries) {
  const target = loads.indexOf(Math.min(...loads));
  loads[target] += binary.seconds;
  if (target === shard - 1) mine.push(binary);
}
console.log(
  `shard ${shard}/${total}: ${mine.length} of ${binaries.length} test binaries, ` +
    `about ${loads[shard - 1] - (shard === 1 ? headStart : 0)}s (shards: ${loads.join("s, ")}s)`,
);

const failures = [];
for (const binary of mine) {
  if (!existsSync(binary.executable)) {
    failures.push(`${binary.label}: missing ${binary.executable}`);
    continue;
  }
  console.log(`\n     Running ${binary.label}`);
  const skips = (SKIPPED[binary.name] ?? []).flatMap((filter) => ["--skip", filter]);
  const started = Date.now();
  const run = spawnSync(binary.executable, [...testArgs, ...skips], {
    cwd: binary.directory,
    stdio: "inherit",
    env: { ...cargoEnv, ...process.env, CARGO_MANIFEST_DIR: binary.directory },
  });
  console.log(`     ${binary.name} took ${Math.round((Date.now() - started) / 1000)}s`);
  if (run.status !== 0) failures.push(`${binary.label}: exit ${run.status ?? run.signal}`);
}

if (shard === 1) {
  console.log("\n     Running doc tests");
  const docs = spawnSync(cargo, ["test", ...workspace, "--doc"], { cwd: core, stdio: "inherit" });
  if (docs.status !== 0) failures.push(`doc tests: exit ${docs.status ?? docs.signal}`);
}

if (failures.length > 0) {
  console.error(`\nshard ${shard}/${total} failed:\n  ${failures.join("\n  ")}`);
  process.exit(1);
}
console.log(`\nshard ${shard}/${total} passed`);
