//! The Tag's other Sessions and its Projects for the supervised Attempt. The Worker Host
//! names the Attempt; an adapter cannot read as another one.
//!
//! `read_trace` is the one read the Worker Host does more than relay: the Control Plane decides
//! whether the turn's Tag may read the trace and says where its normalized form is, and this
//! host reads it from the trace store and returns a bounded range of its steps.
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        ClaimProjectTaskRequest, CreateProjectTaskRequest, DeleteTraceResponse,
        FindTagTraceRequest, ListProjectTasksRequest, ListProjectTasksResponse,
        ListTagProjectsRequest, ListTagProjectsResponse, ListTagSessionsRequest,
        ListTagSessionsResponse, ProjectTask, ReadTagProjectRequest, ReadTagSessionRequest,
        ReadTagSessionResponse, ReadTagTraceRequest, ReadTagTraceResponse, ReadTagTurnRequest,
        ReadTagTurnResponse, SearchTagSessionsRequest, SearchTagSessionsResponse,
        SearchTracesRequest, SearchTracesResponse, SetTagSessionSummaryRequest,
        SetTagSessionSummaryResponse, StoredTraceObject, TagProjectView, TagTraceSubagent,
        TraceBackend, TraceObject, UpdateProjectTaskRequest, UpdateProjectTaskResponse,
        VolumeObjectGrant,
        harness_tag_sessions_server::{HarnessTagSessions, HarnessTagSessionsServer},
    },
};
use tonic::{Code, Request, Response, Status};

use super::Bridge;
use crate::traces::{Catalog, Place, read};

/// The Control Plane's record of a trace the supervised turn's Tag may read: it reads the
/// normalized form, and writes or deletes nothing. Every read is authorized again by the
/// Control Plane, under the reading Attempt's lease.
struct ReaderCatalog {
    bridge: Bridge,
    run_id: String,
    attempt_id: String,
    /// What the Control Plane already returned for the first part.
    first: StoredTraceObject,
}

fn read_only<T>() -> Result<T, Status> {
    Err(Status::permission_denied(
        "a Tag's turn reads a trace; it writes and deletes none",
    ))
}

#[tonic::async_trait]
impl Catalog for ReaderCatalog {
    async fn record(&self, _: &TraceObject, _: (u32, u32), _: &[u8]) -> Result<(), Status> {
        read_only()
    }

    async fn grant(&self, _: &TraceObject) -> Result<VolumeObjectGrant, Status> {
        read_only()
    }

    async fn find(&self, object: &TraceObject, part: u32) -> Result<StoredTraceObject, Status> {
        if self.first.object.as_ref() != Some(object) {
            return Err(Status::not_found("the trace has no such object to read"));
        }
        if part == 0 {
            return Ok(self.first.clone());
        }
        self.bridge
            .find_trace(&self.run_id, &self.attempt_id, part)
            .await?
            .normalized
            .ok_or_else(|| Status::not_found("the trace has no such object to read"))
    }

    async fn list(&self) -> Result<Vec<TraceObject>, Status> {
        Ok(self.first.object.iter().cloned().collect())
    }

    async fn forget(&self) -> Result<DeleteTraceResponse, Status> {
        read_only()
    }
}

impl Bridge {
    pub(super) fn tag_sessions_service(&self) -> HarnessTagSessionsServer<Self> {
        HarnessTagSessionsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    async fn readable(&self) -> Result<(), Status> {
        self.require_attached()?;
        if self.state.lock().await.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        Ok(())
    }

    async fn find_trace(
        &self,
        run_id: &str,
        attempt_id: &str,
        part: u32,
    ) -> Result<supertag_protocol::v2::FindTagTraceResponse, Status> {
        let input = FindTagTraceRequest {
            run_id: run_id.to_owned(),
            attempt_id: attempt_id.to_owned(),
            part,
        };
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.find_trace(request).await }
        })
        .await
        .map(Response::into_inner)
    }
}

// Reads are repeated freely across a Control Plane partition within authority. A creation is
// one per Run and the Control Plane replays it, so it is repeated the same way.
#[tonic::async_trait]
impl HarnessTagSessions for Bridge {
    async fn list_tasks(
        &self,
        request: Request<ListProjectTasksRequest>,
    ) -> Result<Response<ListProjectTasksResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.list_tasks(request).await }
        })
        .await
    }

    async fn create_task(
        &self,
        request: Request<CreateProjectTaskRequest>,
    ) -> Result<Response<ProjectTask>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.create_task(request).await }
        })
        .await
    }

    async fn update_task(
        &self,
        request: Request<UpdateProjectTaskRequest>,
    ) -> Result<Response<UpdateProjectTaskResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.update_task(request).await }
        })
        .await
    }

    async fn claim_task(
        &self,
        request: Request<ClaimProjectTaskRequest>,
    ) -> Result<Response<UpdateProjectTaskResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.claim_task(request).await }
        })
        .await
    }

    async fn list_sessions(
        &self,
        request: Request<ListTagSessionsRequest>,
    ) -> Result<Response<ListTagSessionsResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.list_sessions(request).await }
        })
        .await
    }

    async fn search_sessions(
        &self,
        request: Request<SearchTagSessionsRequest>,
    ) -> Result<Response<SearchTagSessionsResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.search_sessions(request).await }
        })
        .await
    }

    async fn read_session(
        &self,
        request: Request<ReadTagSessionRequest>,
    ) -> Result<Response<ReadTagSessionResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.read_session(request).await }
        })
        .await
    }

    /// A replacement, so a repeat after a Control Plane partition writes the same summary.
    async fn set_summary(
        &self,
        request: Request<SetTagSessionSummaryRequest>,
    ) -> Result<Response<SetTagSessionSummaryResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.set_summary(request).await }
        })
        .await
    }

    async fn read_turn(
        &self,
        request: Request<ReadTagTurnRequest>,
    ) -> Result<Response<ReadTagTurnResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.read_turn(request).await }
        })
        .await
    }

    async fn list_projects(
        &self,
        request: Request<ListTagProjectsRequest>,
    ) -> Result<Response<ListTagProjectsResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.list_projects(request).await }
        })
        .await
    }

    async fn read_project(
        &self,
        request: Request<ReadTagProjectRequest>,
    ) -> Result<Response<TagProjectView>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.read_project(request).await }
        })
        .await
    }

    /// Relayed: the Control Plane keeps the index, and decides what this turn may find in it.
    async fn search_traces(
        &self,
        request: Request<SearchTracesRequest>,
    ) -> Result<Response<SearchTracesResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.tag_sessions.clone();
            async move { client.search_traces(request).await }
        })
        .await
        .map_err(|error| match error.code() {
            Code::Unimplemented => Status::failed_precondition(
                "This Control Plane keeps no search index of traces: it is older than this Worker Host.",
            ),
            _ => error,
        })
    }

    async fn read_trace(
        &self,
        request: Request<ReadTagTraceRequest>,
    ) -> Result<Response<ReadTagTraceResponse>, Status> {
        self.authenticate(&request)?;
        self.readable().await?;
        let input = request.into_inner();
        let limit = match input.limit {
            0 => read::DEFAULT_STEPS,
            1..=read::MAX_STEPS => input.limit,
            _ => {
                return Err(Status::invalid_argument(format!(
                    "limit must be an integer between 1 and {}",
                    read::MAX_STEPS
                )));
            }
        };
        let found = self.find_trace(&input.run_id, &input.attempt_id, 0).await?;
        let trace = found.trace.unwrap_or_default();
        let mut response = ReadTagTraceResponse {
            session_id: found.session_id,
            attempt_id: trace.attempt_id.clone(),
            harness: trace.harness.clone(),
            schema_version: trace.schema_version.clone(),
            step_count: trace.step_count,
            ..Default::default()
        };
        let unreadable = |mut response: ReadTagTraceResponse, why: String| {
            response.unreadable = why;
            Ok(Response::new(response))
        };
        let Some((first, object)) = found
            .normalized
            .and_then(|first| Some((first.clone(), first.object?)))
        else {
            return unreadable(
                response,
                "This turn's trace has no normalized form: its harness left only its own records, which read_trace does not read. read_turn shows the turn's messages and activity.".into(),
            );
        };
        let store = crate::traces::open(
            Box::new(ReaderCatalog {
                bridge: self.clone(),
                run_id: input.run_id.clone(),
                attempt_id: trace.attempt_id.clone(),
                first,
            }),
            Place {
                backend: trace.backend(),
                key_prefix: trace.key_prefix.clone(),
                volumes: self.storage.volumes.clone(),
                host_storage: self
                    .storage
                    .artifact_source
                    .as_ref()
                    .map(|storage| storage.root().to_owned()),
            },
        )?;
        let elsewhere = || match trace.backend() {
            TraceBackend::Host => format!(
                "Worker Host {} holds this trace in its artifact storage, and this turn runs on another Worker Host, so it cannot be read from here.",
                trace.holder_host_id
            ),
            TraceBackend::Volume => format!(
                "Volume {} holds this trace, and this turn's Worker Host could not read it from there.",
                trace.volume_id
            ),
            _ => "The trace store no longer holds this trace's normalized form.".into(),
        };
        let bytes = match store.get(&object).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return unreadable(response, elsewhere()),
            // Another host's storage, or a Volume this host does not map.
            Err(error) if error.code() == Code::FailedPrecondition => {
                return unreadable(response, elsewhere());
            }
            Err(error) => return Err(error),
        };
        let document: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| Status::data_loss("the stored trace is not JSON"))?;
        let page = read::page(
            &document,
            &read::Range {
                trajectory_id: &input.trajectory_id,
                after: input.after,
                limit,
            },
        )?;
        response.schema_version = page.schema_version;
        response.step_count = page.step_count;
        response.steps = page.steps;
        response.next_after = page.next_after;
        response.cuts = page.cuts;
        response.subagents = page
            .subagents
            .into_iter()
            .map(|(trajectory_id, step_count)| TagTraceSubagent {
                trajectory_id,
                step_count,
            })
            .collect();
        Ok(Response::new(response))
    }
}
