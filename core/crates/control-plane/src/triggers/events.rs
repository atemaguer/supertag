//! One signed source per event type and resource. The source's operator grants
//! are also its bounded routing table. A Tag only edits its own slot.
mod inspection;
mod schema;
use super::*;
use crate::AttemptAccess;
use sha2::{Digest, Sha256};

const MAX_TAGS: usize = 16;
const WAKE_LIMIT: i64 = 60;

fn receipt(row: &AnyRow) -> Result<EventReceipt> {
    Ok(EventReceipt {
        event_id: row.try_get("event_id")?,
        run_ids: serde_json::from_str(&row.try_get::<String, _>("runs")?)?,
        throttled: serde_json::from_str(&row.try_get::<String, _>("throttled")?)?,
        duplicate: false,
    })
}

async fn get(tx: &mut Transaction<'_, Any>, id: &str, details: bool) -> Result<EventSource> {
    let row = sqlx::query("SELECT * FROM supertag_v2_event_sources WHERE id=$1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| StoreError::NotFound("unknown event source".into()))?;
    let mut source = EventSource {
        id: id.into(),
        data_schema: row.try_get("data_schema")?,
        secret: row.try_get("secret_ref")?,
        revision: row.try_get::<i64, _>("revision")? as u64,
        resource: row.try_get("resource")?,
        event_type: row.try_get("event_type")?,
        ..Default::default()
    };
    if details {
        for row in
            sqlx::query("SELECT * FROM supertag_v2_event_grants WHERE source=$1 ORDER BY tag_id")
                .bind(id)
                .fetch_all(&mut **tx)
                .await?
        {
            let tag: String = row.try_get("tag_id")?;
            if row.try_get::<Option<String>, _>("instructions")?.is_some() {
                source.subscribers.push(tag.clone());
            }
            if row.try_get::<i64, _>("examples")? != 0 {
                source.example_tags.push(tag.clone());
            }
            source.allowed_tags.push(tag);
        }
        for row in sqlx::query(
            "SELECT * FROM supertag_v2_events WHERE source=$1 ORDER BY received_ms DESC LIMIT 20",
        )
        .bind(id)
        .fetch_all(&mut **tx)
        .await?
        {
            source.recent.push(receipt(&row)?);
        }
    }
    Ok(source)
}

impl Store {
    pub(super) async fn source(&self, id: &str, details: bool) -> Result<EventSource> {
        let mut tx = self.pool.begin().await?;
        get(&mut tx, id, details).await
    }

    pub(super) async fn configure_source(&self, source: EventSource) -> Result<EventSource> {
        let _wake = self.hint_after_commit();
        resource_id("source", &source.id)?;
        if source.allowed_tags.len() > MAX_TAGS
            || supertag_protocol::TriggerSecret::parse(&source.secret).is_none()
        {
            return Err(invalid(
                "expected a Trigger secret reference and at most 16 Tags",
            ));
        }
        for field in [&source.event_type, &source.resource] {
            if field.is_empty()
                || field.len() > 256
                || !field
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
            {
                return Err(invalid("invalid event type or resource"));
            }
        }
        let (mut tx, _) = self.write().await?;
        let existing = if source.revision == 0 {
            String::new()
        } else {
            get(&mut tx, &source.id, false).await?.data_schema
        };
        let definition = if source.data_schema.is_empty() {
            &existing
        } else {
            &source.data_schema
        };
        let schema = schema::Schema::parse(definition)?;
        if !source.example_tags.is_empty()
            && (!schema.has_examples()
                || source
                    .example_tags
                    .iter()
                    .any(|t| !source.allowed_tags.contains(t)))
        {
            return Err(invalid(
                "example access requires an eligible Tag and projected fields",
            ));
        }
        if source.revision == 0 {
            let inserted = sqlx::query(
                "INSERT INTO supertag_v2_event_sources(id,secret_ref,event_type,resource,revision)
             VALUES($1,$2,$3,$4,1) ON CONFLICT DO NOTHING",
            )
            .bind(&source.id)
            .bind(&source.secret)
            .bind(&source.event_type)
            .bind(&source.resource)
            .execute(&mut *tx)
            .await?;
            if inserted.rows_affected() == 0 {
                return Err(invalid("source exists, specify current revision"));
            }
        } else {
            let updated = sqlx::query(
                "UPDATE supertag_v2_event_sources SET revision=revision+1,secret_ref=$1 WHERE id=$2
             AND revision=$3 AND event_type=$4 AND resource=$5",
            )
            .bind(&source.secret)
            .bind(&source.id)
            .bind(source.revision as i64)
            .bind(&source.event_type)
            .bind(&source.resource)
            .execute(&mut *tx)
            .await?;
            if updated.rows_affected() != 1 {
                return Err(invalid("stale revision or changed source identity"));
            }
            let previous = get(&mut tx, &source.id, true).await?;
            for tag in previous.allowed_tags {
                if !source.allowed_tags.contains(&tag) {
                    if previous.subscribers.contains(&tag) {
                        inspection::record_change(
                            &mut tx,
                            &source.id,
                            &tag,
                            previous.revision as i64,
                            self.execution_now_ms(),
                            "revoked",
                            None,
                        )
                        .await?;
                    }
                    // Withdraw work not yet delivered, including Runs waiting on a halt.
                    sqlx::query(
                        "UPDATE supertag_v2_runs SET state=$1,halt_requeue=0 WHERE run_id IN (SELECT run_id
                         FROM supertag_v2_event_wakes WHERE source=$2 AND tag_id=$3) AND (state IN ($4,$5,$6)
                         OR halt_requeue=1)",
                    )
                    .bind(RunState::Cancelled as i64)
                    .bind(&source.id)
                    .bind(&tag)
                    .bind(RunState::Queued as i64)
                    .bind(RunState::Claimed as i64)
                    .bind(RunState::Running as i64)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "DELETE FROM supertag_v2_event_grants WHERE source=$1 AND tag_id=$2",
                    )
                    .bind(&source.id)
                    .bind(tag)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        if definition != &existing {
            let predicates = sqlx::query_scalar::<_, String>(
                "SELECT predicate FROM supertag_v2_event_grants
                 WHERE source=$1 AND predicate IS NOT NULL",
            )
            .bind(&source.id)
            .fetch_all(&mut *tx)
            .await?;
            for predicate in predicates {
                schema.predicate(&predicate, false)?;
            }
            sqlx::query("UPDATE supertag_v2_event_sources SET data_schema=$1 WHERE id=$2")
                .bind(definition)
                .bind(&source.id)
                .execute(&mut *tx)
                .await?;
        }
        // Each revision starts a new history window. Newly granted Tags never see earlier events.
        sqlx::query("DELETE FROM supertag_v2_event_examples WHERE source=$1")
            .bind(&source.id)
            .execute(&mut *tx)
            .await?;
        for tag in &source.allowed_tags {
            crate::tags::require_active(&mut tx, tag).await?;
            sqlx::query(
                "INSERT INTO supertag_v2_event_grants(source,tag_id,examples) VALUES($1,$2,$3)
             ON CONFLICT(source,tag_id) DO UPDATE SET examples=excluded.examples",
            )
            .bind(&source.id)
            .bind(tag)
            .bind(i64::from(source.example_tags.contains(tag)))
            .execute(&mut *tx)
            .await?;
        }
        let saved = get(&mut tx, &source.id, true).await?;
        tx.commit().await?;
        Ok(saved)
    }

    pub(crate) async fn subscription(
        &self,
        authority: &AttemptAccess,
        input: &SubscriptionRequest,
    ) -> Result<SubscriptionResult> {
        let (mut tx, _) = self.write().await?;
        let (run, attempt) = crate::schedules::scheduling_turn_in(
            &mut tx,
            authority.host(),
            Some(authority.lease()),
            self.execution_now_ms(),
        )
        .await?;
        if !eligible(&mut tx, &run).await? {
            return Err(StoreError::PermissionDenied);
        }
        if input.source.is_empty() {
            if input.examples
                || input.preview
                || input.unsubscribe
                || !input.instructions.is_empty()
                || !input.filter.is_empty()
            {
                return Err(invalid("source required for a subscription change"));
            }
            let mut summary = String::new();
            for row in sqlx::query(
                "SELECT s.id,s.resource,s.event_type,s.data_schema,g.examples,g.instructions,g.predicate FROM
             supertag_v2_event_sources s JOIN supertag_v2_event_grants g ON g.source=s.id WHERE
             g.tag_id=$1 ORDER BY s.id",
            )
            .bind(&run.tag_id)
            .fetch_all(&mut *tx)
            .await?
            {
                let raw: String = row.try_get("data_schema")?;
                let entry = serde_json::json!({
                    "dataSchema":serde_json::from_str::<Value>(&raw).ok(),
                    "canReadExamples":row.try_get::<i64,_>("examples")?!=0,
                    "source": row.try_get::<String,_>("id")?,
                    "resource": row.try_get::<String,_>("resource")?,
                    "type": row.try_get::<String,_>("event_type")?,
                    "instructions": row.try_get::<Option<String>,_>("instructions")?,
                    "filter": row.try_get::<Option<String>,_>("predicate")?
                });
                summary.push_str(&format!("{entry}\n"));
            }
            return Ok(SubscriptionResult { summary });
        }
        resource_id("source", &input.source)?;
        let grant = sqlx::query(
            "SELECT s.revision,s.data_schema,g.examples FROM supertag_v2_event_sources s JOIN supertag_v2_event_grants g ON
             g.source=s.id WHERE s.id=$1 AND g.tag_id=$2",
        )
        .bind(&input.source)
        .bind(&run.tag_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::PermissionDenied)?;
        let rev: i64 = grant.try_get("revision")?;
        let schema = schema::Schema::parse(&grant.try_get::<String, _>("data_schema")?)?;
        if input.preview || input.examples {
            if grant.try_get::<i64, _>("examples")? == 0 {
                return Err(StoreError::PermissionDenied);
            }
            let result = schema::inspect(
                &mut tx,
                input,
                &schema,
                &attempt.attempt_id,
                rev,
                self.execution_now_ms(),
            )
            .await?;
            tx.commit().await?;
            return Ok(result);
        }
        let instructions = (!input.unsubscribe).then_some(input.instructions.trim());
        let predicate =
            (!input.unsubscribe && !input.filter.is_empty()).then_some(input.filter.as_str());
        if instructions.is_some_and(|v| {
            v.is_empty()
                || v.chars().count() > PROMPT_MAX_CHARS
                || v.contains(EVENT)
                || v.contains('\0')
        }) || input.filter.len() > EXPRESSION_MAX_BYTES
            || input.filter.contains('\0')
        {
            return Err(invalid(
                "expected 1-4000 characters of instructions without a template and a filter of at most 512 bytes",
            ));
        }
        if let Some(expr) = predicate {
            schema.predicate(expr, false)?;
        }
        let result = sqlx::query(
            "INSERT INTO
             supertag_v2_event_changes(attempt_id,source,revision,instructions,predicate)
             VALUES($1,$2,$3,$4,$5) ON CONFLICT(attempt_id,source) DO NOTHING",
        )
        .bind(&attempt.attempt_id)
        .bind(&input.source)
        .bind(rev)
        .bind(instructions)
        .bind(predicate)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            let old = sqlx::query(
                "SELECT * FROM supertag_v2_event_changes WHERE attempt_id=$1 AND source=$2",
            )
            .bind(&attempt.attempt_id)
            .bind(&input.source)
            .fetch_one(&mut *tx)
            .await?;
            if old.try_get::<Option<String>, _>("instructions")?.as_deref() != instructions
                || old.try_get::<Option<String>, _>("predicate")?.as_deref() != predicate
                || old.try_get::<i64, _>("revision")? != rev
            {
                return Err(invalid("only one change per source per turn"));
            }
        }
        tx.commit().await?;
        let summary = format!(
            "Change to {} staged for this Tag. It takes effect when this turn succeeds if the source revision is unchanged.",
            input.source
        );
        Ok(SubscriptionResult { summary })
    }
}

pub(crate) async fn eligible(tx: &mut Transaction<'_, Any>, run: &Run) -> Result<bool> {
    if run.session_id.starts_with("trigger/") || crate::memories::external_origin(run) {
        return Ok(false);
    }
    let granted: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_event_grants WHERE tag_id=$1")
            .bind(&run.tag_id)
            .fetch_one(&mut **tx)
            .await?;
    if granted == 0 {
        return Ok(false);
    }
    let (who, _) = crate::session_inputs::requester_of_in(tx, &run.run_id).await?;
    Ok(who.starts_with("operator:")
        || crate::projects::owner_session_project_in(tx, run)
            .await?
            .is_some()
            && !crate::triggers::started_in(tx, run).await?
            && matches!(
                crate::memories::turn_audience_in(tx, run).await?,
                Some(None)
            ))
}

pub(crate) async fn finish_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
    attempt: &str,
    now: i64,
) -> Result<()> {
    let changes =
        sqlx::query("DELETE FROM supertag_v2_event_changes WHERE attempt_id=$1 RETURNING *")
            .bind(attempt)
            .fetch_all(&mut **tx)
            .await?;
    if run.state() == RunState::Succeeded {
        for row in changes {
            let source: String = row.try_get("source")?;
            let revision: i64 = row.try_get("revision")?;
            let active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM supertag_v2_event_grants
                WHERE source=$1 AND tag_id=$2 AND instructions IS NOT NULL",
            )
            .bind(&source)
            .bind(&run.tag_id)
            .fetch_one(&mut **tx)
            .await?;
            let action = match (
                active != 0,
                row.try_get::<Option<String>, _>("instructions")?.is_some(),
            ) {
                (false, false) => continue,
                (true, false) => "unsubscribed",
                (false, true) => "subscribed",
                (true, true) => "updated",
            };
            let changed=sqlx::query(
                "UPDATE supertag_v2_event_grants SET instructions=$1,predicate=$2 WHERE source=$3 AND
                 tag_id=$4 AND EXISTS (SELECT 1 FROM supertag_v2_event_sources WHERE id=$3 AND
                 revision=$5)",
            )
            .bind(row.try_get::<Option<String>,_>("instructions")?)
            .bind(row.try_get::<Option<String>,_>("predicate")?)
            .bind(&source)
            .bind(&run.tag_id)
            .bind(revision)
            .execute(&mut **tx)
            .await?;
            if changed.rows_affected() == 1 {
                inspection::record_change(
                    tx,
                    &source,
                    &run.tag_id,
                    revision,
                    now,
                    action,
                    Some(run),
                )
                .await?;
            }
        }
    }
    sqlx::query("DELETE FROM supertag_v2_filter_tests WHERE attempt_id=$1")
        .bind(attempt)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

// A bounded synchronous fan-out keeps event dedupe, admission and receipts in one commit.
impl Store {
    pub(super) async fn publish(&self, input: PublishEventRequest) -> Result<EventReceipt> {
        let _wake = self.hint_after_commit();
        if input.body.len() > supertag_protocol::MAX_TRIGGER_EVENT_BYTES {
            return Err(invalid("oversized event"));
        }
        let event: Value =
            serde_json::from_slice(&input.body).map_err(|_| invalid("invalid event JSON"))?;
        let id = event["id"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 256 && !v.contains('\0'))
            .ok_or_else(|| invalid("event id required"))?;
        let (mut tx, position) = self.write().await?;
        let source = get(&mut tx, &input.source, false).await?;
        let now = self.execution_now_ms();
        if source.revision != input.revision
            || event["source"] != source.id
            || event["resource"] != source.resource
            || event["type"] != source.event_type
            || !event["data"].is_object()
        {
            return Err(invalid("event does not match enrolled source"));
        }
        let digest = format!("{:x}", Sha256::digest(event.to_string().as_bytes()));
        sqlx::query("DELETE FROM supertag_v2_events WHERE source=$1 AND received_ms<$2")
            .bind(&source.id)
            .bind(now - DEDUPE_WINDOW_MS)
            .execute(&mut *tx)
            .await?;
        if let Some(row) =
            sqlx::query("SELECT * FROM supertag_v2_events WHERE source=$1 AND event_id=$2")
                .bind(&source.id)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
        {
            if row.try_get::<String, _>("digest")? != digest {
                return Err(StoreError::FailedPrecondition(
                    "event ID reused with different contents".into(),
                ));
            }
            return Ok(EventReceipt {
                duplicate: true,
                ..receipt(&row)?
            });
        }
        let schema = schema::Schema::parse(&source.data_schema)?;
        let projection = schema.project(&event)?;
        if schema.has_examples() {
            schema::sample(&mut tx, &source.id, position, now, id, &projection, None).await?;
        }
        sqlx::query(
            "DELETE FROM supertag_v2_subscription_deliveries WHERE source=$1 AND received_ms<$2",
        )
        .bind(&source.id)
        .bind(now - DEDUPE_WINDOW_MS)
        .execute(&mut *tx)
        .await?;
        let mut result = EventReceipt {
            event_id: id.into(),
            ..Default::default()
        };
        sqlx::query(
            "DELETE FROM supertag_v2_event_wakes WHERE at_ms<=$1 AND NOT EXISTS (SELECT 1 FROM
             supertag_v2_runs r WHERE r.run_id=supertag_v2_event_wakes.run_id AND (r.state IN
             ($2,$3,$4) OR r.halt_requeue=1))",
        )
        .bind(now - 3600000)
        .bind(RunState::Queued as i64)
        .bind(RunState::Claimed as i64)
        .bind(RunState::Running as i64)
        .execute(&mut *tx)
        .await?;
        for row in sqlx::query(
            "SELECT * FROM supertag_v2_event_grants WHERE source=$1 AND instructions IS NOT NULL
             ORDER BY tag_id",
        )
        .bind(&source.id)
        .fetch_all(&mut *tx)
        .await?
        {
            let tag: String = row.try_get("tag_id")?;
            if let Some(expr) = row.try_get::<Option<String>, _>("predicate")?
                && !filter(&expr)?.matches(&event)
            {
                inspection::delivery(&mut tx, &source.id, &tag, id, now, "filtered", "").await?;
                continue;
            }
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_event_wakes WHERE tag_id=$1")
                    .bind(&tag)
                    .fetch_one(&mut *tx)
                    .await?;
            if count >= WAKE_LIMIT {
                inspection::delivery(&mut tx, &source.id, &tag, id, now, "throttled", "").await?;
                result.throttled.push(tag);
                continue;
            }
            let delivery = Uuid::new_v4().to_string();
            let target = Trigger {
                trigger_id: source.id.clone(),
                session_id: Some(format!("trigger/events/{delivery}")),
                tag_id: tag.clone(),
                prompt: format!("{}\n{EVENT}", row.try_get::<String, _>("instructions")?),
                ..Default::default()
            };
            let run = self
                .queue_trigger_turn_in(&mut tx, &target, &event, &delivery, now, true)
                .await?
                .map_err(StoreError::FailedPrecondition)?;
            inspection::delivery(&mut tx, &source.id, &tag, id, now, "queued", &run.run_id).await?;
            sqlx::query(
                "INSERT INTO supertag_v2_event_wakes(tag_id,at_ms,run_id,source) VALUES($1,$2,$3,$4)",
            )
            .bind(tag)
            .bind(now)
            .bind(&run.run_id)
            .bind(&source.id)
            .execute(&mut *tx)
            .await?;
            result.run_ids.push(run.run_id);
        }
        sqlx::query(
            "INSERT INTO supertag_v2_events(source,event_id,digest,received_ms,runs,throttled)
             VALUES($1,$2,$3,$4,$5,$6)",
        )
        .bind(&source.id)
        .bind(id)
        .bind(digest)
        .bind(now)
        .bind(serde_json::to_string(&result.run_ids)?)
        .bind(serde_json::to_string(&result.throttled)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result)
    }
}
