//! The Inbox is a bounded read model over durable questions, Project
//! limits, and uncertain execution. Decisions always revalidate their source.
use crate::AttemptAccess;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store, StoreError, project_limits as limits,
    projects::{
        ensure_project_access_in, owner_session_project_in, project_admission_in,
        project_link_run_in,
    },
    store::{Result, insert_run, invalid, lease_is_live, name, owned, run_in},
};

const SCAN: usize = 1_000;
const QUESTION_MAX: usize = 16_000;
const PREVIEW: usize = 500;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u8,
    scope: String,
    project_id: String,
    kind: i32,
    as_of_ms: i64,
    upper_order: i64,
    at: i64,
    key: String,
}
fn nonempty_text(value: &str, maximum: usize) -> Result<&str> {
    let value = value.trim();
    if value.is_empty() || value.encode_utf16().count() > maximum || value.contains('\0') {
        return Err(invalid("text is empty or exceeds the supported length"));
    }
    Ok(value)
}
impl Store {
    pub async fn attempt_capabilities(
        &self,
        authority: &AttemptAccess,
    ) -> Result<AttemptCapabilities> {
        let (host, attempt) = (authority.host(), authority.lease());
        let mut tx = self.pool.begin().await?;
        let row = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        if row.try_get::<i64, _>("state")? != RunState::Running as i64
            || !lease_is_live(&row, self.execution_now_ms())?
        {
            return Err(StoreError::FailedPrecondition(
                "capabilities require a live running Attempt".into(),
            ));
        }
        let run = crate::store::run_row(&row)?;
        let project = owner_session_project_in(&mut tx, &run).await?;
        let project_ongoing = match &project {
            Some(id) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT ongoing FROM supertag_v2_projects WHERE project_id=$1",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await?
                    != 0
            }
            None => false,
        };
        let session: String = row.try_get("session_id")?;
        let scope = crate::work_sessions::run_scope_in(&mut tx, &attempt.run_id).await?;
        let kind = scope.as_ref().map(|scope| scope.kind);
        // A memory review reads the Tag's work and keeps its memory; it reaches no one, and it ends
        // with `stay_quiet`.
        let review = crate::memories::review_session(&session);
        let is_root =
            !crate::work_sessions::reserved_session(&session) && kind.is_none() && !review;
        // Only the inbox Session and person conversations reach other Tags. A Project's
        // Session asks its Tag instead.
        let project_session =
            crate::mailbox::project_asks::project_session_in(&mut tx, &run.tag_id, &session)
                .await?
                .is_some();
        let reaches_tags = is_root && !project_session;
        let duty = duty_source_in(&mut tx, &run).await?.is_some();
        let may_ask_project_question = project.is_some()
            || duty
            || sponsor_question_recipient_in(&mut tx, &run)
                .await?
                .is_some();
        // Every later turn of a Session that asked is told the question still waits.
        let open_question = if may_ask_project_question {
            open_question_in(&mut tx, &run.tag_id, &run.session_id).await?
        } else {
            None
        };
        // Every turn of a Project's owner Session may ask its Tag.
        let may_ask_tag = project.is_some();
        let may_request_commit_review =
            crate::commit_reviews::may_request_in(&mut tx, &run).await?;
        let may_continue_work_session =
            crate::work_sessions::continuation::may_continue_in(&mut tx, &run, scope.as_ref())
                .await?;
        let may_start_work_session = crate::work_sessions::may_start_in(&mut tx, &run).await?;
        let may_close_work_session = may_start_work_session
            || crate::work_sessions::reports::reports_in(&mut tx, &run.run_id).await?;
        let (open_work_sessions, max_work_sessions) = if may_start_work_session {
            crate::work_sessions::open_count_in(&mut tx, &run.tag_id).await?
        } else {
            (0, 0)
        };
        let mut tag_portfolio =
            match crate::tag_sessions::viewer_in(&mut tx, run.clone(), kind).await? {
                Some(viewer) => Some(crate::tag_sessions::portfolio_in(&mut tx, &viewer).await?),
                None => None,
            };
        let memory_trusted = crate::memories::trusted_in(&mut tx, &run, kind).await?;
        let may_schedule = crate::schedules::may_schedule_in(&mut tx, &run).await?;
        let may_propose_context = crate::tag_context::writable(&mut tx, &run).await?;
        let delegation_note = if may_propose_context
            && may_start_work_session
            && open_work_sessions < max_work_sessions
        {
            Box::pin(crate::tag_context::delegation_note(
                &mut tx,
                &run,
                self.execution_now_ms(),
            ))
            .await?
        } else {
            None
        };
        let may_read_context =
            crate::tag_context::binding(&run).is_some_and(|b| !b.digest.is_empty());
        let may_subscribe =
            may_schedule && crate::triggers::events::eligible(&mut tx, &run).await?;
        if may_schedule
            && let Some(portfolio) = tag_portfolio.as_mut()
            && let Some(schedules) =
                crate::schedules::portfolio_in(&mut tx, &run, self.time_zone()).await?
        {
            portfolio.push('\n');
            portfolio.push_str(&schedules);
        }
        let may_stay_quiet = crate::attention::may_stay_quiet_in(&mut tx, &run).await?;
        // A closed Project's list no longer changes.
        let project_tasks = match crate::project_tasks::access_in(&mut tx, &run).await? {
            Some((id, access)) if crate::project_tasks::open_in(&mut tx, &id).await? => access,
            _ => ProjectTaskAccess::Unspecified,
        };
        let tag: String = row.try_get("tag_id")?;
        let may_use_workstream = !review
            && !project_session
            && match crate::teams::workstreams::workstream_for_run_in(
                &mut tx,
                &attempt.run_id,
                &tag,
            )
            .await
            {
                Ok(_) => true,
                Err(
                    StoreError::FailedPrecondition(_)
                    | StoreError::NotFound(_)
                    | StoreError::PermissionDenied,
                ) => false,
                Err(error) => return Err(error),
            };
        // A conflict warning named another Session to this one, or one messaged it about one.
        let session_note = crate::mailbox::session_messages::note_in(
            &mut tx,
            &tag,
            &session,
            self.execution_now_ms(),
        )
        .await?;
        tx.commit().await?;
        Ok(AttemptCapabilities {
            project_tasks: project_tasks as i32,
            may_message_session: session_note.is_some(),
            may_ask_project_question,
            may_use_workstream,
            may_read_mailbox: reaches_tags,
            may_send_tag_message: reaches_tags,
            may_delegate_project: (duty
                || project_session
                || crate::mailbox::private_session(&session))
                && crate::projects::delegation::authorized_run(&run),
            may_start_work_session,
            may_continue_work_session,
            may_close_work_session,
            may_ask_work_session_question: kind == Some(crate::work_sessions::CHILD),
            may_request_commit_review,
            may_read_own_session: tag_portfolio.is_none()
                && kind == Some(crate::work_sessions::CHILD),
            may_read_tag_sessions: tag_portfolio.is_some(),
            may_set_session_summary: (tag_portfolio.is_some() && !review)
                || kind == Some(crate::work_sessions::CHILD),
            tag_portfolio: tag_portfolio.unwrap_or_default(),
            project_ongoing,
            may_schedule,
            may_subscribe,
            may_propose_context,
            may_read_context,
            time_zone: self.time_zone().name().to_owned(),
            open_work_sessions,
            max_work_sessions,
            memory_trusted,
            may_stay_quiet,
            may_ask_tag,
            delivery_note: [
                crate::tag_sessions::delivery_note(&run),
                delegation_note,
                open_question.as_ref().map(open_question_note),
                crate::work_sessions::withheld_tools_note(
                    kind,
                    may_start_work_session,
                    may_continue_work_session,
                )
                .map(str::to_owned),
                (kind == Some(crate::work_sessions::CHILD))
                    .then(|| crate::session_summaries::WORK_SESSION_NOTE.to_owned()),
                session_note,
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n"),
        })
    }

    pub async fn ask_question(
        &self,
        authority: &AttemptAccess,
        input: &AskQuestionRequest,
    ) -> Result<ProjectQuestion> {
        let host = authority.host();
        let attempt = authority.lease();
        name("operation ID", &input.operation_id)?;
        let text = nonempty_text(&input.text, QUESTION_MAX)?;
        let (mut tx, _) = self.write().await?;
        let row = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        // An exact durable Ask receipt remains replayable after Finish or expiry.
        if let Some(prior) =
            sqlx::query("SELECT * FROM supertag_v2_project_questions WHERE attempt_id=$1")
                .bind(&attempt.attempt_id)
                .fetch_optional(&mut *tx)
                .await?
        {
            if prior.try_get::<String, _>("operation_id")? != input.operation_id
                || prior.try_get::<String, _>("text")? != text
            {
                return Err(StoreError::Conflict(
                    "this Attempt already asked a different question".into(),
                ));
            }
            let value = question_row(&prior)?;
            tx.rollback().await?;
            return Ok(value);
        }
        let now = self.execution_now_ms();
        if row.try_get::<i64, _>("state")? != RunState::Running as i64 || !lease_is_live(&row, now)?
        {
            return Err(StoreError::FailedPrecondition(
                "asking requires a live running Attempt".into(),
            ));
        }
        let run = crate::store::run_row(&row)?;
        let project_id = owner_session_project_in(&mut tx, &run).await?;
        // For a non-Project question an empty recipient means operators only.
        // A duty event is independent of the holder's personal Sponsor.
        let recipient_user = if duty_source_in(&mut tx, &run).await?.is_some() {
            Some(String::new())
        } else if project_id.is_none() {
            sponsor_question_recipient_in(&mut tx, &run).await?
        } else {
            None
        };
        if project_id.is_none() && recipient_user.is_none() {
            return Err(StoreError::FailedPrecondition("asking requires an open Project, a duty event, or a root turn of a Tag with a Sponsor outside the Sponsor's own conversation".into()));
        }
        crate::mcp_effects::require_no_pending_approval_in(&mut tx, &attempt.attempt_id).await?;
        sqlx::query("INSERT INTO supertag_v2_project_questions (attempt_id,run_id,project_id,recipient_user,operation_id,text,asked_at_ms) VALUES ($1,$2,$3,$4,$5,$6,$7)")
            .bind(&attempt.attempt_id).bind(&attempt.run_id).bind(project_id).bind(recipient_user).bind(&input.operation_id).bind(text).bind(now).execute(&mut *tx).await?;
        let question = question_in(&mut tx, &attempt.run_id, false).await?;
        tx.commit().await?;
        Ok(question)
    }

    pub async fn get_question(&self, principal: &str, run_id: &str) -> Result<ProjectQuestion> {
        crate::store::actor(principal)?;
        name("question Run ID", run_id)?;
        let mut tx = self.pool.begin().await?;
        let question = question_in(&mut tx, run_id, true).await?;
        question_access_in(&mut tx, principal, &question).await?;
        tx.commit().await?;
        Ok(question)
    }

    pub async fn answer_question(
        &self,
        principal: &str,
        input: &AnswerQuestionRequest,
    ) -> Result<Run> {
        crate::store::actor(principal)?;
        name("question Run ID", &input.run_id)?;
        name("operation ID", &input.operation_id)?;
        let text = nonempty_text(&input.text, 65_536)?;
        let digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(&input.run_id, text))?)
        );
        let (mut tx, order) = self.write().await?;
        if let Some(receipt) = sqlx::query("SELECT request_digest,answer_run_id FROM supertag_v2_question_answers WHERE principal=$1 AND operation_id=$2").bind(principal).bind(&input.operation_id).fetch_optional(&mut *tx).await? {
            if receipt.try_get::<String,_>("request_digest")? != digest { return Err(StoreError::Conflict("operation ID was used with a different answer".into())); }
            let run = run_in(&mut tx, &receipt.try_get::<String,_>("answer_run_id")?).await?;
            tx.rollback().await?;
            return Ok(run);
        }
        let question = question_in(&mut tx, &input.run_id, true).await?;
        question_access_in(&mut tx, principal, &question).await?;
        if !run_waits_in(&mut tx, &input.run_id).await? {
            return Err(StoreError::FailedPrecondition(
                "question no longer waits for an answer".into(),
            ));
        }
        let source = run_in(&mut tx, &input.run_id).await?;
        if !question.project_id.is_empty() {
            project_admission_in(
                &mut tx,
                &source.tag_id,
                &source.session_id,
                self.execution_now_ms(),
            )
            .await?;
        }
        // Recheck under the same write lock after admission: a concurrent answer or a new
        // question may have closed it.
        if !run_waits_in(&mut tx, &input.run_id).await? {
            return Err(StoreError::FailedPrecondition(
                "question no longer waits for an answer".into(),
            ));
        }
        let run = if let Some((role, id)) = duty_source_in(&mut tx, &source).await? {
            // Never turn an answer into unrestricted work. Recheck the same
            // holder, current policy and allowance before consuming the question.
            let mut run = crate::store::insert_duty_run(
                &mut tx,
                order,
                &source.tag_id,
                &source.session_id,
                text,
                &role,
                &id,
            )
            .await?;
            crate::duty_limits::record_in(
                &mut tx,
                &role,
                &id,
                &source.tag_id,
                &mut run,
                self.execution_now_ms(),
            )
            .await?;
            run
        } else {
            insert_run(&mut tx, order, &source.tag_id, &source.session_id, text).await?
        };
        if !question.project_id.is_empty() {
            project_link_run_in(&mut tx, &run).await?;
        }
        sqlx::query("UPDATE supertag_v2_project_questions SET answer_run_id=$1 WHERE attempt_id=$2 AND answer_run_id IS NULL").bind(&run.run_id).bind(&question.attempt_id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO supertag_v2_question_answers (principal,operation_id,request_digest,question_attempt_id,answer_run_id) VALUES ($1,$2,$3,$4,$5)")
            .bind(principal).bind(&input.operation_id).bind(digest).bind(&question.attempt_id).bind(&run.run_id).execute(&mut *tx).await?;
        // The answer is the next turn's input; it acts for the person who answered.
        let (_, audience) = crate::session_inputs::requester_of_in(&mut tx, &run.run_id).await?;
        crate::session_inputs::admit_in(
            &mut tx,
            &run,
            crate::session_inputs::NewInput {
                kind: crate::session_inputs::InputKind::Decision,
                source_key: crate::session_inputs::key(&["answer", principal, &input.operation_id]),
                requester: principal,
                audience: &audience,
            },
            self.execution_now_ms(),
        )
        .await?;
        tx.commit().await?;
        Ok(run)
    }

    pub async fn list_inbox_items(
        &self,
        principal: &str,
        input: &ListInboxItemsRequest,
    ) -> Result<ListInboxItemsResponse> {
        // All Control Plane mutations use this lock. Rolling it back leaves this
        // projection read-only while keeping its component reads consistent.
        let (mut tx, order) = self.write().await?;
        let mut page =
            inbox_page_in(&mut tx, order, self.execution_now_ms(), principal, input).await?;
        // Each item says whether and how its notice reached the operator.
        for item in &mut page.items {
            item.notification = Some(
                crate::operator_notifications::item_status_in(&mut tx, principal, item).await?,
            );
        }
        tx.rollback().await?;
        Ok(page)
    }
}

/// One Inbox page, read in the caller's write-locked transaction taken at `order`.
pub(crate) async fn inbox_page_in(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    now: i64,
    principal: &str,
    input: &ListInboxItemsRequest,
) -> Result<ListInboxItemsResponse> {
    crate::store::actor(principal)?;
    if !input.project_id.is_empty() {
        name("Project ID", &input.project_id)?;
    }
    let kind = InboxItemKind::try_from(input.kind).map_err(|_| invalid("unknown Inbox kind"))?;
    let scope = format!("{:x}", Sha256::digest(principal.as_bytes()));
    // A User sees their Projects and the questions of the Tags they sponsor. Execution recovery and MCP
    // logins are Worker Host work, which only operators see and act on.
    let creator = if crate::store::person(principal) {
        principal
    } else {
        ""
    };
    let cursor = if input.cursor.is_empty() {
        Cursor {
            version: 1,
            scope: scope.clone(),
            project_id: input.project_id.clone(),
            kind: kind as i32,
            as_of_ms: now,
            upper_order: order - 1,
            at: i64::MIN,
            key: String::new(),
        }
    } else {
        if input.cursor.len() > 4096 {
            return Err(invalid("invalid Inbox cursor"));
        }
        let cursor: Cursor =
            serde_json::from_str(&input.cursor).map_err(|_| invalid("invalid Inbox cursor"))?;
        if cursor.version != 1
            || cursor.scope != scope
            || cursor.as_of_ms > now
            || cursor.upper_order > order - 1
            || cursor.upper_order < 0
            || InboxItemKind::try_from(cursor.kind).is_err()
            || (!input.project_id.is_empty() && input.project_id != cursor.project_id)
            || (kind != InboxItemKind::Unspecified && input.kind != cursor.kind)
        {
            return Err(invalid("Inbox cursor does not match this request"));
        }
        cursor
    };
    let mut items = vec![];
    let mut truncated = vec![];
    if wants(&cursor, InboxItemKind::Question) {
        let rows = sqlx::query("SELECT q.* FROM supertag_v2_project_questions q JOIN supertag_v2_runs t ON t.run_id=q.run_id AND t.attempt_id=q.attempt_id LEFT JOIN supertag_v2_projects o ON o.project_id=q.project_id WHERE q.published_at_ms IS NOT NULL AND q.published_at_ms<=$1 AND q.published_order<=$2 AND q.answer_run_id IS NULL AND t.state=$3 AND ( (q.project_id IS NOT NULL AND o.status NOT IN ($4,$5) AND t.tag_id=o.owner_tag_id AND t.session_id=o.session_id AND ($6='' OR q.project_id=$6) AND ($8='' OR o.created_by=$8) AND q.closed_at_ms IS NULL) OR (q.recipient_user IS NOT NULL AND $6='' AND (substr(CAST($9 AS TEXT),1,9)='operator:' OR (q.recipient_user<>'' AND $9='user:'||q.recipient_user)) AND q.closed_at_ms IS NULL) ) ORDER BY q.published_at_ms,q.run_id LIMIT $7")
            .bind(cursor.as_of_ms).bind(cursor.upper_order).bind(RunState::Succeeded as i64).bind(ProjectStatus::Completed as i64).bind(ProjectStatus::Cancelled as i64).bind(&cursor.project_id).bind((SCAN + 1) as i64).bind(creator).bind(principal).fetch_all(&mut **tx).await?;
        if rows.len() > SCAN {
            truncated.push(InboxItemKind::Question as i32);
        }
        for row in rows.iter().take(SCAN) {
            let question = question_row(row)?;
            let key = format!("question:{}", question.run_id);
            let preview: String = question.text.chars().take(PREVIEW).collect();
            items.push(InboxItem {
                key: key.clone(),
                occurrence: format!("{key}:{}", question.attempt_id),
                kind: InboxItemKind::Question as i32,
                project_id: question.project_id.clone(),
                run_id: question.run_id,
                attempt_id: Some(question.attempt_id),
                operator_eligible: true,
                actionable_since_ms: question.published_at_ms.unwrap_or(question.asked_at_ms),
                reason: if row.try_get::<Option<String>, _>("recipient_user")?.as_deref() == Some("") {
                    "A Tag reported an exception during a standing responsibility and needs an operator's answer."
                } else if question.project_id.is_empty() {
                    "A Tag you answer for finished a turn and waits for your answer."
                } else {
                    "The Project owner finished a turn and waits for your answer."
                }
                .into(),
                question: Some(InboxQuestion {
                    truncated: preview.len() < question.text.len(),
                    text: preview,
                    asked_at_ms: question.asked_at_ms,
                    recipient_user: row
                        .try_get::<Option<String>, _>("recipient_user")?
                        .unwrap_or_default(),
                }),
                approval: None,
                notification: None,
                uncertain_attempt: None,
                team_halt: None,
                credential_expiry: None,
            });
        }
    }
    if wants(&cursor, InboxItemKind::ProjectBudget) || wants(&cursor, InboxItemKind::ProjectLimit) {
        let rows = sqlx::query("SELECT * FROM supertag_v2_projects WHERE status NOT IN ($1,$2) AND created_at_ms<=$3 AND ($4='' OR project_id=$4) AND ($6='' OR created_by=$6) AND EXISTS (SELECT 1 FROM supertag_v2_attempt_usage usage JOIN supertag_v2_project_runs ot ON ot.run_id=usage.run_id WHERE ot.project_id=supertag_v2_projects.project_id) ORDER BY created_at_ms,project_id LIMIT $5")
            .bind(ProjectStatus::Completed as i64).bind(ProjectStatus::Cancelled as i64).bind(cursor.as_of_ms).bind(&cursor.project_id).bind((SCAN + 1) as i64).bind(creator).fetch_all(&mut **tx).await?;
        if rows.len() > SCAN {
            for kind in [InboxItemKind::ProjectBudget, InboxItemKind::ProjectLimit] {
                if wants(&cursor, kind) {
                    truncated.push(kind as i32);
                }
            }
        }
        for row in rows.iter().take(SCAN) {
            let limits = crate::projects::inbox_limits_row(row)?;
            for event in limits::limit_events(&limits) {
                let kind = if event.kind == limits::NoticeKind::ProjectBudgetExhausted {
                    InboxItemKind::ProjectBudget
                } else {
                    InboxItemKind::ProjectLimit
                };
                if !wants(&cursor, kind) || event.at.as_millis() > cursor.as_of_ms {
                    continue;
                }
                let project: String = row.try_get("project_id")?;
                let key = format!(
                    "{}:{project}:{}",
                    if kind == InboxItemKind::ProjectBudget {
                        "project_budget"
                    } else {
                        "project_limit"
                    },
                    event.key
                );
                let reason = if matches!(
                    event.kind,
                    limits::NoticeKind::ProjectDeadlineApproaching
                        | limits::NoticeKind::DeadlinePassed
                ) {
                    deadline_reason(limits.deadline, cursor.as_of_ms)
                } else {
                    event.message
                };
                items.push(InboxItem {
                    key: key.clone(),
                    occurrence: format!("{key}:{}", event.at.as_millis()),
                    kind: kind as i32,
                    project_id: project,
                    run_id: String::new(),
                    attempt_id: None,
                    operator_eligible: true,
                    actionable_since_ms: event.at.as_millis(),
                    reason,
                    question: None,
                    approval: None,
                    notification: None,
                    uncertain_attempt: None,
                    team_halt: None,
                    credential_expiry: None,
                });
            }
        }
    }
    if wants(&cursor, InboxItemKind::RunAttention) {
        let (uncertain, more) = uncertain_attempts_in(tx, &cursor, principal).await?;
        if more {
            truncated.push(InboxItemKind::RunAttention as i32);
        }
        items.extend(uncertain);
    }
    if creator.is_empty() && wants(&cursor, InboxItemKind::RunAttention) {
        let (interrupted, more) = not_redelivered_in(tx, &cursor, principal).await?;
        if more && !truncated.contains(&(InboxItemKind::RunAttention as i32)) {
            truncated.push(InboxItemKind::RunAttention as i32);
        }
        items.extend(interrupted);
    }
    if wants(&cursor, InboxItemKind::Approval) {
        let pending = crate::approvals::pending_in(
            tx,
            principal,
            &cursor.project_id,
            cursor.as_of_ms,
            cursor.upper_order,
            SCAN + 1,
        )
        .await?;
        if pending.len() > SCAN {
            truncated.push(InboxItemKind::Approval as i32);
        }
        items.extend(pending.into_iter().take(SCAN));
    }
    if creator.is_empty() && wants(&cursor, InboxItemKind::McpLogin) {
        let (logins, more) = mcp_logins_in(tx, &cursor).await?;
        if more {
            truncated.push(InboxItemKind::McpLogin as i32);
        }
        items.extend(logins);
    }
    if wants(&cursor, InboxItemKind::WakeLimit) {
        let (trips, more) = wake_limits_in(tx, &cursor, creator).await?;
        if more {
            truncated.push(InboxItemKind::WakeLimit as i32);
        }
        items.extend(trips);
    }
    // A halted Team is the operator's to resume, so a User sees none, and it has no Project.
    if creator.is_empty() && cursor.project_id.is_empty() && wants(&cursor, InboxItemKind::TeamHalt)
    {
        let (teams, more) =
            crate::teams::halted_teams_in(tx, principal, cursor.as_of_ms, SCAN).await?;
        if more {
            truncated.push(InboxItemKind::TeamHalt as i32);
        }
        items.extend(teams.into_iter().map(team_halt_item));
    }
    // Credentials are operator business and belong to no Project.
    if principal.starts_with("operator:")
        && cursor.project_id.is_empty()
        && wants(&cursor, InboxItemKind::CredentialExpiry)
    {
        let (expiring, more) = credential_expiries_in(tx, principal, cursor.as_of_ms).await?;
        if more {
            truncated.push(InboxItemKind::CredentialExpiry as i32);
        }
        items.extend(expiring);
    }
    items.sort_by(|a, b| (a.actionable_since_ms, &a.key).cmp(&(b.actionable_since_ms, &b.key)));
    items.retain(|item| {
        (item.actionable_since_ms, item.key.as_str()) > (cursor.at, cursor.key.as_str())
    });
    let limit = if input.page_size == 0 {
        50
    } else {
        input.page_size.min(100)
    } as usize;
    let more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = if more {
        let last = items.last().expect("nonempty bounded page");
        serde_json::to_string(&Cursor {
            at: last.actionable_since_ms,
            key: last.key.clone(),
            ..cursor
        })?
    } else {
        String::new()
    };
    Ok(ListInboxItemsResponse {
        as_of_ms: cursor.as_of_ms,
        items,
        next_cursor,
        truncated_kinds: truncated,
    })
}

/// Uncertain Attempts of every Run the caller sees: a conversation turn, a Project's or a
/// Work Session's. Each blocks its Session's later turns until it is resolved, by a person or,
/// when its host confirmed it stopped and it recorded no effect, by SuperTag after a short grace
/// period; the item goes when the Attempt is resolved. A client sees only its own Runs. The item
/// names no prompt or reply text.
async fn uncertain_attempts_in(
    tx: &mut Transaction<'_, Any>,
    cursor: &Cursor,
    principal: &str,
) -> Result<(Vec<InboxItem>, bool)> {
    let rows = sqlx::query(
        "SELECT t.*, COALESCE((SELECT MIN(link.project_id) FROM supertag_v2_project_runs link
                               WHERE link.run_id=t.run_id),'') AS inbox_project_id
         FROM supertag_v2_runs t
         WHERE t.state=$1 AND t.lease_expires_at_ms<=$2
           AND ($3='' OR EXISTS (SELECT 1 FROM supertag_v2_project_runs link
                                 WHERE link.run_id=t.run_id AND link.project_id=$3))
           AND NOT EXISTS (SELECT 1 FROM supertag_v2_project_runs link
                           JOIN supertag_v2_projects o ON o.project_id=link.project_id
                           WHERE link.run_id=t.run_id AND o.status IN ($4,$5))
         ORDER BY t.lease_expires_at_ms,t.run_id LIMIT $6",
    )
    .bind(RunState::Uncertain as i64)
    .bind(cursor.as_of_ms)
    .bind(&cursor.project_id)
    .bind(ProjectStatus::Completed as i64)
    .bind(ProjectStatus::Cancelled as i64)
    .bind((SCAN + 1) as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut items = Vec::new();
    for row in rows.iter().take(SCAN) {
        let run = crate::store::run_row(row)?;
        if !crate::conversations::run_access_in(tx, principal, &run.run_id).await? {
            continue;
        }
        let blocked: i64 = sqlx::query_scalar(
            "SELECT CAST(COUNT(*) AS BIGINT) FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 AND state=$3 AND accepted_order>$4",
        )
        .bind(&run.tag_id)
        .bind(&run.session_id)
        .bind(RunState::Queued as i64)
        .bind(row.try_get::<i64, _>("accepted_order")?)
        .fetch_one(&mut **tx)
        .await?;
        let report =
            crate::execution_report::report_in(tx, row, &run, cursor.as_of_ms, principal).await?;
        let held = crate::store::held_for_person_in(tx, &run).await?;
        let auto_resolve_at = crate::store::auto_resolve_at(row, held.is_some())?;
        let held_reason = match (&auto_resolve_at, held) {
            (Some(_), _) => String::new(),
            (None, Some(effect)) => {
                format!("SuperTag cannot settle it on its own because {effect}.")
            }
            (None, None) => "Its Worker Host has not confirmed that execution stopped.".into(),
        };
        let lease_expired: i64 = row
            .try_get::<Option<i64>, _>("lease_expires_at_ms")?
            .unwrap_or(0);
        let key = format!("run_attention:{}", run.run_id);
        let blocked_text = match blocked {
            0 => String::new(),
            1 => " One later turn of its Session waits for it.".into(),
            count => format!(" {count} later turns of its Session wait for it."),
        };
        let reason = match auto_resolve_at {
            Some(_) => format!(
                "Execution of Run {} of Tag {} is uncertain. Its Worker Host confirmed it stopped and it recorded no effect, so SuperTag records it as failed shortly.{blocked_text}",
                run.run_id, run.tag_id
            ),
            None => format!(
                "Execution of Run {} of Tag {} is uncertain. {held_reason} Check what it did, then retry it or mark it failed.{blocked_text}",
                run.run_id, run.tag_id
            ),
        };
        items.push(InboxItem {
            occurrence: format!("{key}:{}", run.attempt_id.as_deref().unwrap_or("")),
            key,
            kind: InboxItemKind::RunAttention as i32,
            project_id: row.try_get("inbox_project_id")?,
            run_id: run.run_id.clone(),
            attempt_id: run.attempt_id.clone(),
            operator_eligible: true,
            actionable_since_ms: lease_expired,
            reason,
            question: None,
            approval: None,
            notification: None,
            uncertain_attempt: Some(InboxUncertainAttempt {
                tag_id: run.tag_id.clone(),
                session_id: run.session_id.clone(),
                blocked_runs: u32::try_from(blocked).unwrap_or(u32::MAX),
                execution_report: Some(report),
                auto_resolve_at_ms: auto_resolve_at.unwrap_or(0),
                held_reason,
            }),
            team_halt: None,
            credential_expiry: None,
        });
    }
    Ok((items, rows.len() > SCAN))
}

/// Runs whose Worker was lost and that the Control Plane did not run again (see
/// `store::authority::not_redelivered_in`), for a week after it decided, each once. Only the
/// Runs the operator sees are shown.
async fn not_redelivered_in(
    tx: &mut Transaction<'_, Any>,
    cursor: &Cursor,
    principal: &str,
) -> Result<(Vec<InboxItem>, bool)> {
    let rows = sqlx::query(
        "SELECT r.run_id,r.attempt_id,r.resolved_at_ms,r.not_redelivered_reason,t.tag_id,
                COALESCE((SELECT MIN(link.project_id) FROM supertag_v2_project_runs link
                          WHERE link.run_id=r.run_id),'') AS project_id
         FROM supertag_v2_attempt_resolutions r JOIN supertag_v2_runs t ON t.run_id=r.run_id
         WHERE r.not_redelivered_reason IS NOT NULL AND r.resolved_at_ms>$1 AND r.resolved_at_ms<=$2
           AND ($3='' OR EXISTS (SELECT 1 FROM supertag_v2_project_runs link
                                 WHERE link.run_id=r.run_id AND link.project_id=$3))
         ORDER BY r.resolved_at_ms,r.run_id LIMIT $4",
    )
    .bind(cursor.as_of_ms - crate::store::NOT_REDELIVERED_SHOWN_MS)
    .bind(cursor.as_of_ms)
    .bind(&cursor.project_id)
    .bind((SCAN + 1) as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut items = Vec::new();
    for row in rows.iter().take(SCAN) {
        let run_id: String = row.try_get("run_id")?;
        if !crate::conversations::run_access_in(tx, principal, &run_id).await? {
            continue;
        }
        let attempt_id: String = row.try_get("attempt_id")?;
        let tag_id: String = row.try_get("tag_id")?;
        let reason: String = row.try_get("not_redelivered_reason")?;
        let key = format!("run_interrupted:{run_id}");
        items.push(InboxItem {
            occurrence: format!("{key}:{attempt_id}"),
            key,
            kind: InboxItemKind::RunAttention as i32,
            project_id: row.try_get("project_id")?,
            reason: crate::store::not_redelivered_notice(&run_id, &tag_id, &reason),
            run_id,
            attempt_id: Some(attempt_id),
            operator_eligible: true,
            actionable_since_ms: row.try_get("resolved_at_ms")?,
            question: None,
            approval: None,
            notification: None,
            uncertain_attempt: None,
            team_halt: None,
            credential_expiry: None,
        });
    }
    Ok((items, rows.len() > SCAN))
}

/// Queued Project Runs that wait for an OAuth MCP server whose login lapsed: no live
/// Worker Host that may run the Run provides the server, and one of them reports its login
/// lapsed. The item stays until a host provides the server again.
async fn mcp_logins_in(
    tx: &mut Transaction<'_, Any>,
    cursor: &Cursor,
) -> Result<(Vec<InboxItem>, bool)> {
    struct Host {
        id: String,
        all_tags: bool,
        workspaces: Vec<String>,
        provided: Vec<String>,
        lapsed: Vec<String>,
    }
    let mut hosts = Vec::new();
    for row in sqlx::query("SELECT r.host_id,r.workspace_ids,r.execution_profile,h.all_tags FROM supertag_v2_host_readiness r JOIN supertag_v2_hosts h ON h.host_id=r.host_id AND h.generation=r.generation WHERE h.revoked_at_ms IS NULL AND r.presence_expires_at_ms>$1")
        .bind(cursor.as_of_ms).fetch_all(&mut **tx).await?
    {
        let profile = crate::store::read_host_profile(row.try_get("execution_profile")?)?
            .unwrap_or_default();
        hosts.push(Host {
            id: row.try_get("host_id")?,
            all_tags: row.try_get::<i64, _>("all_tags")? != 0,
            workspaces: serde_json::from_str(&row.try_get::<String, _>("workspace_ids")?)?,
            provided: profile.mcp_servers.into_iter().map(|server| server.name).collect(),
            lapsed: profile.mcp_login_servers,
        });
    }
    if !hosts.iter().any(|host| !host.lapsed.is_empty()) {
        return Ok((Vec::new(), false));
    }
    let bindings: Vec<(String, String)> =
        sqlx::query_as("SELECT host_id,tag_id FROM supertag_v2_host_tags")
            .fetch_all(&mut **tx)
            .await?;
    let lapses: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT host_id,server,observed_at_ms FROM supertag_v2_mcp_login_lapses WHERE observed_at_ms<=$1",
    )
    .bind(cursor.as_of_ms)
    .fetch_all(&mut **tx)
    .await?;
    let rows = sqlx::query("SELECT t.*,o.project_id AS inbox_project_id FROM supertag_v2_runs t JOIN supertag_v2_project_runs link ON link.run_id=t.run_id JOIN supertag_v2_projects o ON o.project_id=link.project_id WHERE t.state=$1 AND o.status NOT IN ($2,$3) AND ($4='' OR o.project_id=$4) ORDER BY t.accepted_order LIMIT $5")
        .bind(RunState::Queued as i64).bind(ProjectStatus::Completed as i64).bind(ProjectStatus::Cancelled as i64).bind(&cursor.project_id).bind((SCAN + 1) as i64)
        .fetch_all(&mut **tx).await?;
    let owned: Vec<String> =
        sqlx::query_scalar("SELECT tag_id FROM supertag_v2_tags WHERE owner_user IS NOT NULL")
            .fetch_all(&mut **tx)
            .await?;
    let mut items = Vec::new();
    for row in rows.iter().take(SCAN) {
        let run = crate::store::run_row(row)?;
        let eligible: Vec<&Host> = hosts
            .iter()
            .filter(|host| {
                // A host for every Tag runs shared Tags; a personal Tag runs where it is bound.
                ((host.all_tags && !owned.contains(&run.tag_id))
                    || bindings
                        .iter()
                        .any(|(id, tag)| id == &host.id && tag == &run.tag_id))
                    && run
                        .workspace
                        .as_ref()
                        .is_none_or(|spec| host.workspaces.contains(&spec.workspace_id))
            })
            .collect();
        let workspace = supertag_protocol::mcp::workspace_servers(&run);
        let servers: std::collections::BTreeSet<&str> = supertag_protocol::mcp::grants(&run)
            .filter_map(|(_, grant)| supertag_protocol::mcp::parse_action(&grant.action))
            .map(|(server, _)| server)
            .filter(|server| !workspace.contains(server))
            .collect();
        for server in servers {
            if eligible
                .iter()
                .any(|host| host.provided.iter().any(|name| name == server))
            {
                continue;
            }
            let Some(since) = lapses
                .iter()
                .filter(|(host, name, _)| {
                    name == server
                        && eligible.iter().any(|eligible| {
                            &eligible.id == host
                                && eligible.lapsed.iter().any(|lapsed| lapsed == server)
                        })
                })
                .map(|(_, _, at)| *at)
                .min()
            else {
                continue;
            };
            let key = format!("mcp_login:{}:{server}", run.run_id);
            items.push(InboxItem {
                key: key.clone(),
                occurrence: format!("{key}:{since}"),
                kind: InboxItemKind::McpLogin as i32,
                project_id: row.try_get("inbox_project_id")?,
                run_id: run.run_id.clone(),
                attempt_id: None,
                operator_eligible: true,
                actionable_since_ms: since,
                reason: format!(
                    "The Run needs MCP server {server}, whose login lapsed on its Worker Host. Run {} on that host; the Run waits until then.",
                    mcp_login_command(server)
                ),
                question: None,
                approval: None,
                notification: None, uncertain_attempt: None,
            team_halt: None,
            credential_expiry: None,
            });
        }
    }
    Ok((items, rows.len() > SCAN))
}

/// Wake limits Tags tripped in the last day: one item per limit and window. The messages they
/// held are delivered late, never dropped; the item says how many waited and between which Tags
/// the first went. Its occurrence is the trip, so the operator is notified once per trip, not
/// once per held message.
async fn wake_limits_in(
    tx: &mut Transaction<'_, Any>,
    cursor: &Cursor,
    creator: &str,
) -> Result<(Vec<InboxItem>, bool)> {
    use crate::messages::wakes::{LIMIT_PAIR, LIMIT_PROJECT, LIMIT_TAG};
    const DAY_MS: i64 = 86_400_000;
    let rows = sqlx::query(
        "SELECT trip.* FROM supertag_v2_wake_limit_trips trip
         LEFT JOIN supertag_v2_projects o ON o.project_id=trip.project_id
         WHERE trip.tripped_at_ms>$1 AND trip.tripped_at_ms<=$2
           AND ($3='' OR trip.project_id=$3) AND ($4='' OR o.created_by=$4)
         ORDER BY trip.tripped_at_ms,trip.scope,trip.scope_id LIMIT $5",
    )
    .bind(cursor.as_of_ms - DAY_MS)
    .bind(cursor.as_of_ms)
    .bind(&cursor.project_id)
    .bind(creator)
    .bind((SCAN + 1) as i64)
    .fetch_all(&mut **tx)
    .await?;
    let mut items = Vec::new();
    for row in rows.iter().take(SCAN) {
        let scope: i64 = row.try_get("scope")?;
        let scope_id: String = row.try_get("scope_id")?;
        let window: i64 = row.try_get("window_start_ms")?;
        let limit: i64 = row.try_get("wake_limit")?;
        let held: i64 = row.try_get("held")?;
        let since: i64 = row.try_get("tripped_at_ms")?;
        let sender: String = row.try_get("sender_tag_id")?;
        let recipient: String = row.try_get("recipient_tag_id")?;
        let waited = format!(
            "{}, the first from Tag {sender} to Tag {recipient}",
            if held == 1 {
                "1 message waited".to_owned()
            } else {
                format!("{held} messages waited")
            }
        );
        let reason = match scope {
            LIMIT_PAIR => {
                let mut parts = scope_id.split('\n');
                let (origin, a, b) = (
                    parts.next().unwrap_or_default(),
                    parts.next().unwrap_or_default(),
                    parts.next().unwrap_or_default(),
                );
                format!(
                    "{a} and {b} hit the mutual wake limit ({limit}) for Run {origin}; {waited}."
                )
            }
            LIMIT_TAG => format!(
                "Tag {scope_id} hit the hourly wake limit ({limit}) for wakes by other Tags; {waited}."
            ),
            LIMIT_PROJECT => format!(
                "Project {scope_id} hit the hourly wake limit ({limit}) for its Tags; {waited}."
            ),
            _ => continue,
        };
        let key = format!(
            "wake_limit:{scope}:{}:{window}",
            scope_id.replace('\n', ":")
        );
        items.push(InboxItem {
            key: key.clone(),
            occurrence: format!("{key}:{since}"),
            kind: InboxItemKind::WakeLimit as i32,
            project_id: row
                .try_get::<Option<String>, _>("project_id")?
                .unwrap_or_default(),
            run_id: String::new(),
            attempt_id: None,
            operator_eligible: true,
            actionable_since_ms: since,
            reason: format!(
                "{reason} They are delivered late, never dropped. Raise the Team's spec.wakeLimits if this is expected."
            ),
            question: None,
            approval: None,
            notification: None, uncertain_attempt: None,
            team_halt: None,
            credential_expiry: None,
        });
    }
    Ok((items, rows.len() > SCAN))
}

/// A halted Team: its Tags start no Attempt until an operator resumes it.
fn team_halt_item(team: Team) -> InboxItem {
    let halted_at_ms = team.halted_at_ms.unwrap_or_default();
    let key = format!("team_halt:{}", team.team_id);
    InboxItem {
        occurrence: format!("{key}:{halted_at_ms}"),
        key,
        kind: InboxItemKind::TeamHalt as i32,
        project_id: String::new(),
        run_id: String::new(),
        attempt_id: None,
        operator_eligible: true,
        actionable_since_ms: halted_at_ms,
        reason: format!(
            "Team {} is halted: its Tags and the Tags of every Team under it start no Attempt. Resume it with `supertag team resume {}`.",
            team.name, team.team_id
        ),
        question: None,
        approval: None,
        notification: None,
        uncertain_attempt: None,
        team_halt: Some(InboxTeamHalt {
            team_id: team.team_id,
            name: team.name,
            halted_at_ms,
        }),
        credential_expiry: None,
    }
}

/// How long before a credential expires the Inbox warns about it.
pub const CREDENTIAL_EXPIRY_WARNING_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Reusable Auth Keys and Operator Tokens that expire within [`CREDENTIAL_EXPIRY_WARNING_MS`]
/// and are not revoked. A single-use key is a one-time bootstrap secret and a User's invite key
/// lasts a week by design, so their expiry needs no warning. Every operator sees the Auth Keys; only the admin operator, who manages Operator
/// Tokens, sees them.
async fn credential_expiries_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    now: i64,
) -> Result<(Vec<InboxItem>, bool)> {
    let until = now.saturating_add(CREDENTIAL_EXPIRY_WARNING_MS);
    let keys = sqlx::query("SELECT name, expires_at_ms FROM supertag_v2_auth_keys WHERE reusable=1 AND user_name IS NULL AND revoked_at_ms IS NULL AND expires_at_ms>$1 AND expires_at_ms<=$2 ORDER BY expires_at_ms, name LIMIT $3")
        .bind(now).bind(until).bind((SCAN + 1) as i64).fetch_all(&mut **tx).await?;
    let tokens = if crate::operator_access::is_admin(principal) {
        sqlx::query("SELECT name, expires_at_ms FROM supertag_v2_operator_tokens WHERE revoked_at_ms IS NULL AND expires_at_ms>$1 AND expires_at_ms<=$2 ORDER BY expires_at_ms, name LIMIT $3")
            .bind(now).bind(until).bind((SCAN + 1) as i64).fetch_all(&mut **tx).await?
    } else {
        Vec::new()
    };
    let more = keys.len() > SCAN || tokens.len() > SCAN;
    let mut items = Vec::new();
    for (credential, rows) in [("auth_key", &keys), ("operator_token", &tokens)] {
        for row in rows.iter().take(SCAN) {
            let name: String = row.try_get("name")?;
            let expires_at_ms: i64 = row.try_get("expires_at_ms")?;
            items.push(credential_expiry_item(credential, name, expires_at_ms, now));
        }
    }
    Ok((items, more))
}

fn credential_expiry_item(
    credential: &str,
    name: String,
    expires_at_ms: i64,
    now: i64,
) -> InboxItem {
    let key = format!("credential_expiry:{credential}:{name}");
    let hours = (expires_at_ms - now).max(0) / 3_600_000;
    let left = if hours >= 48 {
        format!("{} days", hours / 24)
    } else {
        format!("{hours} hours")
    };
    let reason = if credential == "auth_key" {
        format!(
            "Auth Key {name} expires in {left}. Create a replacement with `supertag auth-key create` before then."
        )
    } else {
        format!(
            "Operator Token {name} expires in {left}. Rotate it with `supertag operator-token rotate {name}` before then."
        )
    };
    InboxItem {
        occurrence: format!("{key}:{expires_at_ms}"),
        key,
        kind: InboxItemKind::CredentialExpiry as i32,
        project_id: String::new(),
        run_id: String::new(),
        attempt_id: None,
        operator_eligible: true,
        actionable_since_ms: expires_at_ms - CREDENTIAL_EXPIRY_WARNING_MS,
        reason,
        question: None,
        approval: None,
        notification: None,
        uncertain_attempt: None,
        team_halt: None,
        credential_expiry: Some(InboxCredentialExpiry {
            credential: credential.into(),
            name,
            expires_at_ms,
        }),
    }
}

fn mcp_login_command(server: &str) -> String {
    format!("supertag mcp login {server}")
}

/// Only the event's root Session can reach an operator. The durable
/// assignment is required even if a caller knows the Session naming scheme.
async fn duty_source_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
) -> Result<Option<(String, String)>> {
    if !run.session_id.starts_with("trigger/duty/") {
        return Ok(None);
    }
    crate::duty_limits::by_run_in(tx, &run.run_id).await
}

/// The User a Tag's own question goes to: its Sponsor (a personal Tag's owner, else the Sponsor
/// an operator named), when the turn runs in the Tag's inbox Session or in a conversation with
/// someone else. `None` for a Tag with no Sponsor and for every other Session.
async fn sponsor_question_recipient_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
) -> Result<Option<String>> {
    if crate::work_sessions::reserved_session(&run.session_id)
        || crate::memories::review_session(&run.session_id)
        || crate::work_sessions::run_scope_in(tx, &run.run_id)
            .await?
            .is_some()
        || crate::mailbox::project_asks::project_session_in(tx, &run.tag_id, &run.session_id)
            .await?
            .is_some()
        || !(run.session_id == format!("inbox:{}", run.tag_id)
            || crate::conversations::private_session(&run.session_id))
    {
        return Ok(None);
    }
    let Some(sponsor) = crate::tags::effective_sponsor_in(tx, &run.tag_id).await? else {
        return Ok(None);
    };
    if crate::conversations::private_session(&run.session_id) {
        match crate::tag_sessions::audience_in(tx, &run.tag_id, &run.session_id).await? {
            crate::tag_sessions::Audience::Private(Some(requester))
                if requester != format!("user:{sponsor}") => {}
            _ => return Ok(None),
        }
    }
    Ok(Some(sponsor))
}

async fn question_access_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    question: &ProjectQuestion,
) -> Result<()> {
    if !question.project_id.is_empty() {
        return ensure_project_access_in(tx, principal, &question.project_id)
            .await
            .map_err(|_| StoreError::NotFound("question was not found".into()));
    }
    let owner: Option<String> = sqlx::query_scalar(
        "SELECT recipient_user FROM supertag_v2_project_questions WHERE attempt_id=$1",
    )
    .bind(&question.attempt_id)
    .fetch_one(&mut **tx)
    .await?;
    if owner.is_some_and(|owner| {
        (!owner.is_empty() && principal == format!("user:{owner}"))
            || principal.starts_with("operator:")
    }) {
        Ok(())
    } else {
        Err(StoreError::NotFound("question was not found".into()))
    }
}

fn wants(cursor: &Cursor, kind: InboxItemKind) -> bool {
    cursor.kind == 0 || cursor.kind == kind as i32
}
fn deadline_reason(deadline: Option<limits::Timestamp>, now: i64) -> String {
    match deadline {
        Some(deadline) if deadline.as_millis() > now => format!(
            "The Project deadline is {deadline}; {} seconds remain.",
            (deadline.as_millis() - now) / 1_000
        ),
        Some(deadline) => format!(
            "The Project deadline {deadline} has passed. New work is refused until an operator changes the limit."
        ),
        None => "The Project reached a deadline limit.".into(),
    }
}
fn question_row(row: &AnyRow) -> Result<ProjectQuestion> {
    Ok(ProjectQuestion {
        run_id: row.try_get("run_id")?,
        attempt_id: row.try_get("attempt_id")?,
        project_id: row
            .try_get::<Option<String>, _>("project_id")?
            .unwrap_or_default(),
        text: row.try_get("text")?,
        asked_at_ms: row.try_get("asked_at_ms")?,
        published_at_ms: row.try_get("published_at_ms")?,
        answer_run_id: row.try_get("answer_run_id")?,
    })
}
async fn question_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    published: bool,
) -> Result<ProjectQuestion> {
    let row = sqlx::query("SELECT q.* FROM supertag_v2_project_questions q JOIN supertag_v2_runs t ON t.run_id=q.run_id AND t.attempt_id=q.attempt_id WHERE q.run_id=$1 AND ($2=0 OR q.published_at_ms IS NOT NULL)").bind(run_id).bind(i64::from(published)).fetch_optional(&mut **tx).await?.ok_or_else(|| StoreError::NotFound("published question was not found".into()))?;
    question_row(&row)
}
pub(crate) async fn run_waits_in(tx: &mut Transaction<'_, Any>, run_id: &str) -> Result<bool> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_questions q JOIN supertag_v2_runs t ON t.run_id=q.run_id AND t.attempt_id=q.attempt_id LEFT JOIN supertag_v2_projects o ON o.project_id=q.project_id WHERE q.run_id=$1 AND q.published_at_ms IS NOT NULL AND q.answer_run_id IS NULL AND t.state=$2 AND ((q.project_id IS NOT NULL AND o.status NOT IN ($3,$4) AND t.tag_id=o.owner_tag_id AND t.session_id=o.session_id AND q.closed_at_ms IS NULL) OR (q.recipient_user IS NOT NULL AND q.closed_at_ms IS NULL))")
        .bind(run_id).bind(RunState::Succeeded as i64).bind(ProjectStatus::Completed as i64).bind(ProjectStatus::Cancelled as i64).fetch_one(&mut **tx).await?;
    Ok(count != 0)
}
pub(crate) async fn finish_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    signal: i32,
    now: i64,
) -> Result<()> {
    let Some(attempt) = &run.attempt_id else {
        return Ok(());
    };
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT attempt_id FROM supertag_v2_project_questions WHERE run_id=$1 AND attempt_id=$2",
    )
    .bind(&run.run_id)
    .bind(attempt)
    .fetch_optional(&mut **tx)
    .await?;
    if exists.is_none() {
        return Ok(());
    }
    if signal != ProjectSignal::Progress as i32 {
        return Err(invalid(
            "a question cannot be combined with a Project completion or status signal",
        ));
    }
    if run.state() != RunState::Succeeded {
        return Ok(());
    }
    sqlx::query("UPDATE supertag_v2_project_questions SET published_at_ms=$1,published_order=(SELECT revision FROM supertag_v2_write_order WHERE singleton=1) WHERE attempt_id=$2 AND published_at_ms IS NULL")
        .bind(now).bind(attempt).execute(&mut **tx).await?;
    // A Session's new question replaces the one it asked before.
    sqlx::query("UPDATE supertag_v2_project_questions SET closed_at_ms=$1 WHERE attempt_id<>$2 AND answer_run_id IS NULL AND closed_at_ms IS NULL AND run_id IN (SELECT t.run_id FROM supertag_v2_runs t WHERE t.tag_id=$3 AND t.session_id=$4)")
        .bind(now).bind(attempt).bind(&run.tag_id).bind(&run.session_id).execute(&mut **tx).await?;
    Ok(())
}

/// The question the Session waits on, if any: a Project owner's, or a Tag's to its Sponsor.
/// It stays open until it is answered or replaced by the Session's next question; a
/// Project's also closes on a reported status or when the Project closes. No other turn
/// retires it.
pub(crate) async fn open_question_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    session_id: &str,
) -> Result<Option<ProjectQuestion>> {
    Ok(open_questions_in(tx, tag_id, &[session_id])
        .await?
        .remove(session_id))
}

/// [`open_question_in`] for several of a Tag's Sessions at once, by Session.
pub(crate) async fn open_questions_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    session_ids: &[&str],
) -> Result<std::collections::HashMap<String, ProjectQuestion>> {
    let mut questions = std::collections::HashMap::new();
    for chunk in session_ids.chunks(crate::store::ID_BATCH) {
        let sql = format!(
            "SELECT q.*,t.session_id AS question_session_id FROM supertag_v2_project_questions q JOIN supertag_v2_runs t ON t.run_id=q.run_id AND t.attempt_id=q.attempt_id LEFT JOIN supertag_v2_projects o ON o.project_id=q.project_id WHERE t.tag_id=$1 AND t.session_id IN ({}) AND q.published_at_ms IS NOT NULL AND q.answer_run_id IS NULL AND q.closed_at_ms IS NULL AND t.state=$2 AND (q.project_id IS NULL OR (o.status NOT IN ($3,$4) AND o.owner_tag_id=t.tag_id AND o.session_id=t.session_id)) ORDER BY q.published_order DESC",
            crate::store::placeholders(5, chunk.len())
        );
        let mut query = sqlx::query(&sql)
            .bind(tag_id)
            .bind(RunState::Succeeded as i64)
            .bind(ProjectStatus::Completed as i64)
            .bind(ProjectStatus::Cancelled as i64);
        for session in chunk {
            query = query.bind(*session);
        }
        for row in query.fetch_all(&mut **tx).await? {
            let session: String = row.try_get("question_session_id")?;
            if let std::collections::hash_map::Entry::Vacant(entry) = questions.entry(session) {
                entry.insert(question_row(&row)?);
            }
        }
    }
    Ok(questions)
}

/// A reported Project status supersedes the owner's open question.
pub(crate) async fn close_questions_in(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
    now: i64,
) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_project_questions SET closed_at_ms=$1 WHERE project_id=$2 AND answer_run_id IS NULL AND closed_at_ms IS NULL")
        .bind(now).bind(project_id).execute(&mut **tx).await?;
    Ok(())
}

/// What every later turn of the Session is told about the question it still waits on.
fn open_question_note(question: &ProjectQuestion) -> String {
    const SHOWN: usize = 2_000;
    let mut text: String = question.text.chars().take(SHOWN).collect();
    if question.text.chars().count() > SHOWN {
        text.push_str(" [truncated]");
    }
    let since = question.published_at_ms.unwrap_or(question.asked_at_ms);
    let since = limits::Timestamp::from_millis(since)
        .map_or_else(|| since.to_string(), |at| at.to_string());
    format!(
        "Your question still waits for an answer (asked {since}): {text}\nIt stays open until it is answered, whatever else this Session hears. Asking again replaces it; in a Project, report_project closes it."
    )
}

impl ControlPlane {
    pub fn inbox_service(&self) -> inbox_server::InboxServer<Self> {
        inbox_server::InboxServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}
#[tonic::async_trait]
impl inbox_server::Inbox for ControlPlane {
    async fn list_items(
        &self,
        request: Request<ListInboxItemsRequest>,
    ) -> std::result::Result<Response<ListInboxItemsResponse>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .list_inbox_items(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn get_question(
        &self,
        request: Request<GetQuestionRequest>,
    ) -> std::result::Result<Response<ProjectQuestion>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .get_question(&principal, &request.get_ref().run_id)
                .await?,
        ))
    }
    async fn answer_question(
        &self,
        request: Request<AnswerQuestionRequest>,
    ) -> std::result::Result<Response<Run>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .answer_question(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn get_approval(
        &self,
        request: Request<GetApprovalRequest>,
    ) -> std::result::Result<Response<Approval>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .get_approval(&principal, &request.get_ref().approval_id)
                .await?,
        ))
    }
    async fn list_approvals(
        &self,
        request: Request<ListApprovalsRequest>,
    ) -> std::result::Result<Response<ListApprovalsResponse>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .list_approvals(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn decide_approval(
        &self,
        request: Request<DecideApprovalRequest>,
    ) -> std::result::Result<Response<Approval>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .decide_approval(&principal, request.get_ref())
                .await?,
        ))
    }
}
