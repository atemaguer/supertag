//! Approval decisions authorize one bound effect, never a Worker or native process.
use crate::maintenance::{self, Failures, settle};
use std::{collections::BTreeMap, fmt};

use prost::Message;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use uuid::Uuid;

use crate::{
    HostAuthority, Store, StoreError,
    projects::{project_admission_in, project_link_run_in},
    store::{
        Result, approval_rules_from_row, insert_run_from_snapshot, invalid, lease_is_live, name,
        owned, run_in,
    },
};

const VIEW: &str = "SELECT a.*,c.grant_approval_id,c.covered_at_ms,g.state AS grant_state,g.scope AS grant_scope,g.decided_at_ms AS grant_decided_at_ms,g.decided_by AS grant_decided_by,g.reason AS grant_reason,g.valid_until_ms AS grant_valid_until_ms,(SELECT w.continuation_run_id FROM supertag_v2_approval_waits w WHERE w.run_id=a.run_id) AS continuation_run_id FROM supertag_v2_approvals a LEFT JOIN supertag_v2_approval_coverage c ON c.approval_id=a.approval_id LEFT JOIN supertag_v2_approvals g ON g.approval_id=c.grant_approval_id";
const ARGUMENT_LIMIT: usize = 131_072;

/// Operators and Users read and decide approvals in work they can see.
fn operator(principal: &str) -> Result<&str> {
    crate::store::actor(principal)?;
    Ok(principal)
}
fn digest(value: &impl serde::Serialize) -> Result<String> {
    Ok(format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(value)?)
    ))
}
fn summary(value: &str, limit: usize) -> Result<String> {
    let value = value.trim();
    if value.is_empty()
        || value.encode_utf16().count() > limit
        || value
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(invalid(
            "approval text is empty, oversized, or contains control characters",
        ));
    }
    Ok(value.to_owned())
}
/// Whether `principal` may decide. The Tag's Sponsor always may. With no approvers named, any
/// operator may and no other User may: a User decides only an approval that names them
/// (`user:NAME`). Operators are named by their operator ID, such as `local` or `token:laptop`.
/// A Tag is never a principal here, so no Tag decides.
fn eligible(approval: &Approval, principal: &str, sponsor: &str) -> bool {
    if !sponsor.is_empty() && principal.strip_prefix("user:") == Some(sponsor) {
        return true;
    }
    if approval.operator_ids.is_empty() {
        return principal.starts_with("operator:");
    }
    approval
        .operator_ids
        .iter()
        .any(|approver| approver_is(approver, principal))
}

/// Whether an approver entry names `principal`: `user:NAME` in full, an operator by its ID.
fn approver_is(approver: &str, principal: &str) -> bool {
    if approver.starts_with("user:") {
        approver == principal
    } else {
        principal.strip_prefix("operator:") == Some(approver)
    }
}
/// The User accountable for the Tag, or empty: see [`crate::tags::effective_sponsor_in`].
async fn tag_sponsor_in(tx: &mut Transaction<'_, Any>, tag_id: &str) -> Result<String> {
    Ok(crate::tags::effective_sponsor_in(tx, tag_id)
        .await?
        .unwrap_or_default())
}
/// Whether `principal` sees the approval. A Tag's Sponsor sees every request of the Tag. A
/// personal Tag's requests are otherwise for operators only; a shared Tag's are also seen by
/// whoever sees the Run that asked.
async fn access_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    approval: &Approval,
) -> Result<bool> {
    let sponsor = tag_sponsor_in(tx, &approval.tag_id).await?;
    if !sponsor.is_empty() && principal.strip_prefix("user:") == Some(sponsor.as_str()) {
        return Ok(true);
    }
    if crate::store::users::owner_in(tx, &approval.tag_id)
        .await?
        .is_some()
    {
        return Ok(principal.starts_with("operator:"));
    }
    crate::conversations::run_access_in(tx, principal, &approval.run_id).await
}
/// The SQL form of [`access_in`] for the approval `a` and the principal in `$4`.
fn access_sql() -> String {
    format!(
        "(EXISTS (SELECT 1 FROM supertag_v2_tags tag WHERE tag.tag_id=a.tag_id AND ($4='user:'||{} OR (tag.owner_user IS NOT NULL AND substr(CAST($4 AS TEXT),1,9)='operator:'))) OR (EXISTS (SELECT 1 FROM supertag_v2_tags tag WHERE tag.tag_id=a.tag_id AND tag.owner_user IS NULL) AND EXISTS (SELECT 1 FROM supertag_v2_run_audience audience WHERE audience.run_id=a.run_id AND {})))",
        crate::tags::SPONSOR_SQL,
        crate::store::sees_owner_sql("audience.owner", "$4")
    )
}

fn effect_request_digest(input: &RequestApprovalRequest) -> Result<String> {
    let canonical = canonical_arguments(&input.arguments_json)?;
    let arguments_digest = format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()));
    digest(&(
        &input.action,
        &input.resource,
        &arguments_digest,
        &summary(&input.summary, 500)?,
    ))
}

/// A duplicate effect may skip consuming new authority, but cannot repurpose an
/// operation that already requested approval for a different normalized effect.
/// Compare the operation's own digest, not the original grant's arguments.
pub(crate) async fn ensure_operation_matches_in(
    tx: &mut Transaction<'_, Any>,
    attempt_id: &str,
    input: &RequestApprovalRequest,
) -> Result<()> {
    let prior: Option<String> = sqlx::query_scalar("SELECT request_digest FROM supertag_v2_approval_operations WHERE attempt_id=$1 AND operation_id=$2")
        .bind(attempt_id).bind(&input.operation_id).fetch_optional(&mut **tx).await?;
    if let Some(prior) = prior
        && prior != effect_request_digest(input)?
    {
        return Err(StoreError::Conflict(
            "approval operation used different arguments".into(),
        ));
    }
    Ok(())
}

/// Called in the same transaction as the actual effect, after its resource scope
/// and prior effect receipt have been checked. A standalone grant is not exposed.
pub(crate) async fn gate_in(
    tx: &mut Transaction<'_, Any>,
    host: &HostAuthority,
    input: &RequestApprovalRequest,
    now: i64,
    order: i64,
) -> Result<RequestApprovalResponse> {
    let attempt = input
        .attempt
        .as_ref()
        .ok_or_else(|| invalid("Attempt identity is required"))?;
    let run = owned(
        tx,
        host,
        &attempt.run_id,
        &attempt.attempt_id,
        &attempt.lease_token,
    )
    .await?;
    if run.try_get::<i64, _>("state")? != RunState::Running as i64 || !lease_is_live(&run, now)? {
        return Err(StoreError::FailedPrecondition(
            "approval requires a live running Attempt".into(),
        ));
    }
    let rules = approval_rules_from_row(&run)?;
    let Some(rule) = rules.into_iter().find(|rule| rule.action == input.action) else {
        // An unconfigured Workstream is authorized by its real Team membership.
        return Ok(RequestApprovalResponse {
            approval: None,
            granted: true,
        });
    };
    let actions: Vec<String> = serde_json::from_str(&run.try_get::<String, _>("allowed_actions")?)?;
    if !actions.contains(&input.action) {
        return Err(StoreError::PermissionDenied);
    }
    name("approval resource", &input.resource)?;
    gate_effect_in(tx, input, &run, rule.operator_ids, None, now, order).await
}

/// The caller has already fenced the effect and its Attempt. Persist consumption
/// in the same transaction as either the in-store mutation or external dispatch intent.
pub(crate) async fn gate_effect_in(
    tx: &mut Transaction<'_, Any>,
    input: &RequestApprovalRequest,
    run: &AnyRow,
    mut operators: Vec<String>,
    authority: Option<&str>,
    now: i64,
    order: i64,
) -> Result<RequestApprovalResponse> {
    let attempt = input.attempt.as_ref().expect("validated effect Attempt");
    name("approval operation ID", &input.operation_id)?;
    let summary = summary(&input.summary, 500)?;
    let canonical = canonical_arguments(&input.arguments_json)?;
    let arguments_digest = format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()));
    operators.sort_unstable();
    operators.dedup();
    let conversation_owner = crate::conversations::run_owner_in(tx, &attempt.run_id)
        .await?
        .ok_or(StoreError::PermissionDenied)?;
    if !conversation_owner.is_empty() {
        let owner = operator(&conversation_owner)?;
        if !operators.is_empty()
            && !operators.iter().any(|id| approver_is(id, owner))
            && tag_sponsor_in(tx, &run.try_get::<String, _>("tag_id")?)
                .await?
                .is_empty()
        {
            return Err(StoreError::PermissionDenied);
        }
    }
    let mut request_digest = effect_request_digest(input)?;
    let rule_digest = if let Some(authority) = authority {
        request_digest = digest(&(&request_digest, authority))?;
        digest(&(&input.action, &operators, authority))?
    } else {
        digest(&(&input.action, &operators))?
    };
    let tag: String = run.try_get("tag_id")?;
    let session: String = run.try_get("session_id")?;
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM supertag_v2_project_runs WHERE run_id=$1")
            .bind(&attempt.run_id)
            .fetch_optional(&mut **tx)
            .await?;
    let prior = sqlx::query("SELECT request_digest,approval_id,granted FROM supertag_v2_approval_operations WHERE attempt_id=$1 AND operation_id=$2")
        .bind(&attempt.attempt_id).bind(&input.operation_id).fetch_optional(&mut **tx).await?;
    let mut approval = if let Some(prior) = prior {
        if prior.try_get::<String, _>("request_digest")? != request_digest {
            return Err(StoreError::Conflict(
                "approval operation used different arguments".into(),
            ));
        }
        let value = load_in(tx, &prior.try_get::<String, _>("approval_id")?).await?;
        if prior.try_get::<i64, _>("granted")? == 1 {
            // This exact operation already consumed authority atomically with its
            // effect; its caller owns effect deduplication, not a bearer grant.
            return Ok(RequestApprovalResponse {
                approval: Some(value),
                granted: true,
            });
        }
        value
    } else {
        // Existing decisions on these exact arguments take precedence over a
        // broad grant. In particular, a new operation ID cannot bypass a denial.
        let exact: Option<String> = sqlx::query_scalar("SELECT a.approval_id FROM supertag_v2_approvals a LEFT JOIN supertag_v2_approval_coverage c ON c.approval_id=a.approval_id LEFT JOIN supertag_v2_approvals g ON g.approval_id=c.grant_approval_id WHERE a.tag_id=$1 AND a.session_id=$2 AND a.action=$3 AND a.resource=$4 AND a.arguments_digest=$5 AND a.rule_digest=$6 AND a.state IN (1,2,3) AND (c.approval_id IS NULL OR (g.state=2 AND (g.valid_until_ms IS NULL OR g.valid_until_ms>$7))) AND (a.valid_until_ms IS NULL OR a.valid_until_ms>$7) AND (a.consumed_at_ms IS NULL OR a.state<>2 OR a.scope=2) AND ((a.run_id=$8 AND a.attempt_id=$9) OR EXISTS (SELECT 1 FROM supertag_v2_approval_waits w JOIN supertag_v2_approval_wait_requests r ON r.run_id=w.run_id WHERE r.approval_id=a.approval_id AND w.continuation_run_id=$8)) ORDER BY a.requested_order LIMIT 1")
            .bind(&tag).bind(&session).bind(&input.action).bind(&input.resource).bind(&arguments_digest).bind(&rule_digest).bind(now).bind(&attempt.run_id).bind(&attempt.attempt_id).fetch_optional(&mut **tx).await?;
        let scoped: Option<String> = if exact.is_none() {
            if let Some(project) = &project {
                sqlx::query_scalar("SELECT approval_id FROM supertag_v2_approvals WHERE project_id=$1 AND tag_id=$2 AND action=$3 AND resource=$4 AND rule_digest=$5 AND state=2 AND scope=2 AND (valid_until_ms IS NULL OR valid_until_ms>$6) ORDER BY requested_order LIMIT 1")
                    .bind(project).bind(&tag).bind(&input.action).bind(&input.resource).bind(&rule_digest).bind(now).fetch_optional(&mut **tx).await?
            } else {
                None
            }
        } else {
            None
        };
        let id = match exact.or(scoped) {
            Some(id) => id,
            None => {
                let id = Uuid::new_v4().to_string();
                sqlx::query("INSERT INTO supertag_v2_approvals (approval_id,run_id,attempt_id,tag_id,session_id,project_id,action,resource,canonical_arguments_json,arguments_digest,rule_digest,summary,operator_ids,state,requested_at_ms,requested_order) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,1,$14,$15)")
                    .bind(&id).bind(&attempt.run_id).bind(&attempt.attempt_id).bind(&tag).bind(&session).bind(&project).bind(&input.action).bind(&input.resource).bind(canonical).bind(&arguments_digest).bind(&rule_digest).bind(summary).bind(serde_json::to_string(&operators)?).bind(now).bind(order).execute(&mut **tx).await?;
                id
            }
        };
        sqlx::query("INSERT INTO supertag_v2_approval_operations (attempt_id,operation_id,request_digest,approval_id) VALUES ($1,$2,$3,$4)")
            .bind(&attempt.attempt_id).bind(&input.operation_id).bind(request_digest).bind(&id).execute(&mut **tx).await?;
        load_in(tx, &id).await?
    };
    approval.state = effective_state(tx, &approval, now).await? as i32;
    let granted = approval.state() == ApprovalState::Approved
        && (approval.scope() == ApprovalScope::Project || approval.consumed_at_ms.is_none());
    if granted {
        if approval.scope() == ApprovalScope::Once {
            sqlx::query("UPDATE supertag_v2_approvals SET consumed_at_ms=$1 WHERE approval_id=$2 AND consumed_at_ms IS NULL")
                .bind(now).bind(&approval.approval_id).execute(&mut **tx).await?;
            approval.consumed_at_ms = Some(now);
        }
        sqlx::query("UPDATE supertag_v2_approval_operations SET granted=1 WHERE attempt_id=$1 AND operation_id=$2")
            .bind(&attempt.attempt_id).bind(&input.operation_id).execute(&mut **tx).await?;
    }
    Ok(RequestApprovalResponse {
        approval: Some(approval),
        granted,
    })
}

impl Store {
    pub async fn get_approval(&self, principal: &str, id: &str) -> Result<Approval> {
        operator(principal)?;
        name("approval ID", id)?;
        let mut tx = self.pool.begin().await?;
        let mut value = load_in(&mut tx, id).await?;
        if !access_in(&mut tx, principal, &value).await? {
            return Err(StoreError::NotFound("approval was not found".into()));
        }
        value.state = effective_state(&mut tx, &value, self.execution_now_ms()).await? as i32;
        tx.commit().await?;
        Ok(value)
    }

    pub async fn list_approvals(
        &self,
        principal: &str,
        input: &ListApprovalsRequest,
    ) -> Result<ListApprovalsResponse> {
        operator(principal)?;
        if input.limit > 100 {
            return Err(invalid("approval page limit must be at most 100"));
        }
        let state =
            ApprovalState::try_from(input.state).map_err(|_| invalid("unknown approval state"))?;
        let scope = digest(&(principal, &input.project_id, &input.run_id, input.state))?;
        let after = if input.cursor.is_empty() {
            0
        } else {
            let (position, bound) = input
                .cursor
                .split_once('|')
                .ok_or_else(|| invalid("invalid approval cursor"))?;
            if bound != scope || input.cursor.len() > 160 {
                return Err(invalid("approval cursor scope differs"));
            }
            position
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .ok_or_else(|| invalid("invalid approval cursor"))?
        };
        let mut tx = self.pool.begin().await?;
        let access = access_sql();
        let rows = sqlx::query(&format!("{VIEW} WHERE a.requested_order>$1 AND ($2='' OR a.project_id=$2) AND ($3='' OR a.run_id=$3) AND {access} ORDER BY a.requested_order LIMIT 1001"))
            .bind(after).bind(&input.project_id).bind(&input.run_id).bind(principal).fetch_all(&mut *tx).await?;
        let limit = if input.limit == 0 {
            50
        } else {
            input.limit as usize
        };
        let mut approvals = vec![];
        let mut position = after;
        let mut bytes = 0;
        let mut more = false;
        for row in &rows {
            let mut value = approval_row(row)?;
            value.state = effective_state(&mut tx, &value, self.execution_now_ms()).await? as i32;
            if state == ApprovalState::Unspecified || value.state() == state {
                if approvals.len() == limit || bytes + value.encoded_len() > MAX_MESSAGE_BYTES / 2 {
                    more = true;
                    break;
                }
                bytes += value.encoded_len();
                approvals.push(value);
            }
            position = row.try_get("requested_order")?;
        }
        more |= rows.len() == 1001;
        tx.commit().await?;
        Ok(ListApprovalsResponse {
            approvals,
            next_cursor: if more {
                format!("{position}|{scope}")
            } else {
                String::new()
            },
        })
    }

    pub async fn decide_approval(
        &self,
        principal: &str,
        input: &DecideApprovalRequest,
    ) -> Result<Approval> {
        let _wake = self.hint_after_commit();
        let id = operator(principal)?;
        name("approval ID", &input.approval_id)?;
        name("decision operation ID", &input.operation_id)?;
        let reason = if input.reason.trim().is_empty() {
            None
        } else {
            Some(summary(&input.reason, 2000)?)
        };
        if !input.approve && reason.is_none() {
            return Err(invalid("denial requires a reason"));
        }
        let requested_scope =
            ApprovalScope::try_from(input.scope).map_err(|_| invalid("unknown approval scope"))?;
        let scope = if input.approve {
            if requested_scope == ApprovalScope::Unspecified {
                ApprovalScope::Once
            } else {
                requested_scope
            }
        } else {
            if requested_scope != ApprovalScope::Unspecified || input.valid_until_ms.is_some() {
                return Err(invalid("denial cannot grant a scope or validity period"));
            }
            ApprovalScope::Unspecified
        };
        let request_digest = digest(&(
            &input.approval_id,
            input.approve,
            scope as i32,
            input.valid_until_ms,
            &reason,
        ))?;
        let (mut tx, _) = self.write().await?;
        let mut value = load_in(&mut tx, &input.approval_id).await?;
        if !access_in(&mut tx, principal, &value).await? {
            return Err(StoreError::NotFound("approval was not found".into()));
        }
        let sponsor = tag_sponsor_in(&mut tx, &value.tag_id).await?;
        if !eligible(&value, id, &sponsor) {
            return Err(StoreError::PermissionDenied);
        }
        let receipt=sqlx::query("SELECT request_digest,approval_id FROM supertag_v2_approval_decisions WHERE principal=$1 AND operation_id=$2")
            .bind(principal).bind(&input.operation_id).fetch_optional(&mut *tx).await?;
        if let Some(receipt) = receipt {
            if receipt.try_get::<String, _>("request_digest")? != request_digest {
                return Err(StoreError::Conflict(
                    "decision operation used different content".into(),
                ));
            }
            tx.rollback().await?;
            return Ok(value);
        }
        let now = self.execution_now_ms();
        let effective = effective_state(&mut tx, &value, now).await?;
        if effective == ApprovalState::Expired {
            sqlx::query("UPDATE supertag_v2_approvals SET state=4 WHERE approval_id=$1")
                .bind(&value.approval_id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Err(StoreError::FailedPrecondition(
                "approval request expired".into(),
            ));
        }
        if effective != ApprovalState::Pending {
            return Err(StoreError::FailedPrecondition(
                "approval request already has a decision".into(),
            ));
        }
        if scope == ApprovalScope::Project && value.project_id.is_none() {
            return Err(invalid("Project scope requires a Project"));
        }
        if input.valid_until_ms.is_some_and(|until| until <= now) {
            return Err(invalid("approval validity must end in the future"));
        }
        let state = if input.approve {
            ApprovalState::Approved
        } else {
            ApprovalState::Denied
        };
        sqlx::query("UPDATE supertag_v2_approvals SET state=$1,scope=$2,decided_at_ms=$3,decided_by=$4,reason=$5,valid_until_ms=$6 WHERE approval_id=$7")
            .bind(state as i64).bind(scope as i64).bind(now).bind(id).bind(reason).bind(input.valid_until_ms).bind(&value.approval_id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO supertag_v2_approval_decisions (principal,operation_id,request_digest,approval_id) VALUES ($1,$2,$3,$4)")
            .bind(principal).bind(&input.operation_id).bind(request_digest).bind(&value.approval_id).execute(&mut *tx).await?;
        if state == ApprovalState::Approved && scope == ApprovalScope::Project {
            cover_pending_in(&mut tx, &value.approval_id, now).await?;
        }
        continue_in(&mut tx, &value.run_id, now).await?;
        value = load_in(&mut tx, &value.approval_id).await?;
        tx.commit().await?;
        Ok(value)
    }

    pub async fn sweep_approvals(&self) -> Result<()> {
        let (mut write, _) = self.write().await?;
        let tx = &mut write;
        let now = self.execution_now_ms();
        let cursor = sqlx::query(
            "SELECT request_order,wait_order FROM supertag_v2_approval_sweep WHERE singleton=1",
        )
        .fetch_one(&mut **tx)
        .await?;
        let rows=sqlx::query("SELECT approval_id,requested_order FROM supertag_v2_approvals WHERE state IN (1,2) AND requested_order>$1 ORDER BY requested_order LIMIT 128")
            .bind(cursor.try_get::<i64,_>("request_order")?).fetch_all(&mut **tx).await?;
        let request_order = if rows.len() == 128 {
            rows.last().unwrap().try_get::<i64, _>("requested_order")?
        } else {
            0
        };
        let mut failures = Failures::load_in(tx, maintenance::APPROVALS).await?;
        for row in rows {
            let id: String = row.try_get("approval_id")?;
            if failures.waiting(&id, now) {
                continue;
            }
            settle!(failures, tx, &id, now, |step| async {
                let value = load_in(step, &id).await?;
                if effective_state(step, &value, now).await? == ApprovalState::Expired {
                    sqlx::query("UPDATE supertag_v2_approvals SET state=4 WHERE approval_id=$1")
                        .bind(&id)
                        .execute(&mut **step)
                        .await?;
                }
                Ok(())
            });
        }
        let waiting=sqlx::query("SELECT w.run_id,t.accepted_order FROM supertag_v2_approval_waits w JOIN supertag_v2_runs t ON t.run_id=w.run_id WHERE w.continuation_run_id IS NULL AND t.accepted_order>$1 ORDER BY t.accepted_order LIMIT 128")
            .bind(cursor.try_get::<i64,_>("wait_order")?).fetch_all(&mut **tx).await?;
        let wait_order = if waiting.len() == 128 {
            waiting
                .last()
                .unwrap()
                .try_get::<i64, _>("accepted_order")?
        } else {
            0
        };
        for row in waiting {
            let run_id: String = row.try_get("run_id")?;
            if !failures.waiting(&run_id, now) {
                settle!(failures, tx, &run_id, now, |step| Box::pin(continue_in(
                    step, &run_id, now
                )));
            }
        }
        sqlx::query("UPDATE supertag_v2_approval_sweep SET request_order=$1,wait_order=$2 WHERE singleton=1").bind(request_order).bind(wait_order).execute(&mut **tx).await?;
        write.commit().await?;
        Ok(())
    }
}

fn waiting_ids(input: &FinishRunRequest) -> Result<Vec<String>> {
    if input.waiting_approval_ids.len() > 32 {
        return Err(invalid("at most 32 approval requests may hold a Run"));
    }
    let mut ids = input.waiting_approval_ids.clone();
    for id in &ids {
        name("approval ID", id)?;
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}
pub(crate) async fn finish_replay_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    input: &FinishRunRequest,
) -> Result<()> {
    let stored: String = sqlx::query_scalar(
        "SELECT finish_waiting_approval_ids FROM supertag_v2_runs WHERE run_id=$1",
    )
    .bind(&run.run_id)
    .fetch_one(&mut **tx)
    .await?;
    if serde_json::from_str::<Vec<String>>(&stored)? != waiting_ids(input)? {
        return Err(StoreError::Conflict(
            "Run already finished with different approval waits".into(),
        ));
    }
    Ok(())
}
pub(crate) async fn finish_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    input: &FinishRunRequest,
    now: i64,
) -> Result<()> {
    let ids = waiting_ids(input)?;
    if ids.is_empty() {
        return Ok(());
    }
    if !input.succeeded
        || run.state() != RunState::Succeeded
        || input.project_signal != ProjectSignal::Progress as i32
    {
        return Err(invalid(
            "approval waits require a successful Progress outcome",
        ));
    }
    let question: Option<String> = sqlx::query_scalar(
        "SELECT attempt_id FROM supertag_v2_project_questions WHERE attempt_id=$1",
    )
    .bind(&input.attempt_id)
    .fetch_optional(&mut **tx)
    .await?;
    if question.is_some() {
        return Err(invalid(
            "a Run cannot wait for both a question and approval",
        ));
    }
    for id in &ids {
        let value = load_in(tx, id).await.map_err(|error| match error {
            StoreError::NotFound(_) => {
                invalid("approval wait does not name a request from this Attempt")
            }
            other => other,
        })?;
        if value.run_id != run.run_id || value.attempt_id != input.attempt_id {
            return Err(invalid(
                "approval wait does not name a request from this Attempt",
            ));
        }
        if value.consumed_at_ms.is_some() {
            return Err(invalid("an already consumed approval cannot hold a Run"));
        }
    }
    sqlx::query("UPDATE supertag_v2_runs SET finish_waiting_approval_ids=$1 WHERE run_id=$2")
        .bind(serde_json::to_string(&ids)?)
        .bind(&run.run_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO supertag_v2_approval_waits (run_id,attempt_id) VALUES ($1,$2)")
        .bind(&run.run_id)
        .bind(&input.attempt_id)
        .execute(&mut **tx)
        .await?;
    for id in ids {
        sqlx::query(
            "INSERT INTO supertag_v2_approval_wait_requests (approval_id,run_id) VALUES ($1,$2)",
        )
        .bind(id)
        .bind(&run.run_id)
        .execute(&mut **tx)
        .await?;
    }
    continue_in(tx, &run.run_id, now).await
}

/// Resolve all existing matching requests atomically with the original decision.
/// A link is authority attribution, not another operator decision. Denied,
/// expired, already covered, or stale requests can never acquire one.
async fn cover_pending_in(tx: &mut Transaction<'_, Any>, grant: &str, now: i64) -> Result<()> {
    sqlx::query("INSERT INTO supertag_v2_approval_coverage (approval_id,grant_approval_id,covered_at_ms) SELECT a.approval_id,g.approval_id,$2 FROM supertag_v2_approvals a JOIN supertag_v2_approvals g ON g.approval_id=$1 WHERE g.state=2 AND g.scope=2 AND a.state=1 AND a.project_id=g.project_id AND a.tag_id=g.tag_id AND a.action=g.action AND a.resource=g.resource AND a.rule_digest=g.rule_digest AND (a.valid_until_ms IS NULL OR a.valid_until_ms>$2) AND NOT EXISTS (SELECT 1 FROM supertag_v2_approval_coverage c WHERE c.approval_id=a.approval_id) AND NOT EXISTS (SELECT 1 FROM supertag_v2_projects o WHERE o.project_id=a.project_id AND o.status IN (5,6)) AND EXISTS (SELECT 1 FROM supertag_v2_runs t WHERE t.run_id=a.run_id AND t.attempt_id=a.attempt_id AND ((t.state=2 AND t.lease_expires_at_ms>$2) OR (t.state=3 AND EXISTS (SELECT 1 FROM supertag_v2_approval_waits w JOIN supertag_v2_approval_wait_requests r ON r.run_id=w.run_id WHERE r.approval_id=a.approval_id AND w.continuation_run_id IS NULL) AND (NOT EXISTS (SELECT 1 FROM supertag_v2_runs newer WHERE newer.tag_id=t.tag_id AND newer.session_id=t.session_id AND newer.accepted_order>t.accepted_order AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs administrative WHERE administrative.run_id=newer.run_id AND administrative.kind='notice')) OR EXISTS (SELECT 1 FROM supertag_v2_project_sessions owner_session JOIN supertag_v2_projects owner_project ON owner_project.project_id=owner_session.project_id WHERE owner_session.tag_id=t.tag_id AND owner_session.session_id=t.session_id AND owner_project.owner_tag_id=t.tag_id)))))")
        .bind(grant).bind(now).execute(&mut **tx).await?;
    let runs: Vec<String> = sqlx::query_scalar("SELECT DISTINCT a.run_id FROM supertag_v2_approval_coverage c JOIN supertag_v2_approvals a ON a.approval_id=c.approval_id WHERE c.grant_approval_id=$1 ORDER BY a.run_id")
        .bind(grant).fetch_all(&mut **tx).await?;
    for run in runs {
        continue_in(tx, &run, now).await?;
    }
    Ok(())
}

/// Called after clearing and storing a Project's pause in this transaction.
/// Keeping the latest valid wait prevents a generic resume turn from expiring
/// its exact continuation authority. Resolved waits reconcile immediately.
pub(crate) async fn resume_wait_in(
    tx: &mut Transaction<'_, Any>,
    project: &str,
    now: i64,
) -> Result<bool> {
    let run: Option<String> = sqlx::query_scalar("SELECT w.run_id FROM supertag_v2_approval_waits w JOIN supertag_v2_runs t ON t.run_id=w.run_id AND t.attempt_id=w.attempt_id JOIN supertag_v2_project_runs link ON link.run_id=t.run_id LEFT JOIN supertag_v2_runs continuation ON continuation.run_id=w.continuation_run_id WHERE link.project_id=$1 AND t.state=3 AND NOT EXISTS (SELECT 1 FROM supertag_v2_approval_continuation_stops stopped WHERE stopped.run_id=w.run_id) AND ((w.continuation_run_id IS NULL AND (NOT EXISTS (SELECT 1 FROM supertag_v2_runs newer WHERE newer.tag_id=t.tag_id AND newer.session_id=t.session_id AND newer.accepted_order>t.accepted_order AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs administrative WHERE administrative.run_id=newer.run_id AND administrative.kind='notice')) OR EXISTS (SELECT 1 FROM supertag_v2_project_sessions owner_session JOIN supertag_v2_projects owner_project ON owner_project.project_id=owner_session.project_id WHERE owner_session.tag_id=t.tag_id AND owner_session.session_id=t.session_id AND owner_project.owner_tag_id=t.tag_id))) OR (continuation.state IN (1,2,6) AND (NOT EXISTS (SELECT 1 FROM supertag_v2_runs newer WHERE newer.tag_id=continuation.tag_id AND newer.session_id=continuation.session_id AND newer.accepted_order>continuation.accepted_order AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs administrative WHERE administrative.run_id=newer.run_id AND administrative.kind='notice')) OR EXISTS (SELECT 1 FROM supertag_v2_project_sessions owner_session JOIN supertag_v2_projects owner_project ON owner_project.project_id=owner_session.project_id WHERE owner_session.tag_id=continuation.tag_id AND owner_session.session_id=continuation.session_id AND owner_project.owner_tag_id=continuation.tag_id)))) ORDER BY t.accepted_order DESC LIMIT 1")
        .bind(project).fetch_optional(&mut **tx).await?;
    let Some(run) = run else {
        return Ok(false);
    };
    let ids: Vec<String> = sqlx::query_scalar("SELECT approval_id FROM supertag_v2_approval_wait_requests WHERE run_id=$1 ORDER BY approval_id")
        .bind(&run).fetch_all(&mut **tx).await?;
    let mut valid = false;
    for id in ids {
        let value = load_in(tx, &id).await?;
        valid |= effective_state(tx, &value, now).await? != ApprovalState::Expired;
    }
    if valid {
        continue_in(tx, &run, now).await?;
    }
    Ok(valid)
}

/// Whether the Run still waits for approval decisions. A newer turn of its Session retires the
/// wait, except in a Project's owner Session, where it waits until it is decided or the
/// Project closes, as the owner's question does.
pub(crate) async fn run_waits_in(tx: &mut Transaction<'_, Any>, run_id: &str) -> Result<bool> {
    let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_approval_waits w JOIN supertag_v2_runs t ON t.run_id=w.run_id AND t.attempt_id=w.attempt_id WHERE w.run_id=$1 AND w.continuation_run_id IS NULL
        AND NOT EXISTS (SELECT 1 FROM supertag_v2_tags tag
            WHERE tag.tag_id=t.tag_id AND tag.retired_at_ms IS NOT NULL)
        AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_session_runs child
            JOIN supertag_v2_work_sessions session ON session.work_session_id=child.work_session_id
            JOIN supertag_v2_tags parent ON parent.tag_id=session.parent_tag_id
            WHERE child.run_id=t.run_id AND parent.retired_at_ms IS NOT NULL)
        AND NOT EXISTS (SELECT 1 FROM supertag_v2_approval_continuation_stops stopped WHERE stopped.run_id=w.run_id) AND t.state=3 AND (NOT EXISTS (SELECT 1 FROM supertag_v2_runs newer WHERE newer.tag_id=t.tag_id AND newer.session_id=t.session_id AND newer.accepted_order>t.accepted_order AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs administrative WHERE administrative.run_id=newer.run_id AND administrative.kind='notice')) OR EXISTS (SELECT 1 FROM supertag_v2_project_sessions owner_session JOIN supertag_v2_projects owner_project ON owner_project.project_id=owner_session.project_id WHERE owner_session.tag_id=t.tag_id AND owner_session.session_id=t.session_id AND owner_project.owner_tag_id=t.tag_id)) AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs link JOIN supertag_v2_projects o ON o.project_id=link.project_id WHERE link.run_id=t.run_id AND o.status IN (5,6))")
        .bind(run_id).fetch_one(&mut **tx).await?;
    Ok(count > 0)
}

/// The pending approval request the Run `run_id` waits on, if any: one its running Attempt
/// asked for, or one its Attempt ended to wait for. The earliest when it asked for several.
pub(crate) async fn pending_for_run_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
) -> Result<Option<Approval>> {
    let id: Option<String> = sqlx::query_scalar(
        "SELECT a.approval_id FROM supertag_v2_approvals a JOIN supertag_v2_runs t ON t.run_id=a.run_id AND t.attempt_id=a.attempt_id
         WHERE a.state=$1 AND NOT EXISTS (SELECT 1 FROM supertag_v2_approval_coverage c WHERE c.approval_id=a.approval_id)
           AND (t.state=$2 OR EXISTS (SELECT 1 FROM supertag_v2_approval_waits w WHERE w.run_id=t.run_id AND w.continuation_run_id IS NULL))
           AND a.run_id=$3 ORDER BY a.requested_order LIMIT 1",
    )
    .bind(ApprovalState::Pending as i64)
    .bind(RunState::Running as i64)
    .bind(run_id)
    .fetch_optional(&mut **tx)
    .await?;
    match id {
        Some(id) => Ok(Some(load_in(tx, &id).await?)),
        None => Ok(None),
    }
}

/// Who a decision waits on, in words: the people `approvers` names and the Tag's Sponsor, or
/// any operator when none is named. A question, which names nobody, passes no approvers.
pub(crate) async fn waits_on_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    approvers: &[String],
) -> Result<String> {
    let mut people: Vec<String> = approvers
        .iter()
        .map(|approver| match approver.strip_prefix("user:") {
            Some(user) => format!("user {user}"),
            None => format!("operator {approver}"),
        })
        .collect();
    let sponsor = tag_sponsor_in(tx, tag_id).await?;
    if !sponsor.is_empty() {
        let sponsor = format!("user {sponsor}");
        if !people.contains(&sponsor) {
            people.push(sponsor);
        }
    }
    if approvers.is_empty() {
        people.push("an operator".to_owned());
    }
    Ok(people.join(" or "))
}

/// Whether any turn of the Session still waits for approval decisions.
pub(crate) async fn session_waits_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    session_id: &str,
) -> Result<bool> {
    let runs: Vec<String> = sqlx::query_scalar("SELECT DISTINCT w.run_id FROM supertag_v2_approval_waits w JOIN supertag_v2_runs t ON t.run_id=w.run_id AND t.attempt_id=w.attempt_id WHERE t.tag_id=$1 AND t.session_id=$2 AND w.continuation_run_id IS NULL")
        .bind(tag_id).bind(session_id).fetch_all(&mut **tx).await?;
    for run in runs {
        if run_waits_in(tx, &run).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn continue_in(tx: &mut Transaction<'_, Any>, run_id: &str, now: i64) -> Result<()> {
    if !run_waits_in(tx, run_id).await? {
        return Ok(());
    }
    let ids:Vec<String>=sqlx::query_scalar("SELECT approval_id FROM supertag_v2_approval_wait_requests WHERE run_id=$1 ORDER BY approval_id").bind(run_id).fetch_all(&mut **tx).await?;
    let mut decisions = vec![];
    for id in ids {
        let mut value = load_in(tx, &id).await?;
        value.state = effective_state(tx, &value, now).await? as i32;
        if value.state() == ApprovalState::Pending {
            return Ok(());
        }
        decisions.push(value);
    }
    if decisions.is_empty() {
        return Ok(());
    }
    let source = run_in(tx, run_id).await?;
    let scope = crate::work_sessions::run_scope_in(tx, run_id).await?;
    let is_child = scope
        .as_ref()
        .is_some_and(|scope| scope.kind == crate::work_sessions::CHILD);
    let allocation = if is_child {
        None
    } else {
        let project: Option<String> =
            sqlx::query_scalar("SELECT project_id FROM supertag_v2_project_runs WHERE run_id=$1")
                .bind(&source.run_id)
                .fetch_optional(&mut **tx)
                .await?;
        match crate::budget_pool::child_in(
            tx,
            &source,
            project.as_deref(),
            source.execution_limits.as_ref(),
        )
        .await
        {
            Ok(value) => value,
            Err(StoreError::FailedPrecondition(_)) => {
                return budget_stop_in(tx, &source, scope.as_ref(), now).await;
            }
            Err(error) => return Err(error),
        }
    };
    match project_admission_in(tx, &source.tag_id, &source.session_id, now).await {
        Ok(()) => {}
        Err(StoreError::FailedPrecondition(_)) => return Ok(()),
        Err(error) => return Err(error),
    }
    if !run_waits_in(tx, run_id).await? {
        return Ok(());
    }
    let prompt = format!(
        "The operator decided the approval requests from your previous turn. Retry an approved action with its exact arguments, or choose another approach for a denied or expired action.\n{}",
        decisions
            .iter()
            .map(|value| format!(
                "{}: {}{}",
                value.approval_id,
                value.state().as_str_name(),
                value
                    .reason
                    .as_deref()
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
    if scope
        .as_ref()
        .is_some_and(|scope| scope.kind == crate::work_sessions::CHILD)
    {
        return Box::pin(crate::work_sessions::automatic::continue_in(
            tx, &source, &prompt, now,
        ))
        .await;
    }
    let order:i64=sqlx::query_scalar("UPDATE supertag_v2_write_order SET revision=revision+1 WHERE singleton=1 RETURNING revision").fetch_one(&mut **tx).await?;
    let mut run =
        if let Some(scope) = scope.filter(|scope| scope.kind == crate::work_sessions::REPORT) {
            let report = if scope.run_id == source.run_id {
                source.clone()
            } else {
                run_in(tx, &scope.run_id).await?
            };
            if report.tag_id != source.tag_id || report.session_id != source.session_id {
                return Err(StoreError::PermissionDenied);
            }
            Box::pin(insert_run_from_snapshot(
                tx,
                order,
                &report,
                &source.session_id,
                &prompt,
            ))
            .await?
        } else {
            crate::store::insert_run_with_requirements(
                tx,
                order,
                &source.tag_id,
                &source.session_id,
                &prompt,
                (allocation.as_ref(), None),
            )
            .await?
        };
    crate::budget_pool::set_in(tx, &mut run, allocation).await?;
    project_link_run_in(tx, &run).await?;
    // A continuation of a private Conversation remains private and visible in
    // that owner's conversation history, regardless of the decision transport.
    crate::conversations::append_turn_in(
        tx,
        &run,
        crate::conversations::TurnSender::Person,
        Some((
            &format!("approval-continuation:{}", run.run_id),
            &digest(&run_id)?,
        )),
        now,
    )
    .await?;
    sqlx::query("UPDATE supertag_v2_approval_waits SET continuation_run_id=$1 WHERE run_id=$2 AND continuation_run_id IS NULL").bind(&run.run_id).bind(run_id).execute(&mut **tx).await?;
    admit_decision_in(tx, &run, run_id, now).await
}

/// Records the operator's decision as the input of `run`, the turn that continues the waiting
/// Run `waiting_run_id`. It acts for whoever the waiting Run acted for.
pub(crate) async fn admit_decision_in(
    tx: &mut Transaction<'_, Any>,
    run: &supertag_protocol::v2::Run,
    waiting_run_id: &str,
    now: i64,
) -> Result<()> {
    admit_continuation_in(
        tx,
        run,
        waiting_run_id,
        crate::session_inputs::InputKind::Decision,
        crate::session_inputs::key(&["approval", waiting_run_id]),
        now,
    )
    .await
}

/// Records a budget or permission stop after an approval decision as the input of the notice
/// `run`. It acts for whoever the stopped Run `stopped_run_id` acted for.
pub(crate) async fn admit_stop_in(
    tx: &mut Transaction<'_, Any>,
    run: &supertag_protocol::v2::Run,
    stopped_run_id: &str,
    now: i64,
) -> Result<()> {
    admit_continuation_in(
        tx,
        run,
        stopped_run_id,
        crate::session_inputs::InputKind::Notice,
        crate::session_inputs::key(&["approval-budget-stop", stopped_run_id]),
        now,
    )
    .await
}

async fn admit_continuation_in(
    tx: &mut Transaction<'_, Any>,
    run: &supertag_protocol::v2::Run,
    source_run_id: &str,
    kind: crate::session_inputs::InputKind,
    source_key: String,
    now: i64,
) -> Result<()> {
    let (requester, _) = crate::session_inputs::requester_of_in(tx, source_run_id).await?;
    let (_, audience) = crate::session_inputs::requester_of_in(tx, &run.run_id).await?;
    crate::session_inputs::admit_in(
        tx,
        run,
        crate::session_inputs::NewInput {
            kind,
            source_key,
            requester: &requester,
            audience: &audience,
        },
        now,
    )
    .await?;
    Ok(())
}

/// A verified operator decision remains durable even when its next owner turn
/// cannot fit the pool. The notice owes no new execution authority.
async fn budget_stop_in(
    tx: &mut Transaction<'_, Any>,
    source: &supertag_protocol::v2::Run,
    scope: Option<&crate::work_sessions::WorkSessionRunScope>,
    now: i64,
) -> Result<()> {
    let order = crate::store::next_order(tx).await?;
    let prompt = "This Session was not continued after the operator's approval decision because too little of its reported budget remains. Report this limit and wait for a new allowance from the operator.";
    let mut notice =
        insert_run_from_snapshot(tx, order, source, &source.session_id, prompt).await?;
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM supertag_v2_project_runs WHERE run_id=$1")
            .bind(&source.run_id)
            .fetch_optional(&mut **tx)
            .await?;
    let allocation = crate::budget_pool::owed_in(
        tx,
        source,
        project.as_deref(),
        source.execution_limits.as_ref(),
    )
    .await?;
    crate::budget_pool::set_in(tx, &mut notice, allocation).await?;
    sqlx::query("UPDATE supertag_v2_runs SET allowed_actions='[]' WHERE run_id=$1")
        .bind(&notice.run_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO supertag_v2_project_runs (run_id,project_id,kind) SELECT $1,project_id,'notice' FROM supertag_v2_project_runs WHERE run_id=$2").bind(&notice.run_id).bind(&source.run_id).execute(&mut **tx).await?;
    if let Some(scope) = scope {
        sqlx::query("INSERT INTO supertag_v2_work_session_runs (run_id,work_session_id,kind) VALUES ($1,$2,2)").bind(&notice.run_id).bind(&scope.work_session_id).execute(&mut **tx).await?;
    }
    let event = format!("approval-budget-stop:{}", source.run_id);
    let route_digest = format!("{:x}", Sha256::digest(event.as_bytes()));
    sqlx::query("INSERT INTO supertag_v2_inbound_events (account_id,event_id,request_digest,run_id,conversation_id,thread_id) SELECT account_id,$1,$2,$3,conversation_id,thread_id FROM supertag_v2_inbound_events WHERE run_id=$4").bind(&event).bind(&route_digest).bind(&notice.run_id).bind(&source.run_id).execute(&mut **tx).await?;
    // In a person's conversation: a stop of the person's own turn is theirs; one in a Work
    // Session's report is the Tag's notice, beside the report.
    if scope.is_none() {
        crate::conversations::append_turn_in(
            tx,
            &notice,
            crate::conversations::TurnSender::Person,
            Some((&event, &route_digest)),
            now,
        )
        .await?;
    } else {
        crate::conversations::append_turn_in(
            tx,
            &notice,
            crate::conversations::TurnSender::Tag,
            None,
            now,
        )
        .await?;
    }
    sqlx::query("INSERT INTO supertag_v2_approval_continuation_stops (run_id,reason,notice_run_id) VALUES ($1,'budget',$2)").bind(&source.run_id).bind(&notice.run_id).execute(&mut **tx).await?;
    admit_stop_in(tx, &notice, &source.run_id, now).await
}

/// The stored state alone includes expired requests and requests covered
/// by another grant. Neither should prevent a Project from completing.
pub(crate) async fn project_pending_count_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    now_ms: i64,
) -> Result<u32> {
    let rows = sqlx::query(&format!(
        "{VIEW} WHERE a.project_id=$1 AND a.state=$2 AND c.approval_id IS NULL"
    ))
    .bind(id)
    .bind(ApprovalState::Pending as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut count = 0;
    for row in rows {
        if effective_state(tx, &approval_row(&row)?, now_ms).await? == ApprovalState::Pending {
            count += 1;
        }
    }
    Ok(count)
}

pub(crate) async fn pending_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    project_id: &str,
    as_of_ms: i64,
    upper_order: i64,
    limit: usize,
) -> Result<Vec<InboxItem>> {
    operator(principal)?;
    let access = access_sql();
    let mut rows=sqlx::query(&format!("{VIEW} WHERE a.state=1 AND c.approval_id IS NULL AND a.requested_at_ms<=$1 AND a.requested_order<=$2 AND ($3='' OR a.project_id=$3) AND {access} AND NOT EXISTS (SELECT 1 FROM supertag_v2_projects o WHERE o.project_id=a.project_id AND o.status IN (5,6)) AND EXISTS (SELECT 1 FROM supertag_v2_runs t WHERE t.run_id=a.run_id AND t.attempt_id=a.attempt_id AND ((t.state=2 AND t.lease_expires_at_ms>$1) OR (t.state=3 AND EXISTS (SELECT 1 FROM supertag_v2_approval_waits w JOIN supertag_v2_approval_wait_requests r ON r.run_id=w.run_id WHERE r.approval_id=a.approval_id AND w.continuation_run_id IS NULL) AND (NOT EXISTS (SELECT 1 FROM supertag_v2_runs newer WHERE newer.tag_id=t.tag_id AND newer.session_id=t.session_id AND newer.accepted_order>t.accepted_order AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs administrative WHERE administrative.run_id=newer.run_id AND administrative.kind='notice')) OR EXISTS (SELECT 1 FROM supertag_v2_project_sessions owner_session JOIN supertag_v2_projects owner_project ON owner_project.project_id=owner_session.project_id WHERE owner_session.tag_id=t.tag_id AND owner_session.session_id=t.session_id AND owner_project.owner_tag_id=t.tag_id))))) ORDER BY a.requested_order LIMIT $5"))
        .bind(as_of_ms).bind(upper_order).bind(project_id).bind(principal).bind(limit.min(1001) as i64).fetch_all(&mut **tx).await?;
    rows.sort_by_key(|row| row.get::<i64, _>("requested_order"));
    rows.dedup_by(|a, b| a.get::<String, _>("approval_id") == b.get::<String, _>("approval_id"));
    rows.truncate(limit.min(1001));
    let mut items = vec![];
    for row in rows {
        let value = approval_row(&row)?;
        if effective_state(tx, &value, as_of_ms).await? != ApprovalState::Pending {
            continue;
        }
        items.push(InboxItem {
            key: format!("approval:{}", value.approval_id),
            occurrence: value.approval_id.clone(),
            kind: InboxItemKind::Approval as i32,
            project_id: value.project_id.clone().unwrap_or_default(),
            run_id: value.run_id.clone(),
            attempt_id: Some(value.attempt_id.clone()),
            operator_eligible: eligible(
                &value,
                principal,
                &tag_sponsor_in(tx, &value.tag_id).await?,
            ),
            actionable_since_ms: value.requested_at_ms,
            reason: value.summary.clone(),
            question: None,
            approval: Some(InboxApproval {
                approval_id: value.approval_id,
                tag_id: value.tag_id,
                action: value.action,
                resource: value.resource,
                summary: value.summary,
            }),
            notification: None,
            uncertain_attempt: None,
            team_halt: None,
            credential_expiry: None,
        });
    }
    Ok(items)
}

pub(crate) async fn load_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<Approval> {
    let row = sqlx::query(&format!("{VIEW} WHERE a.approval_id=$1"))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| StoreError::NotFound("approval was not found".into()))?;
    approval_row(&row)
}
fn approval_row(row: &AnyRow) -> Result<Approval> {
    let grant_approval_id: Option<String> = row.try_get("grant_approval_id")?;
    let covered = grant_approval_id.is_some();
    let stored_state: i64 = row.try_get("state")?;
    Ok(Approval {
        approval_id: row.try_get("approval_id")?,
        run_id: row.try_get("run_id")?,
        attempt_id: row.try_get("attempt_id")?,
        tag_id: row.try_get("tag_id")?,
        session_id: row.try_get("session_id")?,
        project_id: row.try_get("project_id")?,
        action: row.try_get("action")?,
        resource: row.try_get("resource")?,
        canonical_arguments_json: row.try_get("canonical_arguments_json")?,
        arguments_digest: row.try_get("arguments_digest")?,
        summary: row.try_get("summary")?,
        operator_ids: serde_json::from_str(&row.try_get::<String, _>("operator_ids")?)?,
        state: if covered && stored_state == ApprovalState::Pending as i64 {
            row.try_get::<i64, _>("grant_state")? as i32
        } else {
            stored_state as i32
        },
        scope: row.try_get::<i64, _>(if covered { "grant_scope" } else { "scope" })? as i32,
        requested_at_ms: row.try_get("requested_at_ms")?,
        decided_at_ms: row.try_get(if covered {
            "grant_decided_at_ms"
        } else {
            "decided_at_ms"
        })?,
        decided_by: row.try_get(if covered {
            "grant_decided_by"
        } else {
            "decided_by"
        })?,
        reason: row.try_get(if covered { "grant_reason" } else { "reason" })?,
        valid_until_ms: row.try_get(if covered {
            "grant_valid_until_ms"
        } else {
            "valid_until_ms"
        })?,
        consumed_at_ms: row.try_get("consumed_at_ms")?,
        continuation_run_id: row.try_get("continuation_run_id")?,
        grant_approval_id,
        covered_at_ms: row.try_get("covered_at_ms")?,
    })
}
async fn effective_state(
    tx: &mut Transaction<'_, Any>,
    value: &Approval,
    now: i64,
) -> Result<ApprovalState> {
    let state = value.state();
    if !matches!(state, ApprovalState::Pending | ApprovalState::Approved) {
        return Ok(state);
    }
    if value.valid_until_ms.is_some_and(|until| until <= now) {
        return Ok(ApprovalState::Expired);
    }
    if let Some(project) = &value.project_id {
        let status: i64 =
            sqlx::query_scalar("SELECT status FROM supertag_v2_projects WHERE project_id=$1")
                .bind(project)
                .fetch_one(&mut **tx)
                .await?;
        if matches!(
            ProjectStatus::try_from(status as i32),
            Ok(ProjectStatus::Completed | ProjectStatus::Cancelled)
        ) {
            return Ok(ApprovalState::Expired);
        }
        if state == ApprovalState::Approved && value.scope() == ApprovalScope::Project {
            return Ok(state);
        }
    }
    if value.consumed_at_ms.is_some() {
        return Ok(state);
    }
    let row = sqlx::query(
        "SELECT state,attempt_id,lease_expires_at_ms FROM supertag_v2_runs WHERE run_id=$1",
    )
    .bind(&value.run_id)
    .fetch_one(&mut **tx)
    .await?;
    if row.try_get::<Option<String>, _>("attempt_id")?.as_deref() != Some(value.attempt_id.as_str())
    {
        return Ok(ApprovalState::Expired);
    }
    if row.try_get::<i64, _>("state")? == RunState::Running as i64 && lease_is_live(&row, now)? {
        return Ok(state);
    }
    if row.try_get::<i64, _>("state")? == RunState::Succeeded as i64 {
        let waiting:Option<Option<String>>=sqlx::query_scalar("SELECT w.continuation_run_id FROM supertag_v2_approval_waits w JOIN supertag_v2_approval_wait_requests r ON r.run_id=w.run_id WHERE r.approval_id=$1").bind(&value.approval_id).fetch_optional(&mut **tx).await?;
        if let Some(Some(continuation)) = waiting {
            // Once grants are eligible only for this exact continuation, never an
            // arbitrary later turn in the same Session.
            let active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM supertag_v2_runs WHERE run_id=$1 AND state IN (1,2,6)",
            )
            .bind(continuation)
            .fetch_one(&mut **tx)
            .await?;
            if active > 0 {
                return Ok(state);
            }
        } else if waiting.is_some() && run_waits_in(tx, &value.run_id).await? {
            return Ok(state);
        }
    }
    Ok(ApprovalState::Expired)
}

// Reject duplicate keys rather than hashing only whichever duplicate a parser
// happened to keep. Object key order/whitespace do not change action identity.
struct Canonical(serde_json::Value);
impl<'de> Deserialize<'de> for Canonical {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Canonical;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("bounded JSON arguments without duplicate keys")
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(Canonical(serde_json::Value::Null))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Self::Value, E> {
                Ok(Canonical(v.into()))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> {
                Ok(Canonical(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> {
                Ok(Canonical(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Self::Value, E> {
                if v == 0.0 {
                    return Ok(Canonical(0.into()));
                }
                if v.fract() == 0.0 && v.abs() <= 9_007_199_254_740_991.0 {
                    return Ok(Canonical((v as i64).into()));
                }
                serde_json::Number::from_f64(v)
                    .map(|n| Canonical(n.into()))
                    .ok_or_else(|| E::custom("nonfinite JSON number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Self::Value, E> {
                Ok(Canonical(v.into()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Self::Value, E> {
                Ok(Canonical(v.into()))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = vec![];
                while let Some(Canonical(value)) = sequence.next_element()? {
                    values.push(value);
                }
                Ok(Canonical(values.into()))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = BTreeMap::new();
                while let Some((key, Canonical(value))) = map.next_entry::<String, Canonical>()? {
                    if values.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate JSON key"));
                    }
                }
                Ok(Canonical(serde_json::Value::Object(
                    values.into_iter().collect(),
                )))
            }
        }
        deserializer.deserialize_any(V)
    }
}
pub(crate) fn canonical_arguments(input: &str) -> Result<String> {
    if input.len() > ARGUMENT_LIMIT {
        return Err(invalid("approval arguments exceed 128 KiB"));
    }
    let Canonical(value) = serde_json::from_str(input)
        .map_err(|_| invalid("approval arguments must be valid JSON without duplicate keys"))?;
    if !value.is_object() {
        return Err(invalid("approval arguments must be a JSON object"));
    }
    Ok(serde_json::to_string(&value)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_arguments_ignore_key_order_but_reject_ambiguous_or_excessive_documents() {
        assert_eq!(
            canonical_arguments(r#"{ "z": [1.0, -0.0], "a":{"b":true} }"#).unwrap(),
            canonical_arguments(r#"{"a":{"b":true},"z":[1,0]}"#).unwrap()
        );
        for input in [r#"{"a":1,"a":2}"#, r#"{"a":{"b":1,"b":2}}"#, "[]", "null"] {
            assert!(canonical_arguments(input).is_err());
        }
        assert!(canonical_arguments(&" ".repeat(ARGUMENT_LIMIT + 1)).is_err());
        assert!(canonical_arguments(&format!("{}0{}", "[".repeat(200), "]".repeat(200))).is_err());
    }
}

#[cfg(test)]
#[path = "approvals/budget_tests.rs"]
mod budget_tests;

#[cfg(test)]
mod eligibility_tests {
    use super::*;

    fn approval(approvers: &[&str]) -> Approval {
        Approval {
            operator_ids: approvers.iter().map(|id| (*id).to_owned()).collect(),
            ..Default::default()
        }
    }

    /// With no approvers named, any operator decides and no User does; a User decides only when
    /// named by their full principal or as the Tag's Sponsor, and an operator only by its
    /// operator ID. A Tag decides nothing, even one named like the Sponsor.
    #[test]
    fn users_decide_only_when_named_or_as_the_sponsor() {
        let open = approval(&[]);
        assert!(eligible(&open, "operator:local", ""));
        assert!(eligible(&open, "operator:token:laptop", ""));
        assert!(!eligible(&open, "user:alice", ""));
        assert!(eligible(&open, "user:alice", "alice"));
        assert!(!eligible(&open, "user:bob", "alice"));
        assert!(eligible(&open, "operator:local", "alice"));
        let named = approval(&["local", "user:alice"]);
        assert!(eligible(&named, "operator:local", ""));
        assert!(eligible(&named, "user:alice", ""));
        assert!(!eligible(&named, "user:bob", ""));
        assert!(eligible(&named, "user:bob", "bob"));
        assert!(!eligible(&named, "operator:token:laptop", ""));
        // A User's name never matches an operator, nor an operator ID a User.
        assert!(!eligible(&approval(&["alice"]), "user:alice", ""));
        assert!(!eligible(
            &approval(&["user:alice"]),
            "operator:user:alice",
            ""
        ));
        for tag in ["tag:alice", "alice", "host:alice", "user:"] {
            assert!(!eligible(&open, tag, "alice"), "{tag}");
            assert!(!eligible(&approval(&["tag:alice"]), tag, ""), "{tag}");
        }
    }
}
