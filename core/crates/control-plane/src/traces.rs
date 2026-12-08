//! The trace of each Task Attempt: what its harness reasoned, called, and said, shipped by its
//! Worker as ordered segments of the harness's own records and of their normalized form.
//!
//! The organization keeps traces in one store ([`Store::with_trace_store`]): this database, a
//! Volume, or the artifact storage of the Worker Host that ran the Attempt. Whichever it is, the
//! Control Plane keeps one record per Attempt and one row per segment; only the database store
//! keeps the segments' bytes here. That is a deliberate exception, for traces only, to the rule
//! that the Control Plane stores no files.
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{traces, v2::*};

use crate::{
    HostAuthority, Store, StoreError,
    policy::operator,
    store::{Result, invalid, name},
};

/// The most parts the database store keeps one object in: a normalized trace of 32 MiB.
const MAX_PARTS: u32 = (traces::MAX_NORMALIZED_BYTES / traces::MAX_SEGMENT_BYTES) as u32 + 1;

fn backend(row: &AnyRow) -> Result<TraceBackend> {
    Ok(TraceBackend::try_from(row.try_get::<i64, _>("backend")? as i32).unwrap_or_default())
}

fn object(row: &AnyRow) -> Result<TraceObject> {
    Ok(TraceObject {
        name: row.try_get("name")?,
        segment: row.try_get::<i64, _>("segment")? as u32,
        byte_length: row.try_get::<i64, _>("byte_length")? as u64,
        sha256: row.try_get("sha256")?,
    })
}

fn checked(input: Option<&TraceObject>) -> Result<&TraceObject> {
    input
        .filter(|object| traces::valid_object(object))
        .ok_or_else(|| {
            invalid("a trace object needs a name, a segment number, a size within its limit, and a SHA-256")
        })
}

/// The running Attempt's trace record, made on its first segment in the store the organization
/// keeps traces in now. A record keeps the store it was made in.
async fn record_in(
    tx: &mut Transaction<'_, Any>,
    host: &HostAuthority,
    store: &TraceStore,
    (task, attempt_id): (&Task, &str),
    now: i64,
) -> Result<AnyRow> {
    let harness = task
        .attempt_execution
        .as_ref()
        .and_then(|execution| supertag_protocol::checkpoint_harness(execution.harness_kind()))
        .unwrap_or_default();
    let holder = (store.backend() == TraceBackend::Host).then(|| host.id());
    let volume = (store.backend() == TraceBackend::Volume).then_some(store.volume_id.as_str());
    sqlx::query(
        "INSERT INTO supertag_v2_task_traces
            (attempt_id,task_id,tag_id,session_id,backend,volume_id,holder_host_id,key_prefix,harness,created_at_ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT(attempt_id) DO NOTHING",
    )
    .bind(attempt_id)
    .bind(&task.task_id)
    .bind(&task.tag_id)
    .bind(&task.session_id)
    .bind(store.backend as i64)
    .bind(volume)
    .bind(holder)
    .bind(traces::key_prefix(&task.tag_id, &task.session_id, attempt_id))
    .bind(harness)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(
        sqlx::query("SELECT * FROM supertag_v2_task_traces WHERE attempt_id=$1")
            .bind(attempt_id)
            .fetch_one(&mut **tx)
            .await?,
    )
}

/// The complete objects of a trace, by name and then segment number. An object the database
/// store holds in parts is complete once every part has arrived.
const COMPLETE: &str = "SELECT name,segment,byte_length,sha256 FROM supertag_v2_task_trace_objects
    WHERE attempt_id=$1 GROUP BY name,segment,byte_length,sha256
    HAVING COUNT(*)=MAX(parts) ORDER BY name,segment";

/// Records one object, or one part of it with its bytes for the database store. The same part
/// again is answered alike; other bytes under its name and number are refused.
async fn put_in(
    tx: &mut Transaction<'_, Any>,
    attempt_id: &str,
    object: &TraceObject,
    (part, parts): (u32, u32),
    content: Option<&[u8]>,
) -> Result<()> {
    let prior: Option<String> = sqlx::query_scalar(
        "SELECT sha256 FROM supertag_v2_task_trace_objects
         WHERE attempt_id=$1 AND name=$2 AND segment=$3 AND part=$4",
    )
    .bind(attempt_id)
    .bind(&object.name)
    .bind(i64::from(object.segment))
    .bind(i64::from(part))
    .fetch_optional(&mut **tx)
    .await?;
    match prior {
        Some(sha256) if sha256 == object.sha256 => return Ok(()),
        Some(_) => {
            return Err(StoreError::Conflict(
                "the trace already holds other bytes for this object".into(),
            ));
        }
        None => {}
    }
    sqlx::query(
        "INSERT INTO supertag_v2_task_trace_objects (attempt_id,name,segment,part,parts,byte_length,sha256,content)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(attempt_id)
    .bind(&object.name)
    .bind(i64::from(object.segment))
    .bind(i64::from(part))
    .bind(i64::from(parts))
    .bind(object.byte_length as i64)
    .bind(&object.sha256)
    .bind(content.map(<[u8]>::to_vec))
    .execute(&mut **tx)
    .await?;
    if content.is_none() || parts == 1 {
        return Ok(());
    }
    // The last part to arrive completes the object: its parts must add up to it, and agree on
    // what it is.
    let row = sqlx::query(
        "SELECT COUNT(*) AS arrived, CAST(COALESCE(SUM(LENGTH(content)),0) AS BIGINT) AS bytes,
                COUNT(DISTINCT sha256) AS digests, MIN(parts) AS fewest, MAX(parts) AS most
         FROM supertag_v2_task_trace_objects WHERE attempt_id=$1 AND name=$2 AND segment=$3",
    )
    .bind(attempt_id)
    .bind(&object.name)
    .bind(i64::from(object.segment))
    .fetch_one(&mut **tx)
    .await?;
    let consistent = row.try_get::<i64, _>("digests")? == 1
        && row.try_get::<i64, _>("fewest")? == i64::from(parts)
        && row.try_get::<i64, _>("most")? == i64::from(parts);
    let complete = row.try_get::<i64, _>("arrived")? == i64::from(parts);
    if !consistent || (complete && row.try_get::<i64, _>("bytes")? as u64 != object.byte_length) {
        return Err(invalid(
            "the object's parts do not add up to its size, or disagree on what it is",
        ));
    }
    Ok(())
}

/// Records one segment of a running Attempt's trace on the Volume the organization keeps traces
/// on, for `VolumeObjects.Grant`: the Volume, the segment's key, and its bytes' reference.
pub(crate) async fn grant_in(
    tx: &mut Transaction<'_, Any>,
    host: &HostAuthority,
    store: &TraceStore,
    (task, attempt_id): (&Task, &str),
    input: &VolumeObjectGrantRequest,
    now: i64,
) -> Result<(String, String, BlobReference)> {
    let object = checked(input.trace_object.as_ref())?;
    let record = record_in(tx, host, store, (task, attempt_id), now).await?;
    if backend(&record)? != TraceBackend::Volume {
        return Err(StoreError::FailedPrecondition(
            "this Attempt's trace is not kept on a Volume".into(),
        ));
    }
    put_in(tx, attempt_id, object, (0, 1), None).await?;
    Ok((
        record
            .try_get::<Option<String>, _>("volume_id")?
            .unwrap_or_default(),
        traces::object_key(
            &record.try_get::<String, _>("key_prefix")?,
            &object.name,
            object.segment,
        ),
        BlobReference {
            sha256: object.sha256.clone(),
            byte_length: object.byte_length,
        },
    ))
}

/// The traces of the Task's Attempts, oldest first, each with its segments: two reads, whatever
/// the number of Attempts.
pub(crate) async fn for_task(pool: &sqlx::Pool<Any>, task_id: &str) -> Result<Vec<TaskTrace>> {
    let (rows, objects) = tokio::try_join!(
        sqlx::query(
            "SELECT * FROM supertag_v2_task_traces WHERE task_id=$1 ORDER BY created_at_ms,attempt_id",
        )
        .bind(task_id)
        .fetch_all(pool),
        sqlx::query(
            "SELECT o.attempt_id,o.name,o.segment,o.byte_length,o.sha256
             FROM supertag_v2_task_trace_objects o
             JOIN supertag_v2_task_traces t ON t.attempt_id=o.attempt_id
             WHERE t.task_id=$1 GROUP BY o.attempt_id,o.name,o.segment,o.byte_length,o.sha256
             HAVING COUNT(*)=MAX(o.parts) ORDER BY o.attempt_id,o.name,o.segment",
        )
        .bind(task_id)
        .fetch_all(pool),
    )?;
    let mut by_attempt: std::collections::HashMap<String, Vec<TraceObject>> =
        std::collections::HashMap::new();
    for row in &objects {
        by_attempt
            .entry(row.try_get("attempt_id")?)
            .or_default()
            .push(object(row)?);
    }
    let mut found = Vec::with_capacity(rows.len());
    for row in &rows {
        let attempt_id: String = row.try_get("attempt_id")?;
        found.push(trace(
            row,
            by_attempt.remove(&attempt_id).unwrap_or_default(),
        )?);
    }
    Ok(found)
}

/// A trace's record with `objects`.
fn trace(row: &AnyRow, objects: Vec<TraceObject>) -> Result<TaskTrace> {
    Ok(TaskTrace {
        objects,
        attempt_id: row.try_get("attempt_id")?,
        backend: backend(row)?.into(),
        volume_id: row
            .try_get::<Option<String>, _>("volume_id")?
            .unwrap_or_default(),
        holder_host_id: row
            .try_get::<Option<String>, _>("holder_host_id")?
            .unwrap_or_default(),
        key_prefix: row.try_get("key_prefix")?,
        harness: row.try_get("harness")?,
        normalized: row.try_get::<i64, _>("normalized")? != 0,
        schema_version: row.try_get("schema_version")?,
        step_count: row.try_get::<i64, _>("step_count")? as u32,
        created_at_ms: row.try_get("created_at_ms")?,
        closed_at_ms: row.try_get("closed_at_ms")?,
        indexed_steps: row.try_get::<i64, _>("indexed_steps")? as u32,
        index_partial: row.try_get::<i64, _>("index_partial")? != 0,
    })
}

/// The record of the trace a Tag reads of one of its Tasks: the named Attempt's, or with no
/// name the latest Attempt's that stored one. Whether the Tag may read the Task is the
/// caller's to decide first, from the Task.
pub(crate) async fn of_task_in(
    tx: &mut Transaction<'_, Any>,
    task_id: &str,
    attempt_id: &str,
) -> Result<Option<AnyRow>> {
    let named = if attempt_id.is_empty() {
        ""
    } else {
        " AND attempt_id=$2"
    };
    let sql = format!(
        "SELECT * FROM supertag_v2_task_traces WHERE task_id=$1{named}
         ORDER BY created_at_ms DESC, attempt_id DESC LIMIT 1"
    );
    let mut query = sqlx::query(&sql).bind(task_id);
    if !attempt_id.is_empty() {
        query = query.bind(attempt_id);
    }
    Ok(query.fetch_optional(&mut **tx).await?)
}

/// What `read_turn` says of a Task's trace: that its latest Attempt that stored one has it, and
/// how many steps its normalized form holds.
pub(crate) async fn turn_in(
    tx: &mut Transaction<'_, Any>,
    task_id: &str,
) -> Result<Option<TagTurnTrace>> {
    of_task_in(tx, task_id, "")
        .await?
        .map(|record| {
            Ok(TagTurnTrace {
                attempt_id: record.try_get("attempt_id")?,
                normalized: record.try_get::<i64, _>("normalized")? != 0,
                step_count: record.try_get::<i64, _>("step_count")? as u32,
            })
        })
        .transpose()
}

/// A trace's record and its normalized form for a reader of steps: part `part` of its bytes
/// from the database store, or where a Volume or a Worker Host keeps it. `None` when the
/// adapter left no normalized form. The harness's own records are never returned.
pub(crate) async fn normalized_in(
    tx: &mut Transaction<'_, Any>,
    record: &AnyRow,
    part: u32,
) -> Result<(TaskTrace, Option<StoredTraceObject>)> {
    if record.try_get::<i64, _>("normalized")? == 0 {
        return Ok((trace(record, vec![])?, None));
    }
    let stored = stored_in(tx, record, (traces::NORMALIZED, 0, part)).await?;
    Ok((
        trace(record, stored.object.iter().cloned().collect())?,
        Some(stored),
    ))
}

/// One object of the trace `record` is of: its bytes from the database store, or where a
/// Volume or a Worker Host keeps them.
async fn stored_in(
    connection: &mut sqlx::AnyConnection,
    record: &AnyRow,
    (name, segment, part): (&str, u32, u32),
) -> Result<StoredTraceObject> {
    let row = sqlx::query(
        "SELECT * FROM supertag_v2_task_trace_objects
         WHERE attempt_id=$1 AND name=$2 AND segment=$3 AND part=$4",
    )
    .bind(record.try_get::<String, _>("attempt_id")?)
    .bind(name)
    .bind(i64::from(segment))
    .bind(i64::from(part))
    .fetch_optional(&mut *connection)
    .await?
    .ok_or_else(|| StoreError::NotFound("the trace has no such segment".into()))?;
    let found = object(&row)?;
    let backend = backend(record)?;
    let key = traces::object_key(
        &record.try_get::<String, _>("key_prefix")?,
        &found.name,
        found.segment,
    );
    let volume = match record.try_get::<Option<String>, _>("volume_id")? {
        Some(id) => Some(
            sqlx::query("SELECT volume_id,source,revision FROM supertag_v2_artifact_volumes WHERE volume_id=$1 AND deleted=0")
                .bind(&id)
                .fetch_optional(&mut *connection)
                .await?
                .map(|row| -> Result<ArtifactVolume> {
                    Ok(ArtifactVolume {
                        volume_id: row.try_get("volume_id")?,
                        source: row.try_get("source")?,
                        revision: row.try_get::<i64, _>("revision")? as u64,
                    })
                })
                .transpose()?
                .ok_or_else(|| {
                    StoreError::FailedPrecondition(format!(
                        "Volume {id}, which holds the trace, is no longer registered"
                    ))
                })?,
        ),
        None => None,
    };
    Ok(StoredTraceObject {
        object: Some(found),
        backend: backend.into(),
        content: row
            .try_get::<Option<Vec<u8>>, _>("content")?
            .unwrap_or_default(),
        volume,
        presigned: None,
        key: if backend == TraceBackend::Database {
            String::new()
        } else {
            key
        },
        holder_host_id: record
            .try_get::<Option<String>, _>("holder_host_id")?
            .unwrap_or_default(),
        parts: row.try_get::<i64, _>("parts")? as u32,
    })
}

impl Store {
    /// Keeps the organization's traces in `store` from now on. A trace already begun stays in
    /// the store it began in.
    pub fn with_trace_store(mut self, store: TraceStore) -> Self {
        // This Control Plane keeps a search index whichever store holds the traces.
        self.trace_store = TraceStore {
            search_index: true,
            ..store
        };
        self
    }

    /// Where the organization keeps traces.
    pub fn trace_store(&self) -> &TraceStore {
        &self.trace_store
    }

    /// Stores one segment of a running Attempt's trace in the database store, or records one
    /// its host wrote to its own artifact storage. Only the host that holds the Attempt's lease
    /// may: one that lost it is refused.
    pub async fn put_trace_object(
        &self,
        host: &HostAuthority,
        input: &PutTraceObjectRequest,
    ) -> Result<PutTraceObjectResponse> {
        let attempt = input
            .attempt
            .as_ref()
            .ok_or_else(|| invalid("a trace segment names its Attempt"))?;
        let object = checked(input.object.as_ref())?;
        let now = self.execution_now_ms();
        let (mut tx, _) = self.write().await?;
        let row = crate::store::owned(
            &mut tx,
            host,
            &attempt.task_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        crate::artifact_captures::running(&row, now)?;
        let task = crate::store::task_row(&row)?;
        let record = record_in(
            &mut tx,
            host,
            &self.trace_store,
            (&task, &attempt.attempt_id),
            now,
        )
        .await?;
        // Only the database store takes bytes, and only it splits an object across calls.
        let parts = input.parts.max(1);
        let whole = parts == 1 && input.part == 0;
        let content = match backend(&record)? {
            TraceBackend::Database => {
                use sha2::Digest as _;
                let fits = (1..=traces::MAX_SEGMENT_BYTES).contains(&input.content.len());
                let exact = input.content.len() as u64 == object.byte_length
                    && format!("{:x}", sha2::Sha256::digest(&input.content)) == object.sha256;
                if input.part >= parts
                    || parts > MAX_PARTS
                    || !fits
                    || (whole && !exact)
                    || (!whole && input.content.len() as u64 >= object.byte_length)
                {
                    return Err(invalid(
                        "the object's bytes differ from its size and SHA-256, or its parts are not parts of it",
                    ));
                }
                Some(input.content.as_slice())
            }
            TraceBackend::Host if input.content.is_empty() && whole => None,
            TraceBackend::Host => {
                return Err(invalid(
                    "this Attempt's trace is kept on its Worker Host, which sends no bytes",
                ));
            }
            _ => {
                return Err(StoreError::FailedPrecondition(
                    "this Attempt's trace is kept on a Volume; write the object under its Volume grant".into(),
                ));
            }
        };
        put_in(
            &mut tx,
            &attempt.attempt_id,
            object,
            (input.part, parts),
            content,
        )
        .await?;
        tx.commit().await?;
        Ok(PutTraceObjectResponse {
            key_prefix: record.try_get("key_prefix")?,
        })
    }

    /// Records that the Attempt's Worker finished shipping its trace, and what the normalized
    /// form holds. An Attempt that stored no segment has no trace to close.
    pub async fn close_trace(
        &self,
        host: &HostAuthority,
        input: &CloseTraceRequest,
    ) -> Result<CloseTraceResponse> {
        let attempt = input
            .attempt
            .as_ref()
            .ok_or_else(|| invalid("closing a trace names its Attempt"))?;
        crate::store::text("schema version", &input.schema_version, 64)?;
        let now = self.execution_now_ms();
        let (mut tx, _) = self.write().await?;
        let row = crate::store::owned(
            &mut tx,
            host,
            &attempt.task_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        crate::artifact_captures::running(&row, now)?;
        sqlx::query(
            "UPDATE supertag_v2_task_traces SET normalized=$1, schema_version=$2, step_count=$3, closed_at_ms=$4
             WHERE attempt_id=$5",
        )
        .bind(i64::from(input.normalized))
        .bind(&input.schema_version)
        .bind(i64::from(input.step_count))
        .bind(now)
        .bind(&attempt.attempt_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(CloseTraceResponse {})
    }

    /// One segment of an Attempt's trace for an operator: its bytes from the database store, or
    /// where a Volume or a Worker Host keeps them.
    pub async fn get_trace_object(
        &self,
        principal: &str,
        input: &GetTraceObjectRequest,
    ) -> Result<StoredTraceObject> {
        operator(principal)?;
        name("Attempt ID", &input.attempt_id)?;
        // Reads only, outside a transaction: a trace is read one segment per call, so each
        // call's round trips to the database add up over the trace.
        let mut connection = self.pool.acquire().await?;
        let record = sqlx::query("SELECT * FROM supertag_v2_task_traces WHERE attempt_id=$1")
            .bind(&input.attempt_id)
            .fetch_optional(&mut *connection)
            .await?
            .ok_or_else(|| StoreError::NotFound("the trace has no such segment".into()))?;
        stored_in(
            &mut connection,
            &record,
            (&input.name, input.segment, input.part),
        )
        .await
    }

    /// Deletes an Attempt's trace record and segments. A Volume's objects are queued for
    /// deletion as its other objects are; a host's files are named for whoever can remove them.
    /// Deleting a trace that is already gone succeeds.
    pub async fn delete_trace(
        &self,
        principal: &str,
        input: &DeleteTraceRequest,
    ) -> Result<DeleteTraceResponse> {
        operator(principal)?;
        name("Attempt ID", &input.attempt_id)?;
        let (mut tx, _) = self.write().await?;
        let host_keys = delete_in(&mut tx, &input.attempt_id).await?;
        tx.commit().await?;
        Ok(DeleteTraceResponse { host_keys })
    }
}

/// Deletes one Attempt's trace, and returns the keys of the files a Worker Host still holds.
pub(crate) async fn delete_in(
    tx: &mut Transaction<'_, Any>,
    attempt_id: &str,
) -> Result<Vec<String>> {
    let Some(record) = sqlx::query("SELECT * FROM supertag_v2_task_traces WHERE attempt_id=$1")
        .bind(attempt_id)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(vec![]);
    };
    let prefix: String = record.try_get("key_prefix")?;
    let rows = sqlx::query(COMPLETE)
        .bind(attempt_id)
        .fetch_all(&mut **tx)
        .await?;
    let mut host_keys = Vec::new();
    for row in &rows {
        let object = object(row)?;
        let key = traces::object_key(&prefix, &object.name, object.segment);
        match backend(&record)? {
            TraceBackend::Volume => {
                crate::volume_garbage::queue_trace_object_in(
                    tx,
                    (
                        &record.try_get::<String, _>("tag_id")?,
                        &record.try_get::<String, _>("session_id")?,
                    ),
                    &record
                        .try_get::<Option<String>, _>("volume_id")?
                        .unwrap_or_default(),
                    &key,
                    &BlobReference {
                        sha256: object.sha256,
                        byte_length: object.byte_length,
                    },
                )
                .await?;
            }
            TraceBackend::Host => host_keys.push(key),
            _ => {}
        }
    }
    // The search index goes with the trace it points into.
    for table in [
        "supertag_v2_trace_steps",
        "supertag_v2_task_trace_objects",
        "supertag_v2_task_traces",
    ] {
        sqlx::query(&format!("DELETE FROM {table} WHERE attempt_id=$1"))
            .bind(attempt_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(host_keys)
}
