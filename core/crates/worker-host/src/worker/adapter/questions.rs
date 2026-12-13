use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        AskQuestionRequest, HarnessAskQuestionRequest, ProjectQuestion,
        harness_questions_server::{HarnessQuestions, HarnessQuestionsServer},
    },
};
use tonic::{Request, Response, Status};

use super::Bridge;

impl Bridge {
    pub(super) fn questions_service(&self) -> HarnessQuestionsServer<Self> {
        HarnessQuestionsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl HarnessQuestions for Bridge {
    async fn ask_question(
        &self,
        request: Request<HarnessAskQuestionRequest>,
    ) -> Result<Response<ProjectQuestion>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let mut state = self.state.lock().await;
        if state.outcome.is_some() {
            return Err(Status::failed_precondition(
                "execution is not accepting questions",
            ));
        }
        let input = request.into_inner();
        // An exact repeat of this Attempt's question returns its durable receipt.
        let ask = AskQuestionRequest {
            operation_id: input.operation_id,
            text: self.redact(&input.text),
        };
        let question = self
            .retry(ask, |request| {
                let mut host = self.host.clone();
                async move { host.ask_question(request).await }
            })
            .await?;
        // The turn ends waiting on the person it asked.
        state.asked_person = true;
        drop(state);
        Ok(question)
    }
}
