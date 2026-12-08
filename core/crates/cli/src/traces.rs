//! Task Attempt traces for operators: what `describe task` shows of each, `task trace`, which
//! prints one, and `task search`, which finds steps in them. A trace is read through the trace
//! store (`supertag_worker_host::traces`), so the command is the same wherever the organization
//! keeps traces; the search index is the Control Plane's.
use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    negotiation::ProtocolChannel,
    traces::{NORMALIZED, describe_store},
    v2::{
        DeleteTraceRequest, DeleteTraceResponse, GetTaskRequest, GetTraceObjectRequest,
        SearchTracesRequest, SearchTracesResponse, StoredTraceObject, TaskTrace, TraceBackend,
        TraceObject, VolumeObjectGrant, artifact_volumes_client::ArtifactVolumesClient,
        operator_client::OperatorClient,
    },
};
use supertag_worker_host::traces::{Catalog, Place, TraceStore};
use tonic::Status;

use crate::{Connection, request};

/// One Attempt's trace as `describe task` shows it: where it is kept, how much, and whether its
/// normalized form exists. Never its content.
pub(crate) fn describe(trace: &TaskTrace) -> Value {
    let bytes = |normalized: bool| -> u64 {
        trace
            .objects
            .iter()
            .filter(|object| (object.name == NORMALIZED) == normalized)
            .map(|object| object.byte_length)
            .sum()
    };
    json!({
        "attempt_id": trace.attempt_id,
        "store": describe_store(trace.backend(), &trace.volume_id),
        "holder_host_id": (!trace.holder_host_id.is_empty()).then_some(&trace.holder_host_id),
        "key_prefix": (trace.backend() != TraceBackend::Database).then_some(&trace.key_prefix),
        "harness": (!trace.harness.is_empty()).then_some(&trace.harness),
        "objects": trace.objects.len(),
        "raw_bytes": bytes(false),
        "normalized": trace.normalized,
        "normalized_bytes": bytes(true),
        "schema_version": trace.normalized.then_some(&trace.schema_version),
        "step_count": trace.normalized.then_some(trace.step_count),
        "created_at_ms": trace.created_at_ms,
        "closed_at_ms": trace.closed_at_ms,
        "indexed_steps": trace.indexed_steps,
        "index_partial": trace.index_partial,
    })
}

/// A `--since` or `--until` value: an RFC 3339 time, or a UTC date, which is its first moment.
pub(crate) fn time_ms(flag: &str, value: &str) -> Result<i64> {
    let value = value.trim();
    if let Ok(time) = chrono::DateTime::parse_from_rfc3339(value) {
        return Ok(time.timestamp_millis());
    }
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|time| time.and_utc().timestamp_millis())
        .with_context(|| {
            format!("{flag} must be an RFC 3339 time, such as 2026-12-08T09:00:00Z, or a date")
        })
}

/// What `task search` prints: each hit as a pointer to its step with a snippet, and where the
/// next page starts.
fn found(response: &SearchTracesResponse) -> Value {
    json!({
        "hits": response.hits.iter().map(|hit| json!({
            "tag_id": hit.tag_id,
            "session_id": hit.session_id,
            "task_id": hit.task_id,
            "attempt_id": hit.attempt_id,
            "trajectory_id": (!hit.trajectory_id.is_empty()).then_some(&hit.trajectory_id),
            "step": hit.step,
            "source": hit.source,
            "harness": (!hit.harness.is_empty()).then_some(&hit.harness),
            "at_ms": hit.at_ms,
            "snippet": hit.snippet,
        })).collect::<Vec<_>>(),
        "next_before": response.next_before,
    })
}

/// `supertag task search`: the indexed steps of stored traces that match, newest first.
pub(crate) async fn search(connection: Connection, search: SearchTracesRequest) -> Result<()> {
    let (channel, token) = crate::connect_operator(connection).await?;
    let response = ArtifactVolumesClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
        .search_traces(request(search, &token)?)
        .await
        .map_err(|error| match error.code() {
            tonic::Code::Unimplemented => anyhow::anyhow!(
                "this Control Plane keeps no search index of traces: it is older than this CLI (see `supertag get server`)"
            ),
            _ => error.into(),
        })?
        .into_inner();
    crate::terminal::print_json(&found(&response))?;
    Ok(())
}

/// The Control Plane's record of one Attempt's trace, as an operator: it reads and deletes, and
/// writes nothing.
struct OperatorCatalog {
    channel: ProtocolChannel,
    token: String,
    trace: TaskTrace,
}

impl OperatorCatalog {
    fn client(&self) -> ArtifactVolumesClient<ProtocolChannel> {
        ArtifactVolumesClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    fn signed<T>(&self, message: T, bytes: u64) -> Result<tonic::Request<T>, Status> {
        let mut signed = request(message, &self.token)
            .map_err(|_| Status::internal("invalid operator request"))?;
        signed.set_timeout(deadline(bytes));
        Ok(signed)
    }
}

fn read_only<T>() -> Result<T, Status> {
    Err(Status::permission_denied(
        "only the Worker of a running Task Attempt writes its trace",
    ))
}

#[tonic::async_trait]
impl Catalog for OperatorCatalog {
    async fn record(&self, _: &TraceObject, _: (u32, u32), _: &[u8]) -> Result<(), Status> {
        read_only()
    }

    async fn grant(&self, _: &TraceObject) -> Result<VolumeObjectGrant, Status> {
        read_only()
    }

    async fn find(&self, object: &TraceObject, part: u32) -> Result<StoredTraceObject, Status> {
        Ok(self
            .client()
            .get_trace_object(
                self.signed(
                    GetTraceObjectRequest {
                        attempt_id: self.trace.attempt_id.clone(),
                        name: object.name.clone(),
                        segment: object.segment,
                        part,
                    },
                    object
                        .byte_length
                        .min(supertag_protocol::traces::MAX_SEGMENT_BYTES as u64),
                )?,
            )
            .await?
            .into_inner())
    }

    async fn list(&self) -> Result<Vec<TraceObject>, Status> {
        Ok(self.trace.objects.clone())
    }

    async fn forget(&self) -> Result<DeleteTraceResponse, Status> {
        Ok(self
            .client()
            .delete_trace(self.signed(
                DeleteTraceRequest {
                    attempt_id: self.trace.attempt_id.clone(),
                },
                0,
            )?)
            .await?
            .into_inner())
    }
}

/// How long one trace call may take: ten seconds, and one more for each 64 KiB it carries, so a
/// large segment over a slow link is not cut off the way a small call's deadline would cut it.
fn deadline(bytes: u64) -> Duration {
    Duration::from_secs(10 + bytes / (64 * 1024))
}

/// How many segments `task trace` reads at once. Each is a call, so on a distant Control Plane
/// a trace of many segments takes their round trips divided by this.
const CONCURRENT_SEGMENTS: usize = 8;

/// The store that holds `trace`, for an operator on this machine. `host_storage` is the artifact
/// storage of a Worker Host here; without it, the local services' host of the holder's name is
/// tried.
pub(crate) fn open(
    channel: ProtocolChannel,
    token: &str,
    trace: TaskTrace,
    host_storage: Option<PathBuf>,
) -> Result<Box<dyn TraceStore>> {
    let host_storage = host_storage.or_else(|| {
        let local = supertag_local_state::state_directory(None)
            .ok()?
            .join("hosts")
            .join(&trace.holder_host_id)
            .join("artifacts");
        (!trace.holder_host_id.is_empty() && local.is_dir()).then_some(local)
    });
    let place = Place {
        backend: trace.backend(),
        key_prefix: trace.key_prefix.clone(),
        volumes: Arc::default(),
        host_storage,
    };
    Ok(supertag_worker_host::traces::open(
        Box::new(OperatorCatalog {
            channel,
            token: token.to_owned(),
            trace,
        }),
        place,
    )?)
}

/// `supertag task trace`: prints an Attempt's normalized trace, or its harness's own records.
pub(crate) async fn print(
    connection: Connection,
    task_id: String,
    attempt: Option<String>,
    raw: bool,
    host_storage: Option<PathBuf>,
) -> Result<()> {
    let (channel, token) = crate::connect_operator(connection).await?;
    let task = OperatorClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
        .get_task(request(GetTaskRequest { task_id }, &token)?)
        .await?
        .into_inner();
    let trace = match &attempt {
        Some(attempt) => task
            .traces
            .iter()
            .find(|trace| trace.attempt_id == *attempt)
            .with_context(|| format!("Task Attempt {attempt} of this Task stored no trace"))?,
        // The Task's latest Attempt that stored one.
        None => task.traces.last().context(
            "this Task stored no trace: its turn ran before traces were kept, or on a harness that keeps none",
        )?,
    }
    .clone();
    if !raw && !trace.normalized {
        bail!(
            "Task Attempt {} left no normalized trace; print its harness's own records with --raw",
            trace.attempt_id
        );
    }
    let store = open(channel, &token, trace.clone(), host_storage)?;
    let objects: Vec<TraceObject> = store
        .list()
        .await?
        .into_iter()
        .filter(|object| (object.name == NORMALIZED) != raw)
        .collect();
    // Read ahead, print in order.
    let mut segments = futures_util::stream::iter(objects.iter())
        .map(|object| {
            let store = &store;
            async move { (object, store.get(object).await) }
        })
        .buffered(CONCURRENT_SEGMENTS);
    while let Some((object, bytes)) = segments.next().await {
        let bytes = bytes?.with_context(|| {
            format!(
                "segment {} of {} is missing from the trace store ({})",
                object.segment,
                object.name,
                describe_store(trace.backend(), &trace.volume_id)
            )
        })?;
        out!("{}", String::from_utf8_lossy(&bytes));
    }
    if !raw {
        outln!();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_larger_segment_gets_a_longer_deadline() {
        assert_eq!(deadline(0), Duration::from_secs(10));
        assert_eq!(deadline(768 * 1024), Duration::from_secs(22));
    }

    #[test]
    fn a_search_prints_pointers_with_snippets_and_takes_times_or_dates() {
        let response = SearchTracesResponse {
            hits: vec![supertag_protocol::v2::TraceSearchHit {
                tag_id: "lead".into(),
                session_id: "conversation/1".into(),
                task_id: "task-1".into(),
                attempt_id: "attempt-1".into(),
                trajectory_id: String::new(),
                step: 7,
                source: "agent".into(),
                harness: "codex".into(),
                at_ms: 1_796_083_260_000,
                snippet: "Renewing the lease before the sweep".into(),
            }],
            next_before: Some(8192),
        };
        assert_eq!(
            found(&response),
            json!({
                "hits": [{
                    "tag_id": "lead",
                    "session_id": "conversation/1",
                    "task_id": "task-1",
                    "attempt_id": "attempt-1",
                    "trajectory_id": null,
                    "step": 7,
                    "source": "agent",
                    "harness": "codex",
                    "at_ms": 1_796_083_260_000_i64,
                    "snippet": "Renewing the lease before the sweep",
                }],
                "next_before": 8192,
            })
        );
        assert_eq!(
            time_ms("--since", "2026-12-01T00:00:00Z").unwrap(),
            1_796_083_200_000
        );
        assert_eq!(time_ms("--since", "2026-12-01").unwrap(), 1_796_083_200_000);
        assert!(
            time_ms("--until", "yesterday")
                .unwrap_err()
                .to_string()
                .contains("--until must be")
        );
    }

    #[test]
    fn describe_task_shows_where_a_trace_is_kept_and_how_much_never_its_content() {
        let object = |name: &str, segment: u32, byte_length: u64| TraceObject {
            name: name.into(),
            segment,
            byte_length,
            sha256: "c".repeat(64),
        };
        let trace = TaskTrace {
            attempt_id: "attempt-1".into(),
            backend: TraceBackend::Host.into(),
            holder_host_id: "laptop".into(),
            key_prefix: "tags/aa/sessions/bb/traces/attempt-1".into(),
            harness: "codex".into(),
            normalized: true,
            schema_version: "ATIF-v1.8".into(),
            step_count: 9,
            created_at_ms: 1_700_000_000_000,
            closed_at_ms: Some(1_700_000_060_000),
            indexed_steps: 9,
            index_partial: true,
            objects: vec![
                object("raw/main.jsonl", 0, 700),
                object("raw/main.jsonl", 1, 300),
                object(NORMALIZED, 0, 2048),
            ],
            ..Default::default()
        };
        assert_eq!(
            describe(&trace),
            json!({
                "attempt_id": "attempt-1",
                "store": "host",
                "holder_host_id": "laptop",
                "key_prefix": "tags/aa/sessions/bb/traces/attempt-1",
                "harness": "codex",
                "objects": 3,
                "raw_bytes": 1000,
                "normalized": true,
                "normalized_bytes": 2048,
                "schema_version": "ATIF-v1.8",
                "step_count": 9,
                "created_at_ms": 1_700_000_000_000_i64,
                "closed_at_ms": 1_700_000_060_000_i64,
                "indexed_steps": 9,
                "index_partial": true,
            })
        );
        // The database store has no holder or key, and a crashed adapter leaves raw records only.
        let shown = describe(&TaskTrace {
            backend: TraceBackend::Database.into(),
            holder_host_id: String::new(),
            normalized: false,
            closed_at_ms: None,
            objects: vec![object("raw/main.jsonl", 0, 700)],
            ..trace.clone()
        });
        assert_eq!(shown["store"], "database");
        for absent in [
            "holder_host_id",
            "key_prefix",
            "schema_version",
            "step_count",
            "closed_at_ms",
        ] {
            assert!(shown[absent].is_null(), "{absent}");
        }
        assert_eq!(
            (&shown["normalized"], &shown["normalized_bytes"]),
            (&json!(false), &json!(0))
        );
        assert_eq!(
            describe(&TaskTrace {
                backend: TraceBackend::Volume.into(),
                volume_id: "vault".into(),
                ..trace
            })["store"],
            "volume vault"
        );
    }
}
