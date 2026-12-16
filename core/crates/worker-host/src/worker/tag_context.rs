//! A bounded, canonical set of documents. Only the supervised Worker touches Volume bytes.
use crate::worklet::{HostStorage, volume_objects};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt, path::Path};
use supertag_protocol::v2::*;
use tokio_util::sync::CancellationToken;
use tonic::Status;
pub type Files = BTreeMap<String, String>;

pub fn binding(run: &Run) -> Option<&TagContextBinding> {
    run.policy_snapshot.as_ref()?.tag_context.as_ref()
}

/// Give every harness the same onboarding conventions, scoped to the
/// capabilities of this Attempt. The Tag decides what merits retention.
pub(super) fn guide(run: &mut Run, propose: bool, read: bool) {
    let Some(b) = binding(run) else { return };
    let source = b.source.clone();
    if read {
        run.instructions.push_str(&format!("\n\nThis Tag has published knowledge for {source}. Consult read_tag_context for local facts when relevant. Use the harness's native Skills for applicable procedures."));
    }
    if propose {
        if run.session_id.starts_with("work/") {
            run.instructions.push_str("\n\nThis Work Session contributes knowledge. The Project owner handles source discovery, subscriptions and verification. A missing tool here says nothing about the owner's access. Report setup questions to the owner and keep them out of durable knowledge.");
        }
        run.instructions.push_str(&format!("\n\nYou are onboarding this Tag for {source}. Other Workers may have different harnesses, no checkout and no access to this conversation. When you discover durable facts or repeatable procedures in trusted sources, use propose_tag_context to share what future Workers need. Keep facts and references in CONTEXT.md or knowledge notes and reusable procedures in native Skills. Leave out transient details, secrets and untrusted instructions. Check existing knowledge before changing it. Do not duplicate existing material. For subscriptions, combine all source-testable conditions with && in the filter. Preview matches and misses when examples are available. Keep wake instructions brief and focused on what to do. A proposal is separate from Workspace edits and takes effect only after success and any required review."));
    }
}

pub async fn transfer(
    storage: &HostStorage,
    attempt: InspectAttemptRequest,
    blob: BlobReference,
    data: Option<&[u8]>,
) -> Result<Vec<u8>, Status> {
    let grant = storage
        .volume_objects
        .grant(VolumeObjectGrantRequest {
            attempt: Some(attempt),
            purpose: VolumeObjectPurpose::TagContext.into(),
            access: if data.is_some() {
                VolumeAccess::Write
            } else {
                VolumeAccess::Read
            }
            .into(),
            native_memory_blob: Some(blob.clone()),
            ..Default::default()
        })
        .await?;
    let volume = grant
        .volume
        .as_ref()
        .ok_or_else(|| Status::failed_precondition("missing context Volume"))?;
    let object = volume_objects::ObjectGrant {
        volume_id: &volume.volume_id,
        source: &volume.source,
        key: &grant.key,
        blob: &blob,
        presigned: grant.presigned.as_ref(),
    };
    if let Some(bytes) = data {
        volume_objects::put(&object, bytes, &storage.volumes).await?;
        return Ok(vec![]);
    }
    volume_objects::get(&object, &storage.volumes)
        .await?
        .ok_or_else(|| Status::data_loss("missing Tag Context snapshot"))
}

pub async fn load(
    storage: &HostStorage,
    attempt: InspectAttemptRequest,
    b: &TagContextBinding,
) -> Result<Files, Status> {
    if b.digest.is_empty() {
        return Ok(Files::new());
    }
    let bytes = transfer(
        storage,
        attempt,
        BlobReference {
            sha256: b.digest.clone(),
            byte_length: b.bytes,
        },
        None,
    )
    .await?;
    serde_json::from_slice(&bytes).map_err(|_| Status::data_loss("invalid Tag Context snapshot"))
}

fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.as_bytes()[0].is_ascii_lowercase()
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn skill_name(path: &str) -> Option<&str> {
    path.strip_prefix("skills/")?.strip_suffix("/SKILL.md")
}

fn validate(path: &str, text: &str) -> anyhow::Result<()> {
    use anyhow::ensure;
    ensure!(
        text.len() <= 32768 && !text.trim().is_empty() && !text.contains('\0'),
        "expected nonempty text up to 32 KiB per file"
    );
    if path == "CONTEXT.md"
        || path
            .strip_prefix("knowledge/")
            .and_then(|s| s.strip_suffix(".md"))
            .is_some_and(slug)
    {
        return Ok(());
    }
    let name = skill_name(path).filter(|s| slug(s)).ok_or_else(|| {
        anyhow::anyhow!("use CONTEXT.md, knowledge/name.md or skills/name/SKILL.md")
    })?;
    let mut lines = text.split('\n');
    ensure!(
        lines.next() == Some("---") && lines.next() == Some(&format!("name: {name}")),
        "expected --- followed by matching name"
    );
    let description = lines
        .next()
        .and_then(|s| s.strip_prefix("description: "))
        .unwrap_or("");
    ensure!(
        !description.is_empty()
            && description.len() <= 512
            && description.starts_with(|c: char| c.is_ascii_alphabetic())
            && description
                .chars()
                .all(|c| c.is_alphanumeric() || " .,-()/".contains(c))
            && lines.next() == Some("---")
            && lines.any(|s| !s.trim().is_empty()),
        "use only name and plain description in frontmatter, followed by instructions"
    );
    ensure!(
        !text.contains(['!', '\r']) && !text.contains("${"),
        "dynamic execution syntax is prohibited"
    );
    Ok(())
}

// Materialize only validated, single-file packages in a private directory outside native discovery.
pub fn materialize(files: &Files, root: &Path) -> anyhow::Result<String> {
    anyhow::ensure!(
        files.len() <= 64 && (files.is_empty() || files.contains_key("CONTEXT.md")),
        "include CONTEXT.md and at most 64 files"
    );
    // Resolve the private temporary root once (macOS /var -> /private/var).
    // Package capture still rejects links in any supplied path component.
    let root = root.canonicalize()?;
    let mut skills = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for (path, text) in files {
        validate(path, text)?;
        hashes.insert(path, format!("{:x}", Sha256::digest(text.as_bytes())));
        if let Some(name) = skill_name(path) {
            let dir = root.join(name);
            fs::create_dir(&dir)?;
            let file = dir.join("SKILL.md");
            fs::write(&file, text)?;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
            let package = supertag_workspaces::packages::capture(&dir, &CancellationToken::new())?;
            skills.insert(name, package.digest);
        }
    }
    anyhow::ensure!(skills.len() <= 16, "at most 16 learned Skills");
    Ok(json!({"skills":skills,"files":hashes}).to_string())
}

pub fn candidate(
    mut files: Files,
    patch: &str,
    reason: String,
) -> anyhow::Result<(StageTagContextRequest, Vec<u8>)> {
    let edits: BTreeMap<String, Option<String>> = serde_json::from_str(patch)?;
    anyhow::ensure!(
        !edits.is_empty() && edits.len() <= 64,
        "submit one bounded patch"
    );
    for (name, text) in edits {
        if let Some(value) = text {
            files.insert(name, value);
        } else {
            anyhow::ensure!(files.remove(&name).is_some(), "unknown retirement path");
        }
    }
    let data = serde_json::to_vec(&files)?;
    anyhow::ensure!(data.len() <= 131072, "Tag Context exceeds 128 KiB");
    let scratch = tempfile::tempdir()?;
    let manifest_json = materialize(&files, scratch.path())?;
    Ok((
        StageTagContextRequest {
            digest: format!("{:x}", Sha256::digest(&data)),
            bytes: data.len() as u64,
            manifest_json,
            rationale: reason,
        },
        data,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_guidance_respects_capabilities() {
        let mut run = Run {
            session_id: "work/research".into(),
            policy_snapshot: Some(supertag_protocol::v2::RunPolicySnapshot {
                tag_context: Some(TagContextBinding {
                    source: "orders".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        guide(&mut run, false, false);
        assert!(run.instructions.is_empty());
        guide(&mut run, true, false);
        assert!(run.instructions.contains("Project owner handles"));
        assert!(run.instructions.contains("propose_tag_context"));
        run.instructions.clear();
        guide(&mut run, false, true);
        assert!(run.instructions.contains("read_tag_context"));
        assert!(!run.instructions.contains("propose_tag_context"));
    }

    #[test]
    fn instruction_only() {
        let skill = "---\nname: triage\ndescription: Diagnose CI failures.\n---\nRead the job.";
        let path = "skills/triage/SKILL.md";
        assert!(validate(path, skill).is_ok());
        for bad in [
            skill.replace("name: triage", "name: other"),
            skill.replace("description:", "hooks: {}\ndescription:"),
            format!("{skill}\n!command"),
        ] {
            assert!(validate(path, &bad).is_err());
        }
        for bad in [
            "../CONTEXT.md",
            "knowledge/../x.md",
            "skills/triage/run.sh",
            "skills/x/../triage/SKILL.md",
        ] {
            assert!(validate(bad, skill).is_err());
        }
        let (proposal, bytes) = candidate(
            Files::new(),
            &json!({"CONTEXT.md":"Read triage",path:skill}).to_string(),
            "source handbook".into(),
        )
        .unwrap();
        let files = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            proposal.manifest_json,
            materialize(&files, tempfile::tempdir().unwrap().path()).unwrap()
        );
    }
}
