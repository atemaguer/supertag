use crate::AttemptAccess;
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::v2::{
    InspectAttemptRequest, LiveInput, LiveInputDecision, LiveInputReceipt, LiveInputState,
    QueueInputRequest, ResolveInputRequest, Run, RunState, SettleInputRequest, TakeInputResponse,
};

use crate::{
    Store, StoreError,
    projects::{project_admission_in, project_link_run_in},
    session_inputs::{self, InputKind, InputRow, NewInput},
    store::{HostAuthority, Result, insert_run, invalid, lease_is_live, name, owned, run_in, text},
};

const ACKNOWLEDGEMENT_MS: i64 = 10_000;
pub(crate) const MAX_INPUT_BYTES: usize = 16_384;

impl Store {
    pub async fn queue_input(
        &self,
        principal: &str,
        request: &QueueInputRequest,
    ) -> Result<LiveInput> {
        let _wake = self.hint_after_commit();
        validate_operator(principal)?;
        name("Run ID", &request.run_id)?;
        name("operation ID", &request.operation_id)?;
        required_text("live input", &request.text)?;
        let (mut tx, order) = self.write().await?;
        if !crate::conversations::run_access_in(&mut tx, principal, &request.run_id).await? {
            return Err(StoreError::NotFound("Run was not found".into()));
        }
        let existing = session_inputs::by_key_in(
            &mut tx,
            &session_inputs::key(&[LIVE, principal, &request.operation_id]),
        )
        .await?;
        if let Some(existing) = existing {
            let (input, _) = input_in(&mut tx, &existing.input_id).await?;
            if input.run_id != request.run_id || input.text != request.text {
                return Err(StoreError::Conflict(
                    "operation ID was used with different live input".into(),
                ));
            }
            tx.rollback().await?;
            return Ok(input);
        }
        let run = sqlx::query("SELECT * FROM supertag_v2_runs WHERE run_id=$1")
            .bind(&request.run_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StoreError::NotFound("Run was not found".into()))?;
        let now = self.execution_now_ms();
        if !running(&run, now)? {
            return Err(StoreError::FailedPrecondition(
                "live input requires a running Attempt".into(),
            ));
        }
        let attempt_id: String = run.try_get("attempt_id")?;
        let tag_id: String = run.try_get("tag_id")?;
        let session_id: String = run.try_get("session_id")?;
        if crate::mailbox::private_session(&session_id) {
            return Err(StoreError::FailedPrecondition(
                "Mailbox Runs receive input through delivery".into(),
            ));
        }
        if crate::memories::review_session(&session_id) {
            return Err(StoreError::FailedPrecondition(
                "a memory review takes no input".into(),
            ));
        }
        if crate::conversations::private_session(&session_id) {
            return Err(StoreError::FailedPrecondition(
                "send messages through the conversation".into(),
            ));
        }
        if crate::work_sessions::run_kind_in(&mut tx, &request.run_id).await?
            == Some(crate::work_sessions::REPORT)
        {
            return Err(StoreError::FailedPrecondition(
                "Work Session reports do not accept live input".into(),
            ));
        }
        if crate::work_sessions::reserved_session(&session_id)
            && crate::work_sessions::run_kind_in(&mut tx, &request.run_id).await?
                != Some(crate::work_sessions::CHILD)
        {
            return Err(StoreError::FailedPrecondition(
                "only a Work Session Run accepts live input".into(),
            ));
        }
        let child_scope = crate::work_sessions::run_scope_in(&mut tx, &request.run_id).await?;
        let work_child = child_scope
            .as_ref()
            .is_some_and(|scope| scope.kind == crate::work_sessions::CHILD);
        if child_scope
            .as_ref()
            .is_none_or(|scope| scope.kind != crate::work_sessions::CHILD)
        {
            project_admission_in(&mut tx, &tag_id, &session_id, now).await?;
        }
        let mut follower = if child_scope
            .as_ref()
            .is_some_and(|scope| scope.kind == crate::work_sessions::CHILD)
        {
            crate::work_sessions::interventions::require_message_allowed_in(
                &mut tx,
                &request.run_id,
            )
            .await?;
            let active = run_in(&mut tx, &request.run_id).await?;
            crate::store::insert_run_from_snapshot(
                &mut tx,
                order,
                &active,
                &session_id,
                &request.text,
            )
            .await?
        } else {
            insert_run(&mut tx, order, &tag_id, &session_id, &request.text).await?
        };
        project_link_run_in(&mut tx, &follower).await?;
        if let Some(scope) = child_scope
            && scope.kind == crate::work_sessions::CHILD
        {
            // Closing can leave the current Attempt running while its Workspace lands.
            // Never let guidance add a turn after that boundary.
            let starter: String = sqlx::query_scalar(
                "SELECT COALESCE(k.starter_run_id,w.starter_run_id)
                 FROM supertag_v2_work_session_runs k
                 JOIN supertag_v2_work_sessions w ON w.work_session_id=k.work_session_id
                 WHERE k.run_id=$1 AND w.closed_at_ms IS NULL",
            )
            .bind(&scope.run_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StoreError::FailedPrecondition("this Work Session is closed".into()))?;
            crate::work_sessions::interventions::record_in(
                &mut tx,
                order,
                &scope.work_session_id,
                &request.run_id,
                principal,
                "guided",
                now,
            )
            .await?;
            sqlx::query("INSERT INTO supertag_v2_work_session_runs (run_id,work_session_id,kind,starter_run_id) VALUES ($1,$2,$3,$4)")
                    .bind(&follower.run_id).bind(&scope.work_session_id)
                    .bind(crate::work_sessions::CHILD).bind(starter).execute(&mut *tx).await?;
            sqlx::query(
                "UPDATE supertag_v2_work_sessions SET latest_run_id=$1 WHERE work_session_id=$2",
            )
            .bind(&follower.run_id)
            .bind(&scope.work_session_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("INSERT INTO supertag_v2_project_runs (run_id,project_id,kind) SELECT $1,project_id,'work' FROM supertag_v2_work_sessions WHERE work_session_id=$2 AND project_id IS NOT NULL ON CONFLICT(run_id) DO NOTHING")
                .bind(&follower.run_id).bind(&scope.work_session_id).execute(&mut *tx).await?;
            let project: Option<String> = sqlx::query_scalar(
                "SELECT project_id FROM supertag_v2_work_sessions WHERE work_session_id=$1",
            )
            .bind(&scope.work_session_id)
            .fetch_one(&mut *tx)
            .await?;
            if project.is_some() {
                let owner_session: String = sqlx::query_scalar("SELECT parent_session_id FROM supertag_v2_work_sessions WHERE work_session_id=$1")
                    .bind(&scope.work_session_id).fetch_one(&mut *tx).await?;
                project_admission_in(&mut tx, &tag_id, &owner_session, now).await?;
            }
            let active = run_in(&mut tx, &request.run_id).await?;
            let allocation = crate::budget_pool::child_in(
                &mut tx,
                &active,
                project.as_deref(),
                active.execution_limits.as_ref(),
            )
            .await?;
            crate::budget_pool::set_in(&mut tx, &mut follower, allocation).await?;
        }
        let (_, audience) = session_inputs::requester_of_in(&mut tx, &follower.run_id).await?;
        let own = session_inputs::admit_in(
            &mut tx,
            &follower,
            NewInput {
                kind: InputKind::Person,
                source_key: session_inputs::key(&[LIVE, principal, &request.operation_id]),
                requester: principal,
                audience: &audience,
            },
            now,
        )
        .await?;
        let mut input = offer_in(&mut tx, &request.run_id, &attempt_id, &own, true)
            .await?
            .ok_or_else(|| {
                StoreError::FailedPrecondition(
                    "Run policy changed; submit a new Run to continue this Session".into(),
                )
            })?;
        if work_child
            && !supertag_protocol::harness::has_anywhere(
                run_in(&mut tx, &request.run_id).await?.harness_kind(),
                supertag_protocol::harness::LIVE_INPUT,
            )
        {
            set_state(&mut tx, &mut input, LiveInputState::Rejected).await?;
        }
        tx.commit().await?;
        Ok(input)
    }

    pub async fn get_input(&self, input_id: &str) -> Result<LiveInput> {
        name("live input ID", input_id)?;
        let mut tx = self.pool.begin().await?;
        let (input, _) = input_in(&mut tx, input_id).await?;
        tx.commit().await?;
        Ok(input)
    }

    pub async fn take_input(&self, authority: &AttemptAccess) -> Result<Option<LiveInput>> {
        Ok(self.take_input_for_attempt(authority).await?.input)
    }

    pub async fn take_input_for_attempt(
        &self,
        authority: &AttemptAccess,
    ) -> Result<TakeInputResponse> {
        let host = authority.host();
        let attempt = authority.lease();
        let (mut tx, _) = self.write().await?;
        let run = owned_attempt(&mut tx, host, attempt).await?;
        let now = self.execution_now_ms();
        sweep_in(&mut tx, now).await?;
        if !running(&run, now)? {
            tx.commit().await?;
            return Ok(TakeInputResponse::default());
        }
        let tag_id: String = run.try_get("tag_id")?;
        let session_id: String = run.try_get("session_id")?;
        let id: Option<String> = sqlx::query_scalar(
            "SELECT i.input_id FROM supertag_v2_session_inputs i WHERE i.offer_run_id=$1 AND i.offer_attempt_id=$2 AND i.offer_state=$3
             AND i.admitted_run_id=(SELECT run_id FROM supertag_v2_runs WHERE tag_id=$4 AND session_id=$5 AND state=$6 ORDER BY accepted_order LIMIT 1)
             AND NOT EXISTS (SELECT 1 FROM supertag_v2_session_inputs prior WHERE prior.tag_id=$4 AND prior.session_id=$5 AND prior.offer_state IN ($7,$8))",
        )
        .bind(&attempt.run_id).bind(&attempt.attempt_id).bind(LiveInputState::Pending as i64)
        .bind(tag_id).bind(session_id).bind(RunState::Queued as i64)
        .bind(LiveInputState::Dispatching as i64).bind(LiveInputState::Unknown as i64)
        .fetch_optional(&mut *tx).await?;
        let Some(id) = id else {
            tx.commit().await?;
            return Ok(TakeInputResponse::default());
        };
        let (mut input, _) = input_in(&mut tx, &id).await?;
        // A Pending row created before policy was checked at admission may be
        // left on disk. Leave its follower queued for ordinary execution.
        if !compatible_policy_in(&mut tx, &attempt.run_id, &input.follower_run_id).await? {
            set_state(&mut tx, &mut input, LiveInputState::Rejected).await?;
            tx.commit().await?;
            return Ok(TakeInputResponse::default());
        }
        let lease_end: i64 = run.try_get("lease_expires_at_ms")?;
        let valid_for_ms = lease_end.saturating_sub(now).min(ACKNOWLEDGEMENT_MS) as u64;
        sqlx::query("UPDATE supertag_v2_session_inputs SET offer_state=$1,acknowledgement_deadline_ms=$2 WHERE input_id=$3")
            .bind(LiveInputState::Dispatching as i64).bind(now.saturating_add(ACKNOWLEDGEMENT_MS))
            .bind(&id).execute(&mut *tx).await?;
        input.state = LiveInputState::Dispatching.into();
        let _wake = self.hint_after_commit();
        // A lost response is uncertain. No later take returns this text again.
        tx.commit().await?;
        Ok(TakeInputResponse {
            input: Some(input),
            valid_for_ms,
        })
    }

    pub async fn settle_input(
        &self,
        authority: &AttemptAccess,
        request: &SettleInputRequest,
    ) -> Result<LiveInput> {
        let host = authority.host();
        let _wake = self.hint_after_commit();
        name("live input ID", &request.input_id)?;
        let attempt = authority.lease();
        let next = match request.receipt() {
            LiveInputReceipt::Accepted => LiveInputState::Accepted,
            LiveInputReceipt::Rejected => LiveInputState::Rejected,
            LiveInputReceipt::Unknown => LiveInputState::Unknown,
            LiveInputReceipt::Withdrawn => LiveInputState::Withdrawn,
            LiveInputReceipt::Unspecified => return Err(invalid("live input receipt is required")),
        };
        let (mut tx, _) = self.write().await?;
        owned_attempt(&mut tx, host, attempt).await?;
        let now = self.execution_now_ms();
        sweep_in(&mut tx, now).await?;
        let (mut input, _) = input_in(&mut tx, &request.input_id).await?;
        if input.run_id != attempt.run_id || input.attempt_id != attempt.attempt_id {
            return Err(StoreError::PermissionDenied);
        }
        let current = input.state();
        if current == next || current == LiveInputState::Withdrawn {
            // A withdrawal can arrive before the acknowledgement. The withdrawal
            // proves the input was unread and stays authoritative.
            tx.commit().await?;
            return Ok(input);
        }
        let withdrawal = next == LiveInputState::Withdrawn
            && matches!(current, LiveInputState::Accepted | LiveInputState::Unknown);
        if current != LiveInputState::Dispatching && !withdrawal {
            tx.commit().await?;
            return Err(StoreError::FailedPrecondition(
                "live input receipt cannot change the recorded delivery".into(),
            ));
        }
        match next {
            LiveInputState::Accepted => {
                let result = format!("Input accepted by Run {}.", input.run_id);
                update_follower(
                    &mut tx,
                    &input.follower_run_id,
                    RunState::Queued,
                    RunState::Succeeded,
                    Some(&result),
                )
                .await?;
                crate::reply_progress::follow_up_in(&mut tx, &input.run_id).await?;
                session_inputs::bind_in(&mut tx, &input.input_id, &input.run_id, false, now)
                    .await?;
                sqlx::query("UPDATE supertag_v2_work_sessions SET latest_run_id=$1 WHERE latest_run_id=$2 AND EXISTS (SELECT 1 FROM supertag_v2_work_session_runs k WHERE k.run_id=$2 AND k.kind=$3)")
                    .bind(&input.run_id).bind(&input.follower_run_id)
                    .bind(crate::work_sessions::CHILD).execute(&mut *tx).await?;
            }
            LiveInputState::Withdrawn if current == LiveInputState::Accepted => {
                session_inputs::unbind_in(&mut tx, &input.input_id).await?;
                update_follower(
                    &mut tx,
                    &input.follower_run_id,
                    RunState::Succeeded,
                    RunState::Queued,
                    None,
                )
                .await?;
                sqlx::query("UPDATE supertag_v2_work_sessions SET latest_run_id=$1 WHERE latest_run_id=$2 AND EXISTS (SELECT 1 FROM supertag_v2_work_session_runs k WHERE k.run_id=$1 AND k.kind=$3)")
                    .bind(&input.follower_run_id).bind(&input.run_id)
                    .bind(crate::work_sessions::CHILD).execute(&mut *tx).await?;
            }
            _ => {}
        }
        set_state(&mut tx, &mut input, next).await?;
        tx.commit().await?;
        Ok(input)
    }

    pub async fn resolve_input(
        &self,
        principal: &str,
        request: &ResolveInputRequest,
    ) -> Result<LiveInput> {
        let _wake = self.hint_after_commit();
        validate_operator(principal)?;
        name("live input ID", &request.input_id)?;
        name("operation ID", &request.operation_id)?;
        required_text("live input recovery evidence", &request.evidence)?;
        let next = match request.decision() {
            LiveInputDecision::Fail => LiveInputState::Failed,
            LiveInputDecision::Retry => LiveInputState::Retried,
            LiveInputDecision::Unspecified => {
                return Err(invalid("live input recovery decision is required"));
            }
        };
        let (mut tx, _) = self.write().await?;
        let replay = sqlx::query("SELECT input_id,resolution_decision AS decision,resolution_evidence AS evidence FROM supertag_v2_session_inputs WHERE resolution_principal=$1 AND resolution_operation_id=$2")
            .bind(principal).bind(&request.operation_id).fetch_optional(&mut *tx).await?;
        if let Some(replay) = replay {
            if replay.try_get::<String, _>("input_id")? != request.input_id
                || replay.try_get::<i64, _>("decision")? != i64::from(request.decision)
                || replay.try_get::<String, _>("evidence")? != request.evidence
            {
                return Err(StoreError::Conflict(
                    "operation ID was used with different live input recovery evidence".into(),
                ));
            }
            let input = input_in(&mut tx, &request.input_id).await?.0;
            tx.rollback().await?;
            return Ok(input);
        }
        let now = self.execution_now_ms();
        sweep_in(&mut tx, now).await?;
        let (mut input, follower_state) = input_in(&mut tx, &request.input_id).await?;
        if input.state() != LiveInputState::Unknown {
            return Err(StoreError::FailedPrecondition(
                "only uncertain live input can be resolved".into(),
            ));
        }
        if next == LiveInputState::Retried && follower_state != RunState::Queued as i64 {
            return Err(StoreError::FailedPrecondition(
                "live input fallback Run is no longer queued".into(),
            ));
        }
        if next == LiveInputState::Failed {
            update_follower(
                &mut tx,
                &input.follower_run_id,
                RunState::Queued,
                RunState::Failed,
                Some("Uncertain live input delivery was closed by an operator."),
            )
            .await?;
        }
        sqlx::query("UPDATE supertag_v2_session_inputs SET resolution_principal=$2,resolution_operation_id=$3,resolution_decision=$4,resolution_evidence=$5,resolved_at_ms=$6 WHERE input_id=$1")
            .bind(&input.input_id).bind(principal).bind(&request.operation_id)
            .bind(i64::from(request.decision)).bind(&request.evidence).bind(now)
            .execute(&mut *tx).await?;
        set_state(&mut tx, &mut input, next).await?;
        tx.commit().await?;
        Ok(input)
    }

    pub async fn sweep_inputs(&self) -> Result<u64> {
        let (mut tx, _) = self.write().await?;
        let changed = sweep_in(&mut tx, self.execution_now_ms()).await?;
        if changed == 0 {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
        }
        Ok(changed)
    }
}

pub(crate) async fn sweep_in(tx: &mut Transaction<'_, Any>, now: i64) -> Result<u64> {
    // The target can finish while a valid acknowledgement is in flight.
    // Preserve the dispatch hold until that receipt arrives or its window ends.
    let unknown = sqlx::query("UPDATE supertag_v2_session_inputs SET offer_state=$1 WHERE offer_state=$2 AND acknowledgement_deadline_ms <= $3")
        .bind(LiveInputState::Unknown as i64).bind(LiveInputState::Dispatching as i64).bind(now)
        .execute(&mut **tx).await?.rows_affected();
    // A pending input was never taken. It can fall back to its ordinary queued
    // Run when the original attempt can no longer receive it.
    let rejected = sqlx::query(
        "UPDATE supertag_v2_session_inputs SET offer_state=$1 WHERE offer_state=$2
         AND (NOT EXISTS (SELECT 1 FROM supertag_v2_runs t WHERE t.run_id=supertag_v2_session_inputs.offer_run_id AND t.attempt_id=supertag_v2_session_inputs.offer_attempt_id AND t.state=$3 AND t.lease_expires_at_ms > $4)
         OR NOT EXISTS (SELECT 1 FROM supertag_v2_runs f WHERE f.run_id=supertag_v2_session_inputs.admitted_run_id AND f.state=$5))",
    )
    .bind(LiveInputState::Rejected as i64).bind(LiveInputState::Pending as i64)
    .bind(RunState::Running as i64).bind(now).bind(RunState::Queued as i64)
    .execute(&mut **tx).await?.rows_affected();
    Ok(unknown + rejected)
}

pub(crate) async fn can_claim_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    order: i64,
) -> Result<bool> {
    let blocked: Option<String> = sqlx::query_scalar(
        "SELECT input_id FROM supertag_v2_session_inputs
         WHERE tag_id=$1 AND session_id=$2 AND position <= $3 AND offer_state IN ($4,$5) LIMIT 1",
    )
    .bind(&run.tag_id)
    .bind(&run.session_id)
    .bind(order)
    .bind(LiveInputState::Dispatching as i64)
    .bind(LiveInputState::Unknown as i64)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(blocked.is_none())
}

/// Offers a person's message, its own input `own`, to the running Attempt `attempt_id` of
/// `run_id`. `None` when the message is not a person's message waiting for its turn, or when the
/// running Run's policy differs: the message waits for its own turn. A message from another
/// requester, or one whose reply another audience sees, is recorded as a Rejected offer: a run
/// binds only inputs that share its requester and reply audience, so it too waits for its own turn.
/// An operator who sends input to one running Run chose that Run, so `chosen` skips the
/// requester check; the policy and audience checks still apply.
pub(crate) async fn offer_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    attempt_id: &str,
    own: &InputRow,
    chosen: bool,
) -> Result<Option<LiveInput>> {
    let Some(follower) = own.admitted_run_id.as_deref() else {
        return Ok(None);
    };
    if own.kind != InputKind::Person || own.offer_state.is_some() || own.run_id.is_some() {
        return Ok(None);
    }
    if !compatible_policy_in(tx, run_id, follower).await? {
        return Ok(None);
    }
    let (requester, audience) = session_inputs::requester_of_in(tx, run_id).await?;
    let state = if (chosen || requester == own.requester) && audience == own.audience {
        LiveInputState::Pending
    } else {
        LiveInputState::Rejected
    };
    sqlx::query("UPDATE supertag_v2_session_inputs SET offer_run_id=$1,offer_attempt_id=$2,offer_state=$3 WHERE input_id=$4")
        .bind(run_id).bind(attempt_id).bind(state as i64).bind(&own.input_id)
        .execute(&mut **tx).await?;
    Ok(Some(input_in(tx, &own.input_id).await?.0))
}

/// Delivers a person's just-admitted message, its own input `own`, into the Session's running
/// Attempt as live input, when one is running and the message fits. The message stays an ordinary
/// queued Run until the harness accepts it; if the harness never does, it runs on its own or joins
/// the next claim.
pub(crate) async fn fold_in(
    tx: &mut Transaction<'_, Any>,
    follower: &Run,
    own: &InputRow,
    now: i64,
) -> Result<Option<LiveInput>> {
    if follower.prompt.len() > MAX_INPUT_BYTES {
        return Ok(None);
    }
    let active = sqlx::query("SELECT run_id,attempt_id FROM supertag_v2_runs t WHERE tag_id=$1 AND session_id=$2 AND state=$3 AND lease_expires_at_ms>$4 AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_session_runs wt WHERE wt.run_id=t.run_id AND wt.kind=$5) ORDER BY accepted_order LIMIT 1")
        .bind(&follower.tag_id).bind(&follower.session_id).bind(RunState::Running as i64).bind(now)
        .bind(crate::work_sessions::REPORT).fetch_optional(&mut **tx).await?;
    let Some(active) = active else {
        return Ok(None);
    };
    let source: String = active.try_get("run_id")?;
    let attempt: String = active.try_get("attempt_id")?;
    offer_in(tx, &source, &attempt, own, false).await
}

/// A batch answers at most this many messages: the claimed Run's and the ones joined to it.
pub(crate) const MAX_BATCH_MESSAGES: usize = 10;
/// Joined messages carry at most this much text in total.
pub(crate) const MAX_JOINED_BYTES: usize = 16 * 1024;
/// The first field of a live input's or joined message's source key.
const LIVE: &str = "live";

/// The person's messages a claimed Run answers together with its own. The first claim binds
/// them: the later Queued messages of the Session, up to the first that is not a person's message,
/// acts for another requester or replies to another audience, has another policy, or would pass a
/// cap. Each joined message is bound to the Run as live input it accepted, so it settles now and
/// gets no reply of its own. Every later claim of the Run (a lost-start replay, an expired
/// reservation, a redelivery) presents the same messages, and the ones an earlier Attempt took in.
pub(crate) async fn join_at_claim_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    attempt_id: &str,
    now: i64,
) -> Result<Vec<supertag_protocol::v2::JoinedMessage>> {
    let claimed_before: Option<String> =
        sqlx::query_scalar("SELECT run_id FROM supertag_v2_claims WHERE run_id=$1 LIMIT 1")
            .bind(&run.run_id)
            .fetch_optional(&mut **tx)
            .await?;
    if claimed_before.is_some() {
        return session_inputs::replayed_in(tx, &run.run_id, attempt_id).await;
    }
    let Some(head) = session_inputs::own_in(tx, &run.run_id).await? else {
        return Ok(vec![]);
    };
    if head.kind != InputKind::Person {
        return Ok(vec![]);
    }
    let order: i64 =
        sqlx::query_scalar("SELECT accepted_order FROM supertag_v2_runs WHERE run_id=$1")
            .bind(&run.run_id)
            .fetch_one(&mut **tx)
            .await?;
    let later = sqlx::query("SELECT run_id,prompt,accepted_at_ms FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 AND state=$3 AND attempt_id IS NULL AND accepted_order>$4 ORDER BY accepted_order LIMIT $5")
        .bind(&run.tag_id).bind(&run.session_id).bind(RunState::Queued as i64).bind(order)
        .bind(MAX_BATCH_MESSAGES as i64).fetch_all(&mut **tx).await?;
    let mut joined = Vec::new();
    let mut bytes = 0;
    for row in later {
        let id: String = row.try_get("run_id")?;
        let text: String = row.try_get("prompt")?;
        if joined.len() + 1 >= MAX_BATCH_MESSAGES || bytes + text.len() > MAX_JOINED_BYTES {
            break;
        }
        // A Run with no input of its own, or another kind of input (a Schedule fire, a notice, a
        // GitHub or Linear event), ends the run.
        let Some(own) = session_inputs::own_in(tx, &id).await? else {
            break;
        };
        // An input its harness never took falls back to its queued Run, which joins here.
        let unoffered = own.offer_state.is_none_or(|state| {
            [
                LiveInputState::Rejected as i64,
                LiveInputState::Retried as i64,
                LiveInputState::Withdrawn as i64,
            ]
            .contains(&state)
        });
        if own.kind != InputKind::Person
            || own.run_id.is_some()
            || !unoffered
            || !session_inputs::shares_with(&head, &own)
            || !compatible_policy_in(tx, &run.run_id, &id).await?
        {
            break;
        }
        let input_id = own.input_id;
        sqlx::query("UPDATE supertag_v2_session_inputs SET offer_run_id=$1,offer_attempt_id=$2,offer_state=$3,acknowledgement_deadline_ms=NULL WHERE input_id=$4")
            .bind(&run.run_id).bind(attempt_id).bind(LiveInputState::Accepted as i64)
            .bind(&input_id).execute(&mut **tx).await?;
        session_inputs::bind_in(tx, &input_id, &run.run_id, true, now).await?;
        let result = format!("Input accepted by Run {}.", run.run_id);
        update_follower(
            tx,
            &id,
            RunState::Queued,
            RunState::Succeeded,
            Some(&result),
        )
        .await?;
        bytes += text.len();
        joined.push(supertag_protocol::v2::JoinedMessage {
            run_id: id,
            text,
            sent_at_ms: row
                .try_get::<Option<i64>, _>("accepted_at_ms")?
                .unwrap_or_default(),
        });
    }
    Ok(joined)
}

/// The messages `run_id`'s Attempt `attempt_id` answers with its own; see
/// [`session_inputs::replayed_in`].
pub(crate) async fn joined_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    attempt_id: &str,
) -> Result<Vec<supertag_protocol::v2::JoinedMessage>> {
    session_inputs::replayed_in(tx, run_id, attempt_id).await
}

async fn compatible_policy_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    follower_id: &str,
) -> Result<bool> {
    // Compare accepted Run values. Actions and approval rules are normalized
    // at admission, so a Tag revision with the same policy is immaterial.
    let matches: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_runs active JOIN supertag_v2_runs follower
           ON follower.tag_id=active.tag_id AND follower.session_id=active.session_id
         WHERE active.run_id=$1 AND follower.run_id=$2
           AND active.instructions=follower.instructions
           AND active.allowed_actions=follower.allowed_actions
           AND active.approval_rules=follower.approval_rules
           AND active.policy_effective_digest=follower.policy_effective_digest
           AND (active.execution_limits=follower.execution_limits OR EXISTS
               (SELECT 1 FROM supertag_v2_work_session_runs k WHERE k.run_id=follower.run_id AND k.kind=1))
           AND active.harness_kind=follower.harness_kind
           AND active.workspace_id IS NOT DISTINCT FROM follower.workspace_id
           AND active.workspace_base_commit IS NOT DISTINCT FROM follower.workspace_base_commit
           AND active.workspace_base_ref IS NOT DISTINCT FROM follower.workspace_base_ref
           AND active.workspace_mounts IS NOT DISTINCT FROM follower.workspace_mounts
           AND active.workspace_mcp_servers IS NOT DISTINCT FROM follower.workspace_mcp_servers
           AND active.workspace_references IS NOT DISTINCT FROM follower.workspace_references",
    )
    .bind(run_id)
    .bind(follower_id)
    .fetch_one(&mut **tx)
    .await?;
    if matches == 0 {
        return Ok(false);
    }
    let active = run_in(tx, run_id).await?;
    let follower = run_in(tx, follower_id).await?;
    Ok(active.execution_selection == follower.execution_selection)
}

/// The live input each of `follower_run_ids` delivers, by follower Run ID, in one query.
pub(crate) async fn inputs_for_followers_in(
    tx: &mut Transaction<'_, Any>,
    follower_run_ids: &[&str],
) -> Result<std::collections::HashMap<String, LiveInput>> {
    let mut inputs = std::collections::HashMap::new();
    for chunk in follower_run_ids.chunks(crate::store::ID_BATCH) {
        let sql = format!(
            "{INPUT_SELECT} WHERE i.offer_state IS NOT NULL AND i.admitted_run_id IN ({})",
            crate::store::placeholders(1, chunk.len())
        );
        let mut query = sqlx::query(&sql);
        for id in chunk {
            query = query.bind(*id);
        }
        for row in query.fetch_all(&mut **tx).await? {
            let (input, _) = input_row(&row)?;
            inputs.insert(input.follower_run_id.clone(), input);
        }
    }
    Ok(inputs)
}

/// A live input: a person's message offered to a running Attempt, read as `LiveInput`.
const INPUT_SELECT: &str =
    "SELECT i.input_id,i.offer_run_id,i.offer_attempt_id,i.admitted_run_id,i.offer_state,
         f.prompt AS input_text,f.accepted_order AS input_order,f.state AS follower_state
         FROM supertag_v2_session_inputs i JOIN supertag_v2_runs f ON f.run_id=i.admitted_run_id";

async fn input_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<(LiveInput, i64)> {
    let row = sqlx::query(&format!(
        "{INPUT_SELECT} WHERE i.input_id=$1 AND i.offer_state IS NOT NULL"
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| StoreError::NotFound("live input was not found".into()))?;
    input_row(&row)
}

fn input_row(row: &AnyRow) -> Result<(LiveInput, i64)> {
    Ok((
        LiveInput {
            input_id: row.try_get("input_id")?,
            run_id: row.try_get("offer_run_id")?,
            attempt_id: row.try_get("offer_attempt_id")?,
            follower_run_id: row.try_get("admitted_run_id")?,
            text: row.try_get("input_text")?,
            state: row.try_get::<i64, _>("offer_state")? as i32,
            order: row.try_get::<i64, _>("input_order")? as u64,
        },
        row.try_get("follower_state")?,
    ))
}

async fn owned_attempt(
    tx: &mut Transaction<'_, Any>,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
) -> Result<AnyRow> {
    owned(
        tx,
        host,
        &attempt.run_id,
        &attempt.attempt_id,
        &attempt.lease_token,
    )
    .await
}

async fn update_follower(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    current: RunState,
    next: RunState,
    result: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_runs SET state=$1,result=$2 WHERE run_id=$3 AND state=$4 AND attempt_id IS NULL")
        .bind(next as i64).bind(result).bind(run_id).bind(current as i64)
        .execute(&mut **tx).await?;
    Ok(())
}

async fn set_state(
    tx: &mut Transaction<'_, Any>,
    input: &mut LiveInput,
    state: LiveInputState,
) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_session_inputs SET offer_state=$1 WHERE input_id=$2")
        .bind(state as i64)
        .bind(&input.input_id)
        .execute(&mut **tx)
        .await?;
    input.state = state.into();
    Ok(())
}

fn running(run: &AnyRow, now: i64) -> Result<bool> {
    Ok(run.try_get::<i64, _>("state")? == RunState::Running as i64 && lease_is_live(run, now)?)
}

/// Operators and clients direct input into Runs they can see.
fn validate_operator(principal: &str) -> Result<()> {
    crate::store::actor(principal)
}

fn required_text(kind: &str, value: &str) -> Result<()> {
    text(kind, value, MAX_INPUT_BYTES)?;
    if value.trim().is_empty() {
        return Err(invalid(&format!("{kind} is required")));
    }
    Ok(())
}
