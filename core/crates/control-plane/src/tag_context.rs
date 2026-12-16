//! Tag-owned portable knowledge. One independently authorized collection per source.
//! Only metadata crosses the Control Plane. Files are one immutable Volume object.
use crate::{
    AttemptAccess, Store, StoreError,
    store::{Result, invalid, lease_is_live, owned, resource_id, run_row},
};
use prost::Message;
use serde_json::{Value, json};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::v2::*;
type Tx<'a> = Transaction<'a, Any>;

pub fn binding(run: &Run) -> Option<&TagContextBinding> {
    run.policy_snapshot.as_ref()?.tag_context.as_ref()
}

async fn source_revision(tx: &mut Tx<'_>, tag: &str, source: &str) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT revision FROM supertag_v2_event_sources s JOIN supertag_v2_event_grants g
        ON g.source=s.id WHERE g.tag_id=$1 AND s.id=$2",
    )
    .bind(tag)
    .bind(source)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(StoreError::PermissionDenied)
}

pub async fn bind(
    tx: &mut Tx<'_>,
    tag: &str,
    source: Option<&str>,
    project: Option<&str>,
    policy: &mut crate::policy::AdmissionPolicy,
) -> Result<()> {
    bind_snapshot(tx, tag, source, project, &mut policy.snapshot).await?;
    if policy.snapshot.tag_context.is_some() {
        policy.effective_digest = crate::policy::effective_digest(&policy.snapshot)?;
    }
    Ok(())
}

async fn bind_snapshot(
    tx: &mut Tx<'_>,
    tag: &str,
    source: Option<&str>,
    project: Option<&str>,
    snapshot: &mut RunPolicySnapshot,
) -> Result<()> {
    let Some(row) = sqlx::query(
        "SELECT c.* FROM supertag_v2_tag_context c
        JOIN supertag_v2_event_sources s ON c.source=s.id AND c.source_revision=s.revision
        JOIN supertag_v2_event_grants g ON g.tag_id=c.tag_id AND g.source=c.source
        WHERE c.tag_id=$1 AND c.project<>'' AND
        (c.source=$2 OR c.project=$3)",
    )
    .bind(tag)
    .bind(source.unwrap_or(""))
    .bind(project.unwrap_or(""))
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    let b = TagContextBinding {
        volume: row.try_get("volume")?,
        source: row.try_get("source")?,
        revision: row.try_get::<i64, _>("revision")? as u64,
        source_revision: row.try_get::<i64, _>("source_revision")? as u64,
        digest: row.try_get("digest")?,
        bytes: row.try_get::<i64, _>("bytes")? as u64,
        project: project.unwrap_or("").to_owned(),
    };
    if crate::artifact_volumes::tag_volume_in(tx, tag, None)
        .await?
        .as_ref()
        != Some(&b.volume)
    {
        // A stale mandate must not drop unrelated subscriptions in the same publication.
        return Ok(());
    }
    if source.is_some() && b.digest.is_empty() {
        return Ok(());
    }
    let manifest: Value = serde_json::from_str(&row.try_get::<String, _>("manifest")?)?;
    let mut items = Vec::new();
    if let Some(skills) = manifest["skills"].as_object() {
        for (name, digest) in skills {
            items.push(PolicyContextItem {
                item_id: name.clone(),
                item_key: format!("tag-context/{name}"),
                r#type: "supertag/skill".into(),
                version: 1,
                required: true,
                config_json:
                    json!({"reference":name,"version":b.revision.to_string(),"digest":digest})
                        .to_string(),
                ..Default::default()
            });
        }
    }
    if !items.is_empty() {
        snapshot.context_sets.push(ContextSet {
            set_id: "internal/tag-context".into(),
            name: "Tag Context".into(),
            revision: b.revision,
            items,
        });
    }
    snapshot.tag_context = Some(b);
    Ok(())
}

// A report is a new admission, but normally inherits the starter verbatim.
// Refresh only the portable files, and only within the original grant.
pub async fn refresh_report(tx: &mut Tx<'_>, report: &mut Run) -> Result<()> {
    let Some(old) = binding(report) else {
        return Ok(());
    };
    if old.project.is_empty() || !authorized(tx, report, true).await? {
        return Ok(());
    }
    let mut snapshot = report.policy_snapshot.clone().unwrap_or_default();
    snapshot
        .context_sets
        .retain(|s| s.set_id != "internal/tag-context");
    snapshot.tag_context = None;
    bind_snapshot(tx, &report.tag_id, None, Some(&old.project), &mut snapshot).await?;
    let Some(new) = &snapshot.tag_context else {
        return Ok(());
    };
    if new.source != old.source || new.revision == old.revision {
        return Ok(());
    }
    let digest = crate::policy::effective_digest(&snapshot)?;
    sqlx::query(
        "UPDATE supertag_v2_runs SET policy_snapshot=$1,policy_effective_digest=$2 WHERE run_id=$3",
    )
    .bind(snapshot.encode_to_vec())
    .bind(digest)
    .bind(&report.run_id)
    .execute(&mut **tx)
    .await?;
    *report = crate::store::bounded_run_in(tx, &report.run_id).await?;
    Ok(())
}

/// Offer a real choice only on the opening turn of a shared onboarding
/// Project. Reports, retries of later turns and delegated children do not
/// recursively restart onboarding.
pub async fn delegation_note(tx: &mut Tx<'_>, run: &Run, now: i64) -> Result<Option<String>> {
    let Some(b) = binding(run) else {
        return Ok(None);
    };
    if !b.digest.is_empty() || b.project.is_empty() {
        return Ok(None);
    }
    let enabled: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_tag_context c
         JOIN supertag_v2_projects p ON c.project=p.project_id AND c.tag_id=p.owner_tag_id
         WHERE c.tag_id=$1 AND c.source=$2 AND c.revision=$3 AND c.work_sessions=1
           AND p.starting_run_id=$4
           AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_sessions w WHERE w.starter_run_id=$4)",
    )
    .bind(&run.tag_id)
    .bind(&b.source)
    .bind(b.revision as i64)
    .bind(&run.run_id)
    .fetch_one(&mut **tx)
    .await?;
    if enabled == 0 || !authorized(tx, run, false).await? {
        return Ok(None);
    }
    let choices = crate::placement::onboarding_harnesses(tx, run, now).await?;
    if choices.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "Available Work Session harnesses for onboarding: {}. For a new ongoing responsibility, prefer splitting onboarding before doing the research yourself. When local procedure research can proceed independently of event setup, start one Work Session now using start_session. Choose a listed harness. Give the Worker the job and ownership of learning the procedure and contributing durable knowledge and native Skills via propose_tag_context. Keep event discovery, filter testing and subscription setup with the owner. Do not duplicate delegated research. Wait for the report, verify the contribution and account for any pending review before completing the Project. Work directly if the task cannot be split or the Worker is unavailable.",
        choices.join(", ")
    )))
}

pub async fn writable(tx: &mut Tx<'_>, run: &Run) -> Result<bool> {
    let Some(b) = binding(run) else {
        return Ok(false);
    };
    if b.project.is_empty()
        || crate::memories::external_origin(run)
        || crate::triggers::started_in(tx, run).await?
        || !matches!(
            crate::memories::turn_audience_in(tx, run).await?,
            Some(None)
        )
    {
        return Ok(false);
    }
    if !crate::work_sessions::reserved_session(&run.session_id) {
        return Ok(crate::projects::owner_session_project_in(tx, run)
            .await?
            .as_ref()
            == Some(&b.project));
    }
    // Membership alone is insufficient. Require an open child of this Tag's
    // actual owner Session, with its own recorded starter and current grant.
    let starter: Option<String> = sqlx::query_scalar(
        "SELECT r.starter_run_id FROM supertag_v2_work_session_runs r
         JOIN supertag_v2_work_sessions w ON r.work_session_id=w.work_session_id
         JOIN supertag_v2_tag_context c ON c.tag_id=w.tag_id AND c.project=w.project_id
         WHERE r.run_id=$1 AND w.work_session_id=$2 AND w.tag_id=$3 AND w.parent_tag_id=$3
           AND w.project_id=$4 AND c.source=$5 AND c.work_sessions=1 AND c.revision=$6
           AND w.closed_at_ms IS NULL AND r.kind=$7",
    )
    .bind(&run.run_id)
    .bind(&run.session_id)
    .bind(&run.tag_id)
    .bind(&b.project)
    .bind(&b.source)
    .bind(b.revision as i64)
    .bind(crate::work_sessions::CHILD)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(id) = starter else { return Ok(false) };
    let parent = crate::store::run_in(tx, &id).await?;
    Ok(parent.tag_id == run.tag_id
        && binding(&parent) == Some(b)
        && !crate::memories::external_origin(&parent)
        && !crate::triggers::started_in(tx, &parent).await?
        && crate::projects::owner_session_project_in(tx, &parent)
            .await?
            .as_ref()
            == Some(&b.project))
}

// A normal publication preserves the immutable snapshot of an admitted Run.
// Reconfiguration fences old readers. Writers always require the exact head.
async fn authorized(tx: &mut Tx<'_>, run: &Run, read: bool) -> Result<bool> {
    let b = binding(run).ok_or(StoreError::PermissionDenied)?;
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_tag_context c
        JOIN supertag_v2_event_sources s ON s.id=c.source AND s.revision=c.source_revision
        JOIN supertag_v2_event_grants g ON g.source=s.id AND g.tag_id=c.tag_id
        WHERE c.tag_id=$1 AND c.source=$2 AND (c.revision=$3 OR (CAST($5 AS BIGINT)=1 AND $3 BETWEEN c.allowed_from AND c.revision)) AND c.volume=$4 AND c.project<>''",
    )
    .bind(&run.tag_id)
    .bind(&b.source)
    .bind(b.revision as i64)
    .bind(&b.volume)
    .bind(i64::from(read))
    .fetch_one(&mut **tx)
    .await?;
    Ok(n == 1
        && crate::artifact_volumes::tag_volume_in(tx, &run.tag_id, None)
            .await?
            .as_ref()
            == Some(&b.volume))
}

pub async fn object(
    tx: &mut Tx<'_>,
    run: &Run,
    volume: &str,
    access: VolumeAccess,
    blob: &BlobReference,
) -> Result<String> {
    let b = binding(run).ok_or(StoreError::PermissionDenied)?;
    if volume != b.volume
        || !supertag_protocol::valid_sha256(&blob.sha256)
        || blob.byte_length > 131072
        || !authorized(tx, run, access == VolumeAccess::Read).await?
        || match access {
            VolumeAccess::Write => !writable(tx, run).await?,
            VolumeAccess::Read => b.digest != blob.sha256 || b.bytes != blob.byte_length,
            _ => true,
        }
    {
        return Err(StoreError::PermissionDenied);
    }
    Ok(format!(
        "{}/tag-context/{}/{}",
        crate::artifact_volumes::tag_root(&run.tag_id),
        b.source,
        blob.sha256
    ))
}

impl Store {
    pub async fn stage_context(
        &self,
        auth: &AttemptAccess,
        input: StageTagContextRequest,
    ) -> Result<TagContextResult> {
        let now = self.execution_now_ms();
        let a = auth.lease();
        let (mut tx, _) = self.write().await?;
        let row = owned(
            &mut tx,
            auth.host(),
            &a.run_id,
            &a.attempt_id,
            &a.lease_token,
        )
        .await?;
        let run = run_row(&row)?;
        let b = binding(&run).ok_or(StoreError::PermissionDenied)?;
        if run.state() != RunState::Running
            || !lease_is_live(&row, now)?
            || !writable(&mut tx, &run).await?
            || !authorized(&mut tx, &run, false).await?
        {
            return Err(StoreError::PermissionDenied);
        }
        if !supertag_protocol::valid_sha256(&input.digest)
            || input.bytes > 131072
            || input.bytes == 0
            || input.rationale.trim().is_empty()
            || input.rationale.len() > 1024
            || input.rationale.contains('\0')
            || input.manifest_json.len() > 16384
        {
            return Err(invalid("invalid Tag Context metadata"));
        }
        let manifest: Value =
            serde_json::from_str(&input.manifest_json).map_err(|_| invalid("invalid manifest"))?;
        let skills = manifest["skills"]
            .as_object()
            .ok_or_else(|| invalid("missing Skills"))?;
        if skills.len() > 16 {
            return Err(invalid("at most 16 learned Skills"));
        }
        for (name, digest) in skills {
            resource_id("Skill", name)?;
            if !digest
                .as_str()
                .and_then(|s| s.strip_prefix("sha256:"))
                .is_some_and(supertag_protocol::valid_sha256)
            {
                return Err(invalid("invalid Skill digest"));
            }
        }
        let inserted = sqlx::query(
            "INSERT INTO supertag_v2_tag_context_changes
        (attempt_id,tag_id,source,project,run_id,base,digest,bytes,manifest,reason,status,created_ms)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,'staged',$11)
        ON CONFLICT(attempt_id) DO NOTHING",
        )
        .bind(&a.attempt_id).bind(&run.tag_id).bind(&b.source).bind(&b.project).bind(&run.run_id)
        .bind(b.revision as i64).bind(&input.digest).bind(input.bytes as i64).bind(&input.manifest_json)
        .bind(&input.rationale).bind(now).execute(&mut *tx).await?;
        if inserted.rows_affected() == 0 {
            let previous: String = sqlx::query_scalar(
                "SELECT digest FROM supertag_v2_tag_context_changes WHERE attempt_id=$1",
            )
            .bind(&a.attempt_id)
            .fetch_one(&mut *tx)
            .await?;
            if previous != input.digest {
                return Err(invalid("only one proposal per turn"));
            }
        }
        tx.commit().await?;
        let result = json!({"staged":input.digest,"base":b.revision,"effective":"after success and any required review"});
        Ok(TagContextResult {
            json: result.to_string(),
        })
    }
}

async fn publish(tx: &mut Tx<'_>, row: &AnyRow, revision: i64) -> Result<()> {
    let updated = sqlx::query(
        "UPDATE supertag_v2_tag_context SET revision=revision+1,digest=$1,bytes=$2,manifest=$3
        WHERE tag_id=$4 AND source=$5 AND revision=$6 AND project<>''",
    )
    .bind(row.try_get::<String, _>("digest")?)
    .bind(row.try_get::<i64, _>("bytes")?)
    .bind(row.try_get::<String, _>("manifest")?)
    .bind(row.try_get::<String, _>("tag_id")?)
    .bind(row.try_get::<String, _>("source")?)
    .bind(revision)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(StoreError::Conflict("stale Tag Context".into()));
    }
    Ok(())
}

pub async fn finish(tx: &mut Tx<'_>, run: &Run, attempt: &str) -> Result<()> {
    let Some(row) = sqlx::query(
        "SELECT * FROM supertag_v2_tag_context_changes WHERE attempt_id=$1 AND status='staged'",
    )
    .bind(attempt)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    let status = if run.state() != RunState::Succeeded {
        "discarded"
    } else if !authorized(tx, run, false).await? || !writable(tx, run).await? {
        "stale"
    } else {
        let auto: i64 = sqlx::query_scalar(
            "SELECT auto_publish FROM supertag_v2_tag_context WHERE tag_id=$1 AND source=$2",
        )
        .bind(&run.tag_id)
        .bind(row.try_get::<String, _>("source")?)
        .fetch_one(&mut **tx)
        .await?;
        if auto == 1 {
            publish(tx, &row, row.try_get("base")?).await?;
            "published"
        } else {
            "pending"
        }
    };
    sqlx::query("UPDATE supertag_v2_tag_context_changes SET status=$1 WHERE attempt_id=$2")
        .bind(status)
        .bind(attempt)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

impl Store {
    pub async fn tag_context(&self, input: TagContextRequest) -> Result<TagContextResult> {
        let (mut tx, _) = self.write().await?;
        let tag = &input.tag_id;
        let source = &input.source;
        resource_id("source", source)?;
        let existing =
            sqlx::query("SELECT * FROM supertag_v2_tag_context WHERE tag_id=$1 AND source=$2")
                .bind(tag)
                .bind(source)
                .fetch_optional(&mut *tx)
                .await?;
        let rev = existing
            .as_ref()
            .map(|r| r.try_get::<i64, _>("revision"))
            .transpose()?
            .unwrap_or(0);
        if input.action != "inspect" && input.revision != rev as u64 {
            return Err(StoreError::Conflict("stale Tag Context revision".into()));
        }
        match input.action.as_str() {
            "configure" | "configure-workers" => {
                resource_id("Project", &input.project)?;
                let v = crate::artifact_volumes::tag_volume_in(&mut tx, tag, None)
                    .await?
                    .ok_or_else(|| invalid("configure a Tag Volume first"))?;
                let sr = source_revision(&mut tx, tag, source).await?;
                let changed = sqlx::query(
                    "INSERT INTO supertag_v2_tag_context(tag_id,source,project,volume,source_revision,revision,auto_publish,work_sessions,digest,bytes,manifest)
              VALUES($1,$2,$3,$4,$5,1,$6,$7,'',0,'{}')
              ON CONFLICT(tag_id,source) DO UPDATE SET project=excluded.project,work_sessions=excluded.work_sessions,auto_publish=excluded.auto_publish,
              allowed_from=supertag_v2_tag_context.revision+1,
              revision=supertag_v2_tag_context.revision+1,source_revision=excluded.source_revision
              WHERE supertag_v2_tag_context.volume=excluded.volume",
                )
              .bind(tag).bind(source).bind(&input.project).bind(&v).bind(sr).bind(i64::from(input.auto_publish)).bind(i64::from(input.action=="configure-workers")).execute(&mut *tx).await?;
                if changed.rows_affected() == 0 {
                    return Err(invalid("Tag Volume changed"));
                }
            }
            "disable" if rev > 0 => {
                sqlx::query("UPDATE supertag_v2_tag_context SET project='',work_sessions=0,auto_publish=0,revision=revision+1 WHERE tag_id=$1 AND source=$2")
                .bind(tag).bind(source).execute(&mut *tx).await?;
            }
            "approve" | "restore" | "reject" => {
                let head = existing.ok_or_else(|| invalid("unknown Tag Context"))?;
                if source_revision(&mut tx, tag, source).await?
                    != head.try_get::<i64, _>("source_revision")?
                    || crate::artifact_volumes::tag_volume_in(&mut tx, tag, None).await?
                        != Some(head.try_get("volume")?)
                {
                    return Err(invalid("renew mandate first"));
                }
                let row=sqlx::query("SELECT * FROM supertag_v2_tag_context_changes WHERE tag_id=$1 AND source=$2 AND attempt_id=$3")
              .bind(tag).bind(source).bind(&input.candidate).fetch_optional(&mut *tx).await?.ok_or_else(||invalid("unknown candidate"))?;
                let status: String = row.try_get("status")?;
                if input.action == "restore" {
                    if status != "published" {
                        return Err(invalid("only published revisions can be restored"));
                    }
                    publish(&mut tx, &row, rev).await?;
                    sqlx::query("INSERT INTO supertag_v2_tag_context_changes(attempt_id,tag_id,source,project,run_id,base,digest,bytes,manifest,reason,status,created_ms)
                    SELECT $1,tag_id,source,project,run_id,$2,digest,bytes,manifest,$3,status,$4 FROM supertag_v2_tag_context_changes WHERE attempt_id=$5")
                    .bind(uuid::Uuid::new_v4().to_string()).bind(rev).bind(format!("Restored {}",input.candidate)).bind(self.execution_now_ms()).bind(&input.candidate)
                    .execute(&mut *tx).await?;
                } else {
                    if status != "pending" {
                        return Err(invalid("expected a pending proposal"));
                    }
                    let status = if input.action == "approve" {
                        if row.try_get::<i64, _>("base")? != rev {
                            return Err(invalid("stale candidate"));
                        }
                        publish(&mut tx, &row, rev).await?;
                        "published"
                    } else {
                        "rejected"
                    };
                    sqlx::query(
                        "UPDATE supertag_v2_tag_context_changes SET status=$1 WHERE attempt_id=$2",
                    )
                    .bind(status)
                    .bind(&input.candidate)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            "inspect" => {}
            _ => return Err(invalid("unknown Tag Context operation")),
        }
        let r = sqlx::query("SELECT * FROM supertag_v2_tag_context WHERE tag_id=$1 AND source=$2")
            .bind(tag)
            .bind(source)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| invalid("unknown Tag Context"))?;
        let authorized = !r.try_get::<String, _>("project")?.is_empty()
            && match source_revision(&mut tx, tag, source).await {
                Ok(sr) => sr == r.try_get::<i64, _>("source_revision")?,
                Err(StoreError::PermissionDenied) => false,
                Err(e) => return Err(e),
            }
            && crate::artifact_volumes::tag_volume_in(&mut tx, tag, None).await?
                == Some(r.try_get("volume")?);
        let mut history = vec![];
        let changes = sqlx::query(
            "SELECT * FROM supertag_v2_tag_context_changes WHERE tag_id=$1 AND source=$2
             ORDER BY created_ms DESC LIMIT 20",
        )
        .bind(tag)
        .bind(source)
        .fetch_all(&mut *tx)
        .await?;
        for h in changes {
            history.push(json!({"candidate":h.try_get::<String,_>("attempt_id")?,"run":h.try_get::<String,_>("run_id")?,
            "project":h.try_get::<String,_>("project")?,"base":h.try_get::<i64,_>("base")?,
            "digest":h.try_get::<String,_>("digest")?,"bytes":h.try_get::<i64,_>("bytes")?,
            "manifest":serde_json::from_str::<Value>(&h.try_get::<String,_>("manifest")?)?,
            "status":h.try_get::<String,_>("status")?,"reason":h.try_get::<String,_>("reason")?,"created_ms":h.try_get::<i64,_>("created_ms")?}));
        }
        let digest: String = r.try_get("digest")?;
        let result = json!({"authorized":authorized,"tag":tag,"source":source,"project":r.try_get::<String,_>("project")?,
        "work_sessions":r.try_get::<i64,_>("work_sessions")?==1,
        "auto_publish":r.try_get::<i64,_>("auto_publish")?==1,"volume":r.try_get::<String,_>("volume")?,
        "source_revision":r.try_get::<i64,_>("source_revision")?,"revision":r.try_get::<i64,_>("revision")?,
        "manifest":serde_json::from_str::<Value>(&r.try_get::<String,_>("manifest")?)?,"digest":digest,
        "bytes":r.try_get::<i64,_>("bytes")?,"history":history,"prefix":format!("{}/tag-context/{source}",crate::artifact_volumes::tag_root(tag))});
        tx.commit().await?;
        Ok(TagContextResult {
            json: result.to_string(),
        })
    }
}
