use crate::maintenance::{self, Failures, settle};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::v2::{
    BindHostTagsRequest, HostRecord, InspectAttemptRequest, RunState, UnbindHostTagsRequest,
    WorkerHostStatus, WorkspaceDeliveryReference, WorkspaceLanding, WorkspaceLandingMode,
    WorkspaceLandingState, WorkspaceSourceBundle,
};

use super::{
    Result, Store, StoreError,
    authority::{self, AUTOMATIC_PRINCIPAL, settle_lost_attempt_in},
    enrollments::{Role, enrollee_name, revoke_enrollment_in},
    name, run_row,
};

/// An ephemeral host that joined but never came online is removed after this window.
const EPHEMERAL_JOIN_TIMEOUT_MS: i64 = 10 * 60_000;
/// A registered ephemeral host that has not reported yet stays for one presence window.
/// The same window starts when this Control Plane process begins watching, so
/// time the Control Plane was down never counts as a host being offline.
const EPHEMERAL_REGISTRATION_GRACE_MS: i64 = 30_000;

#[derive(Clone, Debug)]
pub struct HostAuthority {
    pub(crate) principal: String,
    pub(crate) generation: i64,
}

impl HostAuthority {
    pub fn new(principal: impl Into<String>, generation: u64) -> Result<Self> {
        let principal = principal.into();
        host_id(
            principal
                .strip_prefix("host:")
                .ok_or(StoreError::PermissionDenied)?,
        )?;
        let generation = i64::try_from(generation).map_err(|_| StoreError::PermissionDenied)?;
        if generation == 0 {
            return Err(StoreError::PermissionDenied);
        }
        Ok(Self {
            principal,
            generation,
        })
    }

    pub fn id(&self) -> &str {
        &self.principal["host:".len()..]
    }
}

impl Store {
    /// Whether this host may receive only minted Workspace credentials for this Run, never a
    /// stored token or key: a work-only binding, or a host a User owns, the least trusted
    /// machines.
    pub async fn minted_credentials_only(
        &self,
        host: &HostAuthority,
        run_id: &str,
    ) -> Result<bool> {
        let value: Option<i64> = sqlx::query_scalar(
            "SELECT scope.work_sessions_only FROM supertag_v2_runs run JOIN supertag_v2_host_tags scope ON scope.tag_id=run.tag_id AND scope.host_id=$1 JOIN supertag_v2_hosts host ON host.host_id=scope.host_id WHERE run.run_id=$2 AND host.all_tags=0",
        )
        .bind(host.id())
        .bind(run_id)
        .fetch_optional(&self.pool)
        .await?;
        if value == Some(1) {
            return Ok(true);
        }
        let owned: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM supertag_v2_hosts WHERE host_id=$1 AND owner_user IS NOT NULL",
        )
        .bind(host.id())
        .fetch_optional(&self.pool)
        .await?;
        Ok(owned.is_some())
    }
}

/// Most Tags one bind or unbind names.
const MAX_BINDING_TAGS: usize = 256;

impl Store {
    /// Binds an enrolled Worker Host to more Tags, in full or for their Work Sessions only,
    /// without enrolling it again. A Tag already bound takes the list it is named in now.
    pub async fn bind_host_tags(
        &self,
        principal: &str,
        input: &BindHostTagsRequest,
    ) -> Result<WorkerHostStatus> {
        crate::policy::operator(principal)?;
        name("operation ID", &input.operation_id)?;
        host_id(&input.host_id)?;
        let tags = binding_tags(&input.tag_ids)?;
        let work_tags = binding_tags(&input.work_session_tag_ids)?;
        if tags.len() + work_tags.len() > MAX_BINDING_TAGS
            || (tags.is_empty() && work_tags.is_empty())
        {
            return Err(StoreError::InvalidArgument(
                "supply 1–256 Tag IDs to run in full or for their Work Sessions".into(),
            ));
        }
        if let Some(both) = work_tags.iter().find(|tag| tags.contains(tag)) {
            return Err(StoreError::InvalidArgument(format!(
                "Tag {both} is run in full or for its Work Sessions, not both"
            )));
        }
        let digest = crate::policy::digest("bind-host-tags", input);
        let (mut transaction, _) = self.write().await?;
        if let Some(prior) =
            crate::policy::replay(&mut transaction, principal, &input.operation_id, &digest).await?
        {
            return Ok(prior);
        }
        let owner = bindable_host_in(&mut transaction, &input.host_id).await?;
        for tag in tags.iter().chain(&work_tags) {
            crate::tags::require_active(&mut transaction, tag).await?;
            // A User's Worker Host runs only that User's Tags.
            if let Some(owner) = &owner
                && super::users::owner_in(&mut transaction, tag)
                    .await?
                    .as_ref()
                    != Some(owner)
            {
                return Err(StoreError::FailedPrecondition(format!(
                    "Worker Host {} belongs to User {owner} and runs only their Tags, not {tag}",
                    input.host_id
                )));
            }
        }
        for (tag, work_only) in tags
            .iter()
            .map(|tag| (tag, 0))
            .chain(work_tags.iter().map(|tag| (tag, 1)))
        {
            sqlx::query("INSERT INTO supertag_v2_host_tags (host_id,tag_id,work_sessions_only) VALUES ($1,$2,$3) ON CONFLICT (host_id,tag_id) DO UPDATE SET work_sessions_only=excluded.work_sessions_only")
                .bind(&input.host_id).bind(tag).bind(work_only as i64)
                .execute(&mut *transaction).await?;
        }
        let view =
            super::readiness::status_in(&mut transaction, &input.host_id, self.execution_now_ms())
                .await?;
        crate::policy::receipt(
            &mut transaction,
            principal,
            &input.operation_id,
            &digest,
            &view,
        )
        .await?;
        transaction.commit().await?;
        Ok(view)
    }

    /// Removes Tags from a Worker Host's bindings. It claims no new Run of them; Attempts
    /// it already holds run to the end. A Tag it is not bound to is left as it is.
    pub async fn unbind_host_tags(
        &self,
        principal: &str,
        input: &UnbindHostTagsRequest,
    ) -> Result<WorkerHostStatus> {
        crate::policy::operator(principal)?;
        name("operation ID", &input.operation_id)?;
        host_id(&input.host_id)?;
        let tags = binding_tags(&input.tag_ids)?;
        if tags.is_empty() || tags.len() > MAX_BINDING_TAGS {
            return Err(StoreError::InvalidArgument(
                "supply 1–256 Tag IDs to unbind".into(),
            ));
        }
        let digest = crate::policy::digest("unbind-host-tags", input);
        let (mut transaction, _) = self.write().await?;
        if let Some(prior) =
            crate::policy::replay(&mut transaction, principal, &input.operation_id, &digest).await?
        {
            return Ok(prior);
        }
        bindable_host_in(&mut transaction, &input.host_id).await?;
        for tag in &tags {
            sqlx::query("DELETE FROM supertag_v2_host_tags WHERE host_id=$1 AND tag_id=$2")
                .bind(&input.host_id)
                .bind(tag)
                .execute(&mut *transaction)
                .await?;
        }
        let view =
            super::readiness::status_in(&mut transaction, &input.host_id, self.execution_now_ms())
                .await?;
        crate::policy::receipt(
            &mut transaction,
            principal,
            &input.operation_id,
            &digest,
            &view,
        )
        .await?;
        transaction.commit().await?;
        Ok(view)
    }
}

/// Sorted, distinct, valid Tag IDs.
fn binding_tags(tags: &[String]) -> Result<Vec<String>> {
    let mut tags = tags.to_vec();
    for tag in &tags {
        name("Tag ID", tag)?;
    }
    tags.sort_unstable();
    tags.dedup();
    Ok(tags)
}

/// The User who owns a Worker Host whose bindings may change; refused for an unknown or revoked
/// host.
async fn bindable_host_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
) -> Result<Option<String>> {
    let row = host_in(transaction, id)
        .await?
        .ok_or_else(|| StoreError::NotFound(format!("Worker Host {id} was not found")))?;
    if row.try_get::<Option<i64>, _>("revoked_at_ms")?.is_some() {
        return Err(StoreError::FailedPrecondition(format!(
            "Worker Host {id} is revoked"
        )));
    }
    Ok(row.try_get("owner_user")?)
}

impl Store {
    /// Records `host:ID` with every Tag and a credential from startup configuration, as the
    /// Control Plane does for SUPERTAG_BOOTSTRAP_HOST_TOKEN.
    pub async fn seed_host(&self, id: &str, token_digest: &[u8]) -> Result<HostRecord> {
        self.seed_enrollment(Role::Host, id, token_digest).await?;
        let mut transaction = self.pool.begin().await?;
        let row = host_in(&mut transaction, id)
            .await?
            .ok_or(StoreError::PermissionDenied)?;
        transaction.commit().await?;
        host_row(&row)
    }

    pub async fn register_host(&self, id: &str, incarnation_id: &str) -> Result<HostRecord> {
        host_id(id)?;
        name("Worker Host incarnation ID", incarnation_id)?;
        let (mut transaction, _) = self.write().await?;
        let row = host_in(&mut transaction, id)
            .await?
            .ok_or(StoreError::PermissionDenied)?;
        let record = host_row(&row)?;
        if record.revoked {
            return Err(StoreError::PermissionDenied);
        }
        let generation: i64 = row.try_get("generation")?;
        let prior: Option<i64> = sqlx::query_scalar("SELECT generation FROM supertag_v2_host_incarnations WHERE host_id=$1 AND incarnation_id=$2")
            .bind(id).bind(incarnation_id).fetch_optional(&mut *transaction).await?;
        if let Some(prior) = prior {
            if prior != generation {
                return Err(StoreError::FailedPrecondition(
                    "Worker Host incarnation was replaced".into(),
                ));
            }
            transaction.rollback().await?;
            return Ok(record);
        }
        let next = next_generation(generation)?;
        let now = self.execution_now_ms();
        fence_execution_in(&mut transaction, id, generation, now).await?;
        sqlx::query("UPDATE supertag_v2_hosts SET generation=$1 WHERE host_id=$2")
            .bind(next)
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("INSERT INTO supertag_v2_host_incarnations (host_id,incarnation_id,generation,registered_at_ms) VALUES ($1,$2,$3,$4)")
            .bind(id).bind(incarnation_id).bind(next).bind(now).execute(&mut *transaction).await?;
        transaction.commit().await?;
        Ok(HostRecord {
            generation: next as u64,
            ..record
        })
    }

    pub async fn revoke_host(&self, id: &str) -> Result<HostRecord> {
        host_id(id)?;
        let (mut transaction, _) = self.write().await?;
        let row = host_in(&mut transaction, id)
            .await?
            .ok_or_else(|| StoreError::NotFound("Worker Host was not found".into()))?;
        let record = host_row(&row)?;
        if record.revoked {
            transaction.rollback().await?;
            return Ok(record);
        }
        let generation: i64 = row.try_get("generation")?;
        let next = next_generation(generation)?;
        let now = self.execution_now_ms();
        fence_execution_in(&mut transaction, id, generation, now).await?;
        sqlx::query("UPDATE supertag_v2_hosts SET generation=$1,revoked_at_ms=$2 WHERE host_id=$3")
            .bind(next)
            .bind(now)
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        revoke_enrollment_in(&mut transaction, Role::Host, id, now).await?;
        transaction.commit().await?;
        Ok(HostRecord {
            generation: next as u64,
            revoked: true,
            ..record
        })
    }
}

impl Store {
    /// Removes ephemeral Worker Hosts that went offline, or that joined and never
    /// came online. Removal revokes the host, fences its execution, unbinds its
    /// Tags, and hides it from the host list.
    pub async fn sweep_ephemeral_hosts(&self) -> Result<Vec<String>> {
        let now = self.execution_now_ms();
        // Absence counts only while this process watches. After a Control Plane
        // restart every host gets a full presence window to report again.
        let watching_since = *self.ephemeral_watch_since.get_or_init(|| now);
        let observed = watching_since.saturating_add(EPHEMERAL_REGISTRATION_GRACE_MS);
        let due = |row: &AnyRow| -> Result<bool> {
            let registered: Option<i64> = row.try_get("registered_at_ms")?;
            let deadline = match row.try_get::<Option<i64>, _>("presence_expires_at_ms")? {
                Some(presence) => presence,
                None => row
                    .try_get::<i64, _>("enrolled_at_ms")?
                    .saturating_add(EPHEMERAL_JOIN_TIMEOUT_MS),
            };
            let deadline = registered.map_or(deadline, |registered| {
                deadline.max(registered.saturating_add(EPHEMERAL_REGISTRATION_GRACE_MS))
            });
            Ok(now >= deadline.max(observed))
        };
        let query = "SELECT h.host_id, h.enrolled_at_ms, r.presence_expires_at_ms, (SELECT MAX(i.registered_at_ms) FROM supertag_v2_host_incarnations i WHERE i.host_id=h.host_id) AS registered_at_ms FROM supertag_v2_hosts h LEFT JOIN supertag_v2_host_readiness r ON r.host_id=h.host_id WHERE h.ephemeral=1 AND h.revoked_at_ms IS NULL ORDER BY h.host_id";
        let mut candidates = vec![];
        for row in sqlx::query(query).fetch_all(&self.pool).await? {
            if due(&row)? {
                candidates.push(row.try_get::<String, _>("host_id")?);
            }
        }
        if candidates.is_empty() {
            return Ok(candidates);
        }
        let (mut transaction, _) = self.write().await?;
        let mut removed = vec![];
        let mut failures =
            Failures::load_in(&mut transaction, maintenance::EPHEMERAL_HOSTS).await?;
        // Recheck under the write lock: a report may have arrived meanwhile.
        for row in sqlx::query(query).fetch_all(&mut *transaction).await? {
            let id: String = row.try_get("host_id")?;
            if !candidates.contains(&id) || !due(&row)? || failures.waiting(&id, now) {
                continue;
            }
            let tx = &mut transaction;
            if settle!(failures, tx, &id, now, |step| Box::pin(
                remove_ephemeral_in(step, &id, now)
            ))
            .is_some()
            {
                removed.push(id);
            }
        }
        crate::projects::project_sweep_in(&mut transaction, now).await?;
        transaction.commit().await?;
        Ok(removed)
    }
}

/// Removes one ephemeral Worker Host: fences its execution, unbinds its Tags and revokes it.
async fn remove_ephemeral_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
    now: i64,
) -> Result<()> {
    let generation: i64 = host_in(transaction, id)
        .await?
        .ok_or(StoreError::PermissionDenied)?
        .try_get("generation")?;
    fence_execution_in(transaction, id, generation, now).await?;
    settle_removed_host_in(transaction, id, generation, now).await?;
    sqlx::query("UPDATE supertag_v2_hosts SET generation=$1,revoked_at_ms=$2,removed_at_ms=$2,all_tags=0 WHERE host_id=$3")
        .bind(next_generation(generation)?).bind(now).bind(id)
        .execute(&mut **transaction).await?;
    sqlx::query("DELETE FROM supertag_v2_host_tags WHERE host_id=$1")
        .bind(id)
        .execute(&mut **transaction)
        .await?;
    revoke_enrollment_in(transaction, Role::Host, id, now).await
}

pub(crate) async fn current_scope_in(
    transaction: &mut Transaction<'_, Any>,
    host: &HostAuthority,
) -> Result<i64> {
    sqlx::query_scalar("SELECT all_tags FROM supertag_v2_hosts WHERE host_id=$1 AND generation=$2 AND revoked_at_ms IS NULL")
        .bind(host.id()).bind(host.generation)
        .fetch_optional(&mut **transaction).await?.ok_or(StoreError::PermissionDenied)
}

async fn host_in(transaction: &mut Transaction<'_, Any>, id: &str) -> Result<Option<AnyRow>> {
    Ok(
        sqlx::query("SELECT * FROM supertag_v2_hosts WHERE host_id=$1")
            .bind(id)
            .fetch_optional(&mut **transaction)
            .await?,
    )
}

fn host_row(row: &AnyRow) -> Result<HostRecord> {
    Ok(HostRecord {
        host_id: row.try_get("host_id")?,
        generation: row.try_get::<i64, _>("generation")? as u64,
        revoked: row.try_get::<Option<i64>, _>("revoked_at_ms")?.is_some(),
        // The API tier names the deployment's data endpoint; the store keeps none.
        data_endpoint: String::new(),
        messaging_endpoint: String::new(),
    })
}

pub(super) async fn host_exists_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
) -> Result<bool> {
    Ok(host_in(transaction, id).await?.is_some())
}

/// The execution state of a newly enrolled Worker Host: its Tag scope (Tags it runs in full,
/// and Tags it runs only the Work Sessions of), granted labels, and whether it is removed once
/// it goes offline.
#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_host_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
    all_tags: bool,
    tags: &[String],
    work_session_tags: &[String],
    ephemeral: bool,
    labels: &str,
    now: i64,
) -> Result<()> {
    let inserted = sqlx::query("INSERT INTO supertag_v2_hosts (host_id,all_tags,enrolled_at_ms,ephemeral,granted_labels) VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
        .bind(id).bind(i64::from(all_tags)).bind(now).bind(i64::from(ephemeral)).bind(labels)
        .execute(&mut **transaction).await?;
    if inserted.rows_affected() != 1 {
        return Err(StoreError::Conflict(
            "Worker Host ID is already enrolled".into(),
        ));
    }
    for (tag, work_only) in tags
        .iter()
        .map(|tag| (tag, 0))
        .chain(work_session_tags.iter().map(|tag| (tag, 1)))
    {
        sqlx::query(
            "INSERT INTO supertag_v2_host_tags (host_id,tag_id,work_sessions_only) VALUES ($1,$2,$3)",
        )
        .bind(id)
        .bind(tag)
        .bind(work_only as i64)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

async fn fence_execution_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
    generation: i64,
    now: i64,
) -> Result<()> {
    if generation == 0 {
        return Ok(());
    }
    crate::projects::project_sweep_in(transaction, now).await?;
    let principal = format!("host:{id}");
    sqlx::query("UPDATE supertag_v2_runs SET state=$1,attempt_id=NULL,host_principal=NULL,host_generation=NULL,lease_token=NULL,lease_expires_at_ms=NULL,event_sequence_base=0 WHERE host_principal=$2 AND host_generation=$3 AND state=$4")
        .bind(RunState::Queued as i64).bind(&principal).bind(generation).bind(RunState::Claimed as i64)
        .execute(&mut **transaction).await?;
    sqlx::query("UPDATE supertag_v2_runs SET state=$1,cleanup_pending=1,lease_expires_at_ms=$2 WHERE host_principal=$3 AND host_generation=$4 AND state=$5")
        .bind(RunState::Uncertain as i64).bind(now).bind(&principal).bind(generation).bind(RunState::Running as i64)
        .execute(&mut **transaction).await?;
    sqlx::query("UPDATE supertag_v2_runs SET lease_expires_at_ms=$1 WHERE host_principal=$2 AND host_generation=$3 AND state=$4 AND cleanup_pending=1")
        .bind(now).bind(&principal).bind(generation).bind(RunState::Cancelled as i64)
        .execute(&mut **transaction).await?;
    Ok(())
}

/// A removed ephemeral host can never report again, so its interrupted Attempts count as
/// stopped, and the Control Plane decides for each as it does when a host reclaims one (see
/// [`settle_lost_attempt_in`]): a Run whose Attempt did nothing that cannot be repeated is
/// queued to run elsewhere, any other fails saying why, because the removed host may still be
/// running it, and a cancelled one finishes its cleanup.
async fn settle_removed_host_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
    generation: i64,
    now: i64,
) -> Result<()> {
    if generation == 0 {
        return Ok(());
    }
    let principal = format!("host:{id}");
    let rows = sqlx::query("SELECT * FROM supertag_v2_runs t WHERE host_principal=$1 AND host_generation=$2 AND state=$3 AND attempt_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM supertag_v2_attempt_resolutions r WHERE r.attempt_id=t.attempt_id) ORDER BY run_id")
        .bind(&principal).bind(generation).bind(RunState::Uncertain as i64)
        .fetch_all(&mut **transaction).await?;
    for row in rows {
        let run = run_row(&row)?;
        let Some(attempt_id) = run.attempt_id.clone() else {
            continue;
        };
        settle_lost_attempt_in(
            transaction,
            &run,
            &attempt_id,
            RunState::Failed,
            AUTOMATIC_PRINCIPAL,
            &format!("Ephemeral Worker Host {id} went offline and was removed."),
            false,
            removed_host_result,
            now,
        )
        .await?;
        crate::audit::insert_in(
            transaction,
            None,
            now,
            crate::operator_access::AuditRecord {
                actor: AUTOMATIC_PRINCIPAL.into(),
                action: "attempt.resolve".into(),
                target: format!("Run/{}", run.run_id),
                succeeded: true,
                code: "OK".into(),
                method: "automatic".into(),
            },
            "Run",
        )
        .await?;
    }
    sqlx::query("UPDATE supertag_v2_runs SET cleanup_pending=0,cleanup_observed=1 WHERE host_principal=$1 AND host_generation=$2 AND state=$3 AND cleanup_pending=1")
        .bind(&principal).bind(generation).bind(RunState::Cancelled as i64)
        .execute(&mut **transaction).await?;
    crate::teams::requeue_halted_in(transaction, now).await
}

/// The result of a Run that is not run again after its ephemeral Worker Host was removed.
fn removed_host_result(reason: &str) -> String {
    format!(
        "Execution was interrupted before the harness finished: its ephemeral Worker Host went offline and was removed. The outcome is unknown, and SuperTag did not run the Run again because {reason}."
    )
}

fn next_generation(generation: i64) -> Result<i64> {
    generation
        .checked_add(1)
        .ok_or_else(|| StoreError::FailedPrecondition("Worker Host generation is exhausted".into()))
}

fn host_id(id: &str) -> Result<()> {
    enrollee_name(id)
}

impl Store {
    /// An idle reader proves current custody, not possession of an old lease.
    /// Resolve the Workspace from the accepted delivery and current catalog only.
    pub(crate) async fn coordination_source(
        &self,
        host: &HostAuthority,
        input: &InspectAttemptRequest,
    ) -> Result<WorkspaceSourceBundle> {
        name("Run ID", &input.run_id)?;
        name("Attempt ID", &input.attempt_id)?;
        if !input.lease_token.is_empty() {
            return Err(super::invalid("an idle read has no lease"));
        }
        let mut tx = self.pool.begin().await?;
        let scope = current_scope_in(&mut tx, host).await?;
        let row = sqlx::query(
          "SELECT r.*, d.reference AS delivered, t.workspace_id AS current_workspace FROM supertag_v2_runs r
          JOIN supertag_v2_workspace_heads h ON h.tag_id=r.tag_id AND h.session_id=r.session_id AND h.attempt_id=r.attempt_id
          JOIN supertag_v2_workspace_deliveries d ON d.attempt_id=h.attempt_id AND d.run_id=r.run_id
          JOIN supertag_v2_tags t ON t.tag_id=r.tag_id AND t.retired_at_ms IS NULL
          WHERE r.run_id=$1 AND r.attempt_id=$2 AND r.host_principal=$3 AND r.host_generation=$4
          AND d.holder_host_id=$5 AND d.committed_at_ms IS NOT NULL AND r.state=$6
          AND NOT EXISTS (
            SELECT 1 FROM supertag_v2_work_session_runs k
            JOIN supertag_v2_work_sessions w ON w.work_session_id=k.work_session_id
            WHERE k.run_id=r.run_id AND w.closed_at_ms IS NOT NULL
          )",
        )
        .bind(&input.run_id)
        .bind(&input.attempt_id)
        .bind(&host.principal)
        .bind(host.generation)
        .bind(host.id())
        .bind(RunState::Succeeded as i64)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::PermissionDenied)?;
        let run = run_row(&row)?;
        let delivery: WorkspaceDeliveryReference =
            crate::policy::decode(&row.try_get::<Vec<u8>, _>("delivered")?)?;
        if delivery.head_commit == delivery.base_commit
            || !authority::serves_tag(&mut tx, scope, host.id(), &run).await?
        {
            return Err(StoreError::PermissionDenied);
        }
        let pinned = run
            .workspace
            .and_then(|spec| spec.remote)
            .filter(|w| w.mascc.is_some())
            .ok_or(StoreError::PermissionDenied)?;
        if row
            .try_get::<Option<String>, _>("current_workspace")?
            .as_ref()
            != Some(&pinned.workspace_id)
        {
            return Err(StoreError::PermissionDenied);
        }
        let current = crate::remote_workspaces::catalog_in(&mut tx, &pinned.workspace_id)
            .await?
            .filter(|w| {
                w.mascc.is_some() && w.revision == pinned.revision && w.remote == pinned.remote
            })
            .ok_or(StoreError::PermissionDenied)?;
        let landings: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT payload FROM supertag_v2_workspace_landings
             WHERE tag_id=$1 AND session_id=$2 AND state=$3",
        )
        .bind(&run.tag_id)
        .bind(&run.session_id)
        .bind(WorkspaceLandingState::Landed as i64)
        .fetch_all(&mut *tx)
        .await?;
        for bytes in landings {
            let landed: WorkspaceLanding = crate::policy::decode(&bytes)?;
            if landed.mode() == WorkspaceLandingMode::Merge
                && landed
                    .delivery
                    .is_some_and(|d| d.head_commit == delivery.head_commit)
            {
                return Err(StoreError::PermissionDenied);
            }
        }
        tx.commit().await?;
        Ok(WorkspaceSourceBundle {
            workspace: Some(current),
            minted_credentials_only: self.minted_credentials_only(host, &input.run_id).await?,
            ..Default::default()
        })
    }
}
