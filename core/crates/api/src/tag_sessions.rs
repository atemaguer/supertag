use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::transfers::ApiTransfers;

impl ApiTransfers {
    pub fn attempt_tag_sessions_service(
        &self,
    ) -> attempt_tag_sessions_server::AttemptTagSessionsServer<Self> {
        attempt_tag_sessions_server::AttemptTagSessionsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl attempt_tag_sessions_server::AttemptTagSessions for ApiTransfers {
    async fn list_tasks(
        &self,
        request: Request<ListProjectTasksRequest>,
    ) -> Result<Response<ListProjectTasksResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .list_tasks(request)
                    .await
            })
            .await
    }

    async fn create_task(
        &self,
        request: Request<CreateProjectTaskRequest>,
    ) -> Result<Response<ProjectTask>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .create_task(request)
                    .await
            })
            .await
    }

    async fn update_task(
        &self,
        request: Request<UpdateProjectTaskRequest>,
    ) -> Result<Response<UpdateProjectTaskResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .update_task(request)
                    .await
            })
            .await
    }

    async fn claim_task(
        &self,
        request: Request<ClaimProjectTaskRequest>,
    ) -> Result<Response<UpdateProjectTaskResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .claim_task(request)
                    .await
            })
            .await
    }

    async fn list_sessions(
        &self,
        request: Request<ListTagSessionsRequest>,
    ) -> Result<Response<ListTagSessionsResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .list_sessions(request)
                    .await
            })
            .await
    }

    async fn search_sessions(
        &self,
        request: Request<SearchTagSessionsRequest>,
    ) -> Result<Response<SearchTagSessionsResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .search_sessions(request)
                    .await
            })
            .await
    }

    async fn read_session(
        &self,
        request: Request<ReadTagSessionRequest>,
    ) -> Result<Response<ReadTagSessionResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .read_session(request)
                    .await
            })
            .await
    }

    async fn set_summary(
        &self,
        request: Request<SetTagSessionSummaryRequest>,
    ) -> Result<Response<SetTagSessionSummaryResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .set_summary(request)
                    .await
            })
            .await
    }

    async fn read_turn(
        &self,
        request: Request<ReadTagTurnRequest>,
    ) -> Result<Response<ReadTagTurnResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .read_turn(request)
                    .await
            })
            .await
    }

    async fn search_traces(
        &self,
        request: Request<SearchTracesRequest>,
    ) -> Result<Response<SearchTracesResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .search_traces(request)
                    .await
            })
            .await
    }

    async fn list_projects(
        &self,
        request: Request<ListTagProjectsRequest>,
    ) -> Result<Response<ListTagProjectsResponse>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .list_projects(request)
                    .await
            })
            .await
    }

    async fn read_project(
        &self,
        request: Request<ReadTagProjectRequest>,
    ) -> Result<Response<TagProjectView>, Status> {
        self.api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .read_project(request)
                    .await
            })
            .await
    }

    /// The Control Plane decides whether the turn's trace may be read and where it is; an S3
    /// Volume's object is then signed here, where Volume credentials are.
    async fn find_trace(
        &self,
        request: Request<FindTagTraceRequest>,
    ) -> Result<Response<FindTagTraceResponse>, Status> {
        let mut found = self
            .api()
            .forward_attempt(request, |channel, request| async {
                attempt_tag_sessions_client::AttemptTagSessionsClient::new(channel)
                    .max_decoding_message_size(MAX_MESSAGE_BYTES)
                    .max_encoding_message_size(MAX_MESSAGE_BYTES)
                    .find_trace(request)
                    .await
            })
            .await?
            .into_inner();
        if let Some(normalized) = &mut found.normalized {
            self.sign_trace_object(normalized).await?;
        }
        Ok(Response::new(found))
    }
}
