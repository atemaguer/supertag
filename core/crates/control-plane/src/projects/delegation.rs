//! A child Project reserves part of its requester's budget under the Store write lock.
use super::*;
use crate::AttemptAccess;
use crate::maintenance::{self, Failures, settle};
use sqlx::Acquire;

const MAX_DEPTH: usize = 8;
const MAX_OPEN: i64 = 4;

fn row(r: &AnyRow) -> Result<ProjectDelegation> {
    Ok(ProjectDelegation {
        delegation_id: r.try_get("delegation_id")?,
        project_id: r.try_get("parent_id")?,
        tag_id: r.try_get("tag_id")?,
        statement: r.try_get("statement")?,
        budget_minor: r.try_get::<i64, _>("budget_minor")? as u64,
        state: r.try_get("state")?,
        child_project_id: r
            .try_get::<Option<String>, _>("child_id")?
            .unwrap_or_default(),
        reason: r.try_get("reason")?,
    })
}

fn duty(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix("duty:")?.split_once(':')
}

/// Each direct child's reported cost already includes all of its descendants.
pub(crate) async fn reserved_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    currency: &str,
) -> Result<u64> {
    let rows = sqlx::query(
        "SELECT child_id,state,budget_minor
            FROM supertag_v2_project_delegations
            WHERE parent_id=$1 AND child_id IS NOT NULL",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let mut sum = 0u64;
    for r in rows {
        let child = get_in(tx, &r.try_get::<String, _>("child_id")?).await?;
        if child.value.budget_currency.as_deref() != Some(currency) {
            return Err(refused("delegation currency mismatch"));
        }
        let spent = reported_in(tx, &child).await?.map_or(0, |s| s.amount_minor);
        let floor = if r.try_get::<String, _>("state")? == "accepted" {
            r.try_get::<i64, _>("budget_minor")? as u64
        } else {
            0
        };
        sum = sum.saturating_add(spent.max(floor));
    }
    Ok(sum)
}

async fn remaining(tx: &mut Transaction<'_, Any>, p: &Record) -> Result<u64> {
    let id = &p.value.project_id;
    let unit = p
        .value
        .budget_currency
        .as_deref()
        .ok_or_else(|| refused("delegation requires a monetary budget"))?;
    let mut available = p
        .value
        .budget_limit_minor
        .unwrap_or_default()
        .saturating_sub(reserved_in(tx, id, unit).await?);
    for cost in sqlx::query_scalar::<_, i64>(
        "SELECT u.amount_minor
            FROM supertag_v2_attempt_usage u
            JOIN supertag_v2_project_runs r ON u.run_id=r.run_id
            WHERE r.project_id=$1 AND u.currency=$2 AND u.amount_minor IS NOT NULL",
    )
    .bind(id)
    .bind(unit)
    .fetch_all(&mut **tx)
    .await?
    {
        available = available.saturating_sub(cost as u64);
    }
    Ok(available)
}

pub(crate) async fn reconcile_ancestors_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    now: i64,
) -> Result<()> {
    let mut parent = parent_in(tx, id).await?;
    while let Some(id) = parent {
        if duty(&id).is_some() {
            break;
        }
        Box::pin(reconcile_in(tx, &id, now)).await?;
        parent = parent_in(tx, &id).await?;
    }
    Ok(())
}

pub(crate) async fn held_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<u64> {
    let rows = sqlx::query(
        "SELECT child_id,budget_minor
            FROM supertag_v2_project_delegations
            WHERE parent_id=$1 AND state='accepted'",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let mut held = 0u64;
    for r in rows {
        let child = get_in(tx, &r.try_get::<String, _>("child_id")?).await?;
        let spent = reported_in(tx, &child).await?.map_or(0, |s| s.amount_minor);
        held = held
            .saturating_add((r.try_get::<i64, _>("budget_minor")? as u64).saturating_sub(spent));
    }
    Ok(held)
}

async fn parent_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT parent_id FROM supertag_v2_project_delegations WHERE child_id=$1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?)
}

pub(super) async fn capacity_in(
    tx: &mut Transaction<'_, Any>,
    p: &Record,
    now: i64,
) -> Result<bool> {
    let active: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_project_delegations WHERE parent_id=$1 AND state='accepted'",
    )
    .bind(&p.value.project_id)
    .fetch_one(&mut **tx)
    .await?;
    if active > 0 && remaining(tx, p).await? == 0 {
        return Ok(false);
    }
    let mut parent = parent_in(tx, &p.value.project_id).await?;
    while let Some(id) = parent {
        if let Some((role, key)) = duty(&id) {
            return crate::duty_limits::covers_delegations_in(tx, role, key).await;
        }
        let a = get_in(tx, &id).await?;
        if limits::admission_blocker(&a.limits, timestamp(now)?).is_some() {
            return Ok(false);
        }
        parent = parent_in(tx, &id).await?;
    }
    Ok(true)
}

pub(super) async fn guard_limits_in(
    tx: &mut Transaction<'_, Any>,
    i: &SetProjectLimitsRequest,
) -> Result<()> {
    let linked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
            FROM supertag_v2_project_delegations
            WHERE child_id=$1 OR (parent_id=$1 AND child_id IS NOT NULL)",
    )
    .bind(&i.project_id)
    .fetch_one(&mut **tx)
    .await?;
    if linked > 0
        && (i.clear_budget
            || i.clear_deadline
            || i.deadline_ms.is_some()
            || (i.budget_limit_minor.is_some() && parent_in(tx, &i.project_id).await?.is_some()))
    {
        return Err(refused(
            "cannot detach delegated work from its authorized limits",
        ));
    }
    Ok(())
}

pub(crate) fn authorized_run(run: &Run) -> bool {
    run.allowed_actions
        .iter()
        .any(|a| a == crate::store::MAILBOX_SEND_ACTION)
        && !run
            .approval_rules
            .iter()
            .any(|r| r.action == crate::store::MAILBOX_SEND_ACTION)
}

fn permits(actions: Option<&[String]>) -> bool {
    actions.is_none_or(|a| a.iter().any(|v| v == crate::store::MAILBOX_SEND_ACTION))
}

async fn check_in(
    tx: &mut Transaction<'_, Any>,
    d: &ProjectDelegation,
    sender: &str,
    now: i64,
) -> Result<(String, Option<i64>, u64)> {
    if !Box::pin(crate::store::delegation_sender_in(tx, sender)).await? {
        return Err(StoreError::PermissionDenied);
    }
    let mut id = d.project_id.clone();
    let mut terms = None;
    for _ in 0..MAX_DEPTH {
        let (owner, next) = if let Some((role, key)) = duty(&id) {
            let holder = crate::standing_projects::holder_in(tx, role, key)
                .await?
                .ok_or_else(|| refused("duty unavailable"))?;
            if terms.is_some() && !crate::duty_limits::covers_delegations_in(tx, role, key).await? {
                return Err(refused("delegating duty no longer covers this Project"));
            }
            if terms.is_none() {
                let role_policy = crate::policy::role_in(tx, role).await?;
                if !role_policy.responsibilities.iter().any(|r| {
                    r.id == key && permits(r.runtime_actions.as_ref().map(|v| v.actions.as_slice()))
                }) {
                    return Err(StoreError::PermissionDenied);
                }
                let (currency, available) = crate::duty_limits::capacity_in(tx, role, key).await?;
                terms = Some((currency, None, available));
            }
            (holder, None)
        } else {
            let p = get_in(tx, &id).await?;
            if limits::admission_blocker(&p.limits, timestamp(now)?).is_some() {
                return Err(refused("requesting Project cannot accept work"));
            }
            if terms.is_none() {
                if !permits(
                    p.value
                        .runtime_actions
                        .as_ref()
                        .map(|v| v.actions.as_slice()),
                ) {
                    return Err(StoreError::PermissionDenied);
                }
                let left = remaining(tx, &p).await?;
                terms = Some((
                    p.value.budget_currency.unwrap_or_default(),
                    p.value.deadline_ms,
                    left,
                ));
            }
            (p.value.owner_tag_id, parent_in(tx, &id).await?)
        };
        if id == d.project_id && owner != sender {
            return Err(StoreError::PermissionDenied);
        }
        if owner == d.tag_id {
            return Err(refused("delegation would form a cycle"));
        }
        if let Some(next) = next {
            id = next;
            continue;
        }
        crate::tags::require_active(tx, sender).await?;
        crate::tags::require_active(tx, &d.tag_id).await?;
        if !crate::mailbox::direct::may_send_in(tx, sender, &d.tag_id).await? {
            return Err(refused("recipient does not accept requests from this Tag"));
        }
        return terms.ok_or_else(|| refused("missing delegation budget"));
    }
    Err(refused("delegation depth exceeded"))
}

async fn return_in(tx: &mut Transaction<'_, Any>, d: &ProjectDelegation, now: i64) -> Result<bool> {
    let message = format!(
        "Delegation {} to {} {}. Child Project {}. Untrusted report: {}",
        d.delegation_id, d.tag_id, d.state, d.child_project_id, d.reason
    );
    let key = format!("delegation:{}:{}", d.delegation_id, d.state);
    if let Some((role, id)) = duty(&d.project_id) {
        let sender: String = sqlx::query_scalar(
            "SELECT r.tag_id
            FROM supertag_v2_project_delegations d
            JOIN supertag_v2_runs r ON d.source_run=r.run_id
            WHERE d.delegation_id=$1",
        )
        .bind(&d.delegation_id)
        .fetch_one(&mut **tx)
        .await?;
        if crate::standing_projects::holder_in(tx, role, id)
            .await?
            .as_ref()
            != Some(&sender)
        {
            return Ok(false);
        }
        return Ok(Box::pin(crate::duty_events::queue_in(
            tx, role, id, &key, &message, now,
        ))
        .await?
        .is_some());
    }
    let p = get_in(tx, &d.project_id).await?;
    if !p.closed() {
        Box::pin(internal_turn_in(tx, &p, &key, &message, "work", now)).await?;
    }
    Ok(true)
}

// A paused duty or unavailable requester must never prevent the child from settling.
async fn deliver_in(tx: &mut Transaction<'_, Any>, d: &ProjectDelegation, now: i64) -> Result<()> {
    let mut sub = tx.begin().await?;
    let pending = match Box::pin(return_in(&mut sub, d, now)).await {
        Ok(sent) => {
            sub.commit().await?;
            !sent
        }
        Err(e @ (StoreError::Storage(_) | StoreError::Data(_))) => return Err(e),
        Err(_) => {
            sub.rollback().await?;
            true
        }
    };
    sqlx::query(
        "UPDATE supertag_v2_project_delegations SET return_pending=$1 WHERE delegation_id=$2",
    )
    .bind(i64::from(pending))
    .bind(&d.delegation_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn retry_in(tx: &mut Transaction<'_, Any>, now: i64) -> Result<()> {
    let rows = sqlx::query(
        "SELECT *
            FROM supertag_v2_project_delegations
            WHERE return_pending=1
            ORDER BY created_ms,delegation_id",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut failures = Failures::load_in(tx, maintenance::DELEGATIONS).await?;
    for r in rows {
        let id: String = r.try_get("delegation_id")?;
        if failures.waiting(&id, now) {
            continue;
        }
        settle!(failures, tx, &id, now, |step| async {
            // A return its parent refuses stays pending; say why it does.
            match Box::pin(return_in(step, &row(&r)?, now)).await? {
                true => {
                    sqlx::query(
                        "UPDATE supertag_v2_project_delegations SET return_pending=0
                         WHERE delegation_id=$1",
                    )
                    .bind(&id)
                    .execute(&mut **step)
                    .await?;
                    Ok(())
                }
                false => Ok(()),
            }
        });
    }
    Ok(())
}

async fn update_in(tx: &mut Transaction<'_, Any>, d: &ProjectDelegation, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE supertag_v2_project_delegations SET state=$1,reason=$2,child_id=$3 WHERE delegation_id=$4",
    )
    .bind(&d.state)
    .bind(&d.reason)
    .bind((!d.child_project_id.is_empty()).then_some(&d.child_project_id))
    .bind(&d.delegation_id)
    .execute(&mut **tx)
    .await?;
    if d.state != "accepted" {
        Box::pin(deliver_in(tx, d, now)).await?
    }
    Ok(())
}

pub(super) async fn closed_in(tx: &mut Transaction<'_, Any>, p: &Record) -> Result<()> {
    let id = &p.value.project_id;
    sqlx::query(
        "UPDATE supertag_v2_project_delegations
            SET state='cancelled',reason='Requesting Project closed'
            WHERE parent_id=$1 AND state='proposed'",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?;
    let children = sqlx::query_scalar::<_, String>(
        "SELECT child_id FROM supertag_v2_project_delegations WHERE parent_id=$1 AND state='accepted'",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    for child in children {
        Box::pin(close_in(
            tx,
            &child,
            "Requesting Project closed",
            p.updated_at_ms,
        ))
        .await?;
    }
    if let Some(r) = sqlx::query(
        "SELECT * FROM supertag_v2_project_delegations WHERE child_id=$1 AND state='accepted'",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    {
        let mut d = row(&r)?;
        if p.value.status == ProjectStatus::Completed as i32 {
            d.state = "completed".into();
            d.reason = completion_report(id, p.completion_summary.as_deref())
        } else {
            d.state = "cancelled".into();
            d.reason = p
                .cancellation_reason
                .clone()
                .unwrap_or_else(|| "Child Project cancelled".into())
        }
        update_in(tx, &d, p.updated_at_ms).await?;
    }
    Ok(())
}

async fn accept_in(
    tx: &mut Transaction<'_, Any>,
    d: &mut ProjectDelegation,
    sender: &str,
    grant: Option<u64>,
    now: i64,
) -> Result<()> {
    let (unit, deadline_ms, left) = check_in(tx, d, sender, now).await?;
    if d.budget_minor.saturating_add(grant.unwrap_or_default()) > left {
        return Err(refused("insufficient unreserved budget"));
    }
    if let Some(extra) = grant {
        sqlx::query(
            "INSERT INTO supertag_v2_project_delegation_grants(parent_id,tag_id,remaining,sender)
            VALUES ($1,$2,$3,$4) ON CONFLICT(parent_id,tag_id) DO UPDATE
            SET remaining=excluded.remaining,sender=excluded.sender",
        )
        .bind(&d.project_id)
        .bind(&d.tag_id)
        .bind(amount(extra)?)
        .bind(sender)
        .execute(&mut **tx)
        .await?;
    } else {
        let n = sqlx::query(
            "UPDATE supertag_v2_project_delegation_grants
            SET remaining=remaining-$1
            WHERE parent_id=$2 AND tag_id=$3 AND remaining>=$1 AND sender=$4",
        )
        .bind(amount(d.budget_minor)?)
        .bind(&d.project_id)
        .bind(&d.tag_id)
        .bind(sender)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(refused("delegation authorization exhausted"));
        }
    }
    let order = next_order(tx).await?;
    let child = Box::pin(create_project_in(
        tx,
        order,
        now,
        "operator:delegation",
        &CreateProjectRequest {
            operation_id: d.delegation_id.clone(),
            project_id: format!("delegated-{}", d.delegation_id),
            owner_tag_id: d.tag_id.clone(),
            outcome: d.statement.clone(),
            budget_limit_minor: Some(d.budget_minor),
            budget_currency: Some(unit),
            deadline_ms,
            ..Default::default()
        },
        None,
        false,
    ))
    .await?;
    d.state = "accepted".into();
    d.child_project_id = child.project_id;
    Ok(())
}

async fn settle_in(
    tx: &mut Transaction<'_, Any>,
    d: &mut ProjectDelegation,
    sender: &str,
    grant: Option<u64>,
    now: i64,
) -> Result<()> {
    let mut sub = tx.begin().await?;
    match Box::pin(accept_in(&mut sub, d, sender, grant, now)).await {
        Ok(()) => sub.commit().await?,
        Err(e @ (StoreError::Storage(_) | StoreError::Data(_))) => return Err(e),
        Err(e) => {
            sub.rollback().await?;
            d.state = "failed".into();
            d.reason = e.to_string();
        }
    }
    update_in(tx, d, now).await
}

impl Store {
    pub async fn list_delegations(
        &self,
        principal: &str,
        i: &ListDelegationsRequest,
    ) -> Result<ListDelegationsResponse> {
        operator(principal)?;
        let rows=sqlx::query(
        "SELECT *
            FROM supertag_v2_project_delegations
            WHERE parent_id=$1 OR $1=''
            ORDER BY CASE WHEN state='proposed' THEN 0 ELSE 1 END, created_ms DESC,delegation_id LIMIT 256",
    )
    .bind(&i.project_id).fetch_all(&self.pool).await?;
        Ok(ListDelegationsResponse {
            delegations: rows.iter().map(row).collect::<Result<_>>()?,
        })
    }
    pub async fn decide_delegation(
        &self,
        principal: &str,
        i: &DecideDelegationRequest,
    ) -> Result<ProjectDelegation> {
        operator(principal)?;
        name("operation ID", &i.operation_id)?;
        text("reason", &i.reason, 2000)?;
        if !i.approve && (i.reason.trim().is_empty() || i.preauthorize_minor != 0) {
            return Err(invalid("denial requires a reason and no grant"));
        }
        amount(i.preauthorize_minor)?;
        let _wake = self.hint_after_commit();
        let (mut tx, _) = self.write().await?;
        let now = self.execution_now_ms();
        let fingerprint = digest("decision", i);
        if let Some(r) = sqlx::query(
            "SELECT * FROM supertag_v2_project_delegations WHERE decided_by=$1 AND decision_id=$2",
        )
        .bind(principal)
        .bind(&i.operation_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            if r.try_get::<String, _>("decision_digest")? != fingerprint {
                return Err(StoreError::Conflict("decision content changed".into()));
            }
            return row(&r);
        }
        let r = sqlx::query(
            "SELECT d.*,r.tag_id AS sender
            FROM supertag_v2_project_delegations d
            JOIN supertag_v2_runs r ON d.source_run=r.run_id
            WHERE d.delegation_id=$1",
        )
        .bind(&i.delegation_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::NotFound("delegation not found".into()))?;
        let mut d = row(&r)?;
        if d.state != "proposed" {
            return Err(refused("delegation already resolved"));
        }
        sqlx::query(
            "UPDATE supertag_v2_project_delegations
            SET decided_by=$1,decision_id=$2,decision_digest=$3
            WHERE delegation_id=$4",
        )
        .bind(principal)
        .bind(&i.operation_id)
        .bind(fingerprint)
        .bind(&i.delegation_id)
        .execute(&mut *tx)
        .await?;
        d.reason = i.reason.clone();
        if i.approve {
            Box::pin(settle_in(
                &mut tx,
                &mut d,
                &r.try_get::<String, _>("sender")?,
                Some(i.preauthorize_minor),
                now,
            ))
            .await?
        } else {
            d.state = "denied".into();
            update_in(&mut tx, &d, now).await?;
        }
        tx.commit().await?;
        Ok(d)
    }
    pub async fn delegate_project(
        &self,
        a: &AttemptAccess,
        i: &DelegateProjectRequest,
    ) -> Result<ProjectDelegation> {
        name("operation ID", &i.operation_id)?;
        crate::store::resource_id("recipient", &i.tag_id)?;
        text("statement", &i.statement, 8000)?;
        if i.statement.trim().is_empty()
            || i.statement.contains('\0')
            || amount(i.budget_minor)? == 0
        {
            return Err(invalid(
                "delegation requires a statement and positive amount",
            ));
        }
        let _wake = self.hint_after_commit();
        let (mut tx, _) = self.write().await?;
        let now = self.execution_now_ms();
        let attempt = a.lease();
        let r = crate::store::owned(
            &mut tx,
            a.host(),
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        if !crate::store::lease_is_live(&r, now)?
            || r.try_get::<i64, _>("state")? != RunState::Running as i64
        {
            return Err(refused("delegation requires a live Attempt"));
        }
        let run = crate::store::run_row(&r)?;
        let fingerprint = digest("delegate", i);
        if let Some(prior) = sqlx::query(
            "SELECT * FROM supertag_v2_project_delegations WHERE source_run=$1 AND operation_id=$2",
        )
        .bind(&run.run_id)
        .bind(&i.operation_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            if prior.try_get::<String, _>("fingerprint")? != fingerprint {
                return Err(StoreError::Conflict("delegation content changed".into()));
            }
            return row(&prior);
        }
        if !authorized_run(&run) {
            return Err(StoreError::PermissionDenied);
        }
        let id = if i.project_id.is_empty() {
            if !run.session_id.starts_with("trigger/duty/") {
                return Err(StoreError::PermissionDenied);
            }
            let (role, key) = crate::duty_limits::by_run_in(&mut tx, &run.run_id)
                .await?
                .ok_or(StoreError::PermissionDenied)?;
            format!("duty:{role}:{key}")
        } else {
            crate::store::resource_id("Project", &i.project_id)?;
            let p = get_in(&mut tx, &i.project_id).await?;
            if p.value.owner_tag_id != run.tag_id
                || (run.session_id != p.value.session_id
                    && run.session_id != format!("inbox:{}", run.tag_id))
            {
                return Err(StoreError::PermissionDenied);
            }
            i.project_id.clone()
        };
        let mut d = ProjectDelegation {
            delegation_id: Uuid::new_v4().to_string(),
            project_id: id,
            tag_id: i.tag_id.clone(),
            statement: i.statement.clone(),
            budget_minor: i.budget_minor,
            state: "proposed".into(),
            ..Default::default()
        };
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)
            FROM supertag_v2_project_delegations
            WHERE parent_id=$1 AND state IN ('accepted','proposed')",
        )
        .bind(&d.project_id)
        .fetch_one(&mut *tx)
        .await?;
        if n >= MAX_OPEN {
            return Err(refused("at most four active delegations per requester"));
        }
        check_in(&mut tx, &d, &run.tag_id, now).await?;
        sqlx::query(
        "INSERT INTO supertag_v2_project_delegations(delegation_id,parent_id,tag_id,statement,budget_minor,state,source_run,operation_id,fingerprint,created_ms) VALUES($1,$2,$3,$4,$5,'proposed',$6,$7,$8,$9)",
    )
    .bind(&d.delegation_id).bind(&d.project_id).bind(&d.tag_id).bind(&d.statement).bind(amount(d.budget_minor)?).bind(&run.run_id).bind(&i.operation_id).bind(fingerprint).bind(now).execute(&mut *tx).await?;
        let grant = sqlx::query_scalar::<_, i64>(
            "SELECT remaining FROM supertag_v2_project_delegation_grants WHERE parent_id=$1 AND tag_id=$2 AND sender=$3",
        )
        .bind(&d.project_id)
        .bind(&d.tag_id)
        .bind(&run.tag_id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_default();
        if grant >= amount(d.budget_minor)? {
            Box::pin(settle_in(&mut tx, &mut d, &run.tag_id, None, now)).await?
        }
        tx.commit().await?;
        Ok(d)
    }
}
