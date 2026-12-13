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

/// What an operator does so that a Task like `task` gets the actions in `needed`, as one clause
/// for a failure's reason, such as `Grant the Tag web:fetch and files:write`.
///
/// A Project's Task may use only what its Project's runtime-action ceiling admits, whatever its
/// Tag holds. When the ceiling lacks some of `needed`, granting the Tag changes nothing, so the
/// clause names the Project and the command that raises the ceiling, with every action to pass:
/// the command replaces the ceiling. It also says to grant the Tag what the Task's accepted
/// Permission Sets do not show it holds.
pub fn grant_advice(task: &crate::v2::Task, needed: &[&str]) -> String {
    let list = |actions: &[&str]| match actions {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    };
    let snapshot = task.policy_snapshot.as_ref();
    let authority = snapshot.and_then(|snapshot| snapshot.runtime_authority.as_ref());
    let project = authority.and_then(|authority| {
        let project = authority.project_id.as_deref()?;
        let lacking: Vec<&str> = needed
            .iter()
            .copied()
            .filter(|action| !authority.actions.iter().any(|held| held == action))
            .collect();
        (!lacking.is_empty()).then_some((project, &authority.actions, lacking))
    });
    let Some((project, ceiling, lacking)) = project else {
        return format!("Grant the Tag {}", list(needed));
    };
    let mut raised: Vec<&str> = ceiling
        .iter()
        .map(String::as_str)
        .chain(lacking.iter().copied())
        .collect();
    raised.sort_unstable();
    raised.dedup();
    let flags: String = raised
        .iter()
        .map(|action| format!(" --runtime-action {action}"))
        .collect();
    // What the Tag itself holds shows in the Permission Sets the Task was accepted with.
    let held = |action: &str| {
        snapshot.is_some_and(|snapshot| {
            snapshot.permission_sets.iter().any(|set| {
                set.permissions.iter().any(|permission| {
                    permission.target == crate::v2::PolicyPermissionTarget::Runtime as i32
                        && permission.action == action
                })
            })
        })
    };
    let ungranted: Vec<&str> = needed
        .iter()
        .copied()
        .filter(|action| !held(action))
        .collect();
    format!(
        "This Task belongs to Project {project}, whose runtime-action ceiling does not admit {}, so granting the Tag is not enough. Raise the ceiling with `supertag project set-runtime-actions {project}{flags}` (the command replaces the ceiling, so it names every action){}",
        list(&lacking),
        if ungranted.is_empty() {
            String::new()
        } else {
            format!(
                ", and grant the Tag {} if it does not hold it",
                list(&ungranted)
            )
        }
    )
}

/// The protocol minor that added per-call checks and the `TOOL_DECISION` event kind.
pub const MINOR: u32 = 6;

#[cfg(test)]
mod grant_advice_tests {
    use super::grant_advice;
    use crate::v2::{
        PermissionSet, PolicyPermission, PolicyPermissionTarget, Task, TaskPolicySnapshot,
        TaskRuntimeAuthority,
    };

    fn task(project: Option<&str>, ceiling: &[&str], tag: &[&str]) -> Task {
        Task {
            policy_snapshot: Some(TaskPolicySnapshot {
                runtime_authority: Some(TaskRuntimeAuthority {
                    actions: ceiling.iter().map(|action| (*action).to_owned()).collect(),
                    project_id: project.map(str::to_owned),
                    ..Default::default()
                }),
                permission_sets: vec![PermissionSet {
                    permissions: tag
                        .iter()
                        .map(|action| PolicyPermission {
                            target: PolicyPermissionTarget::Runtime as i32,
                            action: (*action).to_owned(),
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_task_is_told_where_the_action_it_lacks_is_granted() {
        let needed = ["web:fetch", "files:write"];
        // Outside a Project, and in a Project whose ceiling admits them: on the Tag.
        for task in [
            Task::default(),
            task(None, &["files:read"], &[]),
            task(
                Some("launch"),
                &["files:write", "web:fetch", "files:read"],
                &[],
            ),
        ] {
            assert_eq!(
                grant_advice(&task, &needed),
                "Grant the Tag web:fetch and files:write"
            );
        }
        assert_eq!(
            grant_advice(&Task::default(), &["files:write"]),
            "Grant the Tag files:write"
        );
        // A Project whose ceiling lacks one: the Project and the command, with every action,
        // since the command replaces the ceiling. The Tag holds both already.
        let held = task(
            Some("launch"),
            &["files:write", "commands:execute", "files:read"],
            &["web:fetch", "files:write"],
        );
        assert_eq!(
            grant_advice(&held, &needed),
            "This Task belongs to Project launch, whose runtime-action ceiling does not admit web:fetch, so granting the Tag is not enough. Raise the ceiling with `supertag project set-runtime-actions launch --runtime-action commands:execute --runtime-action files:read --runtime-action files:write --runtime-action web:fetch` (the command replaces the ceiling, so it names every action)"
        );
        // What the Task's Permission Sets do not show the Tag holds is named too.
        let neither = task(Some("launch"), &["files:read"], &["files:write"]);
        let advice = grant_advice(&neither, &needed);
        assert!(
            advice.contains("does not admit web:fetch and files:write")
                && advice.contains(
                    "set-runtime-actions launch --runtime-action files:read --runtime-action files:write --runtime-action web:fetch`"
                )
                && advice.ends_with(", and grant the Tag web:fetch if it does not hold it"),
            "{advice}"
        );
    }
}
