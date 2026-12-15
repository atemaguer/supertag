mod follow;
mod texts;
mod work_sessions;

pub(crate) use follow::Live;

pub(crate) use work_sessions::{work_session_child_in, work_session_in};

use prost::Message;
use sha2::{Digest, Sha256};
use sqlx::{Acquire, Any, Row, Transaction};
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::{
    ControlPlane, Store, StoreError,
    inputs::inputs_for_followers_in,
    messages::{self, Member, OperationScope},
    projects::{project_admission_in, project_link_run_in},
    store::{
        ID_BATCH, Result, insert_run_with_requirements, invalid, name, next_order,
        output_policy_digest, placeholders, runs_in, text,
    },
    surface_projects::{Command, handoff},
};

const SESSION_PREFIX: &str = "conversation/";
const PAGE_BYTES: usize = MAX_MESSAGE_BYTES - 1024;
/// The most a message's events take of a history page. A prompt and a result are each at most
/// 256 KiB, so a message with its events still fits a page.
const MESSAGE_EVENT_BYTES: usize = 128 * 1024;

pub(crate) fn private_session(session_id: &str) -> bool {
    session_id.starts_with(SESSION_PREFIX)
}

/// Creates the Project a `/project` message asks for, owned by the conversation's Tag and homed in
/// the message's Run, and returns the Control Plane's answer to the message. A request the
/// Control Plane refuses is answered with the reason, and nothing is created.
async fn answer_project_command(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    run: &Run,
    command: Command,
    now_ms: i64,
) -> Result<String> {
    let (outcome, source) =
        match handoff::prepare_in(tx, handoff::Home::Direct(principal, run), command, now_ms)
            .await?
        {
            handoff::Answer::Reply(text) => return Ok(text),
            handoff::Answer::Start { outcome, source } => (outcome, source),
        };
    let request = CreateProjectRequest {
        project_id: crate::surface_projects::new_project_id(&outcome),
        owner_tag_id: run.tag_id.clone(),
        outcome,
        ..Default::default()
    };
    let mut savepoint = tx.begin().await?;
    let order = next_order(&mut savepoint).await?;
    let created = Box::pin(crate::projects::create_project_in(
        &mut savepoint,
        order,
        now_ms,
        principal,
        &request,
        Some(&run.run_id),
    ))
    .await;
    match created {
        Ok(project) => {
            let id = &project.project_id;
            let mut link = String::new();
            if let Some((source_id, token)) = source {
                if !handoff::link_in(&mut savepoint, &source_id, &token, id).await? {
                    savepoint.rollback().await?;
                    return Ok(handoff::POLICY_CHANGED.into());
                }
                link = format!("\nContinued from Run {source_id} in this conversation.");
            }
            savepoint.commit().await?;
            Ok(format!(
                "Created Project {id}: {}\n{} owns it, and its first turn has started. This conversation is its home. Follow it with supertag describe project {id}.{link}",
                crate::surface_projects::outcome_headline(&project.outcome),
                project.owner_tag_id,
            ))
        }
        Err(
            error @ (StoreError::FailedPrecondition(_)
            | StoreError::InvalidArgument(_)
            | StoreError::PermissionDenied
            | StoreError::Conflict(_)),
        ) => {
            savepoint.rollback().await?;
            Ok(format!(
                "The Project was not created: {}.",
                error.to_string().trim_end_matches('.')
            ))
        }
        Err(error) => Err(error),
    }
}

impl Store {
    /// A client lists only the Tags its Auth Key lets it talk to.
    pub async fn list_tags(
        &self,
        principal: &str,
        input: &ListTagsRequest,
    ) -> Result<ListTagsResponse> {
        if !input.cursor.is_empty() {
            name("Tag cursor", &input.cursor)?;
        }
        let allowed = self.client_tags(principal).await?;
        let limit = page_size(input.limit);
        let rows = sqlx::query(&format!(
            "SELECT {} WHERE t.tag_id > $1 AND ($2=1 OR t.retired_at_ms IS NULL)
             ORDER BY t.tag_id LIMIT $3",
            crate::tags::READ
        ))
        .bind(&input.cursor)
        .bind(i64::from(input.include_retired))
        // A client's Tags are filtered below, so its page reads past the ones it may not see.
        .bind(if allowed.is_some() {
            i64::MAX
        } else {
            limit + 1
        })
        .fetch_all(&self.pool)
        .await?;
        let mut page = Page::new(limit);
        for row in rows {
            let tag = crate::tags::tag_from_row(&row)?;
            let cursor = tag.tag_id.clone();
            if allowed
                .as_ref()
                .is_some_and(|allowed| !allowed.contains(&tag.tag_id))
            {
                continue;
            }
            if !page.push(tag, cursor)? {
                break;
            }
        }
        let (tags, next_cursor) = page.finish();
        Ok(ListTagsResponse { tags, next_cursor })
    }

    pub async fn send_message(
        &self,
        principal: &str,
        input: &SendMessageRequest,
    ) -> Result<ConversationMessage> {
        let _wake = self.hint_after_commit();
        let execution_limits = crate::budget_pool::normalize(input.execution_limits.as_ref())?;
        let output_policy =
            supertag_protocol::output_policy::normalize(input.output_policy.as_ref())
                .map_err(|error| invalid(error.message()))?;
        operator(principal)?;
        name("Tag ID", &input.tag_id)?;
        self.ensure_client_tag(principal, &input.tag_id).await?;
        name("operation ID", &input.operation_id)?;
        text("message", &input.text, crate::store::MAX_RUN_PROMPT_BYTES)?;
        if input.text.trim().is_empty() {
            return Err(invalid("message text is required"));
        }
        let mut digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(&input.tag_id, &input.text))?)
        );
        if let Some(limits) = &execution_limits {
            digest = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(
                    &digest,
                    prost::Message::encode_to_vec(limits)
                ))?)
            );
        }
        let digest = output_policy_digest(digest, output_policy.as_ref())?;
        let (mut tx, order) = self.write().await?;
        let prior = messages::operation_in(
            &mut tx,
            OperationScope::Conversation,
            principal,
            &input.operation_id,
        )
        .await?;
        if let Some((prior_digest, message_id)) = prior {
            if prior_digest != digest {
                return Err(StoreError::Conflict(
                    "operation ID was used with a different message".into(),
                ));
            }
            let prior = messages::message_by_id_in(&mut tx, &message_id)
                .await?
                .ok_or_else(|| StoreError::NotFound("Message was not found".into()))?;
            let entry = HistoryEntry {
                run_id: prior
                    .run_id
                    .ok_or_else(|| StoreError::NotFound("Run was not found".into()))?,
                report_id: None,
                order: prior.seq,
            };
            let message = message_in(&mut tx, entry).await?;
            tx.rollback().await?;
            return Ok(message);
        }

        let now = self.execution_now_ms();
        let previous = session_in(&mut tx, principal, &input.tag_id).await?;
        let session = previous
            .clone()
            .unwrap_or_else(|| format!("{SESSION_PREFIX}{}", Uuid::new_v4()));
        project_admission_in(&mut tx, &input.tag_id, &session, now).await?;
        let run = insert_run_with_requirements(
            &mut tx,
            order,
            &input.tag_id,
            &session,
            &input.text,
            (execution_limits.as_ref(), output_policy.as_ref()),
        )
        .await?;
        project_link_run_in(&mut tx, &run).await?;
        if previous.is_none() {
            open_session_in(&mut tx, principal, &input.tag_id, &session, order, now).await?;
        }

        // Posts held for this person go out first, so the Tag's answer follows what they saw.
        crate::attention::release_in(
            &mut tx,
            &input.tag_id,
            &format!("conversation:{principal}"),
            now,
        )
        .await?;
        // As recorded, so a replay of this send returns the same message.
        let sent_at: Option<i64> =
            sqlx::query_scalar("SELECT accepted_at_ms FROM supertag_v2_runs WHERE run_id=$1")
                .bind(&run.run_id)
                .fetch_one(&mut *tx)
                .await?;
        let sent_at = sent_at.unwrap_or_default();
        let seq = append_turn_in(
            &mut tx,
            &run,
            TurnSender::Person,
            Some((&input.operation_id, &digest)),
            now,
        )
        .await?
        .ok_or_else(|| StoreError::NotFound("Conversation was not found".into()))?;
        // The message is the next input of the person's Session: it acts for them, and they see
        // the reply.
        let own = crate::session_inputs::NewInput {
            kind: crate::session_inputs::InputKind::Person,
            source_key: crate::session_inputs::key(&[
                "conversation",
                principal,
                &input.operation_id,
            ]),
            requester: principal,
            audience: principal,
        };
        // `/project <outcome>` creates the Project here: the Tag owns it, this conversation is its
        // home, and the Control Plane answers the message itself.
        if let Some(command) =
            crate::surface_projects::parse(&input.text).filter(Command::starts_project)
        {
            crate::session_inputs::admit_bound_in(&mut tx, &run, own, now).await?;
            let answer = answer_project_command(&mut tx, principal, &run, command, now).await?;
            crate::surface_projects::settle_in(&mut tx, &run.run_id, &answer, now).await?;
            let entry = HistoryEntry {
                run_id: run.run_id,
                report_id: None,
                order: seq,
            };
            let message = message_in(&mut tx, entry).await?;
            tx.commit().await?;
            return Ok(message);
        }
        let own = crate::session_inputs::admit_in(&mut tx, &run, own, now).await?;
        let live_input = crate::inputs::fold_in(&mut tx, &run, &own, now).await?;
        tx.commit().await?;
        Ok(sent(run, live_input, seq, sent_at))
    }

    /// The caller's conversations, the latest active first, in a fixed number of queries. Each
    /// count reads only what it needs: unread turns are the range after the caller's read mark, the
    /// latest turn is found from the newest, and work is the conversation's unfinished Runs.
    pub async fn list_conversations(
        &self,
        principal: &str,
        _input: &ListConversationsRequest,
    ) -> Result<ListConversationsResponse> {
        operator(principal)?;
        let allowed = self.client_tags(principal).await?;
        let mut tx = self.pool.begin().await?;
        // A Schedule's turn counts once it finished, or once a person's message joined it: it may
        // stay quiet, so until then it is neither the latest message nor work the conversation
        // shows.
        let rows = sqlx::query(&format!(
            "SELECT mb.conversation_id,mb.read_seq,tag.member_id AS tag_id,
                    (SELECT m.seq FROM supertag_v2_messages m
                     JOIN supertag_v2_runs t ON t.run_id=m.run_id AND t.quiet=0
                     WHERE m.conversation_id=mb.conversation_id AND m.run_id IS NOT NULL
                       AND {not_held} AND {shown}
                     ORDER BY m.seq DESC LIMIT 1) AS latest_seq,
                    (SELECT COUNT(*) FROM supertag_v2_messages m
                     JOIN supertag_v2_runs t ON t.run_id=m.run_id AND t.quiet=0
                     WHERE m.conversation_id=mb.conversation_id AND m.seq>mb.read_seq
                       AND m.run_id IS NOT NULL AND {not_held}
                       AND (t.state IN ({FINISHED}) OR (t.state=2 AND t.result IS NOT NULL))) AS unread,
                    (SELECT COUNT(*) FROM supertag_v2_conversation_sessions s
                     JOIN supertag_v2_runs t ON t.tag_id=s.tag_id AND t.session_id=s.session_id
                         AND t.state IN ({UNFINISHED}) AND t.quiet=0
                     JOIN supertag_v2_messages m ON m.run_id=t.run_id
                         AND m.conversation_id=s.conversation_id
                     WHERE s.conversation_id=mb.conversation_id
                       AND NOT (t.state=2 AND t.result IS NOT NULL) AND {shown}) AS working
             FROM supertag_v2_conversation_members mb
             JOIN supertag_v2_conversations c ON c.conversation_id=mb.conversation_id AND c.kind=1
             JOIN supertag_v2_conversation_members tag ON tag.conversation_id=mb.conversation_id
                 AND tag.member_kind=1
             WHERE mb.member_kind=2 AND mb.member_id=$1",
            not_held = crate::attention::NOT_HELD,
            shown = SCHEDULE_SHOWN,
        ))
        .bind(principal)
        .fetch_all(&mut *tx)
        .await?;
        let mut conversations: std::collections::HashMap<String, Conversation> = Default::default();
        let mut latest_seqs = Vec::with_capacity(rows.len());
        for row in rows {
            let tag_id: String = row.try_get("tag_id")?;
            if allowed
                .as_ref()
                .is_some_and(|allowed| !allowed.contains(&tag_id))
            {
                continue;
            }
            let conversation_id: String = row.try_get("conversation_id")?;
            let latest: Option<i64> = row.try_get("latest_seq")?;
            if let Some(latest) = latest {
                latest_seqs.push((conversation_id.clone(), latest));
            }
            conversations.insert(
                conversation_id.clone(),
                Conversation {
                    tag_id,
                    conversation_id,
                    latest_order: latest.unwrap_or_default() as u64,
                    read_order: row.try_get::<i64, _>("read_seq")? as u64,
                    working: row.try_get::<i64, _>("working")? > 0,
                    unread_count: row.try_get::<i64, _>("unread")?.try_into().unwrap_or(0),
                    ..Default::default()
                },
            );
        }
        let latest = history_at_seqs_in(&mut tx, &latest_seqs).await?;
        let ids: Vec<&str> = latest
            .iter()
            .map(|(_, entry)| entry.run_id.as_str())
            .collect();
        let runs = runs_in(&mut tx, &ids).await?;
        let fired = crate::schedules::fired_by_in(&mut tx, &ids).await?;
        let asking = open_questions_in(&mut tx, &ids).await?;
        for (conversation_id, entry) in &latest {
            let Some(row) = runs.get(&entry.run_id) else {
                continue;
            };
            let Some(conversation) = conversations.get_mut(conversation_id) else {
                continue;
            };
            conversation.session_id = row.run.session_id.clone();
            let reply = row
                .run
                .result
                .as_deref()
                // A running turn has a result only once its reply showed at harness done.
                .filter(|result| {
                    !result.is_empty()
                        && (finished(row.run.state()) || row.run.state() == RunState::Running)
                });
            let (preview, from_tag) = match reply {
                Some(reply) => (reply, true),
                None if entry.report_id.is_some() || fired.contains_key(&entry.run_id) => {
                    ("", true)
                }
                None => (row.run.prompt.as_str(), false),
            };
            conversation.preview = preview.chars().take(PREVIEW_CHARS).collect();
            conversation.preview_from_tag = from_tag;
            conversation.latest_work_session_report_id = entry.report_id.clone();
            conversation.asking = asking.contains(&entry.run_id);
            conversation.last_activity_at_ms = row
                .completed_at_ms
                .or(row.accepted_at_ms)
                .unwrap_or_default();
        }
        tx.commit().await?;
        // Each conversation numbers its own messages, so they are ranked by when they were last
        // active.
        let mut conversations: Vec<_> = conversations.into_values().collect();
        conversations.sort_by(|a, b| {
            b.last_activity_at_ms
                .cmp(&a.last_activity_at_ms)
                .then_with(|| a.tag_id.cmp(&b.tag_id))
        });
        Ok(ListConversationsResponse { conversations })
    }

    pub async fn list_messages(
        &self,
        principal: &str,
        input: &ListMessagesRequest,
    ) -> Result<ListMessagesResponse> {
        operator(principal)?;
        name("Tag ID", &input.tag_id)?;
        self.ensure_client_tag(principal, &input.tag_id).await?;
        if input.refresh_run_ids.len() > 128 {
            return Err(invalid("at most 128 Runs can be refreshed"));
        }
        for id in &input.refresh_run_ids {
            name("Run ID", id)?;
        }
        let limit = page_size(input.limit);
        let cursor = order_cursor(&input.cursor)?;
        let after = i64::try_from(input.after).map_err(|_| invalid("invalid message order"))?;
        let mut tx = self.pool.begin().await?;
        let Some(conversation_id) = conversation_id_in(&mut tx, principal, &input.tag_id).await?
        else {
            tx.commit().await?;
            return Ok(ListMessagesResponse::default());
        };
        if after > 0
            && input.conversation_id == conversation_id
            && let Some(messages) =
                changes_in(&mut tx, &conversation_id, after, limit, input).await?
        {
            tx.commit().await?;
            return Ok(ListMessagesResponse {
                messages,
                next_cursor: String::new(),
                conversation_id,
                incremental: true,
            });
        }
        let rows = sqlx::query(&format!(
            "{HISTORY} AND m.seq<$2 ORDER BY m.seq DESC LIMIT $3"
        ))
        .bind(&conversation_id)
        .bind(cursor)
        .bind(limit + 1)
        .fetch_all(&mut *tx)
        .await?;
        let entries = rows.iter().map(history_entry).collect::<Result<Vec<_>>>()?;
        let messages = messages_in(&mut tx, entries).await?;
        tx.commit().await?;
        let mut page = Page::new(limit);
        for message in messages {
            let order = message.order.to_string();
            if !page.push(message, order)? {
                break;
            }
        }
        let (messages, next_cursor) = page.finish();
        Ok(ListMessagesResponse {
            messages,
            next_cursor,
            conversation_id,
            incremental: false,
        })
    }

    pub async fn get_message(
        &self,
        principal: &str,
        tag_id: &str,
        run_id: &str,
    ) -> Result<ConversationMessage> {
        operator(principal)?;
        name("Tag ID", tag_id)?;
        name("Run ID", run_id)?;
        let mut tx = self.pool.begin().await?;
        let conversation_id = conversation_id_in(&mut tx, principal, tag_id)
            .await?
            .ok_or_else(|| StoreError::NotFound("Message was not found".into()))?;
        let row = sqlx::query(&format!("{HISTORY_WITH_QUIET} AND m.run_id=$2"))
            .bind(&conversation_id)
            .bind(run_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StoreError::NotFound("Message was not found".into()))?;
        let message = message_in(&mut tx, history_entry(&row)?).await?;
        tx.commit().await?;
        Ok(message)
    }

    /// Records that `principal` read its conversation with a Tag up to a finished turn. The mark
    /// never moves back.
    pub async fn mark_conversation_read(
        &self,
        principal: &str,
        input: &MarkConversationReadRequest,
    ) -> Result<Conversation> {
        let _wake = self.hint_after_commit();
        operator(principal)?;
        name("Tag ID", &input.tag_id)?;
        self.ensure_client_tag(principal, &input.tag_id).await?;
        let order = i64::try_from(input.order).map_err(|_| invalid("invalid message order"))?;
        let (mut tx, _) = self.write().await?;
        let Some(conversation_id) = conversation_id_in(&mut tx, principal, &input.tag_id).await?
        else {
            return Err(StoreError::NotFound("Conversation was not found".into()));
        };
        let now = self.execution_now_ms();
        // One mark for all of the person's devices; the read trigger tells their other clients.
        messages::advance_in(
            &mut tx,
            &conversation_id,
            Member::Principal(principal),
            Some(order),
            None,
            now,
        )
        .await?;
        crate::attention::read_in(&mut tx, principal, &input.tag_id, order, now).await?;
        tx.commit().await?;
        self.list_conversations(principal, &ListConversationsRequest {})
            .await?
            .conversations
            .into_iter()
            .find(|conversation| conversation.tag_id == input.tag_id)
            .ok_or_else(|| StoreError::NotFound("Conversation was not found".into()))
    }

    pub(crate) async fn ensure_run_access(&self, principal: &str, run_id: &str) -> Result<()> {
        name("Run ID", run_id)?;
        // One read, outside a transaction: every Run-scoped call waits on it.
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner FROM supertag_v2_run_audience WHERE run_id=$1")
                .bind(run_id)
                .fetch_optional(&self.pool)
                .await?;
        if !owner.is_some_and(|owner| crate::store::sees_owner(principal, &owner)) {
            return Err(StoreError::NotFound("Run was not found".into()));
        }
        Ok(())
    }

    pub(crate) async fn ensure_input_access(&self, principal: &str, input_id: &str) -> Result<()> {
        name("live input ID", input_id)?;
        let allowed: Option<i64> = sqlx::query_scalar(&format!(
            "SELECT CAST(1 AS BIGINT) FROM supertag_v2_session_inputs i
             JOIN supertag_v2_run_audience source ON source.run_id=i.offer_run_id
             JOIN supertag_v2_run_audience follower ON follower.run_id=i.admitted_run_id
             WHERE i.input_id=$1 AND i.offer_state IS NOT NULL AND {} AND {}",
            crate::store::sees_owner_sql("source.owner", "$2"),
            crate::store::sees_owner_sql("follower.owner", "$2"),
        ))
        .bind(input_id)
        .bind(principal)
        .fetch_optional(&self.pool)
        .await?;
        if allowed.is_none() {
            return Err(StoreError::NotFound("live input was not found".into()));
        }
        Ok(())
    }
}

pub(crate) async fn run_owner_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT owner FROM supertag_v2_run_audience WHERE run_id=$1")
            .bind(run_id)
            .fetch_optional(&mut **tx)
            .await?,
    )
}

pub(crate) async fn run_access_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    run_id: &str,
) -> Result<bool> {
    Ok(run_owner_in(tx, run_id)
        .await?
        .is_some_and(|owner| crate::store::sees_owner(principal, &owner)))
}

/// The conversation's history: the turns of the conversation in `$1`, across all of its Sessions,
/// without quiet turns or posts held for pacing (`attention`). Callers add conditions from `$2`.
const HISTORY: &str =
    "SELECT m.conversation_id,m.run_id,m.seq,wt.work_session_id AS work_session_report_id
     FROM supertag_v2_messages m
     LEFT JOIN supertag_v2_work_session_runs wt ON wt.run_id=m.run_id AND wt.kind=2
     WHERE m.conversation_id=$1 AND m.run_id IS NOT NULL
       AND NOT EXISTS (SELECT 1 FROM supertag_v2_runs q WHERE q.run_id=m.run_id AND q.quiet=1)
       AND NOT EXISTS (SELECT 1 FROM supertag_v2_proactive_posts hp WHERE hp.run_id=m.run_id
                       AND hp.held_until_ms IS NOT NULL AND hp.released_at_ms IS NULL)";
/// [`HISTORY`] with its quiet turns, for a client that holds one as unfinished or asks for it: it
/// learns the turn ended quietly (`Run.quiet`) and drops it. A held post stays out until it is
/// delivered, when it arrives as the newest message.
const HISTORY_WITH_QUIET: &str =
    "SELECT m.conversation_id,m.run_id,m.seq,wt.work_session_id AS work_session_report_id
     FROM supertag_v2_messages m
     LEFT JOIN supertag_v2_work_session_runs wt ON wt.run_id=m.run_id AND wt.kind=2
     WHERE m.conversation_id=$1 AND m.run_id IS NOT NULL
       AND NOT EXISTS (SELECT 1 FROM supertag_v2_proactive_posts hp WHERE hp.run_id=m.run_id
                       AND hp.held_until_ms IS NOT NULL AND hp.released_at_ms IS NULL)";
/// A Schedule's unfinished turn shows only once a person's message is on its way into it or was
/// taken in (live input states 1, 2, 3 and 5), since it may stay quiet; `t` is the turn's Run.
const SCHEDULE_SHOWN: &str = "NOT (t.state IN (1,2,6)
    AND EXISTS (SELECT 1 FROM supertag_v2_schedule_fires f WHERE f.run_id=t.run_id)
    AND NOT EXISTS (SELECT 1 FROM supertag_v2_session_inputs i
                    WHERE i.offer_run_id=t.run_id AND i.offer_state IN (1,2,3,5)))";
const UNFINISHED: &str = "1,2,6";
const FINISHED: &str = "3,4,5";
/// How much of the latest message a conversation list shows.
const PREVIEW_CHARS: usize = 200;

fn finished(state: RunState) -> bool {
    matches!(
        state,
        RunState::Succeeded | RunState::Failed | RunState::Cancelled
    )
}

/// A conversation history row: its Run, the report it carries, and its order.
struct HistoryEntry {
    run_id: String,
    report_id: Option<String>,
    order: i64,
}

fn history_entry(row: &sqlx::any::AnyRow) -> Result<HistoryEntry> {
    Ok(HistoryEntry {
        run_id: row.try_get("run_id")?,
        report_id: row.try_get("work_session_report_id")?,
        order: row.try_get("seq")?,
    })
}

/// The history entries at these places, each with its conversation.
async fn history_at_seqs_in(
    tx: &mut Transaction<'_, Any>,
    places: &[(String, i64)],
) -> Result<Vec<(String, HistoryEntry)>> {
    let mut entries = Vec::with_capacity(places.len());
    for chunk in places.chunks(ID_BATCH / 2) {
        let sql = format!(
            "SELECT m.conversation_id,m.run_id,m.seq,wt.work_session_id AS work_session_report_id
             FROM supertag_v2_messages m
             LEFT JOIN supertag_v2_work_session_runs wt ON wt.run_id=m.run_id AND wt.kind=2
             WHERE m.run_id IS NOT NULL AND ({})",
            (0..chunk.len())
                .map(|index| format!(
                    "(m.conversation_id=${} AND m.seq=${})",
                    2 * index + 1,
                    2 * index + 2
                ))
                .collect::<Vec<_>>()
                .join(" OR ")
        );
        let mut query = sqlx::query(&sql);
        for (conversation_id, seq) in chunk {
            query = query.bind(conversation_id).bind(*seq);
        }
        for row in query.fetch_all(&mut **tx).await? {
            entries.push((row.try_get("conversation_id")?, history_entry(&row)?));
        }
    }
    Ok(entries)
}

/// What changed in the conversation after `after`: its later messages and the current state of
/// the requested ones, newest first. `None` when that is more than a page, so the caller reads the
/// newest page instead.
async fn changes_in(
    tx: &mut Transaction<'_, Any>,
    conversation_id: &str,
    after: i64,
    limit: i64,
    input: &ListMessagesRequest,
) -> Result<Option<Vec<ConversationMessage>>> {
    let rows = sqlx::query(&format!("{HISTORY} AND m.seq>$2 ORDER BY m.seq LIMIT $3"))
        .bind(conversation_id)
        .bind(after)
        .bind(limit + 1)
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() as i64 > limit {
        return Ok(None);
    }
    let mut entries = rows.iter().map(history_entry).collect::<Result<Vec<_>>>()?;
    if !input.refresh_run_ids.is_empty() {
        let sql = format!(
            "{HISTORY_WITH_QUIET} AND m.seq<=$2 AND m.run_id IN ({})",
            placeholders(3, input.refresh_run_ids.len())
        );
        let mut query = sqlx::query(&sql).bind(conversation_id).bind(after);
        for id in &input.refresh_run_ids {
            query = query.bind(id);
        }
        for row in query.fetch_all(&mut **tx).await? {
            entries.push(history_entry(&row)?);
        }
    }
    entries.sort_by(|a, b| b.order.cmp(&a.order));
    let messages = messages_in(tx, entries).await?;
    let bytes: usize = messages
        .iter()
        .map(|message| message.encoded_len() + 8)
        .sum();
    Ok((bytes <= PAGE_BYTES).then_some(messages))
}

/// Which of these Runs asked a Project question that waits for an answer.
async fn open_questions_in(
    tx: &mut Transaction<'_, Any>,
    run_ids: &[&str],
) -> Result<std::collections::HashSet<String>> {
    let mut open = std::collections::HashSet::new();
    for chunk in run_ids.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT q.run_id FROM supertag_v2_project_questions q
             JOIN supertag_v2_runs t ON t.run_id=q.run_id AND t.attempt_id=q.attempt_id
             JOIN supertag_v2_projects o ON o.project_id=q.project_id
             WHERE q.run_id IN ({}) AND q.published_at_ms IS NOT NULL AND q.answer_run_id IS NULL
               AND o.status NOT IN (5,6)",
            placeholders(1, chunk.len())
        );
        let mut query = sqlx::query_scalar::<_, String>(&sql);
        for id in chunk {
            query = query.bind(*id);
        }
        open.extend(query.fetch_all(&mut **tx).await?);
    }
    Ok(open)
}

/// A new conversation Session's ID.
pub(crate) fn new_session_id() -> String {
    format!("{SESSION_PREFIX}{}", Uuid::new_v4())
}

/// The Session the conversation continues: the one its latest message is in, otherwise its newest.
pub(crate) async fn session_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    tag: &str,
) -> Result<Option<String>> {
    let latest: Option<String> = sqlx::query_scalar(
        "SELECT t.session_id FROM supertag_v2_conversations c
         JOIN supertag_v2_messages m ON m.conversation_id=c.conversation_id
         JOIN supertag_v2_runs t ON t.run_id=m.run_id
         WHERE c.direct_key=$1 ORDER BY m.seq DESC LIMIT 1",
    )
    .bind(person_key(principal, tag))
    .fetch_optional(&mut **tx)
    .await?;
    if latest.is_some() {
        return Ok(latest);
    }
    Ok(sqlx::query_scalar(
        "SELECT session_id FROM supertag_v2_conversation_sessions WHERE principal=$1 AND tag_id=$2
         ORDER BY created_order DESC LIMIT 1",
    )
    .bind(principal)
    .bind(tag)
    .fetch_optional(&mut **tx)
    .await?)
}

/// The direct-conversation key of a person's conversation with a Tag.
fn person_key(principal: &str, tag: &str) -> String {
    messages::direct_key(Member::Principal(principal), Member::Tag(tag))
}

/// The ID of `principal`'s conversation with a Tag, once it has one.
async fn conversation_id_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    tag: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT conversation_id FROM supertag_v2_conversations WHERE direct_key=$1",
    )
    .bind(person_key(principal, tag))
    .fetch_optional(&mut **tx)
    .await?)
}

/// Starts a Session of `principal`'s conversation with a Tag, and the conversation with it when it
/// is the first.
pub(crate) async fn open_session_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    tag: &str,
    session_id: &str,
    order: i64,
    now: i64,
) -> Result<()> {
    let conversation_id =
        messages::direct_conversation_in(tx, Member::Principal(principal), Member::Tag(tag), now)
            .await?;
    sqlx::query(
        "INSERT INTO supertag_v2_conversation_sessions
            (session_id,principal,tag_id,created_order,conversation_id)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(session_id)
    .bind(principal)
    .bind(tag)
    .bind(order)
    .bind(conversation_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Who sends a turn into a person's conversation with a Tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TurnSender {
    /// The person: their message, or an action they took (an approval's continuation or stop).
    Person,
    /// The Tag: a Schedule's fire, a Work Session's report, or a notice about one.
    Tag,
}

/// The one place a turn enters a person's conversation: the conversation of the Session the Run
/// runs in, as its newest message. Its content is the Run, so the message has no text. With an
/// operation, the person's receipt for it. Returns the message's seq, or `None` when the Run's
/// Session is no conversation's.
pub(crate) async fn append_turn_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    sender: TurnSender,
    operation: Option<(&str, &str)>,
    now: i64,
) -> Result<Option<i64>> {
    let session: Option<(String, String)> = sqlx::query_as(
        "SELECT principal,conversation_id FROM supertag_v2_conversation_sessions
         WHERE session_id=$1 AND tag_id=$2",
    )
    .bind(&run.session_id)
    .bind(&run.tag_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((principal, conversation_id)) = session else {
        return Ok(None);
    };
    let stored = messages::insert_message_in(
        tx,
        &messages::NewMessage {
            conversation_id: &conversation_id,
            sender: match sender {
                TurnSender::Person => Member::Principal(&principal),
                TurnSender::Tag => Member::Tag(&run.tag_id),
            },
            text: "",
            hops: 0,
            source_run_id: None,
            origin_run_id: None,
            project_id: None,
            run_id: Some(&run.run_id),
            effect_digest: None,
            addressees: &[],
            now,
        },
    )
    .await?;
    if let Some((operation_id, digest)) = operation {
        messages::record_operation_in(
            tx,
            OperationScope::Conversation,
            &principal,
            operation_id,
            digest,
            &stored.message_id,
        )
        .await?;
    }
    Ok(Some(stored.seq))
}

/// A message the Control Plane just accepted.
fn sent(
    run: Run,
    live_input: Option<LiveInput>,
    order: i64,
    sent_at_ms: i64,
) -> ConversationMessage {
    ConversationMessage {
        run: Some(run),
        live_input,
        work_session_report_id: None,
        events: Vec::new(),
        events_truncated: false,
        order: order as u64,
        sent_at_ms,
        completed_at_ms: None,
        schedule_id: None,
        work_session_close_reason: 0,
    }
}

async fn message_in(
    tx: &mut Transaction<'_, Any>,
    entry: HistoryEntry,
) -> Result<ConversationMessage> {
    messages_in(tx, vec![entry])
        .await?
        .pop()
        .ok_or_else(|| StoreError::NotFound("Run was not found".into()))
}

/// The messages of these history entries, in their order. It takes the same few queries however
/// many entries there are.
async fn messages_in(
    tx: &mut Transaction<'_, Any>,
    entries: Vec<HistoryEntry>,
) -> Result<Vec<ConversationMessage>> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = entries.iter().map(|entry| entry.run_id.as_str()).collect();
    let runs = runs_in(tx, &ids).await?;
    let followers: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.report_id.is_none())
        .map(|entry| entry.run_id.as_str())
        .collect();
    let mut inputs = if followers.is_empty() {
        Default::default()
    } else {
        inputs_for_followers_in(tx, &followers).await?
    };
    let mut events = message_events_in(tx, &ids).await?;
    let mut fired = crate::schedules::fired_by_in(tx, &ids).await?;
    let reports: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry.report_id.as_deref())
        .collect();
    let closed = crate::work_sessions::closed_reasons_in(tx, &reports).await?;
    entries
        .into_iter()
        .map(|entry| {
            let schedule_id = fired.remove(&entry.run_id);
            let work_session_close_reason = entry
                .report_id
                .as_ref()
                .and_then(|id| closed.get(id).copied())
                .unwrap_or_default();
            // A report or a Schedule's turn has no operator message.
            let is_report = entry.report_id.is_some() || schedule_id.is_some();
            let (events, events_truncated) = events.remove(&entry.run_id).unwrap_or_default();
            let row = runs
                .get(&entry.run_id)
                .ok_or_else(|| StoreError::NotFound("Run was not found".into()))?;
            let mut run = row.run.clone();
            if is_report {
                // Report and wake-up input is execution data. The conversation only presents
                // its reply.
                run.prompt.clear();
            }
            Ok(ConversationMessage {
                run: Some(run),
                live_input: if is_report {
                    None
                } else {
                    inputs.remove(&entry.run_id)
                },
                work_session_report_id: entry.report_id,
                events,
                events_truncated,
                order: entry.order as u64,
                sent_at_ms: row.accepted_at_ms.unwrap_or_default(),
                completed_at_ms: row.completed_at_ms,
                work_session_close_reason,
                schedule_id,
            })
        })
        .collect()
}

/// What each Run's turn shows from its events, oldest first: every message the Tag wrote and
/// its latest activity or plan event, keeping the latest within [`MESSAGE_EVENT_BYTES`]. The
/// flag says earlier messages were left out.
async fn message_events_in(
    tx: &mut Transaction<'_, Any>,
    run_ids: &[&str],
) -> Result<std::collections::HashMap<String, (Vec<RunEvent>, bool)>> {
    let mut read: std::collections::HashMap<String, Vec<RunEvent>> = Default::default();
    for chunk in run_ids.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT e.run_id,e.sequence,e.text,e.kind,e.recorded_at_ms FROM supertag_v2_run_events e
             WHERE e.run_id IN ({}) AND (e.kind=$1 OR e.sequence=(
                 SELECT MAX(l.sequence) FROM supertag_v2_run_events l WHERE l.run_id=e.run_id AND l.kind<>$1 AND l.kind<>{}))
             ORDER BY e.run_id,e.sequence",
            placeholders(2, chunk.len()),
            // A tool decision is an audit record, not the Run's status.
            RunEventKind::ToolDecision as i64
        );
        let mut query = sqlx::query(&sql).bind(RunEventKind::Message as i64);
        for id in chunk {
            query = query.bind(*id);
        }
        for row in query.fetch_all(&mut **tx).await? {
            read.entry(row.try_get("run_id")?)
                .or_default()
                .push(RunEvent {
                    sequence: row.try_get::<i64, _>("sequence")? as u64,
                    text: row.try_get("text")?,
                    kind: row.try_get::<i64, _>("kind")? as i32,
                    recorded_at_ms: row.try_get("recorded_at_ms")?,
                });
        }
    }
    Ok(read
        .into_iter()
        .map(|(run_id, mut events)| {
            let mut bytes = 0;
            let kept = events
                .iter()
                .rev()
                .take_while(|event| {
                    bytes += event.encoded_len() + 8;
                    bytes <= MESSAGE_EVENT_BYTES
                })
                .count();
            let truncated = kept < events.len();
            events.drain(..events.len() - kept);
            (run_id, (events, truncated))
        })
        .collect())
}

/// Operators and clients converse; each sees only its own conversations.
fn operator(principal: &str) -> Result<()> {
    crate::store::actor(principal)
}

fn page_size(limit: u32) -> i64 {
    i64::from(if limit == 0 { 32 } else { limit.min(128) })
}

fn order_cursor(value: &str) -> Result<i64> {
    if value.is_empty() {
        return Ok(i64::MAX);
    }
    value
        .parse::<i64>()
        .ok()
        .filter(|order| *order > 0 && order.to_string() == value)
        .ok_or_else(|| invalid("invalid conversation cursor"))
}

struct Page<T> {
    values: Vec<T>,
    cursor: String,
    remaining: usize,
    bytes: usize,
    more: bool,
}

impl<T: Message> Page<T> {
    fn new(limit: i64) -> Self {
        Self {
            values: Vec::new(),
            cursor: String::new(),
            remaining: limit as usize,
            bytes: PAGE_BYTES,
            more: false,
        }
    }

    fn push(&mut self, value: T, cursor: String) -> Result<bool> {
        let bytes = value.encoded_len() + 8;
        if self.remaining == 0 || bytes > self.bytes {
            if self.values.is_empty() {
                return Err(StoreError::FailedPrecondition(
                    "conversation entry exceeds the page size".into(),
                ));
            }
            self.more = true;
            return Ok(false);
        }
        self.remaining -= 1;
        self.bytes -= bytes;
        self.values.push(value);
        self.cursor = cursor;
        Ok(true)
    }

    fn finish(self) -> (Vec<T>, String) {
        (
            self.values,
            if self.more {
                self.cursor
            } else {
                String::new()
            },
        )
    }
}

#[tonic::async_trait]
impl conversations_server::Conversations for ControlPlane {
    async fn list_conversations(
        &self,
        request: Request<ListConversationsRequest>,
    ) -> std::result::Result<Response<ListConversationsResponse>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .list_conversations(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn list_messages(
        &self,
        request: Request<ListMessagesRequest>,
    ) -> std::result::Result<Response<ListMessagesResponse>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .list_messages(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn send_message(
        &self,
        request: Request<SendMessageRequest>,
    ) -> std::result::Result<Response<ConversationMessage>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .send_message(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn get_message(
        &self,
        request: Request<GetMessageRequest>,
    ) -> std::result::Result<Response<ConversationMessage>, Status> {
        let principal = self.actor(&request)?;
        let input = request.into_inner();
        Ok(Response::new(
            self.store
                .get_message(&principal, &input.tag_id, &input.run_id)
                .await?,
        ))
    }

    async fn mark_conversation_read(
        &self,
        request: Request<MarkConversationReadRequest>,
    ) -> std::result::Result<Response<Conversation>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .mark_conversation_read(&principal, &request.into_inner())
                .await?,
        ))
    }

    type FollowConversationStream = follow::Updates;

    async fn follow_conversation(
        &self,
        request: Request<FollowConversationRequest>,
    ) -> std::result::Result<Response<Self::FollowConversationStream>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .follow_conversation(&principal, request.into_inner())
                .await?,
        ))
    }
}
