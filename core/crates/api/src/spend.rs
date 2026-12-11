use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::Api;

impl Api {
    pub fn spend_service(&self) -> spend_server::SpendServer<Self> {
        spend_server::SpendServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl spend_server::Spend for Api {
    async fn get_spend(
        &self,
        request: Request<GetSpendRequest>,
    ) -> Result<Response<SpendReport>, Status> {
        self.forward(request, |channel, request| async {
            spend_client::SpendClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .get_spend(request)
                .await
        })
        .await
    }
}

impl Api {
    pub fn project_overview_service(
        &self,
    ) -> project_overviews_server::ProjectOverviewsServer<Self> {
        project_overviews_server::ProjectOverviewsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl project_overviews_server::ProjectOverviews for Api {
    async fn get_project_overview(
        &self,
        request: Request<GetProjectOverviewRequest>,
    ) -> Result<Response<ProjectOverview>, Status> {
        self.forward(request, |channel, request| async {
            project_overviews_client::ProjectOverviewsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .get_project_overview(request)
                .await
        })
        .await
    }
}
