//! The `schedule` and `cancel_schedule` tools for the supervised Attempt. The Worker Host names
//! the Attempt, so an adapter cannot schedule as another one, and redacts the note.
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        AttemptScheduleResponse, CancelAttemptScheduleRequest, CreateAttemptScheduleRequest,
        harness_schedules_server::{HarnessSchedules, HarnessSchedulesServer},
    },
};
use tonic::{Request, Response, Status};

use super::Bridge;

impl Bridge {
    pub(super) fn schedules_service(&self) -> HarnessSchedulesServer<Self> {
        HarnessSchedulesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    async fn schedulable(&self) -> Result<(), Status> {
        self.require_attached()?;
        if self.state.lock().await.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        Ok(())
    }
}

// The Control Plane replays a creation by its operation ID and a cancellation is idempotent,
// so both are repeated across a Control Plane partition within authority.
#[tonic::async_trait]
impl HarnessSchedules for Bridge {
    async fn tag_context(
        &self,
        req: Request<supertag_protocol::v2::TagContextFilesRequest>,
    ) -> Result<Response<supertag_protocol::v2::SubscriptionResult>, Status> {
        use crate::worker::tag_context;
        use supertag_protocol::v2::{BlobReference, InspectAttemptRequest, SubscriptionResult};
        self.authenticate(&req)?;
        self.schedulable().await?;
        let input = req.into_inner();
        let run = self
            .assignment
            .run
            .as_ref()
            .ok_or_else(|| Status::failed_precondition("missing Run"))?;
        let b =
            tag_context::binding(run).ok_or_else(|| Status::permission_denied("no Tag Context"))?;
        let attempt = InspectAttemptRequest {
            run_id: run.run_id.clone(),
            attempt_id: self.assignment.attempt_id.clone(),
            lease_token: self.assignment.lease_token.clone(),
        };
        let mut files = tag_context::load(&self.storage, attempt.clone(), b).await?;
        if input.patch_json.is_empty() {
            files.retain(|path, _| !path.starts_with("skills/"));
            return Ok(Response::new(SubscriptionResult {
                summary: serde_json::json!({"revision":b.revision,"knowledge":files}).to_string(),
            }));
        }
        if b.project.is_empty() {
            return Err(Status::permission_denied("event context is read-only"));
        }
        let patch = self.redact(&input.patch_json);
        let reason = self.redact(&input.rationale);
        if patch != input.patch_json || reason != input.rationale {
            return Err(Status::invalid_argument("remove sensitive values"));
        }
        let (proposal, data) =
            tokio::task::spawn_blocking(move || tag_context::candidate(files, &patch, reason))
                .await
                .map_err(|_| Status::internal("candidate preparation failed"))?
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let sanitized: String = String::from_utf8_lossy(&data).into_owned();
        if self.redact(&sanitized) != sanitized {
            return Err(Status::invalid_argument("remove sensitive values"));
        }
        tag_context::transfer(
            &self.storage,
            attempt,
            BlobReference {
                sha256: proposal.digest.clone(),
                byte_length: proposal.bytes,
            },
            Some(&data),
        )
        .await?;
        let result = self
            .retry(proposal, |request| {
                let mut client = self.coordination.memory.clone();
                async move { client.stage_tag_context(request).await }
            })
            .await?;
        Ok(Response::new(SubscriptionResult {
            summary: result.into_inner().json,
        }))
    }
    async fn subscription(
        &self,
        req: Request<supertag_protocol::v2::SubscriptionRequest>,
    ) -> Result<Response<supertag_protocol::v2::SubscriptionResult>, Status> {
        self.authenticate(&req)?;
        self.schedulable().await?;
        let mut input = req.into_inner();
        input.instructions = self.redact(&input.instructions);
        input.filter = self.redact(&input.filter);
        self.retry(input, |request| {
            let mut client = self.coordination.schedules.clone();
            async move { client.subscription(request).await }
        })
        .await
    }
    async fn create(
        &self,
        request: Request<CreateAttemptScheduleRequest>,
    ) -> Result<Response<AttemptScheduleResponse>, Status> {
        self.authenticate(&request)?;
        self.schedulable().await?;
        let mut input = request.into_inner();
        input.note = self.redact(&input.note);
        self.retry(input, |request| {
            let mut client = self.coordination.schedules.clone();
            async move { client.create(request).await }
        })
        .await
    }

    async fn cancel(
        &self,
        request: Request<CancelAttemptScheduleRequest>,
    ) -> Result<Response<AttemptScheduleResponse>, Status> {
        self.authenticate(&request)?;
        self.schedulable().await?;
        let input = request.into_inner();
        self.retry(input, |request| {
            let mut client = self.coordination.schedules.clone();
            async move { client.cancel(request).await }
        })
        .await
    }
}
