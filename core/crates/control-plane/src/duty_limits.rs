//! One accounting identity across holder changes. A snapshot descendant always
//! inherits the original duty, including reports, retries and approval turns.
use crate::{
    StoreError,
    store::{Result, invalid},
};
use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::*;

type Tx<'a> = Transaction<'a, Any>;

pub(crate) fn validate(d: &RoleResponsibility) -> Result<()> {
    if !d.standing
        && (d.paused
            || d.task_limit.is_some()
            || d.budget_limit_minor.is_some()
            || d.runtime_actions.is_some())
    {
        return Err(invalid("only standing responsibilities have duty settings"));
    }
    if !matches!(
        (d.budget_limit_minor, d.budget_currency.as_deref()),
        (None, None) | (Some(_), Some("USD"))
    ) {
        return Err(invalid("a duty budget requires a limit and USD currency"));
    }
    for n in [d.task_limit, d.budget_limit_minor].into_iter().flatten() {
        if !(1..=9_007_199_254_740_991).contains(&n) {
            return Err(invalid("duty limits must be positive safe integers"));
        }
    }
    if let Some(actions) = &d.runtime_actions {
        for action in &actions.actions {
            crate::store::name("duty action", action)?;
        }
    }
    Ok(())
}

/// Remember even an unused limit. A later manifest that omits it cannot
/// silently switch a duty to unrestricted execution.
pub(crate) async fn remember_in(tx: &mut Tx<'_>, role: &Role) -> Result<()> {
    for d in role.responsibilities.iter().filter(|d| d.standing) {
        sqlx::query("INSERT INTO supertag_v2_duty_limits(role_id,responsibility_id,requires_cost,requires_tasks)
            VALUES ($1,$2,$3,$4) ON CONFLICT(role_id,responsibility_id) DO UPDATE SET
            requires_cost=CASE WHEN excluded.requires_cost=1 THEN 1 ELSE supertag_v2_duty_limits.requires_cost END,
            requires_tasks=CASE WHEN excluded.requires_tasks=1 THEN 1 ELSE supertag_v2_duty_limits.requires_tasks END")
            .bind(&role.role_id)
        .bind(&d.id)
        .bind(i64::from(d.budget_limit_minor.is_some()))
        .bind(i64::from(d.task_limit.is_some()))
        .execute(&mut **tx).await?;
    }
    Ok(())
}

pub(crate) async fn by_run_in(tx: &mut Tx<'_>, run: &str) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT role_id,responsibility_id FROM supertag_v2_duty_runs WHERE run_id=$1",
    )
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?)
}

async fn remaining_in(tx: &mut Tx<'_>, role: &str, id: &str, limit: u64) -> Result<Option<u64>> {
    // A started attempt creates a usage row even before it has a cost.
    // Once the attempt ends, an unknown cost cannot be treated as free.
    let rows = sqlx::query(
        "SELECT u.amount_minor,u.currency,
         CASE WHEN r.attempt_id=u.attempt_id AND r.state=$3 THEN 1 ELSE 0 END AS running
         FROM supertag_v2_duty_runs d JOIN supertag_v2_runs r ON r.run_id=d.run_id
         JOIN supertag_v2_attempt_usage u ON u.run_id=d.run_id
         WHERE d.role_id=$1 AND d.responsibility_id=$2",
    )
    .bind(role)
    .bind(id)
    .bind(RunState::Running as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut remaining = Some(limit);
    for row in rows {
        let amount: Option<i64> = row.try_get("amount_minor")?;
        let currency: Option<String> = row.try_get("currency")?;
        match (amount, currency.as_deref()) {
            (Some(n), Some("USD")) => remaining = remaining.and_then(|v| v.checked_sub(n as u64)),
            (None, None) if row.try_get::<i64, _>("running")? == 1 => {}
            _ => return Ok(None),
        }
    }
    let reserved = Box::pin(crate::projects::delegation::reserved_in(
        tx,
        &format!("duty:{role}:{id}"),
        "USD",
    ))
    .await?;
    Ok(remaining.and_then(|v| v.checked_sub(reserved)))
}

/// Exactly zero remains when a duty has reserved its last cent. Existing
/// children can spend their reservation. A deficit or missing limit stops them.
async fn delegation_balance_in(tx: &mut Tx<'_>, role: &str, id: &str) -> Result<Option<u64>> {
    if crate::standing_projects::holder_in(tx, role, id)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    let Some(limit) = crate::policy::role_in(tx, role)
        .await?
        .responsibilities
        .into_iter()
        .find(|d| d.id == id && d.standing && !d.paused)
        .and_then(|d| d.budget_limit_minor)
    else {
        return Ok(None);
    };
    remaining_in(tx, role, id, limit).await
}

pub(crate) async fn covers_delegations_in(tx: &mut Tx<'_>, role: &str, id: &str) -> Result<bool> {
    Ok(delegation_balance_in(tx, role, id).await?.is_some())
}

pub(crate) async fn capacity_in(tx: &mut Tx<'_>, role: &str, id: &str) -> Result<(String, u64)> {
    let capacity = delegation_balance_in(tx, role, id).await?.ok_or_else(|| {
        StoreError::FailedPrecondition(
            "delegation requires an active duty with a sufficient spend limit".into(),
        )
    })?;
    Ok(("USD".into(), capacity))
}

struct Allowance {
    revision: i64,
    ordinal: i64,
    cost: Option<u64>,
}

async fn allowance_in(
    tx: &mut Tx<'_>,
    role: &str,
    id: &str,
    tag: &str,
    existing: Option<(i64, i64)>,
) -> Result<Option<Allowance>> {
    if crate::standing_projects::holder_in(tx, role, id)
        .await?
        .as_deref()
        != Some(tag)
    {
        return Ok(None);
    }
    let value = crate::policy::role_in(tx, role).await?;
    let Some(d) = value
        .responsibilities
        .iter()
        .find(|d| d.id == id && d.standing && !d.paused)
    else {
        return Ok(None);
    };
    let Some((cost, tasks)) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT requires_cost,requires_tasks FROM supertag_v2_duty_limits
         WHERE role_id=$1 AND responsibility_id=$2",
    )
    .bind(role)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(None);
    };
    if (cost == 0 && tasks == 0)
        || (cost == 1 && d.budget_limit_minor.is_none())
        || (tasks == 1 && d.task_limit.is_none())
    {
        return Ok(None);
    }
    let revision = value.revision as i64;
    let ordinal = match existing {
        Some((rev, n)) if revision == rev => n,
        Some(_) => return Ok(None),
        None => {
            sqlx::query_scalar(
                "SELECT COALESCE(MAX(ordinal),0)+1 FROM supertag_v2_duty_runs
             WHERE role_id=$1 AND responsibility_id=$2",
            )
            .bind(role)
            .bind(id)
            .fetch_one(&mut **tx)
            .await?
        }
    };
    if d.task_limit.is_some_and(|max| ordinal as u64 > max) {
        return Ok(None);
    }
    let cost = match d.budget_limit_minor {
        None => None,
        Some(limit) => match remaining_in(tx, role, id, limit).await? {
            None | Some(0) => return Ok(None),
            n => n,
        },
    };
    Ok(Some(Allowance {
        revision,
        ordinal,
        cost,
    }))
}

pub(crate) async fn audit_in(
    tx: &mut Tx<'_>,
    role: &str,
    id: &str,
    tag: &str,
    run: Option<&str>,
    ok: bool,
    now: i64,
) -> Result<()> {
    crate::audit::insert_in(
        tx,
        None,
        now,
        crate::operator_access::AuditRecord {
            actor: format!("tag:{tag}"),
            action: "duty.dispatch".into(),
            target: format!("duty:{role}:{id}:{}", run.unwrap_or("pending")),
            succeeded: ok,
            code: if ok { "OK" } else { "DUTY_BLOCKED" }.into(),
            method: "Duty".into(),
        },
        "Duty",
    )
    .await
}

pub(crate) async fn available_in(
    tx: &mut Tx<'_>,
    role: &str,
    id: &str,
    tag: &str,
    now: i64,
) -> Result<bool> {
    let ready = allowance_in(tx, role, id, tag, None).await?.is_some();
    if !ready {
        audit_in(tx, role, id, tag, None, false, now).await?;
    }
    Ok(ready)
}

async fn cap_in(
    tx: &mut Tx<'_>,
    run: &mut Run,
    cost: Option<u64>,
    harness: HarnessKind,
) -> Result<bool> {
    let Some(amount) = cost else { return Ok(true) };
    let mut limits = run.execution_limits.clone().unwrap_or_default();
    if limits
        .max_reported_cost
        .as_ref()
        .is_some_and(|max| max.currency != "USD" || max.amount_minor == 0)
    {
        return Ok(false);
    }
    limits.max_reported_cost = Some(ReportedCostLimit {
        amount_minor: limits
            .max_reported_cost
            .as_ref()
            .map_or(amount, |max| max.amount_minor.min(amount)),
        currency: "USD".into(),
    });
    if crate::placement::unsupported_execution_limits(harness, &limits).is_some() {
        return Ok(false);
    }
    crate::budget_pool::set_in(tx, run, Some(limits)).await?;
    Ok(run
        .execution_limits
        .as_ref()
        .and_then(|l| l.max_reported_cost.as_ref())
        .is_some())
}

pub(crate) async fn record_in(
    tx: &mut Tx<'_>,
    role: &str,
    id: &str,
    tag: &str,
    run: &mut Run,
    now: i64,
) -> Result<()> {
    let Some(a) = allowance_in(tx, role, id, tag, None).await? else {
        return Err(blocked());
    };
    if !cap_in(tx, run, a.cost, run.harness_kind()).await? {
        return Err(blocked());
    }
    sqlx::query("INSERT INTO supertag_v2_duty_runs(run_id,role_id,responsibility_id,role_revision,tag_id,ordinal)
         VALUES($1,$2,$3,$4,$5,$6)")
        .bind(&run.run_id)
        .bind(role)
        .bind(id)
        .bind(a.revision)
        .bind(tag)
        .bind(a.ordinal)
        .execute(&mut **tx).await?;
    audit_in(tx, role, id, tag, Some(&run.run_id), true, now).await
}

fn blocked() -> StoreError {
    StoreError::FailedPrecondition(
        "duty is unavailable, out of budget or requires a harness that enforces its cost limit"
            .into(),
    )
}

pub(crate) async fn inherit_in(tx: &mut Tx<'_>, source: &str, run: &str) -> Result<()> {
    sqlx::query("INSERT INTO supertag_v2_duty_runs(run_id,role_id,responsibility_id,role_revision,tag_id,ordinal)
        SELECT $1,d.role_id,d.responsibility_id,d.role_revision,d.tag_id,
        (SELECT MAX(s.ordinal)+1 FROM supertag_v2_duty_runs s WHERE s.role_id=d.role_id AND s.responsibility_id=d.responsibility_id)
        FROM supertag_v2_duty_runs d WHERE d.run_id=$2")
        .bind(run)
        .bind(source)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(crate) async fn check_work_in(tx: &mut Tx<'_>, run: &Run) -> Result<()> {
    if let Some((role, id)) = by_run_in(tx, &run.run_id).await?
        && allowance_in(tx, &role, &id, &run.tag_id, None)
            .await?
            .is_none()
    {
        return Err(blocked());
    }
    Ok(())
}

async fn stop_in(tx: &mut Tx<'_>, run: &str) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_runs SET state=$1, halt_requeue=0 WHERE run_id=$2")
        .bind(RunState::Cancelled as i64)
        .bind(run)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// A claim may have gone out before another attempt reported spend. Return
/// such a reservation to the queue so the host receives the smaller limit.
pub(crate) async fn can_start_in(tx: &mut Tx<'_>, run: &Run) -> Result<bool> {
    let Some((role, id, revision, n)) = sqlx::query_as::<_, (String, String, i64, i64)>(
        "SELECT role_id,responsibility_id,role_revision,ordinal
         FROM supertag_v2_duty_runs WHERE run_id=$1",
    )
    .bind(&run.run_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(true);
    };
    let Some(allowance) = allowance_in(tx, &role, &id, &run.tag_id, Some((revision, n))).await?
    else {
        return Ok(false);
    };
    Ok(allowance.cost.is_none_or(|remaining| {
        run.execution_limits
            .as_ref()
            .and_then(|l| l.max_reported_cost.as_ref())
            .is_some_and(|max| max.currency == "USD" && max.amount_minor <= remaining)
    }))
}

pub(crate) async fn claim_in(
    tx: &mut Tx<'_>,
    run: &str,
    harness: HarnessKind,
    now: i64,
) -> Result<bool> {
    let Some((role, id, tag, revision, n)) =
        sqlx::query_as::<_, (String, String, String, i64, i64)>(
            "SELECT role_id,responsibility_id,tag_id,role_revision,ordinal
         FROM supertag_v2_duty_runs WHERE run_id=$1",
        )
        .bind(run)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(true);
    };
    if let Some(a) = allowance_in(tx, &role, &id, &tag, Some((revision, n))).await? {
        let mut value = crate::store::run_in(tx, run).await?;
        if cap_in(tx, &mut value, a.cost, harness).await? {
            return Ok(true);
        }
    }
    stop_in(tx, run).await?;
    audit_in(tx, &role, &id, &tag, Some(run), false, now).await?;
    Ok(false)
}

pub(crate) async fn reconcile_in(tx: &mut Tx<'_>, role: &str, now: i64) -> Result<()> {
    let open = sqlx::query(
        "SELECT d.* FROM supertag_v2_duty_runs d JOIN supertag_v2_runs r ON d.run_id=r.run_id
         WHERE d.role_id=$1 AND r.state IN ($2,$3,$4,$5) ORDER BY d.ordinal",
    )
    .bind(role)
    .bind(RunState::Queued as i64)
    .bind(RunState::Claimed as i64)
    .bind(RunState::Running as i64)
    .bind(RunState::Uncertain as i64)
    .fetch_all(&mut **tx)
    .await?;
    for row in open {
        let id: String = row.try_get("responsibility_id")?;
        let tag: String = row.try_get("tag_id")?;
        let revision = row.try_get("role_revision")?;
        let n = row.try_get("ordinal")?;
        if allowance_in(tx, role, &id, &tag, Some((revision, n)))
            .await?
            .is_none()
        {
            let run: String = row.try_get("run_id")?;
            stop_in(tx, &run).await?;
            audit_in(tx, role, &id, &tag, Some(&run), false, now).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
