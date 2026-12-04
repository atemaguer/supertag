//! The Attempt's trace directory and its shipping. The Worker makes the directory, names it to
//! the adapter ([`supertag_protocol::traces::DIRECTORY`]), and ships what the adapter and its
//! harness leave there to the organization's trace store while the turn runs and once more when
//! it ends, whatever its outcome; see [`crate::traces::ship`]. A turn never fails because its
//! trace could not be stored.
use std::{
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use supertag_protocol::{
    traces,
    v2::{
        CloseTraceRequest, DeleteTraceResponse, InspectAttemptRequest, PutTraceObjectRequest,
        StoredTraceObject, TraceObject, VolumeAccess, VolumeObjectGrant, VolumeObjectGrantRequest,
        VolumeObjectPurpose,
    },
};
use tokio_util::sync::CancellationToken;
use tonic::Status;

use super::Bridge;
use crate::{
    traces::{Catalog, Place, pipeline::Pipeline, ship},
    worklet::{checkpoints::Transfers, volume_objects::VolumeObjects},
};

/// How long the last shipment may take once the harness has stopped.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(150);

/// The Control Plane's record of the trace, as the Worker of the Attempt it belongs to: it
/// records segments under the Attempt's lease, and reads or deletes nothing.
struct AttemptCatalog {
    transfers: Transfers,
    volume_objects: VolumeObjects,
    attempt: InspectAttemptRequest,
}

fn write_only<T>() -> Result<T, Status> {
    Err(Status::permission_denied(
        "a Worker writes its Attempt's trace; operators read and delete traces",
    ))
}

#[tonic::async_trait]
impl Catalog for AttemptCatalog {
    async fn record(
        &self,
        object: &TraceObject,
        (part, parts): (u32, u32),
        content: &[u8],
    ) -> Result<(), Status> {
        self.transfers
            .put_trace_object(PutTraceObjectRequest {
                attempt: Some(self.attempt.clone()),
                object: Some(object.clone()),
                content: content.to_vec(),
                part,
                parts,
            })
            .await
            .map(|_| ())
    }

    async fn grant(&self, object: &TraceObject) -> Result<VolumeObjectGrant, Status> {
        self.volume_objects
            .grant(VolumeObjectGrantRequest {
                attempt: Some(self.attempt.clone()),
                purpose: VolumeObjectPurpose::TraceObject.into(),
                access: VolumeAccess::Write.into(),
                trace_object: Some(object.clone()),
                ..Default::default()
            })
            .await
    }

    async fn find(&self, _: &TraceObject, _: u32) -> Result<StoredTraceObject, Status> {
        write_only()
    }

    async fn list(&self) -> Result<Vec<TraceObject>, Status> {
        write_only()
    }

    async fn forget(&self) -> Result<DeleteTraceResponse, Status> {
        write_only()
    }
}

/// A running Attempt's trace: its directory, and the task shipping it.
pub(super) struct Trace {
    directory: PathBuf,
    stop: CancellationToken,
    shipping: tokio::task::JoinHandle<()>,
}

fn private_directory(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

impl Trace {
    /// Starts shipping the Attempt's trace, when the Control Plane names a trace store. `None`
    /// when it names none (it is older than protocol 8.7), or the directory cannot be made.
    pub(super) fn start(bridge: &Bridge, state: &Path) -> Option<Self> {
        let store = bridge
            .assignment
            .trace_store
            .clone()
            .filter(|_| bridge.protocol_minor >= traces::MINOR)?;
        let task = bridge.assignment.task.as_ref()?;
        let attempt = bridge.attempt();
        let directory = state.join("traces").join(&attempt.attempt_id);
        let opened = private_directory(&directory.join(traces::RAW))
            .map_err(|error| Status::internal(error.to_string()))
            .and_then(|()| {
                crate::traces::open(
                    Box::new(AttemptCatalog {
                        transfers: bridge.storage.transfers.clone(),
                        volume_objects: bridge.storage.volume_objects.clone(),
                        attempt: attempt.clone(),
                    }),
                    Place {
                        backend: store.backend(),
                        key_prefix: traces::key_prefix(
                            &task.tag_id,
                            &task.session_id,
                            &attempt.attempt_id,
                        ),
                        volumes: bridge.storage.volumes.clone(),
                        host_storage: bridge
                            .storage
                            .artifact_source
                            .as_ref()
                            .map(|storage| storage.root().to_owned()),
                    },
                )
            });
        let store = match opened {
            Ok(store) => store,
            Err(error) => {
                crate::failures::note("This turn keeps no trace", &error);
                return None;
            }
        };
        let redact = bridge.clone();
        let mut shipper = ship::Shipper::new(
            directory.clone(),
            Pipeline::new(Arc::new(move |text: &str| redact.redact(text))),
            store,
        );
        let stop = CancellationToken::new();
        let (stopped, transfers) = (stop.clone(), bridge.storage.transfers.clone());
        let shipping = tokio::spawn(async move {
            let mut ticks = tokio::time::interval(ship::interval());
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticks.tick().await;
            // One failure is said once; the next pass repeats what failed.
            let mut failed = false;
            loop {
                tokio::select! {
                    _ = stopped.cancelled() => break,
                    _ = ticks.tick() => {
                        if let Err(error) = shipper.ship(false).await
                            && !std::mem::replace(&mut failed, true)
                        {
                            crate::failures::note("Trace records could not be stored yet", &error);
                        }
                    }
                }
            }
            let (closed, shipped) = shipper.close().await;
            if let Err(error) = shipped {
                crate::failures::note("The turn's trace could not be stored whole", &error);
            }
            if !closed.stored {
                return;
            }
            if let Err(error) = transfers
                .close_trace(CloseTraceRequest {
                    attempt: Some(attempt),
                    normalized: closed.normalized,
                    schema_version: closed.schema_version,
                    step_count: closed.step_count,
                })
                .await
            {
                crate::failures::note("The turn's trace could not be closed", &error);
            }
        });
        Some(Self {
            directory,
            stop,
            shipping,
        })
    }

    /// Where the adapter and its harness leave the trace.
    pub(super) fn directory(&self) -> &Path {
        &self.directory
    }

    /// Ships what is left, once the harness has stopped, and removes the directory.
    pub(super) async fn finish(mut self) {
        self.stop.cancel();
        if tokio::time::timeout(CLOSE_TIMEOUT, &mut self.shipping)
            .await
            .is_err()
        {
            self.shipping.abort();
            crate::failures::note(
                "The turn's trace could not be stored whole",
                &"storing it took too long",
            );
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
