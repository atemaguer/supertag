//! Holds a Worker Host's claim that finds no Task until one can be claimed.
//!
//! An idle host used to claim four times a second, each claim a write transaction. Now a claim
//! that finds nothing waits: it tries again when a committed write that can queue a Task wakes
//! it, or when the operator watch feed moves, and at least once a second for the maintenance a
//! claim also does. It answers as soon as it claims a Task, when its wait ends, or when the
//! Control Plane drains.
use std::{collections::HashMap, sync::Mutex, time::Duration};

use prost::Message;
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::v2::*;
use tokio::time::Instant;

use crate::{
    HostAuthority, Store,
    store::{ClaimScope, Result, invalid, system_now_ms},
};

/// The longest a claim is held, inside the API tier's 10-second call budget.
const MAX_HOLD: Duration = Duration::from_secs(8);
/// How many claims of one host, across its lanes, may be held at once; more are answered at once.
const MAX_HELD_PER_HOST: usize = 16;
/// How often a held claim checks the watch feed without a signal.
const CHECK: Duration = Duration::from_millis(250);
/// The longest a held claim goes without claiming again, for the sweeps a claim runs.
const RECLAIM: Duration = Duration::from_secs(1);

/// How long a waiting claim's row lasts without being renewed. A held claim claims again at least
/// every `RECLAIM`, renewing it, so a row outlives its holder only briefly, even when the replica
/// that held it stopped.
const LAPSE_MS: i64 = 3_000;

/// How many claims each principal holds waiting in this process, so one host can't hold more
/// than `MAX_HELD_PER_HOST`. What each can run is in `supertag_v2_waiting_claims`.
#[derive(Default)]
pub(crate) struct HeldClaims {
    held: Mutex<HashMap<String, usize>>,
}

pub(crate) struct Held<'a> {
    claims: &'a HeldClaims,
    principal: String,
    id: String,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut held = self.claims.held.lock().unwrap();
        if let Some(count) = held.get_mut(&self.principal) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.principal);
            }
        }
    }
}

impl HeldClaims {
    /// Counts a held claim of `principal`: a Worker Host's Task claim or a connector account's
    /// reply claim. None when `principal` already holds as many as it may.
    pub(crate) fn hold(&self, principal: &str) -> Option<Held<'_>> {
        let mut held = self.held.lock().unwrap();
        let count = held.entry(principal.to_owned()).or_default();
        if *count >= MAX_HELD_PER_HOST {
            return None;
        }
        *count += 1;
        Some(Held {
            claims: self,
            principal: principal.to_owned(),
            id: uuid::Uuid::new_v4().to_string(),
        })
    }
}

/// What the waiting claims of every replica can run, unlapsed. First, by Worker Host ID, those of
/// hosts other than `principal`: a warm Session's Task is left for its host while one of these
/// admits it. Second, those of lanes that run commands in a sandbox: away from their Worker
/// Host, such as a local-vm lane, or in Claude Code's own sandbox on it. A lane that runs them
/// unsandboxed leaves them those Tasks.
pub(crate) async fn waiting_in(
    transaction: &mut Transaction<'_, Any>,
    principal: &str,
) -> Result<(HashMap<String, Vec<ClaimScope>>, Vec<ClaimScope>)> {
    let rows = sqlx::query(
        "SELECT * FROM supertag_v2_waiting_claims WHERE expires_at_ms > $1 \
         AND (principal <> $2 OR sandboxed = 1)",
    )
    .bind(system_now_ms())
    .bind(principal)
    .fetch_all(&mut **transaction)
    .await?;
    let mut waiting: HashMap<String, Vec<ClaimScope>> = HashMap::new();
    let mut sandboxed = Vec::new();
    for row in rows {
        let scope = scope_from_row(&row)?;
        if row.try_get::<i64, _>("sandboxed")? == 1 {
            sandboxed.push(scope.clone());
        }
        if row.try_get::<String, _>("principal")? != principal {
            waiting
                .entry(scope.host_id.clone())
                .or_default()
                .push(scope);
        }
    }
    Ok((waiting, sandboxed))
}

fn scope_from_row(row: &AnyRow) -> Result<ClaimScope> {
    let corrupt = || invalid("stored waiting claim is invalid");
    let ids = |column: &str| -> Result<Vec<String>> {
        serde_json::from_str(&row.try_get::<String, _>(column)?).map_err(|_| corrupt())
    };
    let profile = row.try_get::<Vec<u8>, _>("profile")?;
    let contracts = row.try_get::<Vec<u8>, _>("contracts")?;
    let mut contracts = contracts.as_slice();
    let mut decoded = Vec::new();
    while !contracts.is_empty() {
        decoded
            .push(ContextContract::decode_length_delimited(&mut contracts).map_err(|_| corrupt())?);
    }
    Ok(ClaimScope {
        host_id: row.try_get("host_id")?,
        generation: row.try_get("generation")?,
        all_tags: row.try_get("all_tags")?,
        workspace_ids: ids("workspace_ids")?,
        gateway_workspace_ids: ids("gateway_workspace_ids")?,
        harness: HarnessKind::try_from(row.try_get::<i64, _>("harness")? as i32)
            .map_err(|_| corrupt())?,
        profile: HarnessExecutionProfile::decode(profile.as_slice()).map_err(|_| corrupt())?,
        contracts: decoded,
        // Not recorded: a waiting claim is not counted on for a Task with references.
        workspace_references: false,
    })
}

impl Store {
    /// The operator watch feed's head; it moves with every Task created or changed.
    pub(crate) async fn feed_head(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT head FROM supertag_v2_watch_state WHERE singleton = 1")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// How many of `host`'s claims are held waiting now, on any replica, each having recorded
    /// what it can run. A claim counts once it has claimed again after being held, not while it
    /// first tries.
    pub async fn waiting_claims(&self, host: &HostAuthority) -> Result<usize> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM supertag_v2_waiting_claims WHERE principal=$1 AND expires_at_ms > $2",
        )
        .bind(&host.principal)
        .bind(system_now_ms())
        .fetch_one(&self.pool)
        .await?;
        Ok(count as usize)
    }

    /// Records, or renews, what the held claim `id` of `principal` can run.
    async fn record_waiting(&self, id: &str, principal: &str, scope: &ClaimScope) -> Result<()> {
        let now = system_now_ms();
        let mut contracts = Vec::new();
        for contract in &scope.contracts {
            contract
                .encode_length_delimited(&mut contracts)
                .map_err(|_| invalid("context contract is too large"))?;
        }
        let sandboxed = scope.profile.remote_file_workspace || scope.profile.command_sandbox;
        // A claim renews only its own row, about once a second, so it takes no write order: the
        // write lock serializes every mutation and costs round trips on a remote database.
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM supertag_v2_waiting_claims WHERE expires_at_ms <= $1")
            .bind(now)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO supertag_v2_waiting_claims (claim_id, principal, host_id, generation, \
             all_tags, workspace_ids, gateway_workspace_ids, harness, profile, contracts, \
             sandboxed, expires_at_ms) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) \
             ON CONFLICT (claim_id) DO UPDATE SET host_id=excluded.host_id, \
             generation=excluded.generation, all_tags=excluded.all_tags, \
             workspace_ids=excluded.workspace_ids, \
             gateway_workspace_ids=excluded.gateway_workspace_ids, harness=excluded.harness, \
             profile=excluded.profile, contracts=excluded.contracts, \
             sandboxed=excluded.sandboxed, expires_at_ms=excluded.expires_at_ms",
        )
        .bind(id)
        .bind(principal)
        .bind(&scope.host_id)
        .bind(scope.generation)
        .bind(scope.all_tags)
        .bind(serde_json::to_string(&scope.workspace_ids).expect("IDs serialize"))
        .bind(serde_json::to_string(&scope.gateway_workspace_ids).expect("IDs serialize"))
        .bind(scope.harness as i64)
        .bind(scope.profile.encode_to_vec())
        .bind(contracts)
        .bind(i64::from(sandboxed))
        .bind(now + LAPSE_MS)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn forget_waiting(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM supertag_v2_waiting_claims WHERE claim_id=$1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Claims a Task as `claim_task_with_sources` does, holding a claim that finds none for up
    /// to `wait`.
    pub async fn claim_task_waiting(
        &self,
        host: &HostAuthority,
        input: &ClaimTaskRequest,
        wait: Duration,
    ) -> Result<Option<Assignment>> {
        let harness = HarnessKind::try_from(input.harness_kind)
            .map_err(|_| crate::store::invalid("unknown harness kind"))?;
        let claim = async |scope: &mut Option<ClaimScope>| {
            self.claim_scoped(
                host,
                &input.operation_id,
                (
                    &input.workspace_ids,
                    &input.gateway_workspace_ids,
                    input.workspace_references,
                ),
                (
                    harness,
                    &input.context_contracts,
                    input.execution_profile.as_ref(),
                ),
                scope,
            )
            .await
        };
        let mut changes = self.live.bus.changes.subscribe();
        let mut head = self.feed_head().await?;
        let assignment = claim(&mut None).await?;
        let wait = wait.min(MAX_HOLD);
        if assignment.is_some() || wait.is_zero() {
            return Ok(assignment);
        }
        let Some(held) = self.live.claims.hold(&host.principal) else {
            return Ok(None);
        };
        // Claimed again now that it is held, so what it can run is recorded.
        let mut scope = None;
        if let Some(assignment) = claim(&mut scope).await? {
            return Ok(Some(assignment));
        }
        let id = held.id.clone();
        let held_for: Result<Option<Assignment>> = async {
            if let Some(scope) = &scope {
                self.record_waiting(&id, &host.principal, scope).await?;
            }
            let until = Instant::now() + wait;
            let mut claimed_at = Instant::now();
            loop {
                let next = (Instant::now() + CHECK).min(until);
                tokio::select! {
                    biased;
                    _ = self.live.closing.cancelled() => return Ok(None),
                    _ = changes.changed() => {}
                    _ = tokio::time::sleep_until(next) => {}
                }
                if Instant::now() >= until {
                    return Ok(None);
                }
                let current = self.feed_head().await?;
                if current == head && claimed_at.elapsed() < RECLAIM {
                    continue;
                }
                head = current;
                claimed_at = Instant::now();
                let mut scope = None;
                if let Some(assignment) = claim(&mut scope).await? {
                    return Ok(Some(assignment));
                }
                if let Some(scope) = &scope {
                    self.record_waiting(&id, &host.principal, scope).await?;
                }
            }
        }
        .await;
        // A claim dropped before this, its caller gone, lapses within LAPSE_MS instead.
        self.forget_waiting(&id).await?;
        held_for
    }
}

#[cfg(test)]
#[path = "claims_tests.rs"]
mod tests;
