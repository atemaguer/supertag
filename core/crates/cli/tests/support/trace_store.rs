//! The trace store's contract, against every backend: the Control Plane's database (SQLite or
//! PostgreSQL), host storage, a file Volume, and an S3 Volume. One Task Attempt's segments are
//! put, put again, listed, read back, and deleted through the same interface each time, with a
//! real Control Plane behind it; only where the bytes end up differs. A later turn of the same
//! Tag then reads the normalized trace back through that interface, as `read_trace` does.
use super::*;
use std::sync::{Arc, Mutex};

use supertag_worker_host::traces::{Catalog, Place, TraceStore, object};

/// The Control Plane's record of the trace, as this test: the fixture host writes under the
/// Attempt's lease, and the operator reads and deletes.
struct Fixture {
    channel: supertag_protocol::negotiation::ProtocolChannel,
    host: String,
    operator: String,
    generation: u64,
    attempt: InspectAttemptRequest,
}

impl Fixture {
    fn as_host<T>(&self, value: T) -> Request<T> {
        let mut request = authenticated_request(value, &self.host, None).unwrap();
        request.metadata_mut().insert(
            HOST_GENERATION_HEADER,
            self.generation.to_string().parse().unwrap(),
        );
        request
    }

    fn as_operator<T>(&self, value: T) -> Request<T> {
        authenticated_request(value, &self.operator, None).unwrap()
    }

    async fn traces(&self) -> Result<Vec<TaskTrace>, tonic::Status> {
        Ok(operator_client::OperatorClient::new(self.channel.clone())
            .get_task(self.as_operator(GetTaskRequest {
                task_id: self.attempt.task_id.clone(),
            }))
            .await?
            .into_inner()
            .traces)
    }
}

#[tonic::async_trait]
impl Catalog for Fixture {
    async fn record(
        &self,
        object: &TraceObject,
        (part, parts): (u32, u32),
        content: &[u8],
    ) -> Result<(), tonic::Status> {
        worker_host_client::WorkerHostClient::new(self.channel.clone())
            .put_trace_object(self.as_host(PutTraceObjectRequest {
                attempt: Some(self.attempt.clone()),
                object: Some(object.clone()),
                content: content.to_vec(),
                part,
                parts,
            }))
            .await
            .map(|_| ())
    }

    async fn grant(&self, object: &TraceObject) -> Result<VolumeObjectGrant, tonic::Status> {
        Ok(
            volume_objects_client::VolumeObjectsClient::new(self.channel.clone())
                .grant(self.as_host(VolumeObjectGrantRequest {
                    attempt: Some(self.attempt.clone()),
                    purpose: VolumeObjectPurpose::TraceObject.into(),
                    access: VolumeAccess::Write.into(),
                    trace_object: Some(object.clone()),
                    ..Default::default()
                }))
                .await?
                .into_inner(),
        )
    }

    async fn find(
        &self,
        object: &TraceObject,
        part: u32,
    ) -> Result<StoredTraceObject, tonic::Status> {
        Ok(
            artifact_volumes_client::ArtifactVolumesClient::new(self.channel.clone())
                .get_trace_object(self.as_operator(GetTraceObjectRequest {
                    attempt_id: self.attempt.attempt_id.clone(),
                    name: object.name.clone(),
                    segment: object.segment,
                    part,
                }))
                .await?
                .into_inner(),
        )
    }

    async fn list(&self) -> Result<Vec<TraceObject>, tonic::Status> {
        Ok(self
            .traces()
            .await?
            .into_iter()
            .find(|trace| trace.attempt_id == self.attempt.attempt_id)
            .map(|trace| trace.objects)
            .unwrap_or_default())
    }

    async fn forget(&self) -> Result<DeleteTraceResponse, tonic::Status> {
        Ok(
            artifact_volumes_client::ArtifactVolumesClient::new(self.channel.clone())
                .delete_trace(self.as_operator(DeleteTraceRequest {
                    attempt_id: self.attempt.attempt_id.clone(),
                }))
                .await?
                .into_inner(),
        )
    }
}

/// The Control Plane's record of a trace as a later turn of its Tag reads it for `read_trace`:
/// with that turn's own Attempt credential, the normalized form only, and nothing written.
struct Reader {
    channel: supertag_protocol::negotiation::ProtocolChannel,
    credential: String,
    task_id: String,
}

impl Reader {
    async fn found(&self, part: u32) -> Result<FindTagTraceResponse, tonic::Status> {
        Ok(
            attempt_tag_sessions_client::AttemptTagSessionsClient::new(self.channel.clone())
                .max_decoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES)
                .find_trace(
                    authenticated_request(
                        FindTagTraceRequest {
                            task_id: self.task_id.clone(),
                            attempt_id: String::new(),
                            part,
                        },
                        &self.credential,
                        None,
                    )
                    .unwrap(),
                )
                .await?
                .into_inner(),
        )
    }
}

#[tonic::async_trait]
impl Catalog for Reader {
    async fn record(&self, _: &TraceObject, _: (u32, u32), _: &[u8]) -> Result<(), tonic::Status> {
        Err(tonic::Status::permission_denied("a reader writes nothing"))
    }

    async fn grant(&self, _: &TraceObject) -> Result<VolumeObjectGrant, tonic::Status> {
        Err(tonic::Status::permission_denied("a reader writes nothing"))
    }

    async fn find(
        &self,
        object: &TraceObject,
        part: u32,
    ) -> Result<StoredTraceObject, tonic::Status> {
        self.found(part)
            .await?
            .normalized
            .filter(|normalized| normalized.object.as_ref() == Some(object))
            .ok_or_else(|| tonic::Status::not_found("the trace has no such object to read"))
    }

    async fn list(&self) -> Result<Vec<TraceObject>, tonic::Status> {
        Ok(self.found(0).await?.trace.unwrap_or_default().objects)
    }

    async fn forget(&self) -> Result<DeleteTraceResponse, tonic::Status> {
        Err(tonic::Status::permission_denied("a reader deletes nothing"))
    }
}

/// What every backend must do, whichever it is. `place` is where this host reaches the store.
async fn contract(
    store: &dyn TraceStore,
    credentials: &Credentials,
    fixture: &Fixture,
    (backend, big): (TraceBackend, usize),
    place: &dyn Fn() -> Place,
) -> Result<()> {
    // The normalized trace is one object on every backend, however big: here over what one
    // Control Plane call carries, which only the database store has to work around.
    let normalized =
        serde_json::json!({"schema_version": "ATIF-v1.8", "notes": "y".repeat(big)}).to_string();
    let first = format!(
        "{}\n",
        serde_json::json!({"n": 1, "output": "x".repeat(4096)})
    );
    let files = [
        ("raw/main.jsonl", 0, first.as_bytes()),
        ("raw/main.jsonl", 1, &b"{\"n\":2}\n"[..]),
        ("raw/subagent-7.jsonl", 0, &b"{\"child\":true}\n"[..]),
        ("trace.atif.json", 0, normalized.as_bytes()),
    ];
    assert!(store.list().await?.is_empty());
    for (name, segment, bytes) in files {
        store.put(&object(name, segment, bytes), bytes).await?;
    }
    // The same segment again is accepted; other bytes under its name and number never replace it.
    let (name, segment, bytes) = files[1];
    store.put(&object(name, segment, bytes), bytes).await?;
    let other = b"{\"n\":3}\n";
    assert!(
        store
            .put(&object(name, segment, other), other)
            .await
            .is_err()
    );
    // A name that is not a trace object's is refused by every backend.
    assert!(
        store
            .put(&object("../escape.jsonl", 0, bytes), bytes)
            .await
            .is_err()
    );

    // Every segment is listed by name and then number, and reads back exactly.
    let listed = store.list().await?;
    assert_eq!(
        listed,
        [files[0], files[1], files[2], files[3]]
            .map(|(name, segment, bytes)| object(name, segment, bytes))
    );
    for (stored, (_, _, bytes)) in listed.iter().zip(files) {
        assert_eq!(
            store.get(stored).await?.as_deref(),
            Some(bytes),
            "{stored:?}"
        );
    }
    // A segment that was never stored is absent, not an error.
    assert_eq!(store.get(&object("raw/main.jsonl", 9, bytes)).await?, None);
    let record = fixture.traces().await?.pop().context("the Task's trace")?;
    assert_eq!(record.backend(), backend);
    assert_eq!(record.attempt_id, fixture.attempt.attempt_id);
    assert!(!record.normalized && record.closed_at_ms.is_none());

    // The Worker closes the trace when its harness stops; once the Attempt is finished its
    // lease is gone, and nothing more is written under it.
    let mut host = worker_host_client::WorkerHostClient::new(fixture.channel.clone());
    host.close_trace(fixture.as_host(CloseTraceRequest {
        attempt: Some(fixture.attempt.clone()),
        normalized: true,
        schema_version: "ATIF-v1.8".into(),
        step_count: 4,
    }))
    .await?;
    host.finish_task(credentials.host(
        FinishTaskRequest {
            task_id: fixture.attempt.task_id.clone(),
            attempt_id: fixture.attempt.attempt_id.clone(),
            lease_token: fixture.attempt.lease_token.clone(),
            succeeded: true,
            result: "Done".into(),
            ..Default::default()
        },
        fixture.generation,
    ))
    .await?;
    let late = b"{\"late\":true}\n";
    assert!(
        store
            .put(&object("raw/main.jsonl", 2, late), late)
            .await
            .is_err(),
        "a finished Attempt's Worker writes nothing more"
    );
    let record = fixture.traces().await?.pop().context("the Task's trace")?;
    assert!(record.normalized && record.closed_at_ms.is_some());
    assert_eq!((record.step_count, record.objects.len()), (4, 4));
    assert_eq!(store.get(&listed[0]).await?.as_deref(), Some(files[0].2));

    // A later turn of the same Tag reads the trace's normalized form through the same
    // interface, whichever store holds it: the Control Plane decides, as it does for
    // `read_turn`, and serves the bytes or says where they are. The harness's own records are
    // not a Tag's to read, and nothing is while the reading turn is not running.
    let (reading, credential) = turn(
        credentials,
        &fixture.channel,
        fixture.generation,
        "read",
        None,
    )
    .await?;
    let reader = || Reader {
        channel: fixture.channel.clone(),
        credential: credential.clone(),
        task_id: fixture.attempt.task_id.clone(),
    };
    let found = reader().found(0).await?;
    assert_eq!(found.session_id, "source");
    let read = found.trace.context("the trace's record")?;
    assert_eq!(
        (read.attempt_id.as_str(), read.backend(), read.step_count),
        (fixture.attempt.attempt_id.as_str(), backend, 4)
    );
    assert_eq!(read.objects, [listed[3].clone()]);
    let as_tag = supertag_worker_host::traces::open(Box::new(reader()), place())?;
    assert_eq!(
        as_tag.get(&listed[3]).await?.as_deref(),
        Some(normalized.as_bytes())
    );
    assert_eq!(as_tag.get(&listed[0]).await?, None);
    assert_eq!(as_tag.list().await?, [listed[3].clone()]);
    assert!(as_tag.put(&listed[3], normalized.as_bytes()).await.is_err());
    assert!(as_tag.delete().await.is_err());
    host.finish_task(credentials.host(
        FinishTaskRequest {
            task_id: reading.task_id.clone(),
            attempt_id: reading.attempt_id.clone(),
            lease_token: reading.lease_token.clone(),
            succeeded: true,
            result: "Read".into(),
            ..Default::default()
        },
        fixture.generation,
    ))
    .await?;
    assert!(
        reader().found(0).await.is_err(),
        "a finished turn reads no trace"
    );

    // Deleting removes every segment and the record, and deleting again is no error.
    store.delete().await?;
    assert!(store.list().await?.is_empty());
    assert_eq!(store.get(&listed[0]).await?, None);
    assert!(fixture.traces().await?.is_empty());
    store.delete().await?;
    Ok(())
}

/// Starts a Control Plane that keeps traces in `traces`, runs one turn on the fixture host, and
/// puts the store for its Attempt through [`contract`].
async fn exercise(
    credentials: &Credentials,
    root: &Path,
    database: &str,
    traces: &str,
    volume: Option<(
        &str,
        std::collections::BTreeMap<String, supertag_workspaces::artifact_volumes::FileVolume>,
    )>,
) -> Result<()> {
    let mut command = plane(credentials, root, database);
    command.args(["--traces", traces]);
    let (mut control, public) = service(command).await?;
    if let Some((source, _)) = &volume {
        json(self::volume(
            credentials,
            &public,
            &[
                "put",
                "object",
                "--source",
                source,
                "--operation-id",
                "register-object",
            ],
        ))
        .await?;
    }
    let channel =
        protocol::negotiated(Channel::from_shared(public.clone())?.connect().await?).await?;
    operator_client::OperatorClient::new(channel.clone())
        .put_tag(authenticated_request(
            PutTagRequest {
                tag_id: "writer".into(),
                instructions: "Write".into(),
                allowed_actions: vec!["files:read".into()],
                ..Default::default()
            },
            &credentials.operator,
            None,
        )?)
        .await?;
    let registered = worker_host_client::WorkerHostClient::new(channel.clone())
        .register_host(authenticated_request(
            RegisterHostRequest {
                incarnation_id: "trace-fixture".into(),
            },
            &credentials.host,
            None,
        )?)
        .await?
        .into_inner();
    let (attempt, _) = turn(credentials, &channel, registered.generation, "trace", None).await?;
    let fixture = Fixture {
        channel: channel.clone(),
        host: credentials.host.clone(),
        operator: credentials.operator.clone(),
        generation: registered.generation,
        attempt: attempt.clone(),
    };
    // The S3 double takes bodies up to 1 MiB; every other store gets a trace of several.
    let big = if volume
        .as_ref()
        .is_some_and(|(source, _)| source.starts_with("s3://"))
    {
        600 * 1024
    } else {
        2 * 1024 * 1024
    };
    let backend = supertag_protocol::traces::parse_store(traces)
        .map_err(anyhow::Error::msg)?
        .backend();
    let host_storage = root.join("host-artifacts");
    let volumes = Arc::new(volume.map(|(_, mapped)| mapped).unwrap_or_default());
    let place = || Place {
        backend,
        key_prefix: supertag_protocol::traces::key_prefix("writer", "source", &attempt.attempt_id),
        volumes: volumes.clone(),
        host_storage: Some(host_storage.clone()),
    };
    let store = supertag_worker_host::traces::open(
        Box::new(Fixture {
            channel,
            host: credentials.host.clone(),
            operator: credentials.operator.clone(),
            generation: registered.generation,
            attempt: attempt.clone(),
        }),
        place(),
    )?;
    contract(
        store.as_ref(),
        credentials,
        &fixture,
        (backend, big),
        &place,
    )
    .await?;
    // Host storage is the only backend that touches this host's artifact directory, and it
    // leaves nothing there once the trace is deleted.
    let left = walk(&host_storage);
    assert!(left.is_empty(), "{left:?}");
    stop(&mut control).await
}

/// Every file under `directory`.
fn walk(directory: &Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry.path().is_dir() {
            files.extend(walk(&entry.path()));
        } else {
            files.push(entry.path());
        }
    }
    files
}

database_tests! {
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    every_trace_store_backend_keeps_segments_the_same_way;
}

async fn every_trace_store_backend_keeps_segments_the_same_way(database: String) -> Result<()> {
    let sqlite = |root: &Path| format!("sqlite://{}?mode=rwc", root.join("store.db").display());

    // The Control Plane's own database, SQLite or PostgreSQL as this case runs: no file anywhere.
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().canonicalize()?;
    exercise(&Credentials::new(), &root, &database, "database", None).await?;

    // The Worker Host's artifact storage.
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().canonicalize()?;
    exercise(&Credentials::new(), &root, &sqlite(&root), "host", None).await?;

    // A file Volume the host maps. Its objects go when the Control Plane lists them as garbage
    // to a host that maps the Volume, so the files outlive the record here.
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().canonicalize()?;
    let path = volume_directory(&root)?;
    let mapped = supertag_workspaces::artifact_volumes::FileVolume::open(&path)?;
    exercise(
        &Credentials::new(),
        &root,
        &sqlite(&root),
        "volume=object",
        Some((
            &format!("file://{}", path.display()),
            std::collections::BTreeMap::from([("object".to_owned(), mapped)]),
        )),
    )
    .await?;
    assert_eq!(
        walk(&path).len(),
        4,
        "a file Volume's objects wait for its host to delete them"
    );

    // An S3 Volume: presigned PUTs and GETs, and no mapping on the host.
    let state = Arc::new(Mutex::new(s3_artifact_volume::Bucket::default()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(
        axum::serve(
            listener,
            axum::Router::new()
                .fallback(s3_artifact_volume::bucket)
                .with_state(state.clone()),
        )
        .into_future(),
    );
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().canonicalize()?;
    let credentials = Credentials::new();
    s3_artifact_volume::store_credential(&credentials, &root, &endpoint).await?;
    exercise(
        &credentials,
        &root,
        &sqlite(&root),
        "volume=object",
        Some((s3_artifact_volume::SOURCE, Default::default())),
    )
    .await?;
    {
        let bucket = state.lock().unwrap();
        // Four segments were uploaded by the host, a repeat and a refused replacement included,
        // and read back by presigned GET; the bucket refused nothing it should have accepted.
        assert!(bucket.presigned_puts >= 4, "{}", bucket.presigned_puts);
        assert!(bucket.presigned_gets >= 4, "{}", bucket.presigned_gets);
        assert!(
            bucket.objects.keys().all(|key| key.contains("/traces/")
                && (key.ends_with(".jsonl") || key.ends_with(".atif.json"))),
            "{:?}",
            bucket.objects.keys()
        );
    }
    server.abort();
    Ok(())
}
