//! What each built-in harness supports, as named capabilities: one table that the Control Plane,
//! the Worklet, and the CLI read instead of each matching on [`HarnessKind`].
//!
//! A capability can depend on the host lane that runs the harness: a remote Workspace sandbox,
//! the egress relay into it, or Claude Code's own sandbox. [`Lane`] holds those facts, and
//! [`has`] answers for one lane. A Worklet reports [`lane_capabilities`] for each of its lanes;
//! the Control Plane trusts a reported security or limit capability only when its own table
//! agrees ([`lane_has`]). Custom adapters declare their names in the host's configuration, and
//! the table gives them nothing: their limits are confirmed at run time, and their security
//! settings refused.

use crate::v2::{HarnessExecutionProfile, HarnessKind};

/// What a missing capability costs a Tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Enforces a Permission Set or approval rule. Missing, the Tag's Tasks don't run.
    Security,
    /// Holds a ceiling a person asked for. Missing, a Task that asks for it is refused, and an
    /// Objective's pool is counted without a per-turn cap.
    Limit,
    /// Does something a Task may need. Missing, only a Task that needs it waits.
    Function,
    /// Makes work better or quicker. Missing, the Task runs without it.
    Convenience,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Self::Security => "security",
            Self::Limit => "limit",
            Self::Function => "function",
            Self::Convenience => "convenience",
        }
    }
}

/// A named capability and what it means to a user.
#[derive(Debug)]
pub struct Capability {
    pub name: &'static str,
    pub class: Class,
    pub description: &'static str,
}

const fn capability(name: &'static str, class: Class, description: &'static str) -> Capability {
    Capability {
        name,
        class,
        description,
    }
}

pub const PATH_SCOPE: &str = "path-scope";
pub const PATH_SCOPE_COMMANDS: &str = "path-scope.commands";
pub const PATH_SCOPE_HIDDEN: &str = "path-scope.hidden-from-commands";
pub const PATH_SCOPE_OUTSIDE: &str = "path-scope.additional-directories";
pub const NETWORK_SCOPE: &str = "network-scope";
pub const NETWORK_SCOPE_COMMANDS: &str = "network-scope.commands";
pub const NETWORK_SCOPE_CREDENTIALS: &str = "network-scope.credentials";
pub const COMMAND_SANDBOX: &str = "command-sandbox";
pub const PER_CALL_APPROVAL: &str = "per-call-approval";
pub const WITHOUT_FILE_ACCESS: &str = "without-file-access";
pub const ANY_ACTION: &str = "any-action";
pub const LIMIT_TOKENS: &str = "limit.tokens";
pub const LIMIT_COST: &str = "limit.cost";
pub const LIMIT_NATIVE_AGENTS: &str = "limit.native-agents";
pub const MCP_TASK: &str = "mcp.task";
pub const SKILLS: &str = "skills";
pub const SKILLS_REQUIRED: &str = "skills.required";
pub const TASK_OUTPUTS: &str = "task-outputs";
pub const ARTIFACT_INPUTS: &str = "artifact-inputs";
pub const REMOTE_WORKSPACE: &str = "remote-workspace";
pub const REMOTE_WITHOUT_COMMANDS: &str = "remote-workspace.without-commands";
pub const WORKSPACE_MOUNTS: &str = "workspace-mounts";
pub const WEB_SEARCH: &str = "web.search";
pub const EFFORT: &str = "effort";
pub const LIVE_INPUT: &str = "live-input";
pub const LIVE_INPUT_STEER: &str = "live-input.steer";
pub const NATIVE_MEMORY: &str = "native-memory";
pub const NATIVE_MEMORY_CONSOLIDATION: &str = "native-memory.consolidation";
pub const RESUME: &str = "resume";
pub const TRACES: &str = "traces.atif";
pub const COST_REPORTED: &str = "cost.reported";

/// Every capability SuperTag knows, by class, then name.
pub const CAPABILITIES: &[Capability] = &[
    capability(
        PATH_SCOPE,
        Class::Security,
        "Keeps its file tools to the paths and exclude of the Tag's Permission Sets.",
    ),
    capability(
        PATH_SCOPE_COMMANDS,
        Class::Security,
        "Keeps commands inside the write paths at the operating-system level, without a Workspace whose changes are checked at delivery.",
    ),
    capability(
        PATH_SCOPE_HIDDEN,
        Class::Security,
        "Keeps commands from reading hidden paths.",
    ),
    capability(
        PATH_SCOPE_OUTSIDE,
        Class::Security,
        "Grants directories outside the Workspace (additionalDirectories).",
    ),
    capability(
        NETWORK_SCOPE,
        Class::Security,
        "Keeps web requests to the hosts and methods of the Tag's web:fetch grants.",
    ),
    capability(
        NETWORK_SCOPE_COMMANDS,
        Class::Security,
        "Keeps commands' network traffic to the Tag's network scope.",
    ),
    capability(
        NETWORK_SCOPE_CREDENTIALS,
        Class::Security,
        "Carries network credentials through SuperTag's egress proxy.",
    ),
    capability(
        COMMAND_SANDBOX,
        Class::Security,
        "Runs commands in an operating-system sandbox.",
    ),
    capability(
        PER_CALL_APPROVAL,
        Class::Security,
        "Checks each native tool call, so a native action may require approval.",
    ),
    capability(
        WITHOUT_FILE_ACCESS,
        Class::Security,
        "Runs a Task that may not read files.",
    ),
    capability(
        ANY_ACTION,
        Class::Security,
        "Runs any allowed action, not only a fixed set of scoped tools.",
    ),
    capability(
        LIMIT_TOKENS,
        Class::Limit,
        "Enforces a reported token limit on a turn.",
    ),
    capability(
        LIMIT_COST,
        Class::Limit,
        "Enforces a reported cost limit in USD on a turn.",
    ),
    capability(
        LIMIT_NATIVE_AGENTS,
        Class::Limit,
        "Enforces a native agent limit of 0.",
    ),
    capability(
        MCP_TASK,
        Class::Function,
        "Serves the MCP tools the Tag's Permission Sets grant.",
    ),
    capability(SKILLS, Class::Function, "Loads Skills."),
    capability(
        SKILLS_REQUIRED,
        Class::Function,
        "Runs a Task that requires a Skill.",
    ),
    capability(
        TASK_OUTPUTS,
        Class::Function,
        "Keeps the output files a Task declares.",
    ),
    capability(
        ARTIFACT_INPUTS,
        Class::Function,
        "Gives a Task the artifact files it was handed.",
    ),
    capability(
        REMOTE_WORKSPACE,
        Class::Function,
        "Runs its tools in a remote Workspace sandbox.",
    ),
    capability(
        REMOTE_WITHOUT_COMMANDS,
        Class::Function,
        "Runs a Task without commands:execute in a remote Workspace sandbox.",
    ),
    capability(
        WORKSPACE_MOUNTS,
        Class::Function,
        "Mounts a Workspace's mounts.",
    ),
    capability(
        WEB_SEARCH,
        Class::Function,
        "Searches the web, on a local Worker Host.",
    ),
    capability(
        COST_REPORTED,
        Class::Convenience,
        "Reports or prices what each turn cost.",
    ),
    capability(
        EFFORT,
        Class::Convenience,
        "Applies a Task's reasoning effort.",
    ),
    capability(
        LIVE_INPUT,
        Class::Convenience,
        "Takes a new message into a running turn, at its next tool call.",
    ),
    capability(
        LIVE_INPUT_STEER,
        Class::Convenience,
        "Takes a new message into a running turn at once.",
    ),
    capability(
        NATIVE_MEMORY,
        Class::Convenience,
        "Keeps the Tag's memory in the harness's own format.",
    ),
    capability(
        NATIVE_MEMORY_CONSOLIDATION,
        Class::Convenience,
        "Consolidates its own memory.",
    ),
    capability(
        RESUME,
        Class::Convenience,
        "Resumes a Session's native state from a checkpoint.",
    ),
    capability(
        TRACES,
        Class::Convenience,
        "Records each turn's trace in ATIF.",
    ),
];

/// The capability named `name`, if SuperTag knows it.
pub fn find(name: &str) -> Option<&'static Capability> {
    CAPABILITIES
        .iter()
        .find(|capability| capability.name == name)
}

/// The facts of a host lane that a capability can depend on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lane {
    /// Tools run in a remote Workspace sandbox.
    pub remote: bool,
    /// The remote sandbox's traffic is relayed to the Attempt's egress proxy.
    pub relay: bool,
    /// Commands run in Claude Code's own sandbox (`sandbox-commands`).
    pub command_sandbox: bool,
    /// Claude Code's sandbox can start on the host.
    pub network_sandbox: bool,
}

impl Lane {
    pub fn of(profile: &HarnessExecutionProfile) -> Self {
        Self {
            remote: profile.remote_file_workspace,
            relay: profile.remote_egress_relay,
            command_sandbox: profile.command_sandbox,
            network_sandbox: profile.network_sandbox,
        }
    }

    /// A local lane with every host opt-in: what a harness can do on the best local host.
    pub const LOCAL: Self = Self {
        remote: false,
        relay: false,
        command_sandbox: true,
        network_sandbox: true,
    };

    /// A remote lane with the egress relay: what a harness can do on the best remote host.
    pub const REMOTE: Self = Self {
        remote: true,
        relay: true,
        command_sandbox: false,
        network_sandbox: false,
    };
}

/// On which lanes a harness has a capability.
#[derive(Clone, Copy, Debug)]
enum On {
    Any,
    Local,
    Remote,
    /// A remote lane with the egress relay.
    Relayed,
    LocalOrRelayed,
    /// A local lane that runs commands in Claude Code's sandbox.
    CommandSandbox,
    /// A local lane where Claude Code's sandbox can start, or a relayed remote one.
    NetworkSandboxOrRelayed,
}

impl On {
    fn holds(self, lane: Lane) -> bool {
        match self {
            Self::Any => true,
            Self::Local => !lane.remote,
            Self::Remote => lane.remote,
            Self::Relayed => lane.remote && lane.relay,
            Self::LocalOrRelayed => !lane.remote || lane.relay,
            Self::CommandSandbox => !lane.remote && lane.command_sandbox,
            Self::NetworkSandboxOrRelayed => {
                (!lane.remote && lane.network_sandbox) || (lane.remote && lane.relay)
            }
        }
    }
}

const CODEX: &[(&str, On)] = &[
    (PATH_SCOPE, On::Local),
    (PATH_SCOPE_COMMANDS, On::Local),
    (PATH_SCOPE_HIDDEN, On::Local),
    (PATH_SCOPE_OUTSIDE, On::Local),
    (NETWORK_SCOPE, On::LocalOrRelayed),
    (NETWORK_SCOPE_COMMANDS, On::LocalOrRelayed),
    (NETWORK_SCOPE_CREDENTIALS, On::LocalOrRelayed),
    (COMMAND_SANDBOX, On::Local),
    (ANY_ACTION, On::Any),
    (LIMIT_TOKENS, On::Any),
    (LIMIT_NATIVE_AGENTS, On::Any),
    (SKILLS, On::Any),
    (SKILLS_REQUIRED, On::Any),
    (TASK_OUTPUTS, On::Local),
    (ARTIFACT_INPUTS, On::Local),
    (REMOTE_WORKSPACE, On::Remote),
    (WORKSPACE_MOUNTS, On::Any),
    (WEB_SEARCH, On::Local),
    (COST_REPORTED, On::Any),
    (EFFORT, On::Any),
    (LIVE_INPUT, On::Any),
    (LIVE_INPUT_STEER, On::Any),
    (NATIVE_MEMORY, On::Any),
    (NATIVE_MEMORY_CONSOLIDATION, On::Any),
    (RESUME, On::Any),
    (TRACES, On::Any),
];

const CLAUDE_CODE: &[(&str, On)] = &[
    (PATH_SCOPE, On::Any),
    (PATH_SCOPE_HIDDEN, On::CommandSandbox),
    (PATH_SCOPE_OUTSIDE, On::Local),
    (NETWORK_SCOPE, On::LocalOrRelayed),
    (NETWORK_SCOPE_COMMANDS, On::NetworkSandboxOrRelayed),
    (NETWORK_SCOPE_CREDENTIALS, On::Relayed),
    (COMMAND_SANDBOX, On::CommandSandbox),
    (PER_CALL_APPROVAL, On::Any),
    (WITHOUT_FILE_ACCESS, On::Any),
    (ANY_ACTION, On::Any),
    (LIMIT_COST, On::Any),
    (MCP_TASK, On::Local),
    (SKILLS, On::Any),
    (SKILLS_REQUIRED, On::Any),
    (TASK_OUTPUTS, On::Any),
    (ARTIFACT_INPUTS, On::Local),
    (REMOTE_WORKSPACE, On::Remote),
    (REMOTE_WITHOUT_COMMANDS, On::Remote),
    (WORKSPACE_MOUNTS, On::Any),
    (WEB_SEARCH, On::Local),
    (COST_REPORTED, On::Any),
    (EFFORT, On::Any),
    (LIVE_INPUT, On::Any),
    (NATIVE_MEMORY, On::Any),
    (RESUME, On::Any),
    (TRACES, On::Any),
];

const CURSOR: &[(&str, On)] = &[
    (PATH_SCOPE, On::Remote),
    (NETWORK_SCOPE, On::Relayed),
    (NETWORK_SCOPE_COMMANDS, On::Relayed),
    (NETWORK_SCOPE_CREDENTIALS, On::Relayed),
    (WITHOUT_FILE_ACCESS, On::Any),
    (MCP_TASK, On::Remote),
    (TASK_OUTPUTS, On::Remote),
    (ARTIFACT_INPUTS, On::Any),
    (REMOTE_WORKSPACE, On::Remote),
    (REMOTE_WITHOUT_COMMANDS, On::Remote),
    (WORKSPACE_MOUNTS, On::Any),
    (WEB_SEARCH, On::Local),
    (COST_REPORTED, On::Any),
    (RESUME, On::Any),
    (TRACES, On::Any),
];

const OPENCODE: &[(&str, On)] = &[
    (PATH_SCOPE, On::Any),
    (PATH_SCOPE_OUTSIDE, On::Local),
    (WITHOUT_FILE_ACCESS, On::Any),
    (ANY_ACTION, On::Any),
    (SKILLS, On::Local),
    (ARTIFACT_INPUTS, On::Local),
    (REMOTE_WORKSPACE, On::Remote),
    (REMOTE_WITHOUT_COMMANDS, On::Remote),
    (WORKSPACE_MOUNTS, On::Any),
    (WEB_SEARCH, On::Local),
    (RESUME, On::Any),
    (TRACES, On::Any),
];

const OPENAI_AGENTS: &[(&str, On)] = &[
    (WITHOUT_FILE_ACCESS, On::Any),
    (ANY_ACTION, On::Any),
    (ARTIFACT_INPUTS, On::Local),
];

fn table(harness: HarnessKind) -> &'static [(&'static str, On)] {
    match harness {
        HarnessKind::Codex => CODEX,
        HarnessKind::ClaudeCode => CLAUDE_CODE,
        HarnessKind::Cursor => CURSOR,
        HarnessKind::Opencode => OPENCODE,
        HarnessKind::OpenaiAgents => OPENAI_AGENTS,
        HarnessKind::Unspecified => &[],
    }
}

/// Whether `harness` has capability `name` on a lane with these facts.
pub fn has(harness: HarnessKind, name: &str, lane: Lane) -> bool {
    table(harness)
        .iter()
        .any(|(capability, on)| *capability == name && on.holds(lane))
}

/// Whether `harness` has capability `name` on some local Worker Host.
pub fn has_locally(harness: HarnessKind, name: &str) -> bool {
    has(harness, name, Lane::LOCAL)
}

/// Whether `harness` has capability `name` on some lane, local or remote.
pub fn has_anywhere(harness: HarnessKind, name: &str) -> bool {
    has_locally(harness, name) || has(harness, name, Lane::REMOTE)
}

/// What a Worklet reports for a lane of a built-in `harness` with these facts, in name order.
pub fn lane_capabilities(harness: HarnessKind, lane: Lane) -> Vec<String> {
    let mut names: Vec<String> = table(harness)
        .iter()
        .filter(|(_, on)| on.holds(lane))
        .map(|(name, _)| (*name).to_owned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// What the Control Plane trusts a lane of `harness` with `profile` to support: its table for the
/// lane's facts, narrowed by what the lane reported. A lane that reported nothing, from a release
/// before capabilities, gets the table alone. A report never adds a security or limit capability
/// the table lacks (custom adapters included); it may add a function or convenience one.
pub fn lane_has(harness: HarnessKind, name: &str, profile: &HarnessExecutionProfile) -> bool {
    let reported = profile.capabilities.iter().any(|value| value == name);
    let enforced = find(name)
        .is_some_and(|capability| matches!(capability.class, Class::Security | Class::Limit));
    let table = has(harness, name, Lane::of(profile));
    if profile.capabilities.is_empty() {
        table
    } else if enforced {
        table && reported
    } else {
        reported
    }
}

/// The names a lane of `harness` with `profile` supports, after [`lane_has`], in name order.
pub fn trusted(harness: HarnessKind, profile: &HarnessExecutionProfile) -> Vec<String> {
    let mut names: Vec<String> = CAPABILITIES
        .iter()
        .map(|capability| capability.name)
        .filter(|name| lane_has(harness, name, profile))
        .map(str::to_owned)
        .collect();
    // A function or convenience name the Control Plane does not know yet still shows.
    names.extend(
        profile
            .capabilities
            .iter()
            .filter(|name| find(name).is_none())
            .cloned(),
    );
    names.sort_unstable();
    names.dedup();
    names
}

/// The most names a lane may report, and the longest name.
pub const MAX_NAMES: usize = 128;
pub const MAX_NAME_BYTES: usize = 64;

/// Sorts and deduplicates reported names; false when one is not a lowercase name made of
/// letters, digits, `-`, and `.`, or there are too many.
pub fn normalize(names: &mut Vec<String>) -> bool {
    names.sort_unstable();
    names.dedup();
    names.len() <= MAX_NAMES
        && names.iter().all(|name| {
            !name.is_empty()
                && name.len() <= MAX_NAME_BYTES
                && name.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'.')
                })
        })
}

/// A harness's name in prose: `Codex`, `Claude Code`, or `A custom harness`.
pub fn display_name(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::Unspecified => "A custom harness",
        HarnessKind::Codex => "Codex",
        HarnessKind::ClaudeCode => "Claude Code",
        HarnessKind::OpenaiAgents => "OpenAI Agents",
        HarnessKind::Opencode => "OpenCode",
        HarnessKind::Cursor => "Cursor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILT_IN: [HarnessKind; 5] = [
        HarnessKind::Codex,
        HarnessKind::ClaudeCode,
        HarnessKind::Cursor,
        HarnessKind::Opencode,
        HarnessKind::OpenaiAgents,
    ];

    #[test]
    fn every_table_entry_names_a_known_capability_once() {
        let mut names: Vec<&str> = CAPABILITIES.iter().map(|c| c.name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "capability names repeat");
        for harness in BUILT_IN {
            let entries = table(harness);
            for (name, _) in entries {
                assert!(find(name).is_some(), "{harness:?} names unknown {name}");
                assert_eq!(
                    entries.iter().filter(|(other, _)| other == name).count(),
                    1,
                    "{harness:?} lists {name} twice"
                );
            }
            let mut reported = lane_capabilities(harness, Lane::LOCAL);
            assert!(normalize(&mut reported));
        }
        assert!(lane_capabilities(HarnessKind::Unspecified, Lane::LOCAL).is_empty());
    }

    #[test]
    fn lane_facts_narrow_the_table() {
        let local = Lane::default();
        let sandboxed = Lane {
            command_sandbox: true,
            network_sandbox: true,
            ..local
        };
        let remote = Lane {
            remote: true,
            ..local
        };
        let relayed = Lane {
            relay: true,
            ..remote
        };
        assert!(has(HarnessKind::Codex, PATH_SCOPE, local));
        assert!(!has(HarnessKind::Codex, PATH_SCOPE, remote));
        assert!(!has(HarnessKind::ClaudeCode, COMMAND_SANDBOX, local));
        assert!(has(HarnessKind::ClaudeCode, COMMAND_SANDBOX, sandboxed));
        assert!(has(HarnessKind::Cursor, NETWORK_SCOPE, relayed));
        assert!(!has(HarnessKind::Cursor, NETWORK_SCOPE, remote));
        assert!(!has_locally(HarnessKind::Cursor, PATH_SCOPE));
        assert!(has_anywhere(HarnessKind::Cursor, PATH_SCOPE));
        assert!(!has_anywhere(HarnessKind::Opencode, NETWORK_SCOPE));
    }

    /// A lane's report narrows security capabilities and never widens them; it may add others.
    #[test]
    fn a_report_never_widens_security() {
        let mut profile = HarnessExecutionProfile::default();
        assert!(lane_has(HarnessKind::Codex, NETWORK_SCOPE, &profile));
        profile.capabilities = vec![EFFORT.into()];
        assert!(!lane_has(HarnessKind::Codex, NETWORK_SCOPE, &profile));
        assert!(lane_has(HarnessKind::Codex, EFFORT, &profile));
        profile.capabilities = vec![NETWORK_SCOPE.into(), LIVE_INPUT.into()];
        assert!(!lane_has(HarnessKind::Opencode, NETWORK_SCOPE, &profile));
        assert!(!lane_has(HarnessKind::Unspecified, NETWORK_SCOPE, &profile));
        assert!(lane_has(HarnessKind::Unspecified, LIVE_INPUT, &profile));
        profile.capabilities.push("later.thing".into());
        assert_eq!(
            trusted(HarnessKind::Unspecified, &profile),
            vec!["later.thing".to_owned(), LIVE_INPUT.to_owned()]
        );
    }

    #[test]
    fn reported_names_are_bounded() {
        assert!(normalize(&mut vec!["b".into(), "a.b-c".into(), "b".into()]));
        assert!(!normalize(&mut vec!["Upper".into()]));
        assert!(!normalize(&mut vec![String::new()]));
        assert!(!normalize(&mut vec!["x".repeat(65)]));
    }
}
