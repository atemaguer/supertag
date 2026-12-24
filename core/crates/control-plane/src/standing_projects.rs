//! A duty lives on a Role. Resolve its recipient at admission, in the same transaction
//! that accepts the event. The standing Projects table now contains only upgrade history.

use crate::maintenance::{self, Failures, settle};
use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::*;
use uuid::Uuid;

use crate::store::{Result, system_now_ms};

/// Compare Tag IDs in Rust so the choice is independent of the database collation.
/// Only one active holder handles a shared event, even when several Tags qualify.
async fn recipient_in(
    tx: &mut Transaction<'_, Any>,
    role_id: &str,
    responsibility_id: &str,
) -> Result<Option<String>> {
    let payload: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT payload FROM supertag_v2_roles WHERE role_id=$1 AND status=$2")
            .bind(role_id)
            .bind(RoleStatus::Active as i64)
            .fetch_optional(&mut **tx)
            .await?;
    let Some(payload) = payload else {
        return Ok(None);
    };
    let role: Role = crate::policy::decode(&payload)?;
    if !role
        .responsibilities
        .iter()
        .any(|d| d.id == responsibility_id && d.standing && !d.paused)
    {
        return Ok(None);
    }
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT a.tag_id FROM supertag_v2_role_assignments a
         JOIN supertag_v2_tags t ON t.tag_id=a.tag_id
         WHERE a.role_id=$1 AND a.status=$2 AND t.retired_at_ms IS NULL",
    )
    .bind(role_id)
    .bind(RoleAssignmentStatus::Active as i64)
    .fetch_all(&mut **tx)
    .await?;
    Ok(tags.into_iter().min())
}

pub(crate) async fn holder_in(
    tx: &mut Transaction<'_, Any>,
    role_id: &str,
    responsibility_id: &str,
) -> Result<Option<String>> {
    // Never dispatch through both a legacy Project and a duty. Unresolved links
    // are released by maintenance after the operator closes the old Projects.
    let legacy: Option<String> = sqlx::query_scalar(
        "SELECT project_id FROM supertag_v2_standing_projects
         WHERE role_id=$1 AND responsibility_id=$2 AND released_at_ms IS NULL LIMIT 1",
    )
    .bind(role_id)
    .bind(responsibility_id)
    .fetch_optional(&mut **tx)
    .await?;
    if legacy.is_some() {
        return Ok(None);
    }
    recipient_in(tx, role_id, responsibility_id).await
}

/// Never infer a link from an outcome or owner. Migrate event sources in place,
/// retaining their identities, delivery history, next occurrence and fire receipts.
pub(crate) async fn migrate_in(tx: &mut Transaction<'_, Any>) -> Result<()> {
    let now = system_now_ms();
    let links = sqlx::query(
        "SELECT s.*, p.status, p.runtime_actions,
         CASE WHEN p.budget_limit_minor IS NOT NULL OR p.deadline_ms IS NOT NULL
           OR p.paused_at_ms IS NOT NULL OR p.workspace IS NOT NULL OR p.instructions<>''
           OR p.notification_run_id IS NOT NULL OR p.owner_tag_id<>s.tag_id OR p.ongoing<>1
           OR EXISTS (SELECT 1 FROM supertag_v2_project_tasks WHERE project_id=s.project_id AND state NOT IN (4,5))
           OR EXISTS (SELECT 1 FROM supertag_v2_schedules WHERE project_id=s.project_id
               AND (audience_principal IS NOT NULL OR state=1 OR tag_id<>s.tag_id))
           OR EXISTS (SELECT 1 FROM supertag_v2_triggers WHERE project_id=s.project_id
               AND (dedupe IS NULL OR tag_id<>s.tag_id))
           OR EXISTS (SELECT 1 FROM supertag_v2_standing_projects other
               WHERE other.role_id=s.role_id AND other.responsibility_id=s.responsibility_id
               AND other.project_id<>s.project_id AND other.released_at_ms IS NULL)
           THEN 1 ELSE 0 END AS needs_review
         FROM supertag_v2_standing_projects s JOIN supertag_v2_projects p USING(project_id)
         WHERE s.released_at_ms IS NULL ORDER BY s.project_id",
    )
    .fetch_all(&mut **tx)
    .await?;
    for row in links {
        let project: String = row.try_get("project_id")?;
        let role: String = row.try_get("role_id")?;
        let id: String = row.try_get("responsibility_id")?;
        let tag: String = row.try_get("tag_id")?;
        let status: i64 = row.try_get("status")?;
        if status == ProjectStatus::Completed as i64 || status == ProjectStatus::Cancelled as i64 {
            continue;
        }
        let actions: Vec<String> =
            serde_json::from_str(&row.try_get::<String, _>("runtime_actions")?)?;
        let issue = if status != ProjectStatus::Working as i64
            || row.try_get::<i64, _>("needs_review")? != 0
        {
            Some(
                "check multiple owners, Project settings, unfinished work, audience or missing Trigger deduplication",
            )
        } else if recipient_in(tx, &role, &id).await?.as_ref() != Some(&tag) {
            Some("check the active Role, duty and recipient")
        } else if !crate::store::owner_runtime_actions_in(tx, &tag)
            .await
            .is_ok_and(|current| current.iter().all(|a| actions.contains(a)))
        {
            Some("check the Project's allowed actions")
        } else {
            None
        };
        if let Some(reason) = issue {
            sqlx::query(
                "UPDATE supertag_v2_standing_projects SET migration_issue=$1 WHERE project_id=$2",
            )
            .bind(reason)
            .bind(&project)
            .execute(&mut **tx)
            .await?;
            // terminal-safe: escape identifiers in the upgrade diagnostic.
            eprintln!(
                "Duty {role:?}/{id:?} needs review for Project {project:?}: {reason}. Close it before routing new events."
            );
            sqlx::query("UPDATE supertag_v2_schedules SET state=$1,updated_at_ms=$2,revision=revision+1 WHERE project_id=$3 AND state IN ($4,$5)")
                .bind(crate::schedules::PAUSED).bind(now).bind(&project).bind(crate::schedules::ACTIVE).bind(crate::schedules::STAGED)
                .execute(&mut **tx).await?;
            sqlx::query("UPDATE supertag_v2_triggers SET enabled=0,revision=revision+1,updated_at_ms=$1 WHERE project_id=$2 AND enabled=1")
                .bind(now).bind(&project).execute(&mut **tx).await?;
            continue;
        }
        sqlx::query(
            "UPDATE supertag_v2_trigger_deliveries SET role_id=$1,responsibility_id=$2
            WHERE trigger_id IN (SELECT trigger_id FROM supertag_v2_triggers WHERE project_id=$3)",
        )
        .bind(&role)
        .bind(&id)
        .bind(&project)
        .execute(&mut **tx)
        .await?;
        sqlx::query("UPDATE supertag_v2_triggers SET role_id=$1,responsibility_id=$2,
            project_id=NULL,session_id=NULL,revision=revision+1,updated_at_ms=$3 WHERE project_id=$4")
            .bind(&role).bind(&id).bind(now).bind(&project).execute(&mut **tx).await?;
        // A pre-upgrade duty has no configured limits. Hold the occurrence
        // until an operator supplies one and resumes the Schedule. Otherwise
        // a one-off could be consumed while the old Project is still draining.
        let changed = sqlx::query(
            "UPDATE supertag_v2_schedules SET role_id=$1,responsibility_id=$2,
            project_id=NULL,session_id=$3,updated_at_ms=$4,revision=revision+1,state=$5
            WHERE project_id=$6 AND state IN ($5,$7)",
        )
        .bind(&role)
        .bind(&id)
        .bind(format!("trigger/duty/{}", Uuid::new_v4()))
        .bind(now)
        .bind(crate::schedules::PAUSED)
        .bind(&project)
        .bind(crate::schedules::ACTIVE)
        .execute(&mut **tx)
        .await?;
        if changed.rows_affected() > 0 {
            // terminal-safe: escape identifiers in the upgrade diagnostic.
            eprintln!(
                "Duty {role:?}/{id:?} inherited paused Schedules from Project {project:?}. Set duty limits and resume them after outstanding work finishes."
            );
        }
    }
    drain_in(tx, now).await
}

pub(crate) async fn drain_in(tx: &mut Transaction<'_, Any>, now: i64) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT s.project_id FROM supertag_v2_standing_projects s JOIN supertag_v2_projects p USING(project_id)
         WHERE s.released_at_ms IS NULL AND (s.migration_issue IS NULL OR p.status IN ($1,$2))
         AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs pr JOIN supertag_v2_runs r USING(run_id)
             WHERE pr.project_id=s.project_id AND (r.state IN ($3,$4,$5,$6) OR r.cleanup_pending<>0))
         ORDER BY s.project_id",
    )
    .bind(ProjectStatus::Completed as i64)
    .bind(ProjectStatus::Cancelled as i64)
    .bind(RunState::Queued as i64)
    .bind(RunState::Claimed as i64)
    .bind(RunState::Running as i64)
    .bind(RunState::Uncertain as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut failures = Failures::load_in(tx, maintenance::STANDING_PROJECTS).await?;
    for id in ids {
        if failures.waiting(&id, now) {
            continue;
        }
        settle!(failures, tx, &id, now, |step| release_in(step, &id, now));
    }
    Ok(())
}

async fn release_in(tx: &mut Transaction<'_, Any>, id: &str, now: i64) -> Result<()> {
    let project = crate::projects::project_in(tx, id).await?;
    if !matches!(
        project.status(),
        ProjectStatus::Completed | ProjectStatus::Cancelled
    ) && Box::pin(crate::project_overview::completion_blockers_in(
        tx, &project, now, false,
    ))
    .await?
    .is_some()
    {
        // A quiet Run queue does not mean a pending decision or delivery is settled.
        return Ok(());
    }
    crate::projects::close_in(tx, id, "Standing responsibility moved to its Role.", now).await?;
    sqlx::query("UPDATE supertag_v2_standing_projects SET released_at_ms=$1 WHERE project_id=$2")
        .bind(now)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
