//! Operator and client actions shown in the parent conversation. Only the transaction
//! that changes state records an action, so a retry never duplicates it.
use super::*;

/// A newer child retires the prior child's approval wait. Only the decision path may
/// resume it: an ordinary message must neither replace the wait nor carry the grant.
pub(crate) async fn require_message_allowed_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
) -> Result<()> {
    if crate::approvals::run_waits_in(tx, run_id).await?
        || crate::approvals::pending_for_run_in(tx, run_id)
            .await?
            .is_some()
    {
        return Err(StoreError::FailedPrecondition(
            "this Work Session is waiting for an approval decision".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn record_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    work_session_id: &str,
    run_id: &str,
    actor: &str,
    action: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO supertag_v2_work_session_interventions
         (created_order, work_session_id, run_id, actor, action, at_ms)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(order)
    .bind(work_session_id)
    .bind(run_id)
    .bind(actor)
    .bind(action)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn recent_in(
    tx: &mut Transaction<'_, Any>,
    work_session_id: &str,
    principal: &str,
) -> Result<Vec<WorkSessionIntervention>> {
    let visible = crate::store::sees_owner_sql("a.owner", "$2");
    let rows = sqlx::query(&format!(
        "SELECT i.actor, i.action, i.run_id, i.at_ms
         FROM supertag_v2_work_session_interventions i
         JOIN supertag_v2_run_audience a ON a.run_id=i.run_id
         WHERE i.work_session_id=$1 AND {visible}
         ORDER BY i.created_order DESC LIMIT 20"
    ))
    .bind(work_session_id)
    .bind(principal)
    .fetch_all(&mut **tx)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(WorkSessionIntervention {
                actor: row.try_get("actor")?,
                action: row.try_get("action")?,
                run_id: row.try_get("run_id")?,
                at_ms: row.try_get("at_ms")?,
            })
        })
        .collect()
}
