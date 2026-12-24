use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::Api;

impl Api {
    pub fn session_routes_service(&self) -> session_routes_server::SessionRoutesServer<Self> {
        session_routes_server::SessionRoutesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl session_routes_server::SessionRoutes for Api {
    async fn start(
        &self,
        request: Request<StartSessionRouteRequest>,
    ) -> Result<Response<SessionRouteReceipt>, Status> {
        self.forward(request, |channel, request| async {
            session_routes_client::SessionRoutesClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .start(request)
                .await
        })
        .await
    }

    async fn get(
        &self,
        request: Request<GetSessionRouteRequest>,
    ) -> Result<Response<SessionRouteObservation>, Status> {
        self.forward(request, |channel, request| async {
            session_routes_client::SessionRoutesClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .get(request)
                .await
        })
        .await
    }
}
