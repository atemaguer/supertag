//! The host catalogs: the MCP catalog a Worker Host's local Claude Code harness serves, and each
//! harness's Skill catalog. The Worklet reads them when it starts and again when its supervisor
//! asks it to reload. What a reload changes reaches the Attempts whose Workers start after
//! it: each Worker takes the catalogs current when it starts, in its `Assign`, and never reads
//! the files itself.

use serde::{Deserialize, Serialize};
use supertag_protocol::{
    mcp,
    v2::{HarnessExecutionProfile, HarnessKind},
};

use crate::{McpCatalog, WorkerOptions, context::ContextCatalog, worker::mcp::McpSource};

/// The catalogs a Worker Host offers.
#[derive(Clone, Default)]
pub struct HostCatalogs {
    /// The MCP servers the host offers, with the logins it keeps for them.
    pub mcp: McpCatalog,
    /// Each harness's Skill catalog, in the order of the Worklet's harnesses.
    pub skills: Vec<ContextCatalog>,
}

/// What one Worker takes of the host catalogs.
#[derive(Default, Deserialize, Serialize)]
pub(crate) struct WorkerCatalogs {
    pub(crate) skills: ContextCatalog,
    /// The MCP catalog, for a Worker of the harness that serves it.
    pub(crate) mcp: Option<McpSource>,
}

impl HostCatalogs {
    /// What `worker` enforces now: its profile, with the catalog's MCP servers if it serves them.
    pub(crate) fn profile(&self, worker: &WorkerOptions) -> HarnessExecutionProfile {
        profile(
            &worker.execution_profile,
            serves_mcp(worker.harness, worker.remote_provider.is_some()),
            &self.mcp,
        )
    }

    /// What harness `harness`'s Worker starts with.
    pub(crate) fn for_worker(&self, harness: usize, worker: &WorkerOptions) -> WorkerCatalogs {
        WorkerCatalogs {
            skills: self.skills.get(harness).cloned().unwrap_or_default(),
            mcp: serves_mcp(worker.harness, worker.remote_provider.is_some())
                .then(|| self.mcp.source())
                .flatten(),
        }
    }
}

/// Whether a harness serves the host's MCP catalog: Claude Code, running locally.
pub(crate) fn serves_mcp(harness: HarnessKind, remote: bool) -> bool {
    harness == HarnessKind::ClaudeCode && !remote
}

/// `base`, with `catalog`'s MCP servers and the Workers' own messaging server when the harness
/// `serves` them, and none otherwise.
pub(crate) fn profile(
    base: &HarnessExecutionProfile,
    serves: bool,
    catalog: &McpCatalog,
) -> HarnessExecutionProfile {
    let mut profile = base.clone();
    profile.mcp_servers = if serves {
        let mut servers = catalog.capabilities();
        // A catalog server of the same name keeps it, and a full catalog keeps every server.
        if servers.len() < mcp::MAX_SERVERS
            && servers
                .iter()
                .all(|server| server.name != mcp::MESSAGING_SERVER)
        {
            servers.push(mcp::messaging_capability());
        }
        servers
    } else {
        vec![]
    };
    profile
}

/// What a harness advertises now: its profile, with each catalog server whose login lapsed
/// moved to the servers that need a login.
pub(crate) fn advertised(
    base: &HarnessExecutionProfile,
    serves: bool,
    catalog: &McpCatalog,
) -> HarnessExecutionProfile {
    McpCatalog::advertised(&profile(base, serves, catalog), &catalog.lapsed_logins())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A Worker runs the catalogs its Worklet read, as its Worklet handed them over: a file
    /// changed since, even one that fails its checks, does not reach it.
    #[test]
    fn a_worker_takes_the_catalogs_its_worklet_read_not_the_files() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("mcp.json");
        std::fs::write(
            &file,
            r#"{"version":1,"servers":[{"name":"db","command":["/bin/cat"]}]}"#,
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let skills = directory.path().join("skills");
        std::fs::create_dir_all(skills.join("release")).unwrap();
        let host = HostCatalogs {
            mcp: McpCatalog::load(Some(&file), None).unwrap(),
            skills: vec![ContextCatalog::load(Some(&skills), None).unwrap()],
        };
        std::fs::write(&file, "not a catalog").unwrap();
        let handed = WorkerCatalogs {
            skills: host.skills[0].clone(),
            mcp: host.mcp.source(),
        };
        let received: WorkerCatalogs =
            serde_json::from_slice(&serde_json::to_vec(&handed).unwrap()).unwrap();
        let mcp = McpCatalog::received(received.mcp.unwrap(), None).unwrap();
        assert_eq!(mcp.capabilities(), host.mcp.capabilities());
        assert_eq!(
            received.skills.supported_contracts(),
            host.skills[0].supported_contracts()
        );
        // Only a local Claude Code harness serves the MCP catalog.
        assert!(serves_mcp(HarnessKind::ClaudeCode, false));
        assert!(!serves_mcp(HarnessKind::ClaudeCode, true));
        assert!(!serves_mcp(HarnessKind::Codex, false));
        let base = HarnessExecutionProfile::default();
        let served = profile(&base, true, &host.mcp).mcp_servers;
        assert_eq!(served.len(), 2);
        assert!(served.contains(&mcp::messaging_capability()));
        assert!(profile(&base, false, &host.mcp).mcp_servers.is_empty());
    }
}
