//! A deliberately small schema for scalar fields directly below $.data.
//! Never persist the original payload for sampling. A preview may only use
//! fields present in the authorized projection, including their absence.
use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, rename = "enum")]
    values: Option<Vec<Value>>,
    #[serde(default)]
    example: bool,
    #[serde(default)]
    required: bool,
}

impl Field {
    fn accepts(&self, v: &Value) -> bool {
        let typed = match self.kind.as_str() {
            "string" => v.is_string(),
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            _ => false,
        };
        typed && self.values.as_ref().is_none_or(|values| values.contains(v))
    }
}

pub(super) struct Schema(BTreeMap<String, Field>);

impl Schema {
    pub(super) fn parse(raw: &str) -> Result<Self> {
        if raw.is_empty() {
            return Ok(Self(BTreeMap::new()));
        }
        if raw.len() > 8192 {
            return Err(invalid("event schema exceeds 8 KiB"));
        }
        let fields: BTreeMap<String, Field> = serde_json::from_str(raw).map_err(|_| {
            invalid("expected a map of event data fields with type, optional enum, required and example")
        })?;
        if fields.is_empty() || fields.len() > 32 {
            return Err(invalid("declare 1 to 32 fields"));
        }
        for (key, field) in &fields {
            if key.len() > 64
                || key.is_empty()
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || !matches!(field.kind.as_str(), "string" | "number" | "boolean")
                || field.values.as_ref().is_some_and(|values| {
                    values.is_empty() || values.iter().any(|v| !field.accepts(v))
                })
            {
                return Err(invalid("invalid event field name, type or enum"));
            }
        }
        Ok(Self(fields))
    }

    pub(super) fn has_examples(&self) -> bool {
        self.0.values().any(|f| f.example)
    }

    pub(super) fn project(&self, event: &Value) -> Result<Value> {
        let mut data = serde_json::Map::new();
        for (key, field) in &self.0 {
            match event["data"].get(key) {
                None if !field.required => continue,
                Some(v) if field.accepts(v) => {
                    if field.example {
                        data.insert(key.clone(), v.clone());
                    }
                }
                _ => return Err(invalid(&format!("data.{key} violates the source schema"))),
            }
        }
        Ok(serde_json::json!({"data":data}))
    }

    pub(super) fn predicate(&self, expr: &str, preview: bool) -> Result<Filter> {
        if expr.trim().is_empty() || expr.len() > EXPRESSION_MAX_BYTES || expr.contains('\0') {
            return Err(invalid("expected a filter of 1 to 512 bytes"));
        }
        let parsed = filter(expr)?;
        if self.0.is_empty() && !preview {
            return Ok(parsed);
        }
        for part in &parsed.0 {
            let (steps, value) = match part {
                Comparison::Equals(p, v) | Comparison::Differs(p, v) => (p, Some(v)),
                Comparison::Exists(p) => (p, None),
            };
            match steps.as_slice() {
                [Step::Member(data), Step::Member(key)] if data == "data" => {
                    let field = self
                        .0
                        .get(key)
                        .ok_or_else(|| invalid("unknown data field, check list_event_sources"))?;
                    if preview && !field.example {
                        return Err(invalid("this field is excluded from examples"));
                    }
                    if value.is_some_and(|v| !field.accepts(v)) {
                        return Err(invalid(
                            "filter literal does not match the field type or enum",
                        ));
                    }
                }
                _ if !preview => {}
                _ => return Err(invalid("preview requires a projected $.data.field")),
            }
        }
        Ok(parsed)
    }
}

// Imports and live samples share the same window, independent of live delivery IDs.
pub(super) async fn sample(
    tx: &mut Transaction<'_, Any>,
    source: &str,
    position: i64,
    now: i64,
    id: &str,
    projection: &Value,
    occurred: Option<i64>,
) -> Result<()> {
    let json = projection.to_string();
    if json.len() > 2048 {
        if occurred.is_some() {
            return Err(invalid("example projection exceeds 2 KiB"));
        }
        return Ok(());
    }
    let hash = format!("{:x}", Sha256::digest(id.as_bytes()));
    // A signed live event supersedes an imported example. Re-import never replaces live data.
    sqlx::query(
        "INSERT INTO supertag_v2_event_examples(source,position,received_ms,projection,event_hash,imported)
        SELECT $1,$2,$3,$4,$5,$6 WHERE EXISTS
        (SELECT 1 FROM supertag_v2_event_grants WHERE source=$1 AND examples=1)
        ON CONFLICT(source,event_hash) DO UPDATE SET
        position=excluded.position, received_ms=excluded.received_ms, projection=excluded.projection, imported=0
        WHERE excluded.imported=0",
    )
        .bind(source).bind(position).bind(occurred.unwrap_or(now)).bind(json).bind(hash)
        .bind(i64::from(occurred.is_some())).execute(&mut **tx).await?;
    sqlx::query(
        "DELETE FROM supertag_v2_event_examples WHERE source=$1 AND
        (received_ms<$2 OR position NOT IN (SELECT position FROM supertag_v2_event_examples
         WHERE source=$1 ORDER BY received_ms DESC,position DESC LIMIT 10))",
    )
    .bind(source)
    .bind(now - DEDUPE_WINDOW_MS)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

impl Store {
    pub(in crate::triggers) async fn import_examples(
        &self,
        input: ImportExamplesRequest,
    ) -> Result<ImportExamplesResponse> {
        if !(1..=10).contains(&input.examples.len()) {
            return Err(invalid("import 1 to 10 examples"));
        }
        let (mut tx, _) = self.write().await?;
        let source = get(&mut tx, &input.source, false).await?;
        if input.revision != source.revision {
            return Err(StoreError::FailedPrecondition(
                "stale source revision".into(),
            ));
        }
        let grants: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM supertag_v2_event_grants WHERE source=$1 AND examples=1",
        )
        .bind(&input.source)
        .fetch_one(&mut *tx)
        .await?;
        if grants == 0 {
            return Err(StoreError::FailedPrecondition(
                "grant example access before importing".into(),
            ));
        }
        let schema = Schema::parse(&source.data_schema)?;
        let now = self.execution_now_ms();
        for item in input.examples {
            if item.event_id.is_empty()
                || item.event_id.len() > 256
                || item.event_id.contains('\0')
                || !(now - DEDUPE_WINDOW_MS..=now).contains(&item.occurred_at_ms)
                || item.data_json.len() > supertag_protocol::MAX_TRIGGER_EVENT_BYTES
            {
                return Err(invalid(
                    "expected an event ID, timestamp within the last seven days and at most 64 KiB of data",
                ));
            }
            let data: Value = serde_json::from_str(&item.data_json)
                .map_err(|_| invalid("invalid example JSON"))?;
            if !data.is_object() {
                return Err(invalid("expected an example data object"));
            }
            let projection = schema.project(&serde_json::json!({"data":data}))?;
            let position = crate::store::increment_order(&mut tx).await?;
            sample(
                &mut tx,
                &input.source,
                position,
                now,
                &item.event_id,
                &projection,
                Some(item.occurred_at_ms),
            )
            .await?;
        }
        let available: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM supertag_v2_event_examples WHERE source=$1 AND received_ms>=$2",
        )
        .bind(&input.source)
        .bind(now - DEDUPE_WINDOW_MS)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ImportExamplesResponse {
            available: available as u32,
        })
    }
}

pub(super) async fn inspect(
    tx: &mut Transaction<'_, Any>,
    input: &SubscriptionRequest,
    schema: &Schema,
    attempt: &str,
    revision: i64,
    now: i64,
) -> Result<SubscriptionResult> {
    if input.examples == input.preview
        || input.unsubscribe
        || !input.instructions.is_empty()
        || (input.examples && !input.filter.is_empty())
    {
        return Err(invalid("expected a read-only examples or preview request"));
    }
    let predicate = input
        .preview
        .then(|| schema.predicate(&input.filter, true))
        .transpose()?;
    let mut samples = Vec::new();
    let mut hits = 0;
    let mut imported = 0_i64;
    for row in sqlx::query(
        "SELECT projection,imported,received_ms FROM supertag_v2_event_examples
        WHERE source=$1 AND received_ms>=$2 ORDER BY received_ms DESC,position DESC LIMIT 10",
    )
    .bind(&input.source)
    .bind(now - DEDUPE_WINDOW_MS)
    .fetch_all(&mut **tx)
    .await?
    {
        let mut sample: Value = serde_json::from_str(&row.try_get::<String, _>("projection")?)?;
        let historical = row.try_get::<i64, _>("imported")? != 0;
        imported += i64::from(historical);
        sample["origin"] = if historical { "imported" } else { "live" }.into();
        sample["observedAtMs"] = row.try_get::<i64, _>("received_ms")?.into();
        if let Some(p) = &predicate {
            let hit = p.matches(&sample);
            hits += usize::from(hit);
            sample["matches"] = Value::Bool(hit);
        }
        samples.push(sample);
    }
    let mut report = serde_json::json!({"source":input.source,"count":samples.len(),"untrustedExamples":samples});
    if input.preview {
        // Only aggregate evidence survives the turn, never the example bodies.
        sqlx::query(
        "INSERT INTO supertag_v2_filter_tests(attempt_id,source,revision,predicate,tested_ms,samples,matched,imported)
           VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(attempt_id,source,predicate) DO UPDATE SET
           revision=excluded.revision,tested_ms=excluded.tested_ms,samples=excluded.samples,
           matched=excluded.matched,imported=excluded.imported",
    )
           .bind(attempt).bind(&input.source).bind(revision).bind(&input.filter).bind(now)
           .bind(samples.len() as i64).bind(hits as i64).bind(imported).execute(&mut **tx).await?;
        report["matched"] = hits.into();
        report["missed"] = (samples.len() - hits).into();
    }
    Ok(SubscriptionResult {
        summary: report.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preview_uses_only_declared_example_fields() -> Result<()> {
        let schema = Schema::parse(
            r#"{
            "status":{"type":"string","enum":["completed"],"required":true,"example":true},
            "conclusion":{"type":"string","example":true},
            "internal":{"type":"boolean"}
        }"#,
        )?;
        let sample = schema.project(&json!({"data":{
            "status":"completed","conclusion":"failure","internal":true,"extra":"private"
        }}))?;
        assert_eq!(
            sample,
            json!({"data":{"status":"completed","conclusion":"failure"}})
        );
        assert!(
            schema
                .predicate(r#"$.data.conclusion == "failure""#, true)?
                .matches(&sample)
        );
        assert!(
            schema
                .predicate(
                    r#"$.data.status == "completed" && $.data.conclusion == "failure""#,
                    true
                )?
                .matches(&sample)
        );
        for hidden in [
            "$.data.internal",
            "$.data.extra",
            "$.id",
            "$.data.conclusion == false",
        ] {
            assert!(
                schema
                    .predicate(&format!("$.data.status && {hidden}"), true)
                    .is_err()
            );
        }
        assert!(
            schema
                .predicate("$.data.status && $.data.extra", false)
                .is_err()
        );
        assert!(schema.predicate("$.data.internal == true", false).is_ok());
        assert!(schema.predicate("$.data.internal == true", true).is_err());
        assert!(schema.predicate("$.data.extra == true", true).is_err());
        assert!(
            schema
                .predicate(r#"$.data.status == "failed""#, false)
                .is_err()
        );
        assert!(schema.predicate("$.data.conclusion == true", true).is_err());
        assert!(schema.project(&json!({"data":{}})).is_err());
        Ok(())
    }

    #[test]
    fn enums_must_have_values_of_the_declared_type() {
        assert!(Schema::parse(r#"{"a":{"type":"number","enum":[]}}"#).is_err());
        assert!(Schema::parse(r#"{"a":{"type":"number","enum":["1"]}}"#).is_err());
    }
}
