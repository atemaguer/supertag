//! The Control Plane's record of each Attempt's trace, in whichever store the organization
//! keeps traces: one record per Attempt and one row per segment, with the segment's bytes only
//! for the database store. A segment is put once, only under a live lease; operators read and
//! delete; a Session's later turns and a Run's later Attempts keep their own traces.
mod support;
use sha2::Digest;
use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:run-traces";

/// Sends `tag` a message in the operator's conversation and runs it on `host`.
async fn turn(store: &Store, host: &HostAuthority, tag: &str, text: &str) -> InspectAttemptRequest {
    let run = store
        .send_message(
            OP,
            &SendMessageRequest {
                tag_id: tag.into(),
                text: text.into(),
                operation_id: Uuid::new_v4().to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .run
        .unwrap();
    let assignment = store
        .claim_run_waiting(
            host,
            &ClaimRunRequest {
                operation_id: Uuid::new_v4().to_string(),
                harness_kind: HarnessKind::Codex.into(),
                execution_profile: Some(HarnessExecutionProfile {
                    volumes: vec![VolumeMapping {
                        volume_id: "vault".into(),
                        source: "file:///srv/vault".into(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
            std::time::Duration::ZERO,
        )
        .await
        .unwrap()
        .expect("the host takes the turn at once");
    assert_eq!(assignment.run.as_ref().unwrap().run_id, run.run_id);
    let attempt = InspectAttemptRequest {
        run_id: run.run_id,
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    attempt
}

fn object(name: &str, segment: u32, bytes: &[u8]) -> TraceObject {
    TraceObject {
        name: name.into(),
        segment,
        byte_length: bytes.len() as u64,
        sha256: format!("{:x}", sha2::Sha256::digest(bytes)),
    }
}

fn put(
    attempt: &InspectAttemptRequest,
    object: TraceObject,
    content: &[u8],
) -> PutTraceObjectRequest {
    PutTraceObjectRequest {
        attempt: Some(attempt.clone()),
        object: Some(object),
        content: content.to_vec(),
        ..Default::default()
    }
}

fn grant(attempt: &InspectAttemptRequest, object: TraceObject) -> VolumeObjectGrantRequest {
    VolumeObjectGrantRequest {
        attempt: Some(attempt.clone()),
        purpose: VolumeObjectPurpose::TraceObject.into(),
        access: VolumeAccess::Write.into(),
        trace_object: Some(object),
        ..Default::default()
    }
}

fn read(attempt: &InspectAttemptRequest, name: &str, segment: u32) -> GetTraceObjectRequest {
    GetTraceObjectRequest {
        attempt_id: attempt.attempt_id.clone(),
        name: name.into(),
        segment,
        part: 0,
    }
}

async fn finish(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) {
    store
        .finish_run(
            host,
            &FinishRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                result: "Done".into(),
                succeeded: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

const RAW: &str = "raw/main.jsonl";
const FIRST: &[u8] = b"{\"n\":1}\n";
const SECOND: &[u8] = b"{\"n\":2}\n";
/// A normalized trace over two calls' worth: 768 KiB twice, and a little more.
const ATIF: &[u8] = &[b'y'; 2 * 768 * 1024 + 9];

async fn exercise(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_artifact_volume(
            OP,
            &PutArtifactVolumeRequest {
                operation_id: "register".into(),
                volume_id: "vault".into(),
                source: "file:///srv/vault".into(),
                expected_revision: 0,
            },
        )
        .await
        .unwrap();
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "local".into(),
            instructions: "Keep the work".into(),
            harness_kind: HarnessKind::Codex.into(),
            allowed_actions: vec!["files:read".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    let laptop = support::register_host(&store, "laptop").await;
    let server = support::register_host(&store, "server").await;

    // The database is where traces go unless the organization says otherwise, and a turn that
    // stored nothing has no trace.
    assert_eq!(store.trace_store().backend(), TraceBackend::Database);
    let first = turn(&store, &laptop, "local", "Start the change").await;
    let delivered = store.read_run(OP, &first.run_id).await.unwrap();
    let proof = delivered.provenance.unwrap();
    assert_eq!(proof.attempt_hosts[&first.attempt_id], "laptop");
    assert!(proof.own_direct_input_id.is_some());
    // Even a principal with administrative read access cannot claim someone else's input.
    if let Ok(other) = store.read_run("operator:other", &first.run_id).await {
        assert!(other.provenance.unwrap().own_direct_input_id.is_none());
    }
    assert!(
        store
            .read_run("client:unrelated", &first.run_id)
            .await
            .is_err()
    );

    assert_eq!(store.get_run(&first.run_id).await.unwrap().traces, vec![]);

    // The Worker ships segments as the turn runs. Each is stored once: the same bytes again are
    // accepted, other bytes under the same name and number are not.
    for (segment, bytes) in [(0, FIRST), (1, SECOND)] {
        store
            .put_trace_object(&laptop, &put(&first, object(RAW, segment, bytes), bytes))
            .await
            .unwrap();
    }
    store
        .put_trace_object(&laptop, &put(&first, object(RAW, 1, SECOND), SECOND))
        .await
        .unwrap();
    assert!(matches!(
        store
            .put_trace_object(&laptop, &put(&first, object(RAW, 1, FIRST), FIRST))
            .await,
        Err(StoreError::Conflict(_))
    ));
    // A segment needs a trace object's name, a size within 768 KiB, and bytes that match it.
    let big = vec![b'x'; supertag_protocol::traces::MAX_SEGMENT_BYTES + 1];
    for invalid in [
        put(&first, object("raw/../main.jsonl", 0, FIRST), FIRST),
        put(&first, object("notes.txt", 0, FIRST), FIRST),
        put(&first, object(RAW, 2, &big), &big),
        put(&first, object(RAW, 2, FIRST), SECOND),
        put(&first, object(RAW, 2, FIRST), b""),
        PutTraceObjectRequest {
            object: None,
            ..put(&first, object(RAW, 2, FIRST), FIRST)
        },
    ] {
        assert!(
            matches!(
                store.put_trace_object(&laptop, &invalid).await,
                Err(StoreError::InvalidArgument(_))
            ),
            "{:?}",
            invalid.object
        );
    }
    // Only the host that holds the Attempt's lease writes its trace, and the database store
    // takes no Volume grant.
    assert!(
        store
            .put_trace_object(&server, &put(&first, object(RAW, 2, FIRST), FIRST))
            .await
            .is_err()
    );
    let stale = InspectAttemptRequest {
        lease_token: "another-lease".into(),
        ..first.clone()
    };
    assert!(
        store
            .put_trace_object(&laptop, &put(&stale, object(RAW, 2, FIRST), FIRST))
            .await
            .is_err()
    );
    assert!(matches!(
        store
            .grant_volume_object(&laptop, &grant(&first, object(RAW, 2, FIRST)))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // The Run shows the open trace; an operator, and only an operator, reads a segment.
    let run = store.get_run(&first.run_id).await.unwrap();
    let [open] = run.traces.as_slice() else {
        panic!("one trace: {:?}", run.traces)
    };
    assert_eq!(
        *open,
        RunTrace {
            attempt_id: first.attempt_id.clone(),
            backend: TraceBackend::Database.into(),
            volume_id: String::new(),
            holder_host_id: String::new(),
            key_prefix: supertag_protocol::traces::key_prefix(
                "local",
                &run.session_id,
                &first.attempt_id
            ),
            harness: "codex".into(),
            normalized: false,
            schema_version: String::new(),
            step_count: 0,
            created_at_ms: open.created_at_ms,
            closed_at_ms: None,
            objects: vec![object(RAW, 0, FIRST), object(RAW, 1, SECOND)],
            indexed_steps: 0,
            index_partial: false,
        }
    );
    let stored = store
        .get_trace_object(OP, &read(&first, RAW, 1))
        .await
        .unwrap();
    assert_eq!(stored.content, SECOND);
    assert_eq!(stored.object, Some(object(RAW, 1, SECOND)));
    assert_eq!(
        (stored.backend(), stored.key.as_str()),
        (TraceBackend::Database, "")
    );
    assert!(matches!(
        store.get_trace_object(OP, &read(&first, RAW, 7)).await,
        Err(StoreError::NotFound(_))
    ));
    assert!(
        store
            .get_trace_object("host:laptop", &read(&first, RAW, 1))
            .await
            .is_err()
    );

    // When the harness stops the Worker ships the normalized trace and closes the record.
    // The normalized trace is one object, however big. A Control Plane call carries at most
    // 1 MiB, so the database store takes it in parts, and it exists once the last has arrived.
    let whole = object("trace.atif.json", 0, ATIF);
    let chunks: Vec<&[u8]> = ATIF
        .chunks(supertag_protocol::traces::MAX_SEGMENT_BYTES)
        .collect();
    assert_eq!(chunks.len(), 3);
    let part = |index: usize| PutTraceObjectRequest {
        part: index as u32,
        parts: 3,
        ..put(&first, whole.clone(), chunks[index])
    };
    for index in [0, 2] {
        store.put_trace_object(&laptop, &part(index)).await.unwrap();
    }
    assert_eq!(
        store.get_run(&first.run_id).await.unwrap().traces[0]
            .objects
            .len(),
        2,
        "an object missing a part is not stored yet"
    );
    for invalid in [
        // No such part, a part that is the whole object's size, and parts that disagree.
        PutTraceObjectRequest { part: 3, ..part(1) },
        PutTraceObjectRequest {
            content: ATIF.to_vec(),
            ..part(1)
        },
        PutTraceObjectRequest {
            parts: 4,
            ..part(1)
        },
        // Parts that do not add up to the object.
        PutTraceObjectRequest {
            content: chunks[2].to_vec(),
            ..part(1)
        },
    ] {
        assert!(
            matches!(
                store.put_trace_object(&laptop, &invalid).await,
                Err(StoreError::InvalidArgument(_))
            ),
            "part {} of {}",
            invalid.part,
            invalid.parts
        );
    }
    store.put_trace_object(&laptop, &part(1)).await.unwrap();
    store.put_trace_object(&laptop, &part(1)).await.unwrap();
    let middle = store
        .get_trace_object(
            OP,
            &GetTraceObjectRequest {
                part: 1,
                ..read(&first, "trace.atif.json", 0)
            },
        )
        .await
        .unwrap();
    assert_eq!((middle.content.as_slice(), middle.parts), (chunks[1], 3));
    assert_eq!(middle.object, Some(whole));
    let close = CloseTraceRequest {
        attempt: Some(first.clone()),
        normalized: true,
        schema_version: "ATIF-v1.8".into(),
        step_count: 7,
    };
    store.close_trace(&laptop, &close).await.unwrap();
    assert!(store.close_trace(&server, &close).await.is_err());
    finish(&store, &laptop, &first).await;
    // A finished Attempt's lease is gone: its Worker writes and closes nothing more.
    assert!(matches!(
        store
            .put_trace_object(&laptop, &put(&first, object(RAW, 2, FIRST), FIRST))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert!(store.close_trace(&laptop, &close).await.is_err());
    let closed = store.get_run(&first.run_id).await.unwrap().traces.remove(0);
    assert!(closed.normalized && closed.closed_at_ms.is_some());
    assert_eq!(
        (
            closed.schema_version.as_str(),
            closed.step_count,
            closed.objects.len()
        ),
        ("ATIF-v1.8", 7, 3)
    );

    // From now on the organization keeps traces on Worker Hosts. The Session's next turn runs
    // on another host, which keeps the files and sends the Control Plane no bytes.
    let session = store.get_run(&first.run_id).await.unwrap().session_id;
    let store = store.with_trace_store(supertag_protocol::traces::parse_store("host").unwrap());
    let second = turn(&store, &server, "local", "Continue the change").await;
    let recorded = store
        .put_trace_object(&server, &put(&second, object(RAW, 0, FIRST), b""))
        .await
        .unwrap();
    assert!(matches!(
        store
            .put_trace_object(&server, &put(&second, object(RAW, 1, SECOND), SECOND))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    let held = store
        .get_run(&second.run_id)
        .await
        .unwrap()
        .traces
        .remove(0);
    assert_eq!(
        (
            held.backend(),
            held.holder_host_id.as_str(),
            held.key_prefix.as_str()
        ),
        (TraceBackend::Host, "server", recorded.key_prefix.as_str())
    );
    let located = store
        .get_trace_object(OP, &read(&second, RAW, 0))
        .await
        .unwrap();
    assert!(located.content.is_empty());
    assert_eq!(
        (located.holder_host_id.as_str(), located.key.as_str()),
        (
            "server",
            format!("{}/raw/main.0.jsonl", held.key_prefix).as_str()
        )
    );
    finish(&store, &server, &second).await;
    // The first turn's trace is untouched, in the store it began in.
    let kept = store.get_run(&first.run_id).await.unwrap().traces.remove(0);
    assert_eq!(
        (kept.backend(), kept.objects.len()),
        (TraceBackend::Database, 3)
    );

    // On a Volume, the grant records the segment and names its key; the host writes the bytes.
    let store =
        store.with_trace_store(supertag_protocol::traces::parse_store("volume=vault").unwrap());
    let third = turn(&store, &laptop, "local", "Finish the change").await;
    assert!(matches!(
        store
            .put_trace_object(&laptop, &put(&third, object(RAW, 0, FIRST), FIRST))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let granted = store
        .grant_volume_object(&laptop, &grant(&third, object(RAW, 0, FIRST)))
        .await
        .unwrap();
    assert_eq!(granted.volume.as_ref().unwrap().volume_id, "vault");
    assert_eq!(
        granted.blob,
        Some(BlobReference {
            sha256: object(RAW, 0, FIRST).sha256,
            byte_length: FIRST.len() as u64,
        })
    );
    assert!(
        granted
            .key
            .ends_with(&format!("/traces/{}/raw/main.0.jsonl", third.attempt_id))
    );
    // Volume object keys have at most 8 segments.
    assert_eq!(granted.key.split('/').count(), 8, "{}", granted.key);
    assert_eq!(
        store
            .grant_volume_object(&laptop, &grant(&third, object(RAW, 0, FIRST)))
            .await
            .unwrap(),
        granted
    );
    assert!(matches!(
        store
            .grant_volume_object(&laptop, &grant(&third, object(RAW, 0, SECOND)))
            .await,
        Err(StoreError::Conflict(_))
    ));
    let on_volume = store
        .get_trace_object(OP, &read(&third, RAW, 0))
        .await
        .unwrap();
    assert_eq!(on_volume.volume, granted.volume);
    assert_eq!(on_volume.key, granted.key);
    finish(&store, &laptop, &third).await;

    // Deleting a trace removes its record and segments. The host's files are named for whoever
    // can remove them, a Volume's objects are queued for deletion, and deleting twice is fine.
    let delete = |attempt: &InspectAttemptRequest| DeleteTraceRequest {
        attempt_id: attempt.attempt_id.clone(),
    };
    assert!(
        store
            .delete_trace("host:laptop", &delete(&second))
            .await
            .is_err()
    );
    assert_eq!(
        store
            .delete_trace(OP, &delete(&second))
            .await
            .unwrap()
            .host_keys,
        std::slice::from_ref(&located.key)
    );
    assert_eq!(store.get_run(&second.run_id).await.unwrap().traces, vec![]);
    assert!(
        store
            .delete_trace(OP, &delete(&second))
            .await
            .unwrap()
            .host_keys
            .is_empty()
    );
    assert!(
        store
            .delete_trace(OP, &delete(&third))
            .await
            .unwrap()
            .host_keys
            .is_empty()
    );
    let garbage = store
        .list_volume_garbage(
            &laptop,
            &ListVolumeGarbageRequest {
                volume_id: "vault".into(),
                source: "file:///srv/vault".into(),
                limit: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        garbage
            .objects
            .iter()
            .map(|object| object.key.as_str())
            .collect::<Vec<_>>(),
        [granted.key.as_str()]
    );

    // What is left is the first turn's trace. A Session's traces go with its Tag and Session:
    // the record by those columns, and its segments by the Attempts they name.
    store.close().await;
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let count = |table: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}"))
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(
        (
            count("supertag_v2_run_traces").await,
            count("supertag_v2_run_trace_objects").await
        ),
        // Two raw segments, and the normalized trace in three parts.
        (1, 5)
    );
    sqlx::query(
        "DELETE FROM supertag_v2_run_trace_objects WHERE attempt_id IN
           (SELECT attempt_id FROM supertag_v2_run_traces WHERE tag_id=$1 AND session_id=$2)",
    )
    .bind("local")
    .bind(&session)
    .execute(&pool)
    .await
    .unwrap();
    let deleted =
        sqlx::query("DELETE FROM supertag_v2_run_traces WHERE tag_id=$1 AND session_id=$2")
            .bind("local")
            .bind(&session)
            .execute(&pool)
            .await
            .unwrap();
    assert_eq!(deleted.rows_affected(), 1);
    assert_eq!(count("supertag_v2_run_trace_objects").await, 0);
    pool.close().await;
}

#[tokio::test]
async fn sqlite_run_trace_contract() {
    let dir = tempfile::tempdir().unwrap();
    exercise(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("run-traces.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_run_trace_contract() {
    let path =
        std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("test database file");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_run_traces_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { exercise(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
