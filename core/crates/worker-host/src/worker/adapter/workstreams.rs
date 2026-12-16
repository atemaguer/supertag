use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        Approval, ApprovalState, AskAttemptTagRequest, AskTagResponse, HarnessAskTagRequest,
        HarnessPostWorkstreamRequest, HarnessReadMailboxRequest, HarnessReadWorkstreamRequest,
        HarnessSendTagMessageRequest, ListMailboxMessagesResponse, MessageSessionRequest,
        MessageSessionResponse, PostAttemptWorkstreamRequest, PostAttemptWorkstreamResponse,
        ReadAttemptWorkstreamRequest, ReadAttemptWorkstreamResponse, ReadMailboxRequest,
        ReportSessionConflictRequest, ReportSessionConflictResponse, SendAttemptTagMessageRequest,
        SendTagMessageResponse,
        harness_mailbox_server::{HarnessMailbox, HarnessMailboxServer},
        harness_workstreams_server::{HarnessWorkstreams, HarnessWorkstreamsServer},
    },
};
use tonic::{Request, Response, Status};

use super::Bridge;

impl Bridge {
    pub(super) fn workstreams_service(&self) -> HarnessWorkstreamsServer<Self> {
        HarnessWorkstreamsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    pub(super) fn mailbox_service(&self) -> HarnessMailboxServer<Self> {
        HarnessMailboxServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    fn record_pending(
        &self,
        state: &mut super::AttemptState,
        approval: Option<&Approval>,
    ) -> Result<(), Status> {
        if let Some(approval) = approval
            && approval.state() == ApprovalState::Pending
        {
            if approval.run_id != self.run_id() || approval.attempt_id != self.assignment.attempt_id
            {
                return Err(Status::data_loss(
                    "approval response belongs to a different Attempt",
                ));
            }
            state.observe_approval(approval);
        }
        Ok(())
    }
}

#[tonic::async_trait]
impl HarnessWorkstreams for Bridge {
    async fn read(
        &self,
        request: Request<HarnessReadWorkstreamRequest>,
    ) -> Result<Response<ReadAttemptWorkstreamResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        let input = request.into_inner();
        // Reads are repeated freely; a post carries an operation ID the Control
        // Plane replays, so both ride out a Control Plane partition within authority.
        let upstream = ReadAttemptWorkstreamRequest {
            after_sequence: input.after_sequence,
            limit: input.limit,
            cursor: input.cursor,
        };
        self.retry(upstream, |request| {
            let mut client = self.coordination.workstreams.clone();
            async move { client.read_attempt_workstream(request).await }
        })
        .await
    }
    async fn post(
        &self,
        request: Request<HarnessPostWorkstreamRequest>,
    ) -> Result<Response<PostAttemptWorkstreamResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let mut state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition(
                "execution is not accepting posts",
            ));
        }
        let input = request.into_inner();
        let upstream = PostAttemptWorkstreamRequest {
            operation_id: input.operation_id,
            body: self.redact(&input.body),
            to_tag_ids: input.to_tag_ids,
        };
        let post = self
            .retry(upstream, |request| {
                let mut client = self.coordination.workstreams.clone();
                async move { client.post_attempt_workstream(request).await }
            })
            .await?;
        self.record_pending(&mut state, post.get_ref().approval.as_ref())?;
        Ok(post)
    }
}

#[tonic::async_trait]
impl HarnessMailbox for Bridge {
    async fn read_review_file(
        &self,
        request: Request<supertag_protocol::v2::HarnessReadReviewFileRequest>,
    ) -> Result<Response<supertag_protocol::v2::HarnessReviewFile>, Status> {
        self.review_file(request).await
    }
    async fn read_review_patch(
        &self,
        request: Request<supertag_protocol::v2::HarnessReadReviewPatchRequest>,
    ) -> Result<Response<supertag_protocol::v2::HarnessReviewPatch>, Status> {
        self.review_patch(request).await
    }

    async fn send_message(
        &self,
        request: Request<HarnessSendTagMessageRequest>,
    ) -> Result<Response<SendTagMessageResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let mut state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        let input = request.into_inner();
        // The Control Plane replays a send by its operation ID.
        let upstream = SendAttemptTagMessageRequest {
            kind: input.kind,
            operation_id: input.operation_id,
            recipient_tag_id: input.recipient_tag_id,
            text: self.redact(&input.text),
            review: input.review,
            recipient_project_id: input.recipient_project_id,
            reply_to: input.reply_to,
        };
        let sent = self
            .retry(upstream, |request| {
                let mut client = self.coordination.mailbox.clone();
                async move { client.send_message(request).await }
            })
            .await?;
        self.record_pending(&mut state, sent.get_ref().approval.as_ref())?;
        Ok(sent)
    }
    async fn ask_tag(
        &self,
        request: Request<HarnessAskTagRequest>,
    ) -> Result<Response<AskTagResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        // Keep completion ordered after this effect.
        let state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        let input = request.into_inner();
        // The Control Plane replays an ask by its operation ID.
        let upstream = AskAttemptTagRequest {
            operation_id: input.operation_id,
            text: self.redact(&input.text),
        };
        let response = self
            .retry(upstream, |request| {
                let mut client = self.coordination.mailbox.clone();
                async move { client.ask_tag(request).await }
            })
            .await;
        drop(state);
        response
    }

    /// The adapter passes on a conflict warning of the operator's mascc. Only an Attempt whose
    /// checkout its Worklet attached to mascc has such warnings; any other adapter is refused, so
    /// it cannot name itself a Session to message.
    async fn report_session_conflict(
        &self,
        request: Request<ReportSessionConflictRequest>,
    ) -> Result<Response<ReportSessionConflictResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        if !self.reports_to_mascc {
            return Err(Status::permission_denied(
                "this Attempt's checkout is not attached to mascc",
            ));
        }
        let state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        // The Control Plane renews the same conflict on a repeat.
        let response = self
            .retry(request.into_inner(), |request| {
                let mut client = self.coordination.mailbox.clone();
                async move { client.report_session_conflict(request).await }
            })
            .await;
        drop(state);
        response
    }

    async fn delegate_project(
        &self,
        request: Request<supertag_protocol::v2::DelegateProjectRequest>,
    ) -> Result<Response<supertag_protocol::v2::ProjectDelegation>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        let mut input = request.into_inner();
        input.statement = self.redact(&input.statement);
        let response = self
            .retry(input, |request| {
                let mut client = self.coordination.mailbox.clone();
                async move { client.delegate_project(request).await }
            })
            .await;
        drop(state);
        response
    }

    async fn message_session(
        &self,
        request: Request<MessageSessionRequest>,
    ) -> Result<Response<MessageSessionResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let mut state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        let input = request.into_inner();
        // The Control Plane replays a send by its operation ID.
        let upstream = MessageSessionRequest {
            operation_id: input.operation_id,
            session: input.session,
            text: self.redact(&input.text),
        };
        let sent = self
            .retry(upstream, |request| {
                let mut client = self.coordination.mailbox.clone();
                async move { client.message_session(request).await }
            })
            .await?;
        self.record_pending(&mut state, sent.get_ref().approval.as_ref())?;
        Ok(sent)
    }

    async fn read(
        &self,
        request: Request<HarnessReadMailboxRequest>,
    ) -> Result<Response<ListMailboxMessagesResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition("execution is complete"));
        }
        let input = request.into_inner();
        let upstream = ReadMailboxRequest {
            limit: input.limit,
            cursor: input.cursor,
        };
        self.retry(upstream, |request| {
            let mut client = self.coordination.mailbox.clone();
            async move { client.read_mailbox(request).await }
        })
        .await
    }
}
