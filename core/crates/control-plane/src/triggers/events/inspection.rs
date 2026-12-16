//! Operator inspection records the rule actually committed, not the Tag's report.
use super::*;

pub(super) async fn record_change(
    tx: &mut Transaction<'_, Any>,
    source: &str,
    tag: &str,
    revision: i64,
    now: i64,
    action: &str,
    run: Option<&Run>,
) -> Result<()> {
    let project: Option<String> = if let Some(run) = run {
        // The owner may have completed the Project during this very turn.
        sqlx::query_scalar(
            "SELECT s.project_id FROM supertag_v2_project_sessions s
            JOIN supertag_v2_projects p ON p.project_id=s.project_id
            WHERE s.tag_id=$1 AND s.session_id=$2 AND p.owner_tag_id=$1",
        )
        .bind(tag)
        .bind(&run.session_id)
        .fetch_optional(&mut **tx)
        .await?
    } else {
        None
    };
    let position = crate::store::increment_order(tx).await?;
    sqlx::query(
        "INSERT INTO supertag_v2_subscription_history
        (position,source,tag_id,revision,action,changed_ms,instructions,predicate,run_id,project_id,
         tested_ms,samples,matched,imported)
        SELECT $1,g.source,g.tag_id,$2,$3,$4,COALESCE(g.instructions,''),COALESCE(g.predicate,''),$5,$6,
         t.tested_ms,t.samples,t.matched,t.imported
        FROM supertag_v2_event_grants g LEFT JOIN supertag_v2_filter_tests t
        ON t.source=g.source AND t.revision=$2 AND t.predicate=g.predicate AND t.attempt_id=$7
        WHERE g.source=$8 AND g.tag_id=$9",
    )
        .bind(position).bind(revision).bind(action).bind(now)
        .bind(run.map_or("",|r|r.run_id.as_str())).bind(project.unwrap_or_default())
        .bind(run.and_then(|r|r.attempt_id.as_deref())).bind(source).bind(tag)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn delivery(
    tx: &mut Transaction<'_, Any>,
    source: &str,
    tag: &str,
    event: &str,
    now: i64,
    outcome: &str,
    run: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO supertag_v2_subscription_deliveries
        (source,tag_id,event_id,received_ms,outcome,run_id,change_position)
        VALUES($1,$2,$3,$4,$5,$6,COALESCE((SELECT MAX(position) FROM supertag_v2_subscription_history
            WHERE source=$1 AND tag_id=$2),0))",
    )
        .bind(source).bind(tag).bind(event).bind(now).bind(outcome).bind(run).execute(&mut **tx).await?;
    Ok(())
}

fn change(row: AnyRow) -> Result<SubscriptionChange> {
    let evidence = if let Some(tested_at_ms) = row.try_get::<Option<i64>, _>("tested_ms")? {
        Some(FilterEvidence {
            tested_at_ms,
            samples: row.try_get::<i64, _>("samples")? as u32,
            matched: row.try_get::<i64, _>("matched")? as u32,
            imported: row.try_get::<i64, _>("imported")? as u32,
        })
    } else {
        None
    };
    Ok(SubscriptionChange {
        position: row.try_get("position")?,
        revision: row.try_get::<i64, _>("revision")? as u64,
        action: row.try_get("action")?,
        changed_at_ms: row.try_get("changed_ms")?,
        instructions: row.try_get("instructions")?,
        filter: row.try_get("predicate")?,
        run_id: row.try_get("run_id")?,
        project_id: row.try_get("project_id")?,
        evidence,
    })
}

impl Store {
    pub(in crate::triggers) async fn inspect_subscription(
        &self,
        input: InspectSubscriptionRequest,
    ) -> Result<SubscriptionInspection> {
        let mut tx = self.pool.begin().await?;
        // A revision, the current rule and its deliveries must describe the same instant.
        if !tx.backend_name().eq_ignore_ascii_case("sqlite") {
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
        }
        let source = get(&mut tx, &input.source, false).await?;
        let mut result = SubscriptionInspection {
            source: input.source,
            tag_id: input.tag_id,
            revision: source.revision,
            ..Default::default()
        };
        let tag = &result.tag_id;
        if tag.is_empty() {
            return Err(invalid("Tag ID required"));
        }
        let rows = sqlx::query(
            "SELECT * FROM supertag_v2_subscription_history
             WHERE source=$1 AND tag_id=$2 ORDER BY position DESC LIMIT 20",
        )
        .bind(&source.id)
        .bind(tag)
        .fetch_all(&mut *tx)
        .await?;
        result.history = rows.into_iter().map(change).collect::<Result<_>>()?;
        if let Some(grant) =
            sqlx::query("SELECT * FROM supertag_v2_event_grants WHERE source=$1 AND tag_id=$2")
                .bind(&source.id)
                .bind(tag)
                .fetch_optional(&mut *tx)
                .await?
        {
            result.granted = true;
            result.examples = grant.try_get::<i64, _>("examples")? != 0;
            if let Some(instructions) = grant.try_get::<Option<String>, _>("instructions")? {
                let filter = grant
                    .try_get::<Option<String>, _>("predicate")?
                    .unwrap_or_default();
                // Rules installed before the migration have no recorded origin.
                result.active = Some(
                    result
                        .history
                        .first()
                        .filter(|h| {
                            h.instructions == instructions
                                && h.filter == filter
                                && matches!(h.action.as_str(), "subscribed" | "updated")
                        })
                        .cloned()
                        .unwrap_or(SubscriptionChange {
                            instructions,
                            filter,
                            ..Default::default()
                        }),
                );
            }
        }
        let deliveries = sqlx::query(
            "SELECT * FROM supertag_v2_subscription_deliveries
             WHERE source=$1 AND tag_id=$2 AND received_ms>=$3
             ORDER BY received_ms DESC,event_id DESC LIMIT 20",
        )
        .bind(&source.id)
        .bind(tag)
        .bind(self.execution_now_ms() - DEDUPE_WINDOW_MS)
        .fetch_all(&mut *tx)
        .await?;
        for row in deliveries {
            result.deliveries.push(SubscriptionDelivery {
                event_id: row.try_get("event_id")?,
                received_at_ms: row.try_get("received_ms")?,
                outcome: row.try_get("outcome")?,
                run_id: row.try_get("run_id")?,
                change_position: row.try_get("change_position")?,
            });
        }
        Ok(result)
    }
}
