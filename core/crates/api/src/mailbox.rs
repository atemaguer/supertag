use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::Api;

impl Api {
    pub fn mailbox_service(&self) -> mailbox_server::MailboxServer<Self> {
        mailbox_server::MailboxServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    pub fn attempt_mailbox_service(&self) -> attempt_mailbox_server::AttemptMailboxServer<Self> {
        attempt_mailbox_server::AttemptMailboxServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl mailbox_server::Mailbox for Api {
    async fn wake_session_conflict(
        &self,
        request: Request<WakeSessionConflictRequest>,
    ) -> Result<Response<WakeSessionConflictResponse>, Status> {
        self.forward(request, |channel, request| async {
            mailbox_client::MailboxClient::new(channel)
                .wake_session_conflict(request)
                .await
        })
        .await
    }
    async fn list_messages(
        &self,
        request: Request<ListMailboxMessagesRequest>,
    ) -> Result<Response<ListMailboxMessagesResponse>, Status> {
        self.forward(request, |channel, request| async {
            mailbox_client::MailboxClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .list_messages(request)
                .await
        })
        .await
    }

    async fn change_grant(
        &self,
        request: Request<ChangeMailboxGrantRequest>,
    ) -> Result<Response<ChangeMailboxGrantResponse>, Status> {
        self.forward(request, |channel, request| async {
            mailbox_client::MailboxClient::new(channel)
                .change_grant(request)
                .await
        })
        .await
    }

    async fn list_grants(
        &self,
        request: Request<ListMailboxGrantsRequest>,
    ) -> Result<Response<ListMailboxGrantsResponse>, Status> {
        self.forward(request, |channel, request| async {
            mailbox_client::MailboxClient::new(channel)
                .list_grants(request)
                .await
        })
        .await
    }
}

#[tonic::async_trait]
impl attempt_mailbox_server::AttemptMailbox for Api {
    async fn delegate_project(
        &self,
        request: Request<DelegateProjectRequest>,
    ) -> std::result::Result<Response<ProjectDelegation>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mailbox_client::AttemptMailboxClient::new(channel)
                .delegate_project(request)
                .await
        })
        .await
    }

    async fn send_message(
        &self,
        request: Request<SendAttemptTagMessageRequest>,
    ) -> Result<Response<SendTagMessageResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mailbox_client::AttemptMailboxClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .send_message(request)
                .await
        })
        .await
    }
    async fn read_mailbox(
        &self,
        request: Request<ReadMailboxRequest>,
    ) -> Result<Response<ListMailboxMessagesResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mailbox_client::AttemptMailboxClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .read_mailbox(request)
                .await
        })
        .await
    }
    async fn ask_tag(
        &self,
        request: Request<AskAttemptTagRequest>,
    ) -> Result<Response<AskTagResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mailbox_client::AttemptMailboxClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .ask_tag(request)
                .await
        })
        .await
    }
    async fn report_session_conflict(
        &self,
        request: Request<ReportSessionConflictRequest>,
    ) -> Result<Response<ReportSessionConflictResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mailbox_client::AttemptMailboxClient::new(channel)
                .report_session_conflict(request)
                .await
        })
        .await
    }
    async fn message_session(
        &self,
        request: Request<MessageSessionRequest>,
    ) -> Result<Response<MessageSessionResponse>, Status> {
        self.forward_attempt(request, |channel, request| async {
            attempt_mailbox_client::AttemptMailboxClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .message_session(request)
                .await
        })
        .await
    }
}
