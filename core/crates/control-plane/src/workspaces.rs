use prost::Message;
use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{v2::*, validate_workspace_delivery};
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store, StoreError,
    store::{HostAuthority, Result, invalid, lease_is_live, name, owned},
};

impl Store {
    /// Records the commit the running Attempt's Worker Host resolved for its Run's Workspace
    /// branch. The first resolution in a Session wins: it is recorded on every unresolved Run of
    /// the Session that follows the same branch, and a later or repeated report returns the
    /// recorded commit unchanged.
    pub async fn resolve_workspace_ref(
        &self,
        host: &HostAuthority,
        input: &ResolveWorkspaceRefRequest,
    ) -> Result<Run> {
        let attempt = input
            .attempt
            .as_ref()
            .ok_or_else(|| invalid("Attempt is required"))?;
        if !supertag_protocol::valid_git_commit(&input.base_commit) {
            return Err(invalid("full Git base commit required"));
        }
        let (mut tx, _) = self.write().await?;
        let run = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        require_running(&run, self.execution_now_ms())?;
        let spec = workspace_from_row(&run)?.ok_or_else(|| invalid("Attempt has no workspace"))?;
        if spec.base_ref.is_empty() {
            return Err(StoreError::FailedPrecondition(
                "Run Workspace does not follow a branch".into(),
            ));
        }
        if spec.base_commit.is_empty() {
            sqlx::query(
                "UPDATE supertag_v2_runs SET workspace_base_commit=$1
                 WHERE tag_id=$2 AND session_id=$3 AND workspace_id=$4 AND workspace_base_ref=$5
                   AND workspace_base_commit='' AND state IN ($6,$7,$8)",
            )
            .bind(&input.base_commit)
            .bind(run.try_get::<String, _>("tag_id")?)
            .bind(run.try_get::<String, _>("session_id")?)
            .bind(&spec.workspace_id)
            .bind(&spec.base_ref)
            // A Run that ended unresolved never started from any commit, so it stays unresolved.
            .bind(RunState::Queued as i64)
            .bind(RunState::Claimed as i64)
            .bind(RunState::Running as i64)
            .execute(&mut *tx)
            .await?;
        }
        let mut run = crate::store::run_in(&mut tx, &attempt.run_id).await?;
        // The host commits from this copy, so it carries the Tag's authorship like every other.
        crate::workspace_landings::with_author_in(&mut tx, &mut run).await?;
        crate::projects::hand_over_in(&mut tx, &mut run, host.id()).await?;
        tx.commit().await?;
        Ok(run)
    }

    pub async fn get_workspace_continuation(
        &self,
        host: &HostAuthority,
        attempt: &InspectAttemptRequest,
    ) -> Result<Option<WorkspaceDeliveryReference>> {
        let mut tx = self.pool.begin().await?;
        let run = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        require_running(&run, self.execution_now_ms())?;
        workspace_from_row(&run)?.ok_or_else(|| invalid("Attempt has no workspace"))?;
        let delivery = continuation_in(&mut tx, &run).await?;
        tx.commit().await?;
        Ok(delivery)
    }

    /// The running Attempt waits for the Worker Host holding its Session's last delivery, which is
    /// not connected, or no longer waits. The Run then names that host, taken from the delivery,
    /// so `describe run`, `placement explain` and its conversation say what it waits for.
    pub async fn report_waiting_for_holder(
        &self,
        host: &HostAuthority,
        input: &ReportWaitingForHolderRequest,
    ) -> Result<Run> {
        let _wake = self.hint_after_commit();
        let attempt = input
            .attempt
            .as_ref()
            .ok_or_else(|| invalid("Attempt is required"))?;
        let (mut tx, _) = self.write().await?;
        let run = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        require_running(&run, self.execution_now_ms())?;
        let holder = if input.waiting {
            let delivery = continuation_in(&mut tx, &run)
                .await?
                .ok_or_else(|| invalid("Attempt has no Session continuation to wait for"))?;
            Some(delivery_holder_in(&mut tx, &delivery).await?.host_id)
        } else {
            None
        };
        sqlx::query("UPDATE supertag_v2_runs SET waiting_holder=$1 WHERE run_id=$2")
            .bind(&holder)
            .bind(&attempt.run_id)
            .execute(&mut *tx)
            .await?;
        let run = crate::store::run_in(&mut tx, &attempt.run_id).await?;
        tx.commit().await?;
        Ok(run)
    }

    pub async fn reserve_workspace_delivery(
        &self,
        host: &HostAuthority,
        input: &WorkspaceDeliveryRequest,
    ) -> Result<WorkspaceDeliveryReference> {
        self.record_workspace_delivery(host, input, false).await
    }

    pub async fn commit_workspace_delivery(
        &self,
        host: &HostAuthority,
        input: &WorkspaceDeliveryRequest,
    ) -> Result<WorkspaceDeliveryReference> {
        self.record_workspace_delivery(host, input, true).await
    }

    async fn record_workspace_delivery(
        &self,
        host: &HostAuthority,
        input: &WorkspaceDeliveryRequest,
        commit: bool,
    ) -> Result<WorkspaceDeliveryReference> {
        let attempt = input
            .attempt
            .as_ref()
            .ok_or_else(|| invalid("Attempt identity required"))?;
        let reference = input
            .delivery
            .as_ref()
            .ok_or_else(|| invalid("workspace delivery required"))?;
        validate_workspace_delivery(reference).map_err(|error| invalid(error.message()))?;
        let delivery_id = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(&attempt.run_id, &attempt.attempt_id))?)
        );
        if reference.delivery_id != delivery_id {
            return Err(invalid("workspace delivery does not identify this Attempt"));
        }

        let (mut tx, _) = self.write().await?;
        let run = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        let prior = sqlx::query("SELECT reference,committed_at_ms FROM supertag_v2_workspace_deliveries WHERE attempt_id=$1 AND run_id=$2")
            .bind(&attempt.attempt_id).bind(&attempt.run_id).fetch_optional(&mut *tx).await?;
        let now = self.execution_now_ms();
        if let Some(prior) = prior {
            if &decode_delivery(prior.try_get("reference")?)? != reference {
                return Err(StoreError::Conflict(
                    "Attempt already reserved a different workspace delivery".into(),
                ));
            }
            if commit
                && prior
                    .try_get::<Option<i64>, _>("committed_at_ms")?
                    .is_none()
            {
                require_running(&run, now)?;
                sqlx::query("UPDATE supertag_v2_workspace_deliveries SET committed_at_ms=$1 WHERE attempt_id=$2")
                    .bind(now).bind(&attempt.attempt_id).execute(&mut *tx).await?;
            } else if !commit {
                require_running(&run, now)?;
            }
        } else {
            require_running(&run, now)?;
            if commit {
                return Err(StoreError::FailedPrecondition(
                    "workspace delivery must be reserved first".into(),
                ));
            }
            let spec =
                workspace_from_row(&run)?.ok_or_else(|| invalid("Attempt has no workspace"))?;
            let previous = continuation_in(&mut tx, &run).await?;
            let start = previous
                .as_ref()
                .map_or(&spec.base_commit, |value| &value.head_commit);
            if reference.workspace_id != spec.workspace_id
                || reference.base_commit != spec.base_commit
                || &reference.start_commit != start
            {
                return Err(StoreError::FailedPrecondition(
                    "workspace delivery does not match the accepted pins".into(),
                ));
            }
            // The reporting host holds the patch and bundle; the Control Plane stores neither.
            sqlx::query("INSERT INTO supertag_v2_workspace_deliveries (attempt_id,run_id,reference,holder_host_id) VALUES ($1,$2,$3,$4)")
                .bind(&attempt.attempt_id).bind(&attempt.run_id).bind(reference.encode_to_vec()).bind(host.id()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(reference.clone())
    }

    /// The latest accepted delivery of the one Session the principal may read with this ID,
    /// optionally of one Tag. Two such Sessions are ambiguous and require the Tag.
    pub async fn get_session_delivery(
        &self,
        principal: &str,
        input: &GetSessionDeliveryRequest,
    ) -> Result<SessionDelivery> {
        name("Session ID", &input.session_id)?;
        if !input.tag_id.is_empty() {
            name("Tag ID", &input.tag_id)?;
        }
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query("SELECT h.tag_id,d.run_id,d.reference FROM supertag_v2_workspace_heads h JOIN supertag_v2_workspace_deliveries d ON d.attempt_id=h.attempt_id WHERE h.session_id=$1 AND ($2='' OR h.tag_id=$2) AND d.committed_at_ms IS NOT NULL ORDER BY h.tag_id")
            .bind(&input.session_id)
            .bind(&input.tag_id)
            .fetch_all(&mut *tx)
            .await?;
        let mut found = Vec::new();
        for row in rows {
            let run_id: String = row.try_get("run_id")?;
            if crate::conversations::run_access_in(&mut tx, principal, &run_id).await? {
                found.push(SessionDelivery {
                    run_id,
                    tag_id: row.try_get("tag_id")?,
                    session_id: input.session_id.clone(),
                    delivery: Some(decode_delivery(row.try_get("reference")?)?),
                });
            }
        }
        tx.commit().await?;
        match found.len() {
            0 => Err(StoreError::NotFound(
                "Session has no delivered Workspace commits".into(),
            )),
            1 => Ok(found.remove(0)),
            _ => Err(invalid(
                "more than one Tag has a Session with this ID; name the Tag",
            )),
        }
    }
}

/// The Worker Host holding a committed delivery's bytes, for a reader already authorized for
/// exactly this reference.
pub(crate) async fn delivery_holder_in(
    tx: &mut Transaction<'_, Any>,
    reference: &WorkspaceDeliveryReference,
) -> Result<BlobHolder> {
    let row = sqlx::query(
        "SELECT attempt_id,holder_host_id FROM supertag_v2_workspace_deliveries
         WHERE reference=$1 AND committed_at_ms IS NOT NULL",
    )
    .bind(reference.encode_to_vec())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| StoreError::NotFound("Workspace delivery was not recorded".into()))?;
    let host_id: String = row.try_get("holder_host_id")?;
    if host_id.is_empty() {
        return Err(StoreError::NotFound(
            "Workspace delivery has no holding Worker Host".into(),
        ));
    }
    Ok(BlobHolder {
        host_id,
        attempt_id: row.try_get("attempt_id")?,
    })
}

impl Store {
    /// The Worker Host holding a committed delivery's bytes. Callers authorize the reference first.
    pub async fn workspace_delivery_holder(
        &self,
        reference: &WorkspaceDeliveryReference,
    ) -> Result<BlobHolder> {
        let mut tx = self.pool.begin().await?;
        let holder = delivery_holder_in(&mut tx, reference).await?;
        tx.commit().await?;
        Ok(holder)
    }

    /// Where a delivered Attempt's commits are besides its holding host: the delivering Run's
    /// remote Workspace, if it has one, and its Session branch.
    pub async fn delivery_source(
        &self,
        holder: &BlobHolder,
    ) -> Result<(Option<supertag_protocol::v2::Workspace>, String)> {
        let mut tx = self.pool.begin().await?;
        let run_id: String = sqlx::query_scalar(
            "SELECT run_id FROM supertag_v2_workspace_deliveries WHERE attempt_id=$1",
        )
        .bind(&holder.attempt_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| StoreError::NotFound("Workspace delivery was not recorded".into()))?;
        let run = crate::store::run_in(&mut tx, &run_id).await?;
        tx.commit().await?;
        let branch = supertag_protocol::session_branch(&run.tag_id, &run.session_id);
        Ok((run.workspace.and_then(|spec| spec.remote), branch))
    }
}

pub(crate) async fn finish_in(
    tx: &mut Transaction<'_, Any>,
    run: &AnyRow,
    input: &FinishRunRequest,
) -> Result<()> {
    let spec = workspace_from_row(run)?;
    let Some(reference) = input.workspace_delivery.as_ref() else {
        return if spec.is_some() {
            Err(StoreError::FailedPrecondition(
                "successful workspace Run requires durable delivery".into(),
            ))
        } else {
            Ok(())
        };
    };
    if spec.is_none() {
        return Err(invalid("Run has no workspace"));
    }
    let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT reference FROM supertag_v2_workspace_deliveries WHERE attempt_id=$1 AND run_id=$2 AND committed_at_ms IS NOT NULL")
        .bind(&input.attempt_id).bind(&input.run_id).fetch_optional(&mut **tx).await?;
    let accepted = bytes.ok_or_else(|| {
        StoreError::FailedPrecondition("workspace delivery has not been committed".into())
    })?;
    if &decode_delivery(accepted)? != reference {
        return Err(StoreError::Conflict(
            "Finish named a different workspace delivery".into(),
        ));
    }
    sqlx::query("UPDATE supertag_v2_runs SET workspace_delivery=$1 WHERE run_id=$2")
        .bind(reference.encode_to_vec())
        .bind(&input.run_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO supertag_v2_workspace_heads (tag_id,session_id,attempt_id) VALUES ($1,$2,$3) ON CONFLICT(tag_id,session_id) DO UPDATE SET attempt_id=excluded.attempt_id")
        .bind(run.try_get::<String,_>("tag_id")?)
        .bind(run.try_get::<String,_>("session_id")?)
        .bind(&input.attempt_id)
        .execute(&mut **tx).await?;
    Ok(())
}

/// The Worker Host a queued Run of a local Workspace waits for: the host holding its Session's
/// last delivery, since a local Workspace's Session continues only where its commits are. `None`
/// when `claimer` is that host, the Run's Workspace is remote (any host reads its Session branch
/// from the remote), or the Session has no delivery yet.
pub(crate) async fn local_holder_wait_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    claimer: Option<&str>,
) -> Result<Option<String>> {
    if run
        .workspace
        .as_ref()
        .is_none_or(|spec| spec.remote.is_some())
    {
        return Ok(None);
    }
    let Some(row) = sqlx::query(
        "SELECT d.holder_host_id,d.reference FROM supertag_v2_workspace_heads h
         JOIN supertag_v2_workspace_deliveries d ON h.attempt_id=d.attempt_id
         WHERE h.tag_id=$1 AND h.session_id=$2 AND d.committed_at_ms IS NOT NULL",
    )
    .bind(&run.tag_id)
    .bind(&run.session_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(None);
    };
    // A delivery that committed nothing leaves the Session at its base, which any host has.
    let delivery = decode_delivery(row.try_get("reference")?)?;
    if delivery.head_commit == delivery.base_commit {
        return Ok(None);
    }
    let holder: String = row.try_get("holder_host_id")?;
    Ok((!holder.is_empty() && claimer != Some(holder.as_str())).then_some(holder))
}

pub(crate) async fn continuation_in(
    tx: &mut Transaction<'_, Any>,
    run: &AnyRow,
) -> Result<Option<WorkspaceDeliveryReference>> {
    let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT d.reference FROM supertag_v2_workspace_heads h JOIN supertag_v2_workspace_deliveries d ON h.attempt_id=d.attempt_id WHERE h.tag_id=$1 AND h.session_id=$2 AND d.committed_at_ms IS NOT NULL")
        .bind(run.try_get::<String,_>("tag_id")?)
        .bind(run.try_get::<String,_>("session_id")?)
        .fetch_optional(&mut **tx).await?;
    let Some(delivery) = bytes.map(decode_delivery).transpose()? else {
        return Ok(None);
    };
    // A delivery that changed nothing holds no work to continue. A Session that has delivered
    // none follows its branch anew for each Run (see `bind_session_ref_in`), so such a delivery
    // from an older commit of the branch is no starting point: the Run starts from its own.
    let base: String = run.try_get("workspace_base_commit")?;
    if delivery.head_commit == delivery.base_commit && delivery.base_commit != base {
        return Ok(None);
    }
    Ok(Some(delivery))
}

/// The stored form of a Workspace's followed branch: absent when it pins a commit.
pub(crate) fn encode_base_ref(workspace: Option<&WorkspaceSpec>) -> Option<&str> {
    workspace
        .filter(|spec| !spec.base_ref.is_empty())
        .map(|spec| spec.base_ref.as_str())
}

/// A Run of a Tag that follows a branch, in a Session that delivered a commit, works on the base
/// that delivery was made on, so the Session continues its own work and never moves under it.
pub(crate) async fn bind_session_ref_in(
    tx: &mut Transaction<'_, Any>,
    (tag_id, session_id): (&str, &str),
    workspace: &mut Option<WorkspaceSpec>,
) -> Result<()> {
    let Some(spec) = workspace
        .as_mut()
        .filter(|spec| !spec.base_ref.is_empty() && spec.base_commit.is_empty())
    else {
        return Ok(());
    };
    // A Session that delivered no commit of its own has nothing to continue from, so its next
    // Run follows the branch where it is now instead of where the Session first found it: a
    // long-lived conversation or Project would otherwise work on its first day's code forever.
    let head: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT d.reference FROM supertag_v2_workspace_heads h
           JOIN supertag_v2_workspace_deliveries d ON d.attempt_id=h.attempt_id
          WHERE h.tag_id=$1 AND h.session_id=$2 AND d.committed_at_ms IS NOT NULL",
    )
    .bind(tag_id)
    .bind(session_id)
    .fetch_optional(&mut **tx)
    .await?;
    // A Session that delivered a commit continues from that delivery, so its next Run works on
    // the base that delivery was made on. That is not always the Session's first base: before its
    // first commit the Session followed the branch, so the delivery may sit on a later commit.
    let Some(head) = head.map(decode_delivery).transpose()? else {
        return Ok(());
    };
    if head.head_commit == head.base_commit || head.workspace_id != spec.workspace_id {
        return Ok(());
    }
    spec.base_commit = head.base_commit;
    Ok(())
}

/// Current policy compared with a Run that already resolved the branch it follows: the same
/// Workspace and branch keep that commit.
pub(crate) fn inherit_resolved_ref(
    current: &mut Option<WorkspaceSpec>,
    prior: Option<&WorkspaceSpec>,
) {
    if let (Some(current), Some(prior)) = (current, prior)
        && !current.base_ref.is_empty()
        && current.base_commit.is_empty()
        && current.workspace_id == prior.workspace_id
        && current.base_ref == prior.base_ref
    {
        current.base_commit = prior.base_commit.clone();
    }
}

/// Whether a Run keeps its Session's Workspace. Two Runs that follow the same branch match even
/// when only one has resolved it yet; the Session's resolution then applies to both.
pub(crate) fn same_session_workspace(
    previous: Option<&WorkspaceSpec>,
    next: Option<&WorkspaceSpec>,
) -> bool {
    // A merge follow-up's commit and the commit authorship belong to one Run, not the Session.
    let session = |spec: &WorkspaceSpec| WorkspaceSpec {
        merge_commit: String::new(),
        author_name: String::new(),
        author_email: String::new(),
        co_author: String::new(),
        // A reference's pin is the Session's, so only what it selects must match.
        references: spec
            .references
            .iter()
            .map(|reference| WorkspaceReference {
                base_commit: String::new(),
                remote: reference.remote.as_ref().map(|remote| Workspace {
                    commit: String::new(),
                    resolved_ref: String::new(),
                    ..remote.clone()
                }),
                ..reference.clone()
            })
            .collect(),
        ..spec.clone()
    };
    let previous = previous.map(session);
    let next = next.map(session);
    match (previous.as_ref(), next.as_ref()) {
        (Some(previous), Some(next)) if !next.base_ref.is_empty() => {
            let unresolved = |spec: &WorkspaceSpec| WorkspaceSpec {
                base_commit: String::new(),
                ..spec.clone()
            };
            unresolved(previous) == unresolved(next)
        }
        _ => previous == next,
    }
}

pub(crate) fn workspace_from_row(row: &AnyRow) -> Result<Option<WorkspaceSpec>> {
    let id: Option<String> = row.try_get("workspace_id")?;
    let base: Option<String> = row.try_get("workspace_base_commit")?;
    let base_ref: Option<String> = row.try_get("workspace_base_ref")?;
    // Tag rows have no remote copy: admission resolves their configured catalog.
    let bytes = match row.try_get::<Vec<u8>, _>("workspace_remote") {
        Ok(bytes) => bytes,
        Err(sqlx::Error::ColumnNotFound(_)) => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let remote = if bytes.is_empty() {
        None
    } else {
        Some(crate::policy::decode(&bytes)?)
    };
    let merge_commit = match row.try_get::<String, _>("workspace_merge_commit") {
        Ok(commit) => commit,
        Err(sqlx::Error::ColumnNotFound(_)) => String::new(),
        Err(error) => return Err(error.into()),
    };
    let references = match row.try_get::<Option<Vec<u8>>, _>("workspace_references") {
        Ok(bytes) => crate::workspace_references::decode(bytes)?,
        Err(sqlx::Error::ColumnNotFound(_)) => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    match (id, base) {
        (Some(workspace_id), Some(base_commit)) => Ok(Some(WorkspaceSpec {
            workspace_id,
            base_commit,
            remote,
            merge_commit,
            mounts: crate::workspace_mounts::decode(row.try_get("workspace_mounts")?)?,
            mcp_servers: decode_mcp_servers(row.try_get("workspace_mcp_servers")?)?,
            base_ref: base_ref.unwrap_or_default(),
            references,
            ..Default::default()
        })),
        (None, None) => Ok(None),
        _ => Err(sqlx::Error::Protocol("incomplete stored workspace policy".into()).into()),
    }
}

/// A Workspace's selected `.mcp.json` servers as stored: absent when it selects none.
pub(crate) fn encode_mcp_servers(workspace: Option<&WorkspaceSpec>) -> Option<String> {
    workspace
        .filter(|spec| !spec.mcp_servers.is_empty())
        .map(|spec| serde_json::to_string(&spec.mcp_servers).expect("names serialize"))
}

fn decode_mcp_servers(value: Option<String>) -> Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let mut names: Vec<String> = serde_json::from_str(&value)?;
    let stored = names.clone();
    if !supertag_protocol::mcp::normalize_workspace_servers(&mut names) || names != stored {
        return Err(sqlx::Error::Protocol("invalid stored Workspace MCP servers".into()).into());
    }
    Ok(names)
}

pub(crate) fn delivery_from_row(row: &AnyRow) -> Result<Option<WorkspaceDeliveryReference>> {
    row.try_get::<Option<Vec<u8>>, _>("workspace_delivery")?
        .map(decode_delivery)
        .transpose()
}

fn decode_delivery(bytes: Vec<u8>) -> Result<WorkspaceDeliveryReference> {
    WorkspaceDeliveryReference::decode(bytes.as_slice())
        .map_err(|error| sqlx::Error::Decode(Box::new(error)).into())
}

fn require_running(row: &AnyRow, now: i64) -> Result<()> {
    if row.try_get::<i64, _>("state")? != RunState::Running as i64 || !lease_is_live(row, now)? {
        return Err(StoreError::FailedPrecondition(
            "Attempt is not running with current authority".into(),
        ));
    }
    Ok(())
}

#[tonic::async_trait]
impl workspace_directory_server::WorkspaceDirectory for ControlPlane {
    async fn get_source(
        &self,
        request: Request<DownloadWorkspaceSourceRequest>,
    ) -> std::result::Result<Response<WorkspaceSourceBundle>, Status> {
        let host = self.host_authority(&request)?;
        Ok(Response::new(
            self.store
                .get_workspace_source(&host, request.get_ref())
                .await?,
        ))
    }

    async fn get_coordination_source(
        &self,
        request: Request<InspectAttemptRequest>,
    ) -> std::result::Result<Response<WorkspaceSourceBundle>, Status> {
        let host = self.host_authority(&request)?;
        Ok(Response::new(
            self.store
                .coordination_source(&host, request.get_ref())
                .await?,
        ))
    }

    async fn get_review_artifact(
        &self,
        request: Request<GetReviewArtifactRequest>,
    ) -> std::result::Result<Response<HeldWorkspaceDelivery>, Status> {
        let host = self.host_authority(&request)?;
        let input = request.into_inner();
        let delivery = self.store.get_review_artifact(&host, &input).await?;
        let minted_credentials_only = self
            .store
            .minted_credentials_only(
                &host,
                &input
                    .attempt
                    .as_ref()
                    .ok_or_else(|| Status::invalid_argument("Attempt is required"))?
                    .run_id,
            )
            .await?;
        let holder = self.store.workspace_delivery_holder(&delivery).await?;
        let (workspace, session_branch) = self.store.delivery_source(&holder).await?;
        Ok(Response::new(HeldWorkspaceDelivery {
            delivery: Some(delivery),
            holder: Some(holder),
            workspace,
            session_branch,
            minted_credentials_only,
        }))
    }

    async fn get_continuation(
        &self,
        request: Request<InspectAttemptRequest>,
    ) -> std::result::Result<Response<WorkspaceContinuation>, Status> {
        let host = self.host_authority(&request)?;
        let delivery = self
            .store
            .get_workspace_continuation(&host, &request.into_inner())
            .await?;
        let holder = match &delivery {
            Some(delivery) => Some(self.store.workspace_delivery_holder(delivery).await?),
            None => None,
        };
        Ok(Response::new(WorkspaceContinuation { delivery, holder }))
    }

    async fn reserve_delivery(
        &self,
        request: Request<WorkspaceDeliveryRequest>,
    ) -> std::result::Result<Response<WorkspaceDeliveryReference>, Status> {
        let host = self.host_authority(&request)?;
        Ok(Response::new(
            self.store
                .reserve_workspace_delivery(&host, &request.into_inner())
                .await?,
        ))
    }

    async fn commit_delivery(
        &self,
        request: Request<WorkspaceDeliveryRequest>,
    ) -> std::result::Result<Response<WorkspaceDeliveryReference>, Status> {
        let host = self.host_authority(&request)?;
        Ok(Response::new(
            self.store
                .commit_workspace_delivery(&host, &request.into_inner())
                .await?,
        ))
    }
}
