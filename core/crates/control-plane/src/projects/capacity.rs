//! A refusal reserves a place in line. Only an admitted owner turn reserves
//! wake capacity, and only start_work_session can allocate a new Work Session.
use super::*;

pub(crate) async fn wait_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    run: &Run,
    order: i64,
) -> Result<()> {
    // Repeated calls from this Run keep its place. A wake that loses the
    // admission race joins the tail with a new source and notice identity.
    sqlx::query(
        "INSERT INTO supertag_v2_work_session_capacity
            (project_id, tag_id, session_id, source_run_id, wait_order)
         SELECT project_id, owner_tag_id, session_id, $2, $3 FROM supertag_v2_projects
         WHERE project_id=$1 AND status IN ($4,$5)
         ON CONFLICT(project_id) DO UPDATE SET
            source_run_id=excluded.source_run_id, wait_order=excluded.wait_order,
            reported_blocked=0, wake_run_id=NULL
         WHERE supertag_v2_work_session_capacity.source_run_id<>excluded.source_run_id",
    )
    .bind(id)
    .bind(&run.run_id)
    .bind(order)
    .bind(ProjectStatus::Working as i64)
    .bind(ProjectStatus::Blocked as i64)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn clear_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM supertag_v2_work_session_capacity WHERE project_id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

// New input supersedes a wait, but an already queued wake still counts
// against the Tag until it delegates or settles.
pub(super) async fn supersede_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<()> {
    sqlx::query(
        "DELETE FROM supertag_v2_work_session_capacity
         WHERE project_id=$1 AND wake_run_id IS NULL",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn blocked_in(tx: &mut Transaction<'_, Any>, id: &str, run: &str) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE supertag_v2_work_session_capacity SET reported_blocked=1
         WHERE project_id=$1 AND source_run_id=$2",
    )
    .bind(id)
    .bind(run)
    .execute(&mut **tx)
    .await?;
    if changed.rows_affected() == 0 {
        clear_in(tx, id).await?;
    }
    Ok(())
}

pub(super) async fn pending_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_work_session_capacity w
         LEFT JOIN supertag_v2_runs r ON r.run_id=w.wake_run_id
         WHERE w.project_id=$1 AND (w.wake_run_id IS NULL OR r.state NOT IN ($2,$3,$4))",
    )
    .bind(id)
    .bind(RunState::Succeeded as i64)
    .bind(RunState::Failed as i64)
    .bind(RunState::Cancelled as i64)
    .fetch_one(&mut **tx)
    .await?;
    Ok(count != 0)
}

// The Store write lock spans reconciliation, counting existing wakes, FIFO
// selection and notice insertion. Never count a settled reservation against
// an older waiter, even if the reservation appears later in the queue.
pub(super) async fn sweep_in(tx: &mut Transaction<'_, Any>, now: i64) -> Result<()> {
    sqlx::query(
        "DELETE FROM supertag_v2_work_session_capacity
         WHERE EXISTS (SELECT 1 FROM supertag_v2_runs r
            WHERE r.run_id=supertag_v2_work_session_capacity.wake_run_id
              AND r.state IN ($1,$2,$3))
         OR EXISTS (SELECT 1 FROM supertag_v2_runs r
            WHERE r.run_id=supertag_v2_work_session_capacity.source_run_id AND r.state=$3)",
    )
    .bind(RunState::Succeeded as i64)
    .bind(RunState::Failed as i64)
    .bind(RunState::Cancelled as i64)
    .execute(&mut **tx)
    .await?;

    let waits = sqlx::query(
        "SELECT w.*, p.status FROM supertag_v2_work_session_capacity w
         JOIN supertag_v2_projects p ON p.project_id=w.project_id
            AND p.owner_tag_id=w.tag_id AND p.session_id=w.session_id
         WHERE w.wake_run_id IS NULL AND p.paused_at_ms IS NULL
           AND NOT EXISTS (
             SELECT 1 FROM supertag_v2_project_runs link
             JOIN supertag_v2_runs r ON r.run_id=link.run_id
             WHERE link.project_id=w.project_id
               AND (r.state IN ($1,$2,$3,$4) OR r.cleanup_pending=1))
         ORDER BY w.wait_order",
    )
    .bind(RunState::Queued as i64)
    .bind(RunState::Claimed as i64)
    .bind(RunState::Running as i64)
    .bind(RunState::Uncertain as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut available = BTreeMap::new();
    for row in waits {
        let status: i64 = row.try_get("status")?;
        if status != ProjectStatus::Working as i64
            && !(status == ProjectStatus::Blocked as i64
                && row.try_get::<i64, _>("reported_blocked")? == 1)
        {
            continue;
        }
        let tag: String = row.try_get("tag_id")?;
        let slots = match available.entry(tag.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let (open, limit) = crate::work_sessions::open_count_in(tx, &tag).await?;
                let outstanding: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM supertag_v2_work_session_capacity
                     WHERE tag_id=$1 AND wake_run_id IS NOT NULL",
                )
                .bind(&tag)
                .fetch_one(&mut **tx)
                .await?;
                entry.insert(i64::from(limit) - i64::from(open) - outstanding)
            }
        };
        if *slots <= 0 {
            continue;
        }
        let id: String = row.try_get("project_id")?;
        let mut record = get_in(tx, &id).await?;
        if limits::admission_blocker(&record.limits, timestamp(now)?).is_some()
            || independent_wait_in(tx, &record.value).await?
            || !delegation::capacity_in(tx, &record, now).await?
        {
            continue;
        }
        // A policy change can refuse one owner's turn. Leave it waiting
        // without rolling back reconciliation for every other Project.
        let mut wake = tx.begin().await?;
        record.change_status(ProjectStatus::Working, now);
        record.value.idle_since_ms = None;
        record.idle_wake_count = 0;
        save_in(&mut wake, &record).await?;
        let key = format!("capacity:{}", row.try_get::<i64, _>("wait_order")?);
        match internal_turn_in(
            &mut wake,
            &record,
            &key,
            "Work Session capacity is available again. Retry start_session if the Project still needs that work. The Tag's limit still applies.",
            "idle",
            now,
        )
        .await
        {
            Ok(()) => {}
            Err(
                StoreError::FailedPrecondition(_)
                | StoreError::PermissionDenied
                | StoreError::InvalidArgument(_)
                | StoreError::NotFound(_),
            ) => {
                wake.rollback().await?;
                continue;
            }
            Err(error) => return Err(error),
        }
        sqlx::query(
            "UPDATE supertag_v2_work_session_capacity SET wake_run_id=(
                SELECT run_id FROM supertag_v2_project_notices
                WHERE project_id=$1 AND notice_key=$2)
             WHERE project_id=$1",
        )
        .bind(&id)
        .bind(key)
        .execute(&mut *wake)
        .await?;
        wake.commit().await?;
        *slots -= 1;
    }
    Ok(())
}
