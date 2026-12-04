//! Runtime actions a harness's own tools use, such as a shell command or a file write, that a
//! harness checks per call through its Worker (`HarnessMcp.CheckTool`).

use crate::v2::HarnessKind;

/// The runtime actions a native tool call uses.
pub const ACTIONS: &[&str] = &[
    "commands:execute",
    "files:read",
    "files:write",
    "web:fetch",
    "web:search",
];

/// Whether `action` is one of a harness's native tool actions.
pub fn is_action(action: &str) -> bool {
    ACTIONS.contains(&action)
}

/// Whether `harness` checks each native tool call through its Worker, so a Task may hold a
/// native action that requires approval. Codex, OpenCode, and Cursor don't yet.
pub fn checks_calls(harness: HarnessKind) -> bool {
    harness == HarnessKind::ClaudeCode
}

/// The protocol minor that added per-call checks and the `TOOL_DECISION` event kind.
pub const MINOR: u32 = 5;
