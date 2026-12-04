use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::Api;

impl Api {
    pub fn attempt_mcp_effects_service(
        &self,
    ) -> attempt_mcp_effects_server::AttemptMcpEffectsServer<Self> {
        attempt_mcp_effects_server::AttemptMcpEffectsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl attempt_mcp_effects_server::AttemptMcpEffects for Api {
    async fn reserve(
        &self,
        request: Request<ReserveMcpEffectRequest>,
    ) -> Result<Response<ReserveMcpEffectResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mcp_effects_client::AttemptMcpEffectsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .reserve(request)
                .await
        })
        .await
    }

    async fn settle(
        &self,
        request: Request<SettleMcpEffectRequest>,
    ) -> Result<Response<SettleMcpEffectResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mcp_effects_client::AttemptMcpEffectsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .settle(request)
                .await
        })
        .await
    }

    async fn gate_tool(
        &self,
        request: Request<GateAttemptToolRequest>,
    ) -> Result<Response<RequestApprovalResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mcp_effects_client::AttemptMcpEffectsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .gate_tool(request)
                .await
        })
        .await
    }

    async fn record_workspace_mcp(
        &self,
        request: Request<RecordWorkspaceMcpRequest>,
    ) -> Result<Response<RecordWorkspaceMcpResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mcp_effects_client::AttemptMcpEffectsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .record_workspace_mcp(request)
                .await
        })
        .await
    }
}
