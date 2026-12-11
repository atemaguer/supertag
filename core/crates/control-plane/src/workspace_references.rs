//! Workspace references: other Workspaces a Tag's Tasks read beside their own.
//!
//! A reference names an existing Workspace: one Worker Hosts map from a local repository, or a
//! cataloged remote one. The Tag keeps its references as configured. Admission copies each remote
//! one from the catalog, and its Session pins its commit as it pins the Task's own Workspace (see
//! `remote_workspaces::pins`). A Worker Host checks each out read-only outside the Task's
//! checkout, so nothing in a reference is ever delivered.
use prost::Message;
use sqlx::{Any, Transaction};
use supertag_protocol::{v2::*, valid_git_branch, valid_resource_id};

use crate::{
    StoreError,
    store::{Result, invalid},
};

/// The most references one Tag's Workspace names.
pub const MAX_REFERENCES: usize = 8;

/// The directory name a Task sees a reference under.
pub fn path(reference: &WorkspaceReference) -> &str {
    if reference.path.is_empty() {
        &reference.workspace_id
    } else {
        &reference.path
    }
}

/// A Workspace's references as stored: absent when it names none.
pub(crate) fn encode(workspace: Option<&WorkspaceSpec>) -> Option<Vec<u8>> {
    workspace
        .filter(|spec| !spec.references.is_empty())
        .map(|spec| {
            WorkspaceSpec {
                references: spec.references.clone(),
                ..Default::default()
            }
            .encode_to_vec()
        })
}

pub(crate) fn decode(bytes: Option<Vec<u8>>) -> Result<Vec<WorkspaceReference>> {
    match bytes {
        None => Ok(Vec::new()),
        Some(bytes) => Ok(crate::policy::decode::<WorkspaceSpec>(&bytes)?.references),
    }
}

/// Checks the references the Workspace of a Tag or a Project names, as an operator writes
/// them. `holder` is which, for the refusal.
pub(crate) async fn validate_binding_in(
    tx: &mut Transaction<'_, Any>,
    workspace: Option<&WorkspaceSpec>,
    holder: &str,
) -> Result<()> {
    let Some(spec) = workspace else {
        return Ok(());
    };
    if spec.references.len() > MAX_REFERENCES {
        return Err(invalid(&format!(
            "a Workspace names at most {MAX_REFERENCES} references"
        )));
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut paths = std::collections::BTreeSet::new();
    for reference in &spec.references {
        if !valid_resource_id(&reference.workspace_id) {
            return Err(invalid("a Workspace reference names a Workspace ID"));
        }
        if reference.workspace_id == spec.workspace_id {
            return Err(invalid(&format!(
                "a Workspace reference names another Workspace than the {holder}'s own"
            )));
        }
        if !ids.insert(reference.workspace_id.as_str()) {
            return Err(invalid(&format!(
                "Workspace {} is referenced twice",
                reference.workspace_id
            )));
        }
        // A directory name of its own: no separator, no dot file, nothing a harness protects.
        if !reference.path.is_empty() && !valid_resource_id(&reference.path) {
            return Err(invalid(
                "a Workspace reference path is one directory name, such as api",
            ));
        }
        if !paths.insert(path(reference)) {
            return Err(invalid(&format!(
                "two Workspace references use the path {}",
                path(reference)
            )));
        }
        if !reference.base_commit.is_empty()
            || reference.remote.is_some()
            || !reference.destination.is_empty()
        {
            return Err(invalid(
                "a Workspace reference names a Workspace; SuperTag pins its commit per Session",
            ));
        }
        if !reference.base_ref.is_empty() && !valid_git_branch(&reference.base_ref) {
            return Err(invalid(
                "a Workspace reference's branch is a branch name, such as main",
            ));
        }
        if !reference.base_ref.is_empty()
            && crate::remote_workspaces::catalog_in(tx, &reference.workspace_id)
                .await?
                .is_some()
        {
            return Err(invalid(&format!(
                "Workspace {} is a remote Workspace, which selects its branch itself",
                reference.workspace_id
            )));
        }
    }
    Ok(())
}

/// Copies each cataloged reference into a Task's Workspace. Its commit is pinned per Session.
pub(crate) async fn admission_in(
    tx: &mut Transaction<'_, Any>,
    spec: &mut WorkspaceSpec,
) -> Result<()> {
    for reference in &mut spec.references {
        let Some(value) = crate::remote_workspaces::catalog_in(tx, &reference.workspace_id).await?
        else {
            reference.remote = None;
            continue;
        };
        if !reference.base_ref.is_empty() {
            return Err(StoreError::FailedPrecondition(format!(
                "Workspace {} is a remote Workspace, which selects its branch itself",
                reference.workspace_id
            )));
        }
        crate::remote_workspaces::require_credentials_in(tx, &value).await?;
        reference.remote = Some(value);
    }
    Ok(())
}

/// Whether a Worker Host may run a Task's references: it checks references out, maps every
/// local one, reads remote Workspaces for every remote one, and each remote one is pinned.
pub(crate) fn admitted(
    spec: &WorkspaceSpec,
    supported: bool,
    (local, remote): (&[String], &[String]),
) -> bool {
    if spec.references.is_empty() {
        return true;
    }
    supported
        && spec
            .references
            .iter()
            .all(|reference| match &reference.remote {
                Some(pinned) => {
                    supertag_protocol::valid_git_commit(&pinned.commit)
                        && pinned.commit == reference.base_commit
                        && remote.binary_search(&reference.workspace_id).is_ok()
                }
                None => local.binary_search(&reference.workspace_id).is_ok(),
            })
}

/// The active Tags whose Workspace references `workspace_id`, in ID order.
pub(crate) async fn referencing_tags_in(
    tx: &mut Transaction<'_, Any>,
    workspace_id: &str,
) -> Result<Vec<String>> {
    let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT tag_id, workspace_references FROM supertag_v2_tags
         WHERE workspace_references IS NOT NULL AND retired_at_ms IS NULL ORDER BY tag_id",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut tags = Vec::new();
    for (tag_id, bytes) in rows {
        if decode(Some(bytes))?
            .iter()
            .any(|reference| reference.workspace_id == workspace_id)
        {
            tags.push(tag_id);
        }
    }
    Ok(tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(id: &str, remote: Option<&str>) -> WorkspaceReference {
        WorkspaceReference {
            workspace_id: id.into(),
            base_commit: remote.unwrap_or_default().into(),
            remote: remote.map(|commit| Workspace {
                workspace_id: id.into(),
                commit: commit.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_host_runs_references_it_maps_or_reads_once_they_are_pinned() {
        let commit = "a".repeat(40);
        let spec = WorkspaceSpec {
            workspace_id: "web".into(),
            references: vec![reference("api", None), reference("protos", Some(&commit))],
            ..Default::default()
        };
        let local = vec!["api".to_owned(), "web".to_owned()];
        let remote = vec!["protos".to_owned()];
        assert!(admitted(&spec, true, (&local, &remote)));
        assert!(!admitted(&spec, false, (&local, &remote)));
        assert!(!admitted(&spec, true, (&local, &[])));
        let unpinned = WorkspaceSpec {
            references: vec![reference("protos", Some(""))],
            ..spec.clone()
        };
        assert!(!admitted(&unpinned, true, (&local, &remote)));
        // A Task without references runs anywhere its Workspace does.
        let plain = WorkspaceSpec {
            references: vec![],
            ..spec
        };
        assert!(admitted(&plain, false, (&[], &[])));
    }

    #[test]
    fn a_reference_is_seen_under_its_path_or_its_id() {
        let mut named = reference("api", None);
        assert_eq!(path(&named), "api");
        named.path = "server".into();
        assert_eq!(path(&named), "server");
        let spec = WorkspaceSpec {
            references: vec![named],
            ..Default::default()
        };
        let stored = encode(Some(&spec));
        assert_eq!(decode(stored).unwrap(), spec.references);
        assert_eq!(encode(Some(&WorkspaceSpec::default())), None);
        assert!(decode(None).unwrap().is_empty());
    }
}
