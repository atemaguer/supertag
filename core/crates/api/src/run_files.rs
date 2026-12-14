use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::Api;

impl Api {
    pub fn run_files_service(&self) -> run_files_server::RunFilesServer<Self> {
        run_files_server::RunFilesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    pub fn attempt_run_files_service(
        &self,
    ) -> attempt_run_files_server::AttemptRunFilesServer<Self> {
        attempt_run_files_server::AttemptRunFilesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl run_files_server::RunFiles for Api {
    /// Forwards a client's call to the state owner's RunFiles service. It returns locations
    /// only; no file content crosses the Control Plane.
    async fn locate(
        &self,
        request: Request<LocateRunFilesRequest>,
    ) -> Result<Response<RunFileLocations>, Status> {
        self.forward(request, |channel, request| async {
            run_files_client::RunFilesClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .locate(request)
                .await
        })
        .await
    }
}

#[tonic::async_trait]
impl attempt_run_files_server::AttemptRunFiles for Api {
    async fn report_location(
        &self,
        request: Request<ReportRunFilesLocationRequest>,
    ) -> Result<Response<ReportRunFilesLocationResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_run_files_client::AttemptRunFilesClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .report_location(request)
                .await
        })
        .await
    }
}
