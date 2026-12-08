//! The trace store: where a Task Attempt's trace goes, behind one interface.
//!
//! A trace is a set of files (`raw/<file>.jsonl`, the harness's own records, and
//! `trace.atif.json`, their normalized form), each stored as ordered segments; see
//! `supertag_protocol::traces`. [`TraceStore`] puts, gets, lists, and deletes one Attempt's
//! segments, and nothing above it knows which of its three implementations is in use: the
//! Control Plane's database, a Volume, or the Worker Host's own artifact storage. The
//! organization chooses one in the Control Plane's configuration.
//!
//! Who may do what is separate from where the bytes are: a [`Catalog`] is the Control Plane's
//! record of the trace, reached as the Attempt's Worker (which writes), as an operator (who
//! reads and deletes), or as the Worker of a turn whose Tag may read the trace (which reads its
//! normalized form, for `read_trace`).
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use supertag_protocol::{
    traces,
    v2::{
        BlobReference, DeleteTraceResponse, StoredTraceObject, TraceBackend, TraceObject,
        VolumeObjectGrant,
    },
};
use tonic::Status;

use crate::worklet::volume_objects::{self, HostVolumes, ObjectGrant};

pub(crate) mod index;
pub(crate) mod pipeline;
pub(crate) mod read;
pub(crate) mod ship;

/// The Control Plane's record of one Attempt's trace. Each call is refused for a caller that
/// may not make it: only the Attempt's own Worker records segments, only operators read the
/// harness's own records and delete, and a Tag's turn reads the normalized form of a trace its
/// Tag may read.
#[tonic::async_trait]
pub trait Catalog: Send + Sync {
    /// Records one object. When the Control Plane's database is the store, `content` is part
    /// `part` of the `parts` its bytes are sent in; otherwise it is empty.
    async fn record(
        &self,
        object: &TraceObject,
        (part, parts): (u32, u32),
        content: &[u8],
    ) -> Result<(), Status>;
    /// Records one segment and returns the grant to write it to the organization's Volume.
    async fn grant(&self, object: &TraceObject) -> Result<VolumeObjectGrant, Status>;
    /// One object: where its bytes are, or part `part` of them from the database store.
    async fn find(&self, object: &TraceObject, part: u32) -> Result<StoredTraceObject, Status>;
    /// Every recorded segment, by name and then segment number.
    async fn list(&self) -> Result<Vec<TraceObject>, Status>;
    /// Deletes the record and what the Control Plane itself can delete of the segments.
    async fn forget(&self) -> Result<DeleteTraceResponse, Status>;
}

/// One Task Attempt's trace objects, wherever the organization keeps traces.
#[tonic::async_trait]
pub trait TraceStore: Send + Sync {
    /// Stores one segment. Storing the same segment again succeeds; other bytes under its name
    /// and number are refused.
    async fn put(&self, object: &TraceObject, bytes: &[u8]) -> Result<(), Status>;
    /// The segment's bytes, checked against its size and SHA-256. `None` when the store no
    /// longer holds them.
    async fn get(&self, object: &TraceObject) -> Result<Option<Vec<u8>>, Status>;
    /// Every stored segment, by name and then segment number.
    async fn list(&self) -> Result<Vec<TraceObject>, Status>;
    /// Deletes every segment and the trace's record.
    async fn delete(&self) -> Result<(), Status>;
}

/// The segment that holds `bytes` as `segment` of `name`.
pub fn object(name: &str, segment: u32, bytes: &[u8]) -> TraceObject {
    TraceObject {
        name: name.to_owned(),
        segment,
        byte_length: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    }
}

fn blob(object: &TraceObject) -> BlobReference {
    BlobReference {
        sha256: object.sha256.clone(),
        byte_length: object.byte_length,
    }
}

fn holds(object: &TraceObject, bytes: &[u8]) -> bool {
    bytes.len() as u64 == object.byte_length
        && format!("{:x}", Sha256::digest(bytes)) == object.sha256
}

/// What a store needs besides the catalog, for the store the trace is kept in.
pub struct Place {
    pub backend: TraceBackend,
    /// `tags/<sha256(tag)>/sessions/<sha256(session)>/traces/<attempt id>`.
    pub key_prefix: String,
    /// The file Volumes this machine maps, by Volume ID.
    pub volumes: HostVolumes,
    /// This machine's Worker Host artifact storage, when it has one.
    pub host_storage: Option<PathBuf>,
}

/// The store that keeps one Attempt's trace, for the catalog's caller.
pub fn open(catalog: Box<dyn Catalog>, place: Place) -> Result<Box<dyn TraceStore>, Status> {
    Ok(match place.backend {
        TraceBackend::Database => Box::new(Database { catalog }),
        TraceBackend::Volume => Box::new(Volume {
            catalog,
            volumes: place.volumes,
        }),
        TraceBackend::Host => Box::new(Host {
            catalog,
            root: place.host_storage,
            prefix: place.key_prefix,
        }),
        TraceBackend::Unspecified => {
            return Err(Status::failed_precondition(
                "the Control Plane names no trace store",
            ));
        }
    })
}

/// Segments as rows in the Control Plane's own database.
struct Database {
    catalog: Box<dyn Catalog>,
}

#[tonic::async_trait]
impl TraceStore for Database {
    /// An ordinary Control Plane call carries at most 1 MiB, so a larger object goes in parts,
    /// and is stored once the last has arrived. That limit is this store's alone.
    async fn put(&self, object: &TraceObject, bytes: &[u8]) -> Result<(), Status> {
        let parts = bytes.len().div_ceil(traces::MAX_SEGMENT_BYTES).max(1) as u32;
        for (part, content) in bytes.chunks(traces::MAX_SEGMENT_BYTES).enumerate() {
            self.catalog
                .record(object, (part as u32, parts), content)
                .await?;
        }
        Ok(())
    }

    async fn get(&self, object: &TraceObject) -> Result<Option<Vec<u8>>, Status> {
        let mut bytes = Vec::with_capacity(object.byte_length as usize);
        let mut part = 0;
        loop {
            let found = match self.catalog.find(object, part).await {
                Ok(found) => found,
                Err(error) if error.code() == tonic::Code::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            bytes.extend(found.content);
            part += 1;
            if part >= found.parts.max(1) {
                break;
            }
        }
        Ok(Some(bytes).filter(|bytes| holds(object, bytes)))
    }

    async fn list(&self) -> Result<Vec<TraceObject>, Status> {
        self.catalog.list().await
    }

    async fn delete(&self) -> Result<(), Status> {
        self.catalog.forget().await.map(|_| ())
    }
}

/// Segments as objects on a Volume: presigned requests for S3, this machine's mapping for files.
struct Volume {
    catalog: Box<dyn Catalog>,
    volumes: HostVolumes,
}

#[tonic::async_trait]
impl TraceStore for Volume {
    async fn put(&self, object: &TraceObject, bytes: &[u8]) -> Result<(), Status> {
        let grant = self.catalog.grant(object).await?;
        let (Some(volume), Some(blob)) = (grant.volume.as_ref(), grant.blob.as_ref()) else {
            return Err(Status::data_loss("Volume grant is incomplete"));
        };
        volume_objects::put(
            &ObjectGrant {
                volume_id: &volume.volume_id,
                source: &volume.source,
                key: &grant.key,
                blob,
                presigned: grant.presigned.as_ref(),
            },
            bytes,
            &self.volumes,
        )
        .await
    }

    async fn get(&self, object: &TraceObject) -> Result<Option<Vec<u8>>, Status> {
        let found = match self.catalog.find(object, 0).await {
            Ok(found) => found,
            Err(error) if error.code() == tonic::Code::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let volume = found
            .volume
            .as_ref()
            .ok_or_else(|| Status::data_loss("the trace segment names no Volume"))?;
        // A file Volume this machine does not map by ID is read at its source path, when that
        // path is here.
        let mut volumes = self.volumes.clone();
        if found.presigned.is_none()
            && !volumes.contains_key(&volume.volume_id)
            && let Ok(path) = supertag_protocol::volumes::file_volume_path(&volume.source)
            && let Ok(mapped) = supertag_workspaces::artifact_volumes::FileVolume::open(&path)
        {
            let mut mapping = volumes.as_ref().clone();
            mapping.insert(volume.volume_id.clone(), mapped);
            volumes = std::sync::Arc::new(mapping);
        }
        volume_objects::get(
            &ObjectGrant {
                volume_id: &volume.volume_id,
                source: &volume.source,
                key: &found.key,
                blob: &blob(object),
                presigned: found.presigned.as_ref(),
            },
            &volumes,
        )
        .await
    }

    async fn list(&self) -> Result<Vec<TraceObject>, Status> {
        self.catalog.list().await
    }

    async fn delete(&self) -> Result<(), Status> {
        // The Control Plane queues the Volume's objects for deletion, as its other objects are.
        self.catalog.forget().await.map(|_| ())
    }
}

/// Segments as files in this Worker Host's artifact storage, beside its checkpoints. Only this
/// host reads them back.
struct Host {
    catalog: Box<dyn Catalog>,
    root: Option<PathBuf>,
    prefix: String,
}

impl Host {
    fn root(&self, holder: &str) -> Result<&Path, Status> {
        self.root.as_deref().ok_or_else(|| {
            Status::failed_precondition(if holder.is_empty() {
                "this Worker Host has no artifact storage to keep a trace in".to_owned()
            } else {
                format!(
                    "Worker Host {holder} holds this trace in its artifact storage; read it on that machine"
                )
            })
        })
    }
}

#[tonic::async_trait]
impl TraceStore for Host {
    async fn put(&self, object: &TraceObject, bytes: &[u8]) -> Result<(), Status> {
        let root = self.root("")?.to_owned();
        let key = traces::object_key(&self.prefix, &object.name, object.segment);
        let written = root.join(&key);
        let (blob, content) = (blob(object), bytes.to_vec());
        // A segment is written once: the same bytes again are left as they are, and other
        // bytes never replace them.
        match std::fs::read(root.join(&key)) {
            Ok(stored) if stored == bytes => return self.catalog.record(object, (0, 1), &[]).await,
            Ok(_) => {
                return Err(Status::already_exists(
                    "the trace already holds other bytes for this segment",
                ));
            }
            Err(_) => {}
        }
        tokio::task::spawn_blocking(move || {
            crate::worklet::checkpoints::save_held(&root, &key, &blob, &content)
        })
        .await
        .map_err(|_| Status::internal("the trace segment could not be kept on this host"))?
        .map_err(|error| {
            crate::failures::noted(
                Status::internal("the trace segment could not be kept on this host"),
                &error,
            )
        })?;
        // A segment the Control Plane will not record, as from a Worker that lost its lease,
        // is not kept.
        let recorded = self.catalog.record(object, (0, 1), &[]).await;
        if recorded.is_err() {
            let _ = std::fs::remove_file(written);
        }
        recorded
    }

    async fn get(&self, object: &TraceObject) -> Result<Option<Vec<u8>>, Status> {
        let found = match self.catalog.find(object, 0).await {
            Ok(found) => found,
            Err(error) if error.code() == tonic::Code::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let root = self.root(&found.holder_host_id)?;
        supertag_workspaces::artifact_volumes::key_parts(&found.key, &blob(object))
            .map_err(|_| Status::data_loss("the trace segment's key is not a trace object's"))?;
        let path = root.join(&found.key);
        Ok(std::fs::read(path)
            .ok()
            .filter(|bytes| holds(object, bytes)))
    }

    async fn list(&self) -> Result<Vec<TraceObject>, Status> {
        self.catalog.list().await
    }

    async fn delete(&self) -> Result<(), Status> {
        let forgotten = self.catalog.forget().await?;
        // The record is gone either way; this machine removes the files when it holds them.
        if let Some(root) = &self.root {
            for key in &forgotten.host_keys {
                let _ = std::fs::remove_file(root.join(key));
            }
            let directory = root.join(&self.prefix);
            let _ = std::fs::remove_dir(directory.join(traces::RAW));
            let _ = std::fs::remove_dir(directory);
        }
        Ok(())
    }
}
