# Per-call tool check: Codex and OpenCode (pieces 2 and 3)

Both build on HarnessMcp.CheckTool from work/352b4d39 (not on main yet), so neither can start until it lands.

## Codex (core/crates/codex-adapter)
- Today: `approval_policy="never"` (config.rs ~347, ~605). The app-server client already declines
  `item/commandExecution/requestApproval` and `item/fileChange/requestApproval` (app_server.rs `deny_request`).
- Change: set `approval_policy="untrusted"`. Codex then asks before every command it doesn't consider
  known-safe, and before every patch. Replace `deny_request` for those two methods with a CheckTool call:
  allow → `accept`, deny → `decline` (Codex shows the model a refusal), pending → `decline` and end
  the turn waiting on approval, the same way the MCP proxy does.
- Limit: Codex's own known-safe read-only commands (ls, cat, rg…) and its read/search tools never
  ask. They stay inside the OS sandbox, and the adapter audits them from the `commandExecution` item
  events after they run, not before. Docs must say this. An action marked approval-required must
  therefore cover only commands:execute and files:write on Codex.
- Placement: set Codex as a per-call-checking harness for commands:execute and files:write.

## OpenCode (harnesses/opencode)
- Runs `opencode run --format json`, which has no interactive permission reply, and
  `plugin: []` keeps the worktree's plugins out.
- Change: load one SuperTag-owned plugin from the adapter's own directory (never the worktree). Its
  `tool.execute.before` hook calls CheckTool through the adapter, and throwing refuses the call with
  "denied by SuperTag policy: REASON". This covers bash, edit, write, read, glob, grep, and webfetch.
  Keep the existing permission rules as a second layer.
- Placement: OpenCode becomes per-call-checking.

## Cursor (piece 4)
- Admission-only. Session 1 already keeps approval-required Tasks off it. Docs: per-call refusal,
  approval, and audit don't apply to Cursor.
