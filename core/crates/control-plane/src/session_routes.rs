//! Moving a Session to a named credential profile: one Run, in a new native conversation.
//!
//! A native conversation belongs to the provider account it began on; a provider refuses to restore
//! it under another. So an operator who moves a Session to another account authorizes a fresh one,
//! and [`Store::start_session_route`] accepts its first Run, binds the Session to the profile, and
//! drops the old conversation's checkpoint in one write transaction. Later Runs of the Session copy
//! the binding when they are accepted (see `insert_accepted_run`), so they run under the same
//! profile and resume the new conversation as any Session does.
//!
//! Every write takes the store's one write order first, so a route, a competing Run, and a fence
//! are strictly ordered, on SQLite and PostgreSQL and across replicas. What an operation ID did is
//! a row kept for good: a Run it started, or a fence that says it started nothing. A Start that
//! arrives after its fence finds the row and is refused, which is what makes "absent" final.

use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*, valid_credential_profile};
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store, StoreError,
    store::{Result, invalid, name, run_in, run_row, text},
    work_sessions,
};

const STARTED: i64 = 1;
const FENCED: i64 = 2;
/// The most routed Runs that may be queued or running at once, across the deployment. The Worker
/// Host's own slots bound what executes; this bounds what a controller may pile up.
pub const MAX_ACTIVE_ROUTES: i64 = 32;

/// What a fresh native conversation does not have, for every receipt.
const NOT_CARRIED: [&str; 4] = [
    "The previous native conversation: its transcript, reasoning, tool calls and tool output, and anything only it held. It is not copied, and no later turn resumes it.",
    "The Tag's native memory: turns of this Session neither read nor write it while the Session is bound to a credential profile.",
    "Changes the last Attempt made in its checkout but did not deliver. The Workspace continues from the Session's last verified delivery.",
    "Native tasks, background processes, and temporary files of earlier Attempts.",
];
/// What the new account's provider does receive, for every receipt.
const CARRIED: [&str; 4] = [
    "The Run's request, its Tag's instructions, Context Items and Project context, and the accepted permissions.",
    "The Session's bounded SuperTag recap: its recent requests, replies and messages, and its written summary.",
    "The Session's Workspace, from its last verified delivery.",
    "SuperTag's own record of the Tag's earlier Sessions and stored traces, through the tools the turn has for reading them.",
];

/// What an empty prompt adds before the failed request it runs again.
const REPEATED: &str = "(This turn runs a request again in a new conversation, because the turn that first had it failed. Work from the Workspace and this Session's record, and check what was already done before you repeat an action outside the Workspace.)";

fn refused<T>(message: impl Into<String>) -> Result<T> {
    Err(StoreError::FailedPrecondition(message.into()))
}

fn receipt_row(row: &AnyRow) -> Result<SessionRouteReceipt> {
    Ok(SessionRouteReceipt {
        operation_id: row.try_get("operation_id")?,
        session_id: row.try_get("session_id")?,
        profile: row.try_get("profile")?,
        conversation: NativeConversation::Fresh as i32,
        run_id: row.try_get("run_id")?,
        tag_id: row.try_get("tag_id")?,
        expected_run_id: row.try_get("expected_run_id")?,
        accepted_at_ms: row.try_get("created_at_ms")?,
        not_carried: NOT_CARRIED.map(str::to_owned).to_vec(),
        carried: CARRIED.map(str::to_owned).to_vec(),
    })
}

async fn route_in(tx: &mut Transaction<'_, Any>, operation_id: &str) -> Result<Option<AnyRow>> {
    Ok(
        sqlx::query("SELECT * FROM supertag_v2_session_routes WHERE operation_id=$1")
            .bind(operation_id)
            .fetch_optional(&mut **tx)
            .await?,
    )
}

fn not_visible() -> StoreError {
    StoreError::NotFound("Session route was not found".into())
}

/// Whether any row matches `sql`, whose `$1` and `$2` are the Tag and the Session.
async fn found(
    tx: &mut Transaction<'_, Any>,
    sql: &str,
    (tag, session): (&str, &str),
) -> Result<bool> {
    Ok(
        sqlx::query_scalar::<_, i64>(&format!("SELECT CAST(1 AS BIGINT) WHERE EXISTS ({sql})"))
            .bind(tag)
            .bind(session)
            .fetch_optional(&mut **tx)
            .await?
            .is_some(),
    )
}

/// Refuses a Session whose last Attempt may still run or may have done something nobody confirmed:
/// every Run of it must have ended with its execution stopped, and nothing it began may be open.
async fn require_settled_in(
    tx: &mut Transaction<'_, Any>,
    session: (&str, &str),
    expected: &Run,
) -> Result<()> {
    if !matches!(expected.state(), RunState::Succeeded | RunState::Failed) {
        return refused(match expected.state() {
            RunState::Cancelled => {
                "the Session's latest Run was cancelled; submit new work to it before you route it"
            }
            RunState::Uncertain => {
                "the Session's latest Attempt has an unknown outcome; resolve it first (supertag run resolve-attempt)"
            }
            _ => "the Session's latest Run has not finished",
        });
    }
    if found(
        tx,
        &format!(
            "SELECT 1 FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2
             AND (state NOT IN ({},{},{}) OR cleanup_pending<>0 OR halt_requeue<>0)",
            RunState::Succeeded as i32,
            RunState::Failed as i32,
            RunState::Cancelled as i32
        ),
        session,
    )
    .await?
    {
        return refused(
            "an earlier Run of the Session has not ended, or is not known to have stopped",
        );
    }
    let last = sqlx::query(
        "SELECT attempt_id,cleanup_observed,cleanup_failure FROM supertag_v2_runs
         WHERE tag_id=$1 AND session_id=$2 AND attempt_id IS NOT NULL
         ORDER BY accepted_order DESC LIMIT 1",
    )
    .bind(session.0)
    .bind(session.1)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(last) = last else {
        return refused("the Session has no Attempt to continue from");
    };
    if last.try_get::<i64, _>("cleanup_observed")? != 1
        || last
            .try_get::<Option<String>, _>("cleanup_failure")?
            .is_some()
    {
        return refused("the Session's latest Attempt is not known to have stopped cleanly");
    }
    let attempt: String = last.try_get("attempt_id")?;
    let undelivered: Option<String> = sqlx::query_scalar(
        "SELECT attempt_id FROM supertag_v2_workspace_deliveries WHERE attempt_id=$1 AND committed_at_ms IS NULL",
    )
    .bind(&attempt)
    .fetch_optional(&mut **tx)
    .await?;
    if undelivered.is_some() {
        return refused(
            "the Session's latest Attempt began a Workspace delivery that was never verified",
        );
    }
    if expected.state() == RunState::Failed {
        let effects: i64 = sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM supertag_v2_effect_receipts WHERE run_id=$1)
             + (SELECT COUNT(*) FROM supertag_v2_mcp_effects WHERE run_id=$1)",
        )
        .bind(&expected.run_id)
        .fetch_one(&mut **tx)
        .await?;
        if effects != 0 {
            return refused(
                "the failed Run recorded an external write or MCP call; reconcile its effects before submitting fresh work",
            );
        }
    }
    const RUNS: &str = "SELECT run_id FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2";
    for (sql, reason) in [
        (
            format!("SELECT 1 FROM supertag_v2_effect_receipts WHERE state=1 AND run_id IN ({RUNS})"),
            "an external write of the Session never reported its outcome",
        ),
        (
            format!("SELECT 1 FROM supertag_v2_mcp_effects WHERE state IN (1,3) AND run_id IN ({RUNS})"),
            "an MCP call of the Session never reported its outcome",
        ),
        (
            format!(
                "SELECT 1 FROM supertag_v2_approvals a WHERE a.tag_id=$1 AND a.session_id=$2 AND a.state={}
                 AND NOT EXISTS (SELECT 1 FROM supertag_v2_approval_coverage c WHERE c.approval_id=a.approval_id)",
                ApprovalState::Pending as i32
            ),
            "the Session waits for an approval decision",
        ),
        (
            format!(
                "SELECT 1 FROM supertag_v2_session_inputs WHERE tag_id=$1 AND session_id=$2 AND offer_state IN ({},{},{})",
                LiveInputState::Pending as i32,
                LiveInputState::Dispatching as i32,
                LiveInputState::Unknown as i32
            ),
            "a message to the Session has an unknown delivery",
        ),
        (
            format!(
                "SELECT 1 FROM supertag_v2_work_session_questions q WHERE q.answer_run_id IS NULL
                 AND q.published_at_ms IS NOT NULL AND q.run_id IN ({RUNS})"
            ),
            "the Session waits for the answer to its question",
        ),
    ] {
        if found(tx, &sql, session).await? {
            return refused(reason);
        }
    }
    if crate::approvals::run_waits_in(tx, &expected.run_id).await? {
        return refused("the Session waits for an approval decision");
    }
    Ok(())
}

/// Accepts the routed Run of a Work Session, as an operator's message to it does: under its latest
/// Run's accepted policy, for the same parent, drawing on the same budget.
async fn insert_work_run_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    principal: &str,
    expected: &Run,
    prompt: &str,
    now: i64,
) -> Result<Run> {
    let row = sqlx::query(
        "SELECT w.*,COALESCE(k.starter_run_id,w.starter_run_id) AS starter
         FROM supertag_v2_work_sessions w
         JOIN supertag_v2_work_session_runs k ON k.work_session_id=w.work_session_id AND k.kind=$2
         WHERE k.run_id=$1 AND w.work_session_id=$3 AND w.latest_run_id=$1",
    )
    .bind(&expected.run_id)
    .bind(work_sessions::CHILD)
    .bind(&expected.session_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return refused("the Run is not the Work Session's latest work");
    };
    if row.try_get::<Option<i64>, _>("closed_at_ms")?.is_some() {
        return refused("this Work Session is closed");
    }
    work_sessions::interventions::require_message_allowed_in(tx, &expected.run_id).await?;
    let project: Option<String> = row.try_get("project_id")?;
    if project.is_some() {
        crate::projects::project_admission_in(
            tx,
            &row.try_get::<String, _>("parent_tag_id")?,
            &row.try_get::<String, _>("parent_session_id")?,
            now,
        )
        .await?;
    }
    let starter: String = row.try_get("starter")?;
    let mut run =
        work_sessions::insert_child_in(tx, order, expected, &expected.session_id, prompt).await?;
    let parent = run_in(tx, &starter).await?;
    let limits = crate::budget_pool::child_in(
        tx,
        &parent,
        project.as_deref(),
        expected.execution_limits.as_ref(),
    )
    .await?;
    crate::budget_pool::set_in(tx, &mut run, limits).await?;
    sqlx::query("INSERT INTO supertag_v2_work_session_runs (run_id,work_session_id,kind,starter_run_id) VALUES ($1,$2,$3,$4)")
        .bind(&run.run_id)
        .bind(&run.session_id)
        .bind(work_sessions::CHILD)
        .bind(&starter)
        .execute(&mut **tx)
        .await?;
    if let Some(project) = &project {
        sqlx::query("INSERT INTO supertag_v2_project_runs (run_id,project_id,kind) VALUES ($1,$2,'work') ON CONFLICT(run_id) DO NOTHING")
            .bind(&run.run_id)
            .bind(project)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query("UPDATE supertag_v2_work_sessions SET latest_run_id=$1 WHERE work_session_id=$2")
        .bind(&run.run_id)
        .bind(&run.session_id)
        .execute(&mut **tx)
        .await?;
    work_sessions::interventions::record_in(
        tx,
        order,
        &run.session_id,
        &expected.run_id,
        principal,
        "guided",
        now,
    )
    .await?;
    Ok(run)
}

/// Accepts the routed Run of a Session an operator submits Runs to, as `SubmitRun` does.
async fn insert_submitted_run_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    (principal, operation_id): (&str, &str),
    expected: &Run,
    prompt: &str,
    now: i64,
) -> Result<Run> {
    crate::projects::project_admission_in(tx, &expected.tag_id, &expected.session_id, now).await?;
    let run = crate::store::insert_run_with_requirements(
        tx,
        order,
        &expected.tag_id,
        &expected.session_id,
        prompt,
        (
            expected.execution_limits.as_ref(),
            expected.output_policy.as_ref(),
        ),
    )
    .await?;
    crate::projects::project_link_run_in(tx, &run).await?;
    let (_, audience) = crate::session_inputs::requester_of_in(tx, &run.run_id).await?;
    crate::session_inputs::admit_in(
        tx,
        &run,
        crate::session_inputs::NewInput {
            kind: crate::session_inputs::InputKind::Request,
            source_key: crate::session_inputs::key(&["session-route", operation_id]),
            requester: principal,
            audience: &audience,
        },
        now,
    )
    .await?;
    Ok(run)
}

/// Whether the Session is one an operator submits Runs to: its latest Run came from an operator's
/// `SubmitRun` or an earlier route, and belongs to no person. Conversations, inboxes, surface
/// threads, Schedules, Triggers, and people's own Sessions carry their own audience or reply
/// destination, which a route would not keep.
async fn operator_session_in(tx: &mut Transaction<'_, Any>, run: &Run) -> Result<bool> {
    let submitted: Option<i64> = sqlx::query_scalar(
        "SELECT CAST(1 AS BIGINT) FROM supertag_v2_run_audience a WHERE a.run_id=$1 AND a.owner=''
         AND (EXISTS (SELECT 1 FROM supertag_v2_admissions ad WHERE ad.run_id=a.run_id AND ad.principal LIKE 'operator:%')
              OR EXISTS (SELECT 1 FROM supertag_v2_session_routes r WHERE r.run_id=a.run_id))",
    )
    .bind(&run.run_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(submitted.is_some())
}

impl Store {
    /// Starts one Run of a Session under a credential profile, in a new native conversation, at
    /// most once per operation ID. Everything it checks and everything it writes is one write
    /// transaction.
    pub async fn start_session_route(
        &self,
        principal: &str,
        input: &StartSessionRouteRequest,
    ) -> Result<SessionRouteReceipt> {
        if !principal.starts_with("operator:") {
            return Err(StoreError::PermissionDenied);
        }
        name("principal", principal)?;
        name("operation ID", &input.operation_id)?;
        name("Session ID", &input.session_id)?;
        name("expected Run ID", &input.expected_run_id)?;
        if !valid_credential_profile(&input.profile) {
            return Err(StoreError::InvalidArgument(
                supertag_protocol::resource_id_error("credential profile"),
            ));
        }
        if input.conversation() != NativeConversation::Fresh {
            return Err(invalid(
                "a credential profile change needs a new native conversation, because a provider account cannot resume another's; authorize it by asking for a fresh one",
            ));
        }
        text("prompt", &input.prompt, crate::store::MAX_RUN_PROMPT_BYTES)?;
        let digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                &input.session_id,
                &input.expected_run_id,
                &input.profile,
                &input.prompt,
            ))?)
        );
        let _wake = self.hint_after_commit();
        let (mut tx, order) = self.write().await?;
        if let Some(prior) = route_in(&mut tx, &input.operation_id).await? {
            if prior.try_get::<i64, _>("state")? == FENCED {
                return refused(
                    "this operation ID was retired by a query that found nothing started; use a new one",
                );
            }
            if prior.try_get::<String, _>("request_digest")? != digest {
                return Err(StoreError::Conflict(
                    "operation ID was used with a different Session route".into(),
                ));
            }
            let receipt = receipt_row(&prior)?;
            if !crate::conversations::run_access_in(&mut tx, principal, &receipt.run_id).await? {
                return Err(not_visible());
            }
            tx.rollback().await?;
            return Ok(receipt);
        }
        let now = self.execution_now_ms();
        let expected =
            sqlx::query("SELECT * FROM supertag_v2_runs WHERE run_id=$1 AND session_id=$2")
                .bind(&input.expected_run_id)
                .bind(&input.session_id)
                .fetch_optional(&mut *tx)
                .await?
                .as_ref()
                .map(run_row)
                .transpose()?;
        let missing = || StoreError::NotFound("the Session has no such Run".into());
        let expected = expected.ok_or_else(missing)?;
        if !crate::conversations::run_access_in(&mut tx, principal, &expected.run_id).await? {
            return Err(missing());
        }
        let latest: String = sqlx::query_scalar(
            "SELECT run_id FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 ORDER BY accepted_order DESC LIMIT 1",
        )
        .bind(&expected.tag_id)
        .bind(&expected.session_id)
        .fetch_one(&mut *tx)
        .await?;
        if latest != expected.run_id {
            return refused("the expected Run is no longer the Session's latest Run");
        }
        let work = work_sessions::reserved_session(&expected.session_id);
        if !work && !operator_session_in(&mut tx, &expected).await? {
            return refused(
                "only a Work Session, or a Session an operator submits Runs to, can be routed",
            );
        }
        if expected.harness_kind() != HarnessKind::ClaudeCode {
            return refused("credential profiles are supported only for Claude Code Sessions");
        }
        let session = (expected.tag_id.as_str(), expected.session_id.as_str());
        require_settled_in(&mut tx, session, &expected).await?;
        let active: i64 = sqlx::query_scalar(
            "SELECT CAST(COUNT(*) AS BIGINT) FROM supertag_v2_session_routes r
             JOIN supertag_v2_runs t ON t.run_id=r.run_id WHERE t.state NOT IN ($1,$2,$3)",
        )
        .bind(RunState::Succeeded as i64)
        .bind(RunState::Failed as i64)
        .bind(RunState::Cancelled as i64)
        .fetch_one(&mut *tx)
        .await?;
        if active >= MAX_ACTIVE_ROUTES {
            return refused(format!(
                "{active} routed Runs are queued or running, the most at once; wait for one to end"
            ));
        }
        let prompt = if !input.prompt.trim().is_empty() {
            input.prompt.clone()
        } else if expected.state() != RunState::Failed {
            return Err(invalid(
                "the Session's latest Run succeeded, so there is no request to run again; give a prompt",
            ));
        } else if !expected.input_artifacts.is_empty() {
            return Err(invalid(
                "the failed Run had artifact inputs, which a route does not carry; give a prompt",
            ));
        } else if expected.prompt.starts_with(REPEATED) {
            expected.prompt.clone()
        } else {
            format!("{REPEATED}\n\n{}", expected.prompt)
        };
        // The host that would run it: one connected now that offers the profile to this harness and,
        // for a local Workspace, holds the Session's last verified delivery.
        let mut probe = expected.clone();
        probe.credential_profile.clone_from(&input.profile);
        let holder = crate::workspaces::local_holder_wait_in(&mut tx, &probe, None).await?;
        if !crate::placement::offered_in(&mut tx, &probe, holder.as_deref(), now).await? {
            return refused(format!(
                "no connected Worker Host that can run this Session{} offers credential profile {}",
                if holder.is_some() {
                    " and holds its Workspace"
                } else {
                    ""
                },
                input.profile
            ));
        }
        sqlx::query(
            "INSERT INTO supertag_v2_session_credential_profiles (tag_id,session_id,profile,operation_id,bound_at_ms)
             VALUES ($1,$2,$3,$4,$5) ON CONFLICT (tag_id,session_id) DO UPDATE SET
               profile=excluded.profile, operation_id=excluded.operation_id, bound_at_ms=excluded.bound_at_ms",
        )
        .bind(session.0)
        .bind(session.1)
        .bind(&input.profile)
        .bind(&input.operation_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        crate::checkpoints::end_conversation_in(&mut tx, session.0, session.1).await?;
        let run = if work {
            insert_work_run_in(&mut tx, order, principal, &expected, &prompt, now).await?
        } else {
            insert_submitted_run_in(
                &mut tx,
                order,
                (principal, &input.operation_id),
                &expected,
                &prompt,
                now,
            )
            .await?
        };
        // Never accept a Run that would use another account than the one it was authorized for, or
        // that another harness would run.
        if run.credential_profile != input.profile || run.harness_kind() != expected.harness_kind()
        {
            return refused("the routed Run was not accepted under the credential profile");
        }
        let row = sqlx::query(
            "INSERT INTO supertag_v2_session_routes
               (operation_id,state,principal,created_at_ms,request_digest,tag_id,session_id,expected_run_id,profile,run_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING *",
        )
        .bind(&input.operation_id)
        .bind(STARTED)
        .bind(principal)
        .bind(now)
        .bind(digest)
        .bind(session.0)
        .bind(session.1)
        .bind(&expected.run_id)
        .bind(&input.profile)
        .bind(&run.run_id)
        .fetch_one(&mut *tx)
        .await?;
        let receipt = receipt_row(&row)?;
        supertag_protocol::crash_point("control-plane.session-route", "before-commit");
        tx.commit().await?;
        supertag_protocol::crash_point("control-plane.session-route", "committed");
        Ok(receipt)
    }

    /// What `operation_id` did. A plain read says UNKNOWN when nothing is recorded, since a Start
    /// may be on its way; `fence` settles that by recording that nothing started, after which no
    /// Start with the ID can.
    pub async fn get_session_route(
        &self,
        principal: &str,
        input: &GetSessionRouteRequest,
    ) -> Result<SessionRouteObservation> {
        if !principal.starts_with("operator:") {
            return Err(StoreError::PermissionDenied);
        }
        name("principal", principal)?;
        name("operation ID", &input.operation_id)?;
        let observed = |state: SessionRouteState, receipt| SessionRouteObservation {
            operation_id: input.operation_id.clone(),
            state: state as i32,
            receipt,
        };
        let mut tx = if input.fence {
            self.write().await?.0
        } else {
            self.pool.begin().await?
        };
        let Some(row) = route_in(&mut tx, &input.operation_id).await? else {
            if !input.fence {
                return Ok(observed(SessionRouteState::Unknown, None));
            }
            sqlx::query("INSERT INTO supertag_v2_session_routes (operation_id,state,principal,created_at_ms) VALUES ($1,$2,$3,$4)")
                .bind(&input.operation_id)
                .bind(FENCED)
                .bind(principal)
                .bind(self.execution_now_ms())
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(observed(SessionRouteState::Absent, None));
        };
        if row.try_get::<i64, _>("state")? == FENCED {
            return Ok(observed(SessionRouteState::Absent, None));
        }
        let receipt = receipt_row(&row)?;
        if !crate::conversations::run_access_in(&mut tx, principal, &receipt.run_id).await? {
            return Err(not_visible());
        }
        Ok(observed(SessionRouteState::Started, Some(receipt)))
    }
}

impl ControlPlane {
    pub fn session_routes_service(&self) -> session_routes_server::SessionRoutesServer<Self> {
        session_routes_server::SessionRoutesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl session_routes_server::SessionRoutes for ControlPlane {
    async fn start(
        &self,
        request: Request<StartSessionRouteRequest>,
    ) -> std::result::Result<Response<SessionRouteReceipt>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            Box::pin(
                self.store
                    .start_session_route(&principal, request.get_ref()),
            )
            .await?,
        ))
    }

    async fn get(
        &self,
        request: Request<GetSessionRouteRequest>,
    ) -> std::result::Result<Response<SessionRouteObservation>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .get_session_route(&principal, request.get_ref())
                .await?,
        ))
    }
}
