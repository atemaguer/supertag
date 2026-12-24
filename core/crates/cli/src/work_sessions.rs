use anyhow::Result;
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        CloseWorkSessionRequest, GetSessionRouteRequest, GetWorkSessionRequest,
        ListWorkSessionsRequest, NativeConversation, SessionRouteReceipt, SessionRouteState,
        StartSessionRouteRequest, WorkSession, session_routes_client::SessionRoutesClient,
        work_sessions_client::WorkSessionsClient,
    },
};

use crate::{Connection, connect_operator, request};

// Options for `supertag get sessions`: the Work Sessions started from a parent Session.
#[derive(Args)]
pub struct ListArgs {
    /// Tag that started the Work Sessions.
    #[arg(long, required_unless_present = "id", conflicts_with = "id")]
    parent_tag: Option<String>,
    /// Session that started the Work Sessions.
    #[arg(long, required_unless_present = "id", conflicts_with = "id")]
    parent_session: Option<String>,
    /// Only Work Sessions started by this Run.
    #[arg(long, conflicts_with = "id")]
    starter_run: Option<String>,
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=100), conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

#[derive(Subcommand)]
pub enum SessionCommand {
    /// Close a Work Session, so it no longer counts toward its Tag's open Work Sessions. A closed
    /// Work Session cannot be continued.
    Close {
        /// Work Session ID.
        work_session_id: String,
        /// Close it without landing its changes, where its Workspace would merge them.
        #[arg(long)]
        discard: bool,
    },
    /// Move a Session to another provider account, a credential profile its Worker Host offers, by
    /// starting one Run there in a new conversation.
    Route {
        #[command(subcommand)]
        command: RouteCommand,
    },
}

#[derive(Subcommand)]
pub enum RouteCommand {
    /// Start one Run of the Session under a credential profile, and keep the Session on it. Starts
    /// only while the expected Run is still the Session's latest and ended cleanly, and at most
    /// once for an operation ID. Prints the receipt.
    Start {
        /// Idempotency key: a repeat of the same request returns the first receipt, and any other
        /// request with the key is refused.
        #[arg(long)]
        operation_id: String,
        /// Session to move: a Work Session, or one you submit Runs to.
        #[arg(long)]
        session: String,
        /// The Session's latest Run, as you last saw it.
        #[arg(long)]
        expected_run: String,
        /// Credential profile to run it under.
        #[arg(long)]
        profile: String,
        /// Authorize a new conversation. A provider account cannot resume another's, so what only
        /// the old conversation held is not carried over.
        #[arg(long, required = true)]
        new_conversation: bool,
        /// What to ask. Leave it out to run the expected Run's own request again, if that Run
        /// failed.
        prompt: Option<String>,
    },
    /// Show what an operation ID did: started, absent, or unknown while a start could still be on
    /// its way.
    Get {
        /// The operation ID supplied to session route start.
        operation_id: String,
        /// If nothing started, retire the ID so that nothing can, and answer absent. A later start
        /// needs a new ID.
        #[arg(long)]
        fence: bool,
    },
}

fn receipt(receipt: &SessionRouteReceipt) -> Value {
    json!({
        "operation_id": receipt.operation_id,
        "session_id": receipt.session_id,
        "profile": receipt.profile,
        "conversation": match receipt.conversation() {
            NativeConversation::Fresh => "fresh",
            NativeConversation::Unspecified => "unspecified",
        },
        "run_id": receipt.run_id,
        "tag_id": receipt.tag_id,
        "expected_run_id": receipt.expected_run_id,
        "accepted_at_ms": receipt.accepted_at_ms,
        "not_carried": receipt.not_carried,
        "carried": receipt.carried,
    })
}

async fn route(connection: Connection, command: RouteCommand) -> Result<()> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = SessionRoutesClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES);
    let output = match command {
        RouteCommand::Start {
            operation_id,
            session,
            expected_run,
            profile,
            new_conversation,
            prompt,
        } => {
            let conversation = if new_conversation {
                NativeConversation::Fresh
            } else {
                NativeConversation::Unspecified
            };
            let started = client
                .start(request(
                    StartSessionRouteRequest {
                        operation_id,
                        session_id: session,
                        expected_run_id: expected_run,
                        profile,
                        conversation: conversation.into(),
                        prompt: prompt.unwrap_or_default(),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            receipt(&started)
        }
        RouteCommand::Get {
            operation_id,
            fence,
        } => {
            let observed = client
                .get(request(
                    GetSessionRouteRequest {
                        operation_id,
                        fence,
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            json!({
                "operation_id": observed.operation_id,
                "known": match observed.state() {
                    SessionRouteState::Started => "started",
                    SessionRouteState::Absent => "absent",
                    SessionRouteState::Unknown | SessionRouteState::Unspecified => "unknown",
                },
                "receipt": observed.receipt.as_ref().map(receipt),
            })
        }
    };
    crate::terminal::print_json(&output)?;
    Ok(())
}

pub async fn run(connection: Connection, command: SessionCommand) -> Result<()> {
    let (work_session_id, discard) = match command {
        SessionCommand::Close {
            work_session_id,
            discard,
        } => (work_session_id, discard),
        SessionCommand::Route { command } => return route(connection, command).await,
    };
    let (channel, token) = connect_operator(connection).await?;
    let closed = close(channel, &token, work_session_id, false, discard).await?;
    crate::terminal::print_json(&view(&closed))?;
    Ok(())
}

/// Closes a Work Session; `delivery_pulled` records that its delivery was pulled, and `discard`
/// closes it without landing its changes.
pub(crate) async fn close(
    channel: ProtocolChannel,
    token: &str,
    work_session_id: String,
    delivery_pulled: bool,
    discard: bool,
) -> Result<WorkSession> {
    Ok(client(channel)
        .close(request(
            CloseWorkSessionRequest {
                work_session_id,
                delivery_pulled,
                discard,
            },
            token,
        )?)
        .await?
        .into_inner())
}

fn client(channel: ProtocolChannel) -> WorkSessionsClient<ProtocolChannel> {
    WorkSessionsClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

/// One Work Session, its latest Run, and its report; with `report_run`, the report of that
/// child Run.
pub(crate) async fn fetch(
    channel: ProtocolChannel,
    token: &str,
    work_session_id: String,
    report_run: Option<String>,
) -> Result<Value> {
    Ok(view(
        &client(channel)
            .get(request(
                GetWorkSessionRequest {
                    work_session_id,
                    report_run_id: report_run,
                },
                token,
            )?)
            .await?
            .into_inner(),
    ))
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let page = client(channel)
        .list(request(
            ListWorkSessionsRequest {
                parent_tag_id: args.parent_tag.unwrap_or_default(),
                parent_session_id: args.parent_session.unwrap_or_default(),
                starter_run_id: args.starter_run,
                limit: args.limit,
                cursor: args.cursor,
                ..Default::default()
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(json!({
        "work_sessions": page.work_sessions.iter().map(view).collect::<Vec<_>>(),
        "next_cursor": page.next_cursor,
        "open_work_sessions": page.open_work_sessions,
        "max_work_sessions": page.max_work_sessions,
    }))
}

pub(crate) fn view(session: &WorkSession) -> Value {
    json!({
        "work_session_id": session.work_session_id,
        "title": session.title,
        "parent_tag_id": session.parent_tag_id,
        "parent_session_id": session.parent_session_id,
        "starter_run_id": session.starter_run_id,
        "tag_id": session.tag_id,
        "latest_run_id": session.latest_run_id,
        "latest_run_state": session.latest_run_state().as_str_name(),
        "report_run_id": session.report_run_id,
        "report_run_state": session.report_run_state().as_str_name(),
        "project_id": session.project_id,
        "closed_at_ms": session.closed_at_ms,
        "close_reason": session.closed_at_ms.map(|_| session.close_reason().as_str_name()),
        "question": session.question.as_ref().map(|question| json!({
            "text": question.text,
            "run_id": question.run_id,
            "asked_at_ms": question.asked_at_ms,
            "published_at_ms": question.published_at_ms,
            "answer_run_id": question.answer_run_id,
        })),
        "workspace_delivery": session.workspace_delivery.as_ref().map(|delivery| json!({
            "workspace_id": delivery.workspace_id,
            "delivery_id": delivery.delivery_id,
            "base_commit": delivery.base_commit,
            "start_commit": delivery.start_commit,
            "head_commit": delivery.head_commit,
            "committed": delivery.committed,
            "changed_files": delivery.changed_files,
        })),
    })
}
