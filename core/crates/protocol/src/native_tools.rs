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

/// The action of a native call inside the Tag's own memory directory, which a Task may read and
/// write whatever its permissions, as the memory is the Tag's and not the Workspace's. Its calls
/// are still checked, so each is recorded.
pub const MEMORY: &str = "memory";

/// Whether `action` is one of a harness's native tool actions.
pub fn is_action(action: &str) -> bool {
    ACTIONS.contains(&action)
}

/// Whether `harness` checks each native tool call through its Worker, so a Task may hold a
/// native action that requires approval. Codex, OpenCode, and Cursor don't yet.
pub fn checks_calls(harness: HarnessKind) -> bool {
    crate::harness::has_anywhere(harness, crate::harness::PER_CALL_APPROVAL)
}

/// Why `harness` cannot run a Task admitted only these actions, or `None` when it can. Codex reads
/// the Workspace in every sandbox mode and cannot keep a Task from reading it, so it runs only a
/// Task that may read files; writing a file or running a command reads it too. A lane of a
/// harness that cannot run a Task leaves it for another, and the Codex adapter refuses it.
pub fn file_access_refusal(harness: HarnessKind, actions: &[String]) -> Option<String> {
    let reads = actions.iter().any(|action| {
        matches!(
            action.as_str(),
            "files:read" | "files:write" | "commands:execute"
        )
    });
    // A custom adapter decides for itself.
    (harness != HarnessKind::Unspecified
        && !crate::harness::has_anywhere(harness, crate::harness::WITHOUT_FILE_ACCESS)
        && !reads)
        .then(|| {
            format!(
                "{} requires admitted files:read, files:write, or commands:execute access",
                crate::harness::display_name(harness)
            )
        })
}

/// The protocol minor that added per-call checks and the `TOOL_DECISION` event kind.
pub const MINOR: u32 = 6;
