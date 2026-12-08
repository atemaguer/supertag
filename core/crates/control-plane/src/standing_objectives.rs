//! Standing responsibilities: for every Tag that holds a Role, one open, ongoing Objective per
//! standing responsibility of the Role. Each write that changes a Role or who holds it reconciles
//! in its own transaction, so there is no separate worker. A link row names the Objective by
//! Role and responsibility ID, which makes reconciling twice change nothing.

use std::collections::BTreeMap;

use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::*;
use uuid::Uuid;

use crate::store::Result;

/// Opens the Objectives `tag_id` should have and closes the ones it no longer should. A new
/// Objective is created by `principal`, the one who changed the Role or its holders.
pub(crate) async fn reconcile_tag_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    tag_id: &str,
    now_ms: i64,
) -> Result<()> {
    let role_ids: Vec<String> = sqlx::query_scalar(
        "SELECT a.role_id FROM supertag_v2_role_assignments a
         JOIN supertag_v2_roles r ON a.role_id=r.role_id
         JOIN supertag_v2_tags t ON a.tag_id=t.tag_id
         WHERE a.tag_id=$1 AND a.status=$2 AND r.status=$3 AND t.retired_at_ms IS NULL
         ORDER BY a.role_id",
    )
    .bind(tag_id)
    .bind(RoleAssignmentStatus::Active as i64)
    .bind(RoleStatus::Active as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut wanted = BTreeMap::new();
    for role_id in role_ids {
        let role = crate::policy::role_in(tx, &role_id).await?;
        for item in role
            .responsibilities
            .into_iter()
            .filter(|item| item.standing)
        {
            wanted.insert((role_id.clone(), item.id), item.text);
        }
    }
    let held = sqlx::query(
        "SELECT objective_id,role_id,responsibility_id FROM supertag_v2_standing_objectives
         WHERE tag_id=$1 AND released_at_ms IS NULL ORDER BY role_id,responsibility_id",
    )
    .bind(tag_id)
    .fetch_all(&mut **tx)
    .await?;
    for row in held {
        let key: (String, String) = (row.try_get("role_id")?, row.try_get("responsibility_id")?);
        if wanted.remove(&key).is_some() {
            continue;
        }
        let objective_id: String = row.try_get("objective_id")?;
        crate::objectives::close_in(
            tx,
            &objective_id,
            &format!(
                "Tag {tag_id} no longer holds standing responsibility {} of Role {}.",
                key.1, key.0
            ),
            now_ms,
        )
        .await?;
        sqlx::query(
            "UPDATE supertag_v2_standing_objectives SET released_at_ms=$1 WHERE objective_id=$2",
        )
        .bind(now_ms)
        .bind(&objective_id)
        .execute(&mut **tx)
        .await?;
    }
    for ((role_id, responsibility_id), text) in wanted {
        let objective_id = Uuid::new_v4().to_string();
        let order = crate::objectives::next_order(tx).await?;
        Box::pin(crate::objectives::create_objective_in(
            tx,
            order,
            now_ms,
            principal,
            &CreateObjectiveRequest {
                operation_id: objective_id.clone(),
                objective_id: objective_id.clone(),
                owner_tag_id: tag_id.into(),
                outcome: text,
                ongoing: true,
                ..Default::default()
            },
            None,
        ))
        .await?;
        sqlx::query(
            "INSERT INTO supertag_v2_standing_objectives
             (objective_id,tag_id,role_id,responsibility_id) VALUES ($1,$2,$3,$4)",
        )
        .bind(&objective_id)
        .bind(tag_id)
        .bind(&role_id)
        .bind(&responsibility_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Reconciles every Tag that holds `role_id` or still has one of its standing Objectives open.
pub(crate) async fn reconcile_role_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    role_id: &str,
    now_ms: i64,
) -> Result<()> {
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT tag_id FROM supertag_v2_role_assignments WHERE role_id=$1 AND status=$2
         UNION
         SELECT tag_id FROM supertag_v2_standing_objectives
         WHERE role_id=$1 AND released_at_ms IS NULL
         ORDER BY tag_id",
    )
    .bind(role_id)
    .bind(RoleAssignmentStatus::Active as i64)
    .fetch_all(&mut **tx)
    .await?;
    for tag in tags {
        reconcile_tag_in(tx, principal, &tag, now_ms).await?;
    }
    Ok(())
}
