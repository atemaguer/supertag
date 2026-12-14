//! Resource Sets constrain claims on every harness. A receipt fixes the applicable pool and
//! rule for one attempt. Its balance follows the same Run, claim and usage rows the runtime
//! already commits, including when a replica expires or requeues a claim.
use std::collections::HashMap;

use prost::Message;
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::v2::*;
use tokio_stream::StreamExt;

use crate::{
    Store, StoreError, policy,
    store::{Result, invalid, resource_id},
};

#[derive(Clone, Copy, PartialEq)]
enum Meter {
    Concurrent,
    Starts,
    Input,
    Output,
    Total,
    Spend,
}

impl Meter {
    fn parse(rule: &ResourceLimit) -> Result<Self> {
        let meter = match rule.resource.as_str() {
            "execution.concurrent" => Self::Concurrent,
            "execution.starts" => Self::Starts,
            "tokens.input" => Self::Input,
            "tokens.output" => Self::Output,
            "tokens.total" => Self::Total,
            "inference.spend" => Self::Spend,
            _ => return Err(invalid("unsupported Resource Set meter")),
        };
        let unit = match meter {
            Self::Concurrent | Self::Starts => rule.unit == "count",
            Self::Input | Self::Output | Self::Total => rule.unit == "tokens",
            Self::Spend => {
                rule.unit.len() == 3 && rule.unit.bytes().all(|c| c.is_ascii_uppercase())
            }
        };
        if !unit {
            return Err(invalid("Resource Set unit does not match its meter"));
        }
        Ok(meter)
    }

    fn exact(self) -> bool {
        matches!(self, Self::Concurrent | Self::Starts)
    }
}

pub(crate) fn normalize(rules: &mut [ResourceLimit]) -> Result<()> {
    if !(1..=32).contains(&rules.len()) {
        return Err(invalid("a Resource Set needs 1 to 32 limits"));
    }
    rules.sort_by(|a, b| (&a.resource, &a.unit).cmp(&(&b.resource, &b.unit)));
    if rules
        .windows(2)
        .any(|pair| pair[0].resource == pair[1].resource && pair[0].unit == pair[1].unit)
    {
        return Err(invalid("duplicate Resource Set meter and unit"));
    }
    for rule in rules {
        let meter = Meter::parse(rule)?;
        if !(1..=9_007_199_254_740_991).contains(&rule.limit) {
            return Err(invalid("a resource limit must be a positive safe integer"));
        }
        if meter.exact() != (rule.reserve == 0) || rule.reserve > rule.limit {
            return Err(invalid(
                "omit reserve for execution counts and reserve 1 through the limit for spend and tokens",
            ));
        }
        if !matches!(rule.period.as_str(), "" | "hourly" | "daily")
            || (meter == Meter::Concurrent && !rule.period.is_empty())
        {
            return Err(invalid(
                "use hourly, daily or no period; execution.concurrent has no period",
            ));
        }
    }
    Ok(())
}

/// Maintain the reverse index in the same transaction as the holder's definition.
pub(crate) async fn bind_in(
    tx: &mut Transaction<'_, Any>,
    kind: &str,
    holder: &str,
    ids: &[String],
) -> Result<()> {
    sqlx::query("DELETE FROM supertag_v2_resource_bindings WHERE kind=$1 AND holder=$2")
        .bind(kind)
        .bind(holder)
        .execute(&mut **tx)
        .await?;
    for id in ids {
        sqlx::query(
            "INSERT INTO supertag_v2_resource_bindings(kind,holder,set_id) VALUES ($1,$2,$3)",
        )
        .bind(kind)
        .bind(holder)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

pub(crate) async fn require_unbound_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<()> {
    let holder: Option<(String,String)> = sqlx::query_as(
        "SELECT kind,holder FROM supertag_v2_resource_bindings WHERE set_id=$1 ORDER BY kind,holder LIMIT 1")
        .bind(id).fetch_optional(&mut **tx).await?;
    if let Some((kind, holder)) = holder {
        return Err(StoreError::FailedPrecondition(format!(
            "Resource Set {id} is still attached to {kind} {holder}"
        )));
    }
    Ok(())
}

// As for Team halts, every branch applies. The outer IN also deduplicates a pool reached
// through several memberships, Roles or a direct attachment.
async fn applicable_in(tx: &mut Transaction<'_, Any>, tag: &str) -> Result<Vec<ResourceSet>> {
    let payloads: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT payload FROM supertag_v2_resource_sets WHERE set_id IN (
           SELECT set_id FROM supertag_v2_resource_bindings WHERE kind='Organization'
           UNION ALL SELECT set_id FROM supertag_v2_resource_bindings WHERE kind='Tag' AND holder=$1
           UNION ALL SELECT b.set_id FROM supertag_v2_resource_bindings b
             JOIN supertag_v2_role_assignments a ON a.role_id=b.holder
             JOIN supertag_v2_roles r ON r.role_id=a.role_id
             WHERE b.kind='Role' AND a.tag_id=$1 AND a.status=1 AND r.status=1
           UNION ALL SELECT b.set_id FROM supertag_v2_team_members m
             JOIN supertag_v2_teams t ON t.team_id=m.team_id
             LEFT JOIN supertag_v2_teams p ON p.team_id=t.parent_team_id
             JOIN supertag_v2_resource_bindings b ON b.holder IN (t.team_id,t.parent_team_id,p.parent_team_id)
             WHERE b.kind='Team' AND m.tag_id=$1
         ) ORDER BY set_id")
        .bind(tag).fetch_all(&mut **tx).await?;
    payloads.iter().map(|bytes| policy::decode(bytes)).collect()
}

pub(crate) enum Allocation {
    Available(Vec<ResourceSet>),
    Waiting(Wait),
}

#[derive(Clone)]
pub(crate) struct Wait {
    set_id: String,
    revision: u64,
    balance: ResourceBalance,
}

impl Wait {
    pub(crate) fn explain(&self) -> String {
        let rule = self.balance.rule.as_ref().expect("checked limit");
        let available = rule
            .limit
            .saturating_sub(self.balance.used)
            .saturating_sub(self.balance.held);
        // Spend is stored in minor units. Never present a count of cents as dollars
        // or assume every currency has two decimal places.
        let unit = match (rule.resource.as_str(), rule.unit.as_str()) {
            ("inference.spend", "USD") => "US cents".to_owned(),
            ("inference.spend", code) => format!("{code} minor units"),
            ("execution.concurrent", _) => "slots".to_owned(),
            ("execution.starts", _) => "starts".to_owned(),
            _ => rule.unit.clone(),
        };
        let reset = self
            .balance
            .resets_at_ms
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|at| format!(" Resets at {}.", at.format("%Y-%m-%d %H:%M UTC")))
            .unwrap_or_default();
        format!(
            "Waiting for Resource Set {} ({}, {unit}). {available} available, {} needed ({} used, {} held, limit {}).{reset}",
            self.set_id,
            rule.resource,
            rule.reserve.max(1),
            self.balance.used,
            self.balance.held,
            rule.limit,
        )
    }

    /// Record the first refusal per Run and rule revision, never one per host poll.
    pub(crate) async fn record_in(
        &self,
        tx: &mut Transaction<'_, Any>,
        run: &Run,
        order: i64,
        now: i64,
    ) -> Result<()> {
        let rule = self.balance.rule.as_ref().expect("checked limit");
        sqlx::query(
            "INSERT INTO supertag_v2_resource_entries
            (entry_id,set_id,revision,resource,unit,rule,blocked_by,run_id,tag_id,recorded_at_ms)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
            ON CONFLICT (set_id,revision,resource,unit,run_id) WHERE attempt_id IS NULL DO NOTHING",
        )
        .bind(format!("{order:020}-0-{}", run.run_id))
        .bind(&self.set_id)
        .bind(self.revision as i64)
        .bind(&rule.resource)
        .bind(&rule.unit)
        .bind(rule.encode_to_vec())
        .bind(self.balance.encode_to_vec())
        .bind(&run.run_id)
        .bind(&run.tag_id)
        .bind(now)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}

/// No balance changes while the scheduler scans for a single winner under the write lock.
/// Check a shared pool once even when the queue contains many Tags that draw on it.
#[derive(Default)]
pub(crate) struct ClaimCheck {
    checked: HashMap<String, Option<Wait>>,
}

impl ClaimCheck {
    pub(crate) async fn allocation_in(
        &mut self,
        tx: &mut Transaction<'_, Any>,
        tag: &str,
        now: i64,
    ) -> Result<Allocation> {
        let sets = applicable_in(tx, tag).await?;
        for set in &sets {
            if let Some(verdict) = self.checked.get(&set.set_id) {
                if let Some(reason) = verdict {
                    return Ok(Allocation::Waiting(reason.clone()));
                }
                continue;
            }
            for rule in &set.resources {
                let balance = balance_in(tx, &set.set_id, rule, now).await?;
                let required = rule.reserve.max(1);
                if balance
                    .used
                    .saturating_add(balance.held)
                    .saturating_add(required)
                    > rule.limit
                {
                    let reason = Wait {
                        set_id: set.set_id.clone(),
                        revision: set.revision,
                        balance,
                    };
                    self.checked
                        .insert(set.set_id.clone(), Some(reason.clone()));
                    return Ok(Allocation::Waiting(reason));
                }
            }
            self.checked.insert(set.set_id.clone(), None);
        }
        Ok(Allocation::Available(sets))
    }
}

pub(crate) async fn reserve_in(
    tx: &mut Transaction<'_, Any>,
    sets: &[ResourceSet],
    run: &Run,
    attempt: &str,
    order: i64,
    now: i64,
) -> Result<()> {
    for set in sets {
        for (index, rule) in set.resources.iter().enumerate() {
            let entry = format!("{order:020}-1-{index:02}");
            sqlx::query("INSERT INTO supertag_v2_resource_entries
                (entry_id,set_id,revision,resource,unit,rule,attempt_id,run_id,tag_id,recorded_at_ms)
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
                .bind(entry).bind(&set.set_id).bind(set.revision as i64)
                .bind(&rule.resource).bind(&rule.unit).bind(rule.encode_to_vec())
                .bind(attempt).bind(&run.run_id).bind(&run.tag_id).bind(now)
                .execute(&mut **tx).await?;
        }
    }
    Ok(())
}

fn window(period: &str, now: i64) -> (i64, Option<i64>) {
    let width = match period {
        "hourly" => 3_600_000,
        "daily" => 86_400_000,
        _ => return (i64::MIN, None),
    };
    let start = now.saturating_sub(now.rem_euclid(width));
    (start, Some(start.saturating_add(width)))
}

// Read the latest independent heads, not the sum of cumulative usage reports. A Run may
// have been claimed again. Only the matching attempt can still hold a slot.
const ENTRIES: &str = "SELECT e.*, c.started_at_ms, c.reported_at_ms,
    t.attempt_id AS current_attempt, t.state, t.cleanup_pending, r.resolved_at_ms,
    u.amount_minor, u.currency, u.estimated, n.input_tokens, n.output_tokens, n.total_tokens
    FROM supertag_v2_resource_entries e
    LEFT JOIN supertag_v2_claims c ON c.attempt_id=e.attempt_id
    JOIN supertag_v2_runs t ON t.run_id=e.run_id
    LEFT JOIN supertag_v2_attempt_resolutions r ON r.attempt_id=e.attempt_id
    LEFT JOIN supertag_v2_attempt_usage u ON u.attempt_id=e.attempt_id
    LEFT JOIN supertag_v2_native_usage n ON n.attempt_id=e.attempt_id AND n.sequence=(
        SELECT MAX(h.sequence) FROM supertag_v2_native_usage h WHERE h.attempt_id=e.attempt_id)";

fn entry(row: &AnyRow) -> Result<ResourceEntry> {
    let rule: ResourceLimit = policy::decode(&row.try_get::<Vec<u8>, _>("rule")?)?;
    let mut item = ResourceEntry {
        set_id: row.try_get("set_id")?,
        revision: row.try_get::<i64, _>("revision")? as u64,
        tag_id: row.try_get("tag_id")?,
        run_id: row.try_get("run_id")?,
        recorded_at_ms: row.try_get("recorded_at_ms")?,
        ..Default::default()
    };
    if let Some(blocked) = row.try_get::<Option<Vec<u8>>, _>("blocked_by")? {
        item.rule = Some(rule);
        item.blocked_by = Some(policy::decode(&blocked)?);
        return Ok(item);
    }
    let meter = Meter::parse(&rule)?;
    let attempt_id: String = row.try_get("attempt_id")?;
    let current = row
        .try_get::<Option<String>, _>("current_attempt")?
        .as_ref()
        == Some(&attempt_id);
    let state = RunState::try_from(row.try_get::<i64, _>("state")? as i32)
        .map_err(|_| invalid("invalid Run state in resource ledger"))?;
    let active = current
        && (matches!(
            state,
            RunState::Claimed | RunState::Running | RunState::Uncertain
        ) || row.try_get::<i64, _>("cleanup_pending")? != 0);
    let started = row.try_get::<Option<i64>, _>("started_at_ms")?.is_some();
    let finished = current
        && matches!(state, RunState::Succeeded | RunState::Failed)
        && row.try_get::<Option<i64>, _>("reported_at_ms")?.is_some()
        && row.try_get::<Option<i64>, _>("resolved_at_ms")?.is_none();
    let count = |column: &str| -> Result<Option<u64>> {
        Ok(row.try_get::<Option<i64>, _>(column)?.map(|v| v as u64))
    };
    let observed = match meter {
        Meter::Concurrent => Some(u64::from(active)),
        Meter::Starts => Some(1),
        Meter::Input => count("input_tokens")?,
        Meter::Output => count("output_tokens")?,
        Meter::Total => count("total_tokens")?,
        Meter::Spend
            if row.try_get::<Option<String>, _>("currency")?.as_ref() == Some(&rule.unit) =>
        {
            count("amount_minor")?
        }
        Meter::Spend => None,
    };
    let observed = if meter == Meter::Total && observed.is_none() {
        count("input_tokens")?
            .zip(count("output_tokens")?)
            .map(|(input, output)| input.saturating_add(output))
    } else {
        observed
    };
    let mut estimated =
        meter == Meter::Spend && observed.is_some() && count("estimated")? == Some(1);
    let mut used = observed.unwrap_or_default();
    let held = match meter {
        Meter::Concurrent => {
            used = 0;
            u64::from(active)
        }
        Meter::Starts => 0,
        _ if active => rule.reserve.saturating_sub(used),
        // A claim that never started costs nothing. Missing or partial evidence after an
        // interruption cannot prove that the unused portion is safe to return.
        _ if started && (!finished || observed.is_none()) => {
            estimated |= observed.is_none() || used < rule.reserve;
            used = used.max(rule.reserve);
            0
        }
        _ => 0,
    };
    Ok(ResourceEntry {
        rule: Some(rule),
        attempt_id,
        held,
        used,
        observed,
        estimated,
        active,
        ..item
    })
}

async fn balance_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    rule: &ResourceLimit,
    now: i64,
) -> Result<ResourceBalance> {
    let (start, resets_at_ms) = window(&rule.period, now);
    let mut balance = ResourceBalance {
        rule: Some(rule.clone()),
        resets_at_ms,
        ..Default::default()
    };
    match Meter::parse(rule)? {
        Meter::Concurrent => {
            balance.held = sqlx::query_scalar::<_,i64>(
                "SELECT COUNT(*) FROM supertag_v2_resource_entries e
                 JOIN supertag_v2_runs t ON t.run_id=e.run_id AND t.attempt_id=e.attempt_id
                 WHERE e.set_id=$1 AND e.resource=$2 AND (t.state IN ($3,$4,$5) OR t.cleanup_pending=1)")
                .bind(id).bind(&rule.resource).bind(RunState::Claimed as i64)
                .bind(RunState::Running as i64).bind(RunState::Uncertain as i64)
                .fetch_one(&mut **tx).await? as u64;
        }
        Meter::Starts => {
            balance.used = sqlx::query_scalar::<_,i64>(
                "SELECT COUNT(*) FROM supertag_v2_resource_entries WHERE set_id=$1 AND resource=$2 AND unit=$3 AND attempt_id IS NOT NULL AND recorded_at_ms >= $4")
                .bind(id).bind(&rule.resource).bind(&rule.unit).bind(start)
                .fetch_one(&mut **tx).await? as u64;
        }
        _ => {
            let sql = format!(
                "{ENTRIES} WHERE e.set_id=$1 AND e.resource=$2 AND e.unit=$3 AND e.attempt_id IS NOT NULL AND e.recorded_at_ms >= $4"
            );
            let mut rows = sqlx::query(&sql)
                .bind(id)
                .bind(&rule.resource)
                .bind(&rule.unit)
                .bind(start)
                .fetch(&mut **tx);
            while let Some(row) = rows.try_next().await? {
                let item = entry(&row)?;
                balance.used = balance.used.saturating_add(item.used);
                balance.held = balance.held.saturating_add(item.held);
            }
        }
    }
    Ok(balance)
}

impl Store {
    pub async fn get_resource_usage(
        &self,
        principal: &str,
        input: &GetResourceUsageRequest,
    ) -> Result<ResourceUsage> {
        policy::operator(principal)?;
        resource_id("Resource Set ID", &input.set_id)?;
        let (limit, before) = policy::page(
            &ListPolicyResourcesRequest {
                limit: input.limit,
                cursor: input.cursor.clone(),
            },
            "resource-usage",
            &input.set_id,
        )?;
        let mut tx = self.pool.begin().await?;
        // A concurrent claim or settlement must appear in both the balance and its
        // history, or in neither. SQLite already holds a snapshot from the first read.
        if !tx.backend_name().eq_ignore_ascii_case("sqlite") {
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
        }
        let now = self.execution_now_ms();
        let mut usage = ResourceUsage::default();
        let payload: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT payload FROM supertag_v2_resource_sets WHERE set_id=$1")
                .bind(&input.set_id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(payload) = payload {
            let set: ResourceSet = policy::decode(&payload)?;
            for rule in set.resources {
                usage
                    .balances
                    .push(balance_in(&mut tx, &input.set_id, &rule, now).await?);
            }
        }
        let sql = format!(
            "{ENTRIES} WHERE e.set_id=$1 AND ($2='' OR e.entry_id<$2) ORDER BY e.entry_id DESC LIMIT $3"
        );
        let rows = sqlx::query(&sql)
            .bind(&input.set_id)
            .bind(before)
            .bind((limit + 1) as i64)
            .fetch_all(&mut *tx)
            .await?;
        if usage.balances.is_empty() && rows.is_empty() && input.cursor.is_empty() {
            return Err(StoreError::NotFound(
                "Resource Set has no definition or history".into(),
            ));
        }
        if rows.len() > limit {
            usage.next_cursor = policy::next_cursor(
                "resource-usage",
                &input.set_id,
                &rows[limit - 1].try_get::<String, _>("entry_id")?,
            )?;
        }
        usage.entries = rows.iter().take(limit).map(entry).collect::<Result<_>>()?;
        tx.commit().await?;
        Ok(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(resource: &str, unit: &str, period: &str, reserve: u64) -> ResourceLimit {
        ResourceLimit {
            resource: resource.into(),
            unit: unit.into(),
            limit: 100,
            period: period.into(),
            reserve,
        }
    }

    #[test]
    fn refuses_unsupported_or_ambiguous_limits() {
        let slots = rule("execution.concurrent", "count", "", 0);
        assert!(normalize(&mut []).is_err());
        assert!(normalize(&mut [slots.clone(), slots.clone()]).is_err());
        for bad in [
            rule("compute.memory", "GiB", "", 0),
            rule("execution.concurrent", "count", "hourly", 0),
            rule("execution.starts", "count", "weekly", 0),
            rule("execution.starts", "count", "", 1),
            rule("tokens.input", "count", "daily", 1),
            rule("tokens.output", "tokens", "", 101),
            rule("tokens.total", "tokens", "", 0),
            rule("inference.spend", "usd", "daily", 1),
            ResourceLimit {
                limit: 0,
                ..slots.clone()
            },
            ResourceLimit {
                limit: u64::MAX,
                ..slots
            },
        ] {
            assert!(normalize(&mut [bad]).is_err());
        }
        let mut valid = [
            rule("inference.spend", "USD", "daily", 1),
            rule("inference.spend", "EUR", "daily", 1),
        ];
        normalize(&mut valid).unwrap();
        assert_eq!(valid[0].unit, "EUR");
    }

    #[test]
    fn wait_explains_available_room_in_the_correct_units() {
        let explain = |unit, used, held| {
            Wait {
                set_id: "studio".into(),
                revision: 1,
                balance: ResourceBalance {
                    rule: Some(ResourceLimit {
                        limit: 15,
                        ..rule("inference.spend", unit, "daily", 10)
                    }),
                    used,
                    held,
                    resets_at_ms: Some(86_400_000),
                },
            }
            .explain()
        };
        assert_eq!(
            explain("USD", 6, 0),
            "Waiting for Resource Set studio (inference.spend, US cents). 9 available, 10 needed (6 used, 0 held, limit 15). Resets at 1970-01-02 00:00 UTC."
        );
        assert!(explain("JPY", 1, 10).contains("JPY minor units). 4 available, 10 needed"));
        assert!(explain("USD", 17, 0).contains("0 available, 10 needed"));
    }

    #[test]
    fn fixed_windows_change_on_the_utc_boundary() {
        for (period, width) in [("hourly", 3_600_000), ("daily", 86_400_000)] {
            assert_eq!(window(period, width - 1), (0, Some(width)));
            assert_eq!(window(period, width), (width, Some(2 * width)));
        }
        assert_eq!(window("", 86_400_000), (i64::MIN, None));
    }
}
