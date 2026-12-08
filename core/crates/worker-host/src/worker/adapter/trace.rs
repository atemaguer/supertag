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
        CloseTraceRequest, DeleteTraceResponse, IndexTraceStepsRequest, InspectAttemptRequest,
        PutTraceObjectRequest, StoredTraceObject, TraceIndexStep, TraceObject, VolumeAccess,
        VolumeObjectGrant, VolumeObjectGrantRequest, VolumeObjectPurpose,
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
/// How long the last shipment is tried again while the store does not answer. It ends before
/// [`CLOSE_TIMEOUT`], so that what was stored is still recorded as the turn's trace.
const CLOSE_RETRY_FOR: Duration = Duration::from_secs(120);
/// The wait before the last shipment's second try; each later wait is twice the one before,
/// up to [`CLOSE_RETRY_WAIT_MAX`].
const CLOSE_RETRY_WAIT: Duration = Duration::from_secs(2);
const CLOSE_RETRY_WAIT_MAX: Duration = Duration::from_secs(16);

/// Waits before the last shipment's next try and says whether there is one: `error` is one
/// another try may not meet, and the wait ends before `until`.
async fn try_again(error: &Status, wait: &mut Duration, until: tokio::time::Instant) -> bool {
    if !crate::retryable(error) || tokio::time::Instant::now() + *wait >= until {
        return false;
    }
    tokio::time::sleep(*wait).await;
    *wait = (*wait * 2).min(CLOSE_RETRY_WAIT_MAX);
    true
}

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

/// The Control Plane's search index, as the Worker of the Attempt whose trace it indexes: it
/// sends entries under the Attempt's lease.
struct AttemptIndex {
    transfers: Transfers,
    attempt: InspectAttemptRequest,
}

#[tonic::async_trait]
impl ship::Index for AttemptIndex {
    async fn put(&self, steps: Vec<TraceIndexStep>, partial: bool) -> Result<(), Status> {
        self.transfers
            .index_trace_steps(IndexTraceStepsRequest {
                attempt: Some(self.attempt.clone()),
                steps,
                partial,
            })
            .await
            .map(|_| ())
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
        let indexed = store.search_index;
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
        // A Control Plane that keeps no search index says nothing of one, and gets no entries.
        if indexed {
            shipper = shipper.with_index(Box::new(AttemptIndex {
                transfers: bridge.storage.transfers.clone(),
                attempt: attempt.clone(),
            }));
        }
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
            // The store may be slow to answer just now: a last shipment that fails is tried
            // again, and stores only what is not stored yet.
            let until = tokio::time::Instant::now() + CLOSE_RETRY_FOR;
            let mut wait = CLOSE_RETRY_WAIT;
            let closed = loop {
                let (closed, shipped) = shipper.close().await;
                let Err(error) = shipped else { break closed };
                if !try_again(&error, &mut wait, until).await {
                    crate::failures::note(
                        if shipper.index_waiting() {
                            "The turn's trace is stored, but could not be indexed for search"
                        } else {
                            "The turn's trace could not be stored whole"
                        },
                        &error,
                    );
                    break closed;
                }
            };
            if !closed.stored {
                return;
            }
            let close = CloseTraceRequest {
                attempt: Some(attempt),
                normalized: closed.normalized,
                schema_version: closed.schema_version,
                step_count: closed.step_count,
            };
            while let Err(error) = transfers.close_trace(close.clone()).await {
                if !try_again(&error, &mut wait, until).await {
                    crate::failures::note("The turn's trace could not be closed", &error);
                    break;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_last_shipment_is_tried_again_only_while_another_try_may_help_and_time_is_left() {
        let started = tokio::time::Instant::now();
        let until = started + CLOSE_RETRY_FOR;
        let mut wait = CLOSE_RETRY_WAIT;
        // The store refused: no wait, and no other try.
        assert!(!try_again(&Status::invalid_argument("refused"), &mut wait, until).await);
        assert_eq!(started.elapsed(), Duration::ZERO);
        // The Control Plane's call timed out: each wait is twice the last, up to the longest.
        let timed_out = Status::cancelled("Timeout expired");
        let mut waits = vec![];
        while try_again(&timed_out, &mut wait, until).await {
            waits.push(wait);
        }
        assert_eq!(
            waits[..4],
            [4, 8, 16, 16].map(Duration::from_secs),
            "{waits:?}"
        );
        // It stops before the time the shipment has, with a wait to spare.
        assert!(started.elapsed() < CLOSE_RETRY_FOR);
        assert!(started.elapsed() + CLOSE_RETRY_WAIT_MAX >= CLOSE_RETRY_FOR);
    }
}
