use prost::Message;
use supertag_protocol::v2::{
    AttemptExecutionSelection, ExecutionSelection, HarnessExecutionProfile, HarnessKind,
    ModelSource, PolicyExecutionSettings, Run, RunPolicySnapshot,
};

use super::{Result, invalid};

pub(super) fn normalize_profile(
    supplied: Option<&HarnessExecutionProfile>,
) -> Result<HarnessExecutionProfile> {
    let mut profile = supplied.cloned().unwrap_or_default();
    if !supertag_protocol::harness::normalize(&mut profile.capabilities) {
        return Err(invalid("invalid Worker Host harness capabilities"));
    }
    supertag_protocol::workspace_mounts::normalize_capabilities(&mut profile.workspace_mounts)
        .map_err(|error| invalid(error.message()))?;
    if !supertag_protocol::mcp::normalize_capabilities(&mut profile.mcp_servers) {
        return Err(invalid("invalid Worker Host MCP server capabilities"));
    }
    if !supertag_protocol::mcp::normalize_workspace_servers(&mut profile.mcp_login_servers)
        || profile.mcp_login_servers.iter().any(|name| {
            profile
                .mcp_servers
                .iter()
                .any(|server| &server.name == name)
        })
    {
        return Err(invalid("invalid Worker Host MCP login states"));
    }
    if profile.unverified_workspace_provider && !profile.remote_file_workspace {
        return Err(invalid(
            "an unverified Workspace provider needs a remote file workspace",
        ));
    }
    if profile.remote_file_workspace && profile.allow_unsandboxed_commands {
        return Err(invalid(
            "remote file workspace cannot run unsandboxed commands",
        ));
    }
    // A command sandbox is Claude Code's own, on the Worker Host: it is the lane's one way to run
    // commands, and it needs the sandbox Claude Code reports it can start.
    if profile.command_sandbox
        && (profile.remote_file_workspace
            || profile.allow_unsandboxed_commands
            || !profile.network_sandbox)
    {
        return Err(invalid(
            "a command sandbox runs on the Worker Host, alone, where Claude Code's sandbox can start",
        ));
    }
    if profile.credential_profiles.len() > supertag_protocol::MAX_CREDENTIAL_PROFILES
        || !profile
            .credential_profiles
            .iter()
            .all(|name| supertag_protocol::valid_credential_profile(name))
    {
        return Err(invalid("invalid Worker Host credential profiles"));
    }
    profile.credential_profiles.sort_unstable();
    profile.credential_profiles.dedup();
    if profile.model_ids.len() > 128
        || profile.model_ids.iter().any(|model| {
            model.is_empty()
                || model.len() > 256
                || model
                    .chars()
                    .any(|value| value.is_whitespace() || value.is_control())
        })
    {
        return Err(invalid("invalid Worker Host model capabilities"));
    }
    profile.model_ids.sort_unstable();
    profile.model_ids.dedup();
    if profile
        .default_model
        .as_ref()
        .is_some_and(|model| profile.model_ids.binary_search(model).is_err())
    {
        return Err(invalid(
            "Worker Host default model must be an advertised model",
        ));
    }
    Ok(profile)
}

pub(super) fn accepted(snapshot: Option<&RunPolicySnapshot>) -> ExecutionSelection {
    let execution = snapshot.and_then(|snapshot| snapshot.execution.as_ref());
    let model = execution
        .and_then(|execution| execution.models.first())
        .cloned();
    let effort = execution
        .and_then(|execution| execution.efforts.first())
        .cloned()
        .unwrap_or_else(|| "low".into());
    ExecutionSelection {
        model,
        effort: Some(effort),
    }
}

pub(super) fn normalize_request(
    selection: Option<&ExecutionSelection>,
) -> Result<Option<ExecutionSelection>> {
    let Some(selection) = selection else {
        return Ok(None);
    };
    Ok(
        crate::policy::normalize_execution(Some(PolicyExecutionSettings {
            models: selection.model.iter().cloned().collect(),
            efforts: selection.effort.iter().cloned().collect(),
            harness: None,
        }))?
        .map(|range| ExecutionSelection {
            model: range.models.into_iter().next(),
            effort: range.efforts.into_iter().next(),
        }),
    )
}

pub(super) fn select(
    snapshot: &RunPolicySnapshot,
    requested: Option<&ExecutionSelection>,
) -> Result<ExecutionSelection> {
    let mut selected = accepted(Some(snapshot));
    let Some(requested) = requested else {
        return Ok(selected);
    };
    let range = snapshot.execution.as_ref();
    if let Some(model) = &requested.model {
        if range.is_some_and(|range| !range.models.is_empty() && !range.models.contains(model)) {
            return Err(invalid(
                "requested model is outside the Tag's execution range",
            ));
        }
        selected.model = Some(model.clone());
    }
    if let Some(effort) = &requested.effort {
        if range.is_some_and(|range| !range.efforts.is_empty() && !range.efforts.contains(effort)) {
            return Err(invalid(
                "requested effort is outside the Tag's execution range",
            ));
        }
        selected.effort = Some(effort.clone());
    }
    Ok(selected)
}

pub(super) fn resolve_attempt(
    run: &Run,
    harness: HarnessKind,
    profile: &HarnessExecutionProfile,
) -> Option<AttemptExecutionSelection> {
    if !supertag_protocol::mcp::supports(run, harness, profile)
        || !supertag_protocol::output_policy::supports(run, harness, profile)
        || !supertag_protocol::run_artifact_inputs::supports(run, harness, profile)
        || !supertag_protocol::workspace_mounts::supports(run, harness, profile)
    {
        return None;
    }
    // Cursor, Claude Code, and OpenCode run every Workspace tool in a remote sandbox through
    // split execution; Codex through its own exec-server there.
    if profile.remote_file_workspace
        && (!supertag_protocol::harness::lane_has(
            harness,
            supertag_protocol::harness::REMOTE_WORKSPACE,
            profile,
        ) || run.workspace.is_none())
    {
        return None;
    }
    if lane_requirement(run, harness, profile).is_some() {
        return None;
    }
    let mut selection = run.execution_selection.clone().unwrap_or_default();
    let source = if let Some(required) = &selection.model {
        profile.model_ids.binary_search(required).ok()?;
        ModelSource::Run
    } else if let Some(default) = &profile.default_model {
        selection.model = Some(default.clone());
        ModelSource::HostDefault
    } else {
        ModelSource::HarnessDefault
    };
    let effort_applied = selection
        .effort
        .as_ref()
        .filter(|_| harness != HarnessKind::Unspecified)
        .map(|_| {
            supertag_protocol::harness::lane_has(
                harness,
                supertag_protocol::harness::EFFORT,
                profile,
            )
        });
    Some(AttemptExecutionSelection {
        selection: Some(selection),
        model_source: source as i32,
        harness_kind: harness as i32,
        effort_applied,
        remote_file_workspace: profile.remote_file_workspace,
        mcp_servers: supertag_protocol::mcp::selected_servers(run, profile),
        run_artifact_inputs: !run.input_artifacts.is_empty(),
    })
}

/// What keeps a host lane for `harness` with `profile` from running the Run, as
/// `(requirement, summary)`: commands that would run unsandboxed without the host's opt-in, a
/// path or network scope the lane cannot apply, or a model it does not list. These depend on the
/// host, so `placement explain` reports them only when no bound host's lane can run the Run.
pub(crate) fn lane_requirement(
    run: &Run,
    harness: HarnessKind,
    profile: &HarnessExecutionProfile,
) -> Option<(String, String)> {
    // A Session bound to a credential profile runs only where the profile is offered: never on a
    // host's own sign-in, and never on a host too old to know of profiles.
    if !run.credential_profile.is_empty()
        && (harness != HarnessKind::ClaudeCode
            || !profile
                .credential_profiles
                .contains(&run.credential_profile))
    {
        return Some((
            "credential-profile".into(),
            format!(
                "no bound Worker Host offers credential profile {}, which this Session is bound to; offer it again on a Claude Code Worker Host, or route the Session to another profile",
                run.credential_profile
            ),
        ));
    }
    if let Some(reason) = supertag_protocol::file_scope::reason(run, harness, profile) {
        return Some(("file-scope".into(), reason));
    }
    if let Some(reason) = supertag_protocol::network_scope::reason(run, harness, profile) {
        return Some(("network-scope".into(), reason));
    }
    // A remote sandbox has no network, and web tools would run on the Worker Host instead.
    if profile.remote_file_workspace
        && let Some(action) = run
            .allowed_actions
            .iter()
            .find(|action| match action.as_str() {
                // A network scope on a relayed lane goes through the sandbox's relay.
                // Only commands use it there, so a scoped web:fetch without them is refused too.
                "web:fetch" => {
                    !(profile.remote_egress_relay
                        && supertag_protocol::network_scope::of_run(run).is_some()
                        && run
                            .allowed_actions
                            .iter()
                            .any(|action| action == "commands:execute"))
                }
                "web:search" | "browser:use" => true,
                _ => false,
            })
    {
        return Some((
            "remote-web".into(),
            format!(
                "a remote Workspace sandbox cannot carry {action} yet; run the Tag on a local Worker Host, or remove {action}"
            ),
        ));
    }
    // Codex in a remote sandbox has no sandbox of its own there to keep a Run without commands
    // from running them, so it runs only Runs that may.
    if profile.remote_file_workspace
        && !supertag_protocol::harness::lane_has(
            harness,
            supertag_protocol::harness::REMOTE_WITHOUT_COMMANDS,
            profile,
        )
        && !run
            .allowed_actions
            .iter()
            .any(|action| action == "commands:execute")
    {
        let name = crate::placement::harness_name(harness);
        return Some((
            "codex-remote-commands".into(),
            format!(
                "{name} on a remote Workspace runs only Runs with commands:execute; run the Tag on a local {name} Worker Host, or add commands:execute"
            ),
        ));
    }
    // A Run that names a model runs only on a lane that lists it.
    if let Some(model) = run
        .execution_selection
        .as_ref()
        .and_then(|selection| selection.model.as_ref())
        && profile.model_ids.binary_search(model).is_err()
    {
        return Some((
            "model".into(),
            format!(
                "no bound Worker Host lists model {model} for {}; add it to models on a Worker Host's supertag.yaml service, or choose another model",
                crate::placement::harness_name(harness)
            ),
        ));
    }
    use supertag_protocol::harness::{COMMAND_SANDBOX, Lane, has, has_locally, lane_has};
    // Codex always runs commands in its own sandbox. Custom and OpenAI Agents harnesses are
    // outside this check: they confirm what they run themselves.
    if matches!(
        harness,
        HarnessKind::Unspecified | HarnessKind::OpenaiAgents
    ) || has(harness, COMMAND_SANDBOX, Lane::default())
    {
        return None;
    }
    let name = supertag_protocol::harness_name(harness)?;
    // Remote Workspace sandboxes run commands away from the Worker Host, and
    // a command sandbox runs them in the harness's own sandbox on it.
    (!profile.allow_unsandboxed_commands
        && !lane_has(harness, COMMAND_SANDBOX, profile)
        && !profile.remote_file_workspace
        && run
            .allowed_actions
            .iter()
            .any(|action| action == "commands:execute"))
    .then(|| {
        let label = crate::placement::harness_name(harness);
        let sandbox = if has_locally(harness, COMMAND_SANDBOX) {
            format!(
                "add {name} to sandbox-commands on a Worker Host's supertag.yaml service to run them in {label}'s own sandbox, or "
            )
        } else {
            String::new()
        };
        (
            "unsandboxed-commands".into(),
            format!(
                "{label} runs commands without a sandbox, and no bound Worker Host runs them in one; {sandbox}set environment: local-vm on a Worker Host's supertag.yaml service to run them in a container, add {name} to its allow-unsandboxed-commands, or remove commands:execute"
            ),
        )
    })
}

pub(super) fn read_attempt(bytes: Option<Vec<u8>>) -> Result<Option<AttemptExecutionSelection>> {
    bytes
        .map(|bytes| {
            AttemptExecutionSelection::decode(bytes.as_slice())
                .map_err(|_| invalid("stored Attempt execution selection is invalid"))
        })
        .transpose()
}

pub(super) fn read_profile(bytes: Option<Vec<u8>>) -> Result<Option<HarnessExecutionProfile>> {
    bytes
        .map(|bytes| {
            HarnessExecutionProfile::decode(bytes.as_slice())
                .map_err(|_| invalid("stored Worker Host execution profile is invalid"))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use supertag_protocol::v2::WorkspaceSpec;

    #[test]
    fn a_command_sandbox_lane_runs_claude_code_commands_without_the_unsandboxed_opt_in() {
        let sandboxed = HarnessExecutionProfile {
            command_sandbox: true,
            network_sandbox: true,
            ..Default::default()
        };
        let run = Run {
            allowed_actions: vec!["files:write".into(), "commands:execute".into()],
            ..Default::default()
        };
        assert!(lane_requirement(&run, HarnessKind::ClaudeCode, &sandboxed).is_none());
        let (requirement, summary) =
            lane_requirement(&run, HarnessKind::ClaudeCode, &Default::default()).unwrap();
        assert_eq!(requirement, "unsandboxed-commands");
        assert!(summary.contains("sandbox-commands"), "{summary}");
        assert!(normalize_profile(Some(&sandboxed)).is_ok());
        // It runs alone, on the Worker Host, where Claude Code's sandbox can start.
        for invalid in [
            HarnessExecutionProfile {
                allow_unsandboxed_commands: true,
                ..sandboxed.clone()
            },
            HarnessExecutionProfile {
                remote_file_workspace: true,
                ..sandboxed.clone()
            },
            HarnessExecutionProfile {
                network_sandbox: false,
                ..sandboxed.clone()
            },
        ] {
            assert!(normalize_profile(Some(&invalid)).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn remote_file_host_reserves_split_harness_repository_work_with_sandboxed_commands() {
        let profile = HarnessExecutionProfile {
            remote_file_workspace: true,
            ..Default::default()
        };
        let mut run = Run {
            allowed_actions: vec!["files:read".into(), "files:write".into()],
            ..Default::default()
        };
        assert!(resolve_attempt(&run, HarnessKind::Cursor, &profile).is_none());
        run.workspace = Some(WorkspaceSpec::default());
        // Codex runs there only with commands: nothing else keeps it in bounds in the sandbox.
        assert!(resolve_attempt(&run, HarnessKind::Codex, &profile).is_none());
        assert_eq!(
            lane_requirement(&run, HarnessKind::Codex, &profile)
                .unwrap()
                .0,
            "codex-remote-commands"
        );
        assert!(
            resolve_attempt(&run, HarnessKind::Cursor, &profile)
                .unwrap()
                .remote_file_workspace
        );
        // Commands run in the sandbox, so they need no allow-unsandboxed-commands opt-in.
        run.allowed_actions.push("commands:execute".into());
        assert!(lane_requirement(&run, HarnessKind::Cursor, &profile).is_none());
        assert!(
            resolve_attempt(&run, HarnessKind::Cursor, &profile)
                .unwrap()
                .remote_file_workspace
        );
        // Claude Code and OpenCode split the same way, and Codex runs its own exec-server there;
        // other harnesses never take a remote Workspace.
        for harness in [
            HarnessKind::ClaudeCode,
            HarnessKind::Opencode,
            HarnessKind::Codex,
        ] {
            assert!(
                resolve_attempt(&run, harness, &profile)
                    .unwrap()
                    .remote_file_workspace
            );
        }
        assert!(resolve_attempt(&run, HarnessKind::OpenaiAgents, &profile).is_none());
        // Web tools would run on the Worker Host, outside the sandbox: refused there.
        for action in ["web:fetch", "web:search"] {
            let mut web = run.clone();
            web.allowed_actions.push(action.into());
            assert_eq!(
                lane_requirement(&web, HarnessKind::ClaudeCode, &profile)
                    .unwrap()
                    .0,
                "remote-web"
            );
            assert!(resolve_attempt(&web, HarnessKind::Cursor, &profile).is_none());
        }
        // A scoped web:fetch on a lane whose provider relays to the egress proxy is admitted;
        // web:search still is not.
        let relayed = HarnessExecutionProfile {
            remote_egress_relay: true,
            ..profile.clone()
        };
        let mut scoped = run.clone();
        scoped.allowed_actions.push("web:fetch".into());
        scoped.policy_snapshot = Some(supertag_protocol::v2::RunPolicySnapshot {
            runtime_authority: Some(supertag_protocol::v2::RunRuntimeAuthority {
                network: Some(
                    supertag_protocol::network_scope::compose(
                        [supertag_protocol::network_scope::Grant {
                            action: "web:fetch",
                            hosts: &["https://pypi.org".to_owned()],
                            methods: &[],
                            credential: "",
                            paths: &[],
                            admitted: true,
                        }],
                        false,
                    )
                    .unwrap(),
                ),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert!(lane_requirement(&scoped, HarnessKind::Cursor, &relayed).is_none());
        // Only commands use it on such a lane: without them a scoped web:fetch is refused.
        let mut fetch_only = scoped.clone();
        fetch_only
            .allowed_actions
            .retain(|action| action != "commands:execute");
        assert_eq!(
            lane_requirement(&fetch_only, HarnessKind::Cursor, &relayed)
                .unwrap()
                .0,
            "remote-web"
        );
        assert_eq!(
            lane_requirement(&scoped, HarnessKind::Cursor, &profile)
                .unwrap()
                .0,
            "network-scope"
        );
        let mut unscoped = run.clone();
        unscoped.allowed_actions.push("web:fetch".into());
        assert_eq!(
            lane_requirement(&unscoped, HarnessKind::Cursor, &relayed)
                .unwrap()
                .0,
            "remote-web"
        );
        // A local lane still needs the opt-in.
        assert_eq!(
            lane_requirement(&run, HarnessKind::Cursor, &Default::default())
                .unwrap()
                .0,
            "unsandboxed-commands"
        );
        let invalid = HarnessExecutionProfile {
            allow_unsandboxed_commands: true,
            ..profile
        };
        assert!(normalize_profile(Some(&invalid)).is_err());
    }

    #[test]
    fn a_run_naming_a_model_needs_a_lane_that_lists_it() {
        let run = Run {
            allowed_actions: vec!["files:read".into()],
            execution_selection: Some(ExecutionSelection {
                model: Some("gpt-6-sol".into()),
                effort: None,
            }),
            ..Default::default()
        };
        let unlisted = HarnessExecutionProfile::default();
        let (requirement, summary) = lane_requirement(&run, HarnessKind::Codex, &unlisted).unwrap();
        assert_eq!(requirement, "model");
        assert!(summary.contains("gpt-6-sol") && summary.contains("Codex"));
        assert!(resolve_attempt(&run, HarnessKind::Codex, &unlisted).is_none());
        let listed = HarnessExecutionProfile {
            model_ids: vec!["gpt-6-sol".into()],
            ..Default::default()
        };
        assert!(lane_requirement(&run, HarnessKind::Codex, &listed).is_none());
        assert!(resolve_attempt(&run, HarnessKind::Codex, &listed).is_some());
        // A Run that names no model runs on the lane's default.
        let unnamed = Run {
            execution_selection: None,
            ..run
        };
        assert!(lane_requirement(&unnamed, HarnessKind::Codex, &unlisted).is_none());
    }
}
