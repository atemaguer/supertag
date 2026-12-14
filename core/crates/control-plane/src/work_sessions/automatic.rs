//! An approval resumes the exact child under its original starter's pool, while the grants the
//! decision was made under still hold.
use super::*;
use crate::store::{current_work_policy_in, next_order, run_in};

pub(crate) async fn continue_in(
    tx: &mut Transaction<'_, Any>,
    source: &Run,
    prompt: &str,
    now: i64,
) -> Result<()> {
    let Some(row)=sqlx::query("SELECT w.*,k.starter_run_id AS source_starter FROM supertag_v2_work_sessions w JOIN supertag_v2_work_session_runs k ON k.run_id=w.latest_run_id AND k.kind=1 JOIN supertag_v2_runs t ON t.run_id=k.run_id WHERE k.run_id=$1 AND w.closed_at_ms IS NULL AND t.state=3 AND t.cleanup_pending=0 AND EXISTS (SELECT 1 FROM supertag_v2_work_session_reports r WHERE r.child_run_id=k.run_id)")
  .bind(&source.run_id).fetch_optional(&mut **tx).await? else {return Ok(())};
    let session: String = row.try_get("work_session_id")?;
    let project: Option<String> = row.try_get("project_id")?;
    let starter = run_in(tx, &row.try_get::<String, _>("source_starter")?).await?;
    if let Some(id) = &project {
        let state = sqlx::query(
            "SELECT status,paused_at_ms,deadline_ms FROM supertag_v2_projects WHERE project_id=$1",
        )
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
        if matches!(state.try_get::<i64, _>("status")?, 5 | 6)
            || state.try_get::<Option<i64>, _>("paused_at_ms")?.is_some()
            || state
                .try_get::<Option<i64>, _>("deadline_ms")?
                .is_some_and(|deadline| deadline <= now)
        {
            return Ok(());
        }
    }
    let open:i64=sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_work_sessions w JOIN supertag_v2_runs t ON t.run_id=w.latest_run_id WHERE w.parent_tag_id=$1 AND w.parent_session_id=$2 AND (t.state IN (1,2,6,7) OR t.cleanup_pending=1)")
  .bind(&starter.tag_id).bind(&starter.session_id).fetch_one(&mut **tx).await?;
    if open >= max_work_sessions_in(tx, &starter.tag_id, None).await? as i64 {
        return Ok(());
    }
    let current = Box::pin(current_work_policy_in(
        tx,
        source,
        &starter,
        project.as_deref(),
    ))
    .await;
    match current {
        Ok(current) if continuation::same_grants(source, &current) => {}
        Ok(_)
        | Err(
            StoreError::PermissionDenied
            | StoreError::NotFound(_)
            | StoreError::FailedPrecondition(_)
            | StoreError::InvalidArgument(_),
        ) => {
            return stop_in(
                tx,
                source,
                &starter,
                &session,
                project.as_deref(),
                "permissions",
                now,
            )
            .await;
        }
        Err(error) => return Err(error),
    }
    let limits = match crate::budget_pool::child_in(
        tx,
        &starter,
        project.as_deref(),
        source.execution_limits.as_ref(),
    )
    .await
    {
        Ok(value) => value,
        Err(StoreError::FailedPrecondition(_)) => {
            return stop_in(
                tx,
                source,
                &starter,
                &session,
                project.as_deref(),
                "budget",
                now,
            )
            .await;
        }
        Err(error) => return Err(error),
    };
    let order = next_order(tx).await?;
    let mut next = insert_run_from_snapshot(tx, order, source, &session, prompt).await?;
    crate::budget_pool::set_in(tx, &mut next, limits).await?;
    sqlx::query("INSERT INTO supertag_v2_work_session_runs (run_id,work_session_id,kind,starter_run_id) VALUES ($1,$2,1,$3)").bind(&next.run_id).bind(&session).bind(&starter.run_id).execute(&mut **tx).await?;
    if let Some(id) = project {
        sqlx::query(
            "INSERT INTO supertag_v2_project_runs (run_id,project_id,kind) VALUES ($1,$2,'work')",
        )
        .bind(&next.run_id)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query("UPDATE supertag_v2_work_sessions SET latest_run_id=$1 WHERE work_session_id=$2")
        .bind(&next.run_id)
        .bind(&session)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE supertag_v2_approval_waits SET continuation_run_id=$1 WHERE run_id=$2 AND continuation_run_id IS NULL").bind(&next.run_id).bind(&source.run_id).execute(&mut **tx).await?;
    crate::approvals::admit_decision_in(tx, &next, &source.run_id, now).await
}

async fn stop_in(
    tx: &mut Transaction<'_, Any>,
    source: &Run,
    starter: &Run,
    session: &str,
    project: Option<&str>,
    reason: &str,
    now: i64,
) -> Result<()> {
    let order = next_order(tx).await?;
    let prompt = format!(
        "The Work Session ({session}) was not continued after the operator's approval decision because its {reason} changed or no longer permits new work. Report this to the person directing the parent Session. Do not retry the approved action from this notice."
    );
    let mut notice =
        insert_run_from_snapshot(tx, order, starter, &starter.session_id, &prompt).await?;
    let limits =
        crate::budget_pool::owed_in(tx, starter, project, starter.execution_limits.as_ref())
            .await?;
    crate::budget_pool::set_in(tx, &mut notice, limits).await?;
    sqlx::query("UPDATE supertag_v2_runs SET allowed_actions='[]' WHERE run_id=$1")
        .bind(&notice.run_id)
        .execute(&mut **tx)
        .await?;
    if let Some(id) = project {
        sqlx::query(
            "INSERT INTO supertag_v2_project_runs (run_id,project_id,kind) VALUES ($1,$2,'notice')",
        )
        .bind(&notice.run_id)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO supertag_v2_work_session_runs (run_id,work_session_id,kind) VALUES ($1,$2,2)",
    )
    .bind(&notice.run_id)
    .bind(session)
    .execute(&mut **tx)
    .await?;
    // In a person's conversation, the Tag sends the notice beside its reports.
    crate::conversations::append_turn_in(
        tx,
        &notice,
        crate::conversations::TurnSender::Tag,
        None,
        now,
    )
    .await?;
    let event = format!("work-session-approval-stop:{}", source.run_id);
    let digest = format!("{:x}", Sha256::digest(event.as_bytes()));
    sqlx::query("INSERT INTO supertag_v2_inbound_events (account_id,event_id,request_digest,run_id,conversation_id,thread_id) SELECT account_id,$1,$2,$3,conversation_id,thread_id FROM supertag_v2_inbound_events WHERE run_id=$4").bind(event).bind(digest).bind(&notice.run_id).bind(&starter.run_id).execute(&mut **tx).await?;
    sqlx::query("INSERT INTO supertag_v2_approval_continuation_stops (run_id,reason,notice_run_id) VALUES ($1,$2,$3)").bind(&source.run_id).bind(reason).bind(&notice.run_id).execute(&mut **tx).await?;
    crate::approvals::admit_stop_in(tx, &notice, &source.run_id, now).await
}

#[cfg(test)]
mod tests;
