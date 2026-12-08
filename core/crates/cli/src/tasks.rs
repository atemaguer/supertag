//! `supertag task submit|cancel|events|usage|input|resolve-attempt|download`, and the Task read
//! behind `supertag get task`.

use std::path::PathBuf;

use anyhow::{Result, ensure};
use clap::{Subcommand, ValueEnum};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        AttemptDecision, CancelTaskRequest, DiagnoseTaskPlacementRequest, ExecutionLimits,
        GetTaskRequest, ListEventsRequest, ListNativeUsageRequest, ReportedCostLimit,
        ResolveAttemptRequest, SubmitTaskRequest, TaskEventKind, TaskState,
        operator_client::OperatorClient, placement_client::PlacementClient,
    },
};
use uuid::Uuid;

use crate::{Connection, print_task, request, task_json};

#[derive(Clone, Copy, ValueEnum)]
pub enum RecoveryDecision {
    Failed,
    Retry,
}

#[derive(Subcommand)]
pub enum TaskCommand {
    /// Accept one turn of work in a Tag's Session.
    Submit {
        /// Tag that does the work.
        #[arg(long)]
        tag: String,
        /// Session that the turn belongs to; a new name starts a new Session.
        #[arg(long)]
        session: String,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
        /// Stop the turn when its reported token count reaches this limit.
        #[arg(long)]
        max_reported_tokens: Option<u64>,
        /// Apply a provider-reported spending limit in minor currency units.
        #[arg(long, requires = "reported_cost_currency")]
        max_reported_cost_minor: Option<u64>,
        /// Three-letter currency for the reported cost limit.
        #[arg(long, requires = "max_reported_cost_minor")]
        reported_cost_currency: Option<String>,
        /// Limit native agents and Work Sessions started by this turn.
        #[arg(long)]
        max_native_agents: Option<u64>,
        /// Read declared output requirements from a JSON file.
        #[arg(long)]
        outputs: Option<PathBuf>,
        /// Include one submitted artifact file from the same Objective. Repeat for more files.
        #[arg(long = "artifact-input", value_name = "ARTIFACT_ID:PATH")]
        artifact_inputs: Vec<String>,
        prompt: String,
    },
    /// Cancel a Task.
    Cancel { task_id: String },
    /// Read a page of recorded Task events.
    Events {
        task_id: String,
        /// Only entries after this sequence number.
        #[arg(long, default_value_t = 0)]
        after: u64,
    },
    /// Print the trace of a Task Attempt: what its harness reasoned, each tool call with its
    /// input and output, and what it said, as one ATIF document. Operators only.
    Trace {
        task_id: String,
        /// The Task Attempt whose trace to print. Default: the Task's latest that stored one.
        #[arg(long)]
        attempt: Option<String>,
        /// Print the harness's own session records, as JSON lines, instead of the ATIF document.
        #[arg(long)]
        raw: bool,
        /// With traces kept on Worker Hosts: the artifact directory of the Worker Host that
        /// holds this one, on this machine. Default: the local services' host of that name.
        #[arg(long, value_name = "DIRECTORY")]
        host_storage: Option<PathBuf>,
    },
    /// Search the stored traces for steps that hold every word: what a harness reasoned, its
    /// tool calls, the start of each tool output, and what it said. Prints pointers, newest
    /// first, each with a snippet; `task trace` prints the trace a hit names. Operators only.
    Search {
        /// Words to find, matched whole in any case. Words joined by punctuation, or inside
        /// double quotes, must be side by side.
        query: String,
        /// Only this Tag's traces.
        #[arg(long)]
        tag: Option<String>,
        /// Only this Session's traces.
        #[arg(long)]
        session: Option<String>,
        /// Only traces of this harness, such as claude-code.
        #[arg(long)]
        harness: Option<String>,
        /// Only steps indexed at or after this RFC 3339 time or UTC date.
        #[arg(long)]
        since: Option<String>,
        /// Only steps indexed before this RFC 3339 time or UTC date.
        #[arg(long)]
        until: Option<String>,
        /// Most hits to return, up to 50.
        #[arg(long, default_value_t = 20)]
        limit: u32,
        /// Continue from the next_before the previous page returned.
        #[arg(long)]
        before: Option<u64>,
    },
    /// Read native token usage recorded for a Task Attempt.
    Usage {
        task_id: String,
        attempt_id: String,
        /// Only entries after this sequence number.
        #[arg(long, default_value_t = 0)]
        after: u64,
    },
    /// Send a message to a running Task, with a queued fallback if it cannot take it.
    Input {
        task_id: String,
        text: String,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Record an audited decision for a stopped, uncertain Task Attempt.
    ResolveAttempt {
        task_id: String,
        attempt_id: String,
        /// Mark the Attempt failed, or run the Task again.
        #[arg(long, value_enum)]
        decision: RecoveryDecision,
        /// What you checked that shows the Attempt stopped and what it did.
        #[arg(long)]
        evidence: String,
        /// Confirm that no process of this Attempt is still running.
        #[arg(long)]
        confirmed_stopped: bool,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
}

fn client(channel: ProtocolChannel) -> OperatorClient<ProtocolChannel> {
    OperatorClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

pub async fn run(connection: Connection, command: TaskCommand) -> Result<()> {
    match command {
        TaskCommand::Input {
            task_id,
            text,
            operation_id,
        } => crate::inputs::queue(connection, task_id, text, operation_id).await?,
        TaskCommand::Submit {
            tag,
            session,
            operation_id,
            max_reported_tokens,
            max_reported_cost_minor,
            reported_cost_currency,
            max_native_agents,
            outputs,
            artifact_inputs,
            prompt,
        } => {
            ensure!(
                !conversation_session(&session),
                "{session} is your conversation with {tag}, which the desktop app shows; send to it with supertag message {tag} TEXT. task submit runs a separate Session: name another --session."
            );
            let (mut operator, token) = crate::operator(connection).await?;
            let max_reported_cost = max_reported_cost_minor.zip(reported_cost_currency).map(
                |(amount_minor, currency)| ReportedCostLimit {
                    amount_minor,
                    currency,
                },
            );
            let execution_limits = (max_reported_tokens.is_some()
                || max_reported_cost.is_some()
                || max_native_agents.is_some())
            .then_some(ExecutionLimits {
                max_reported_tokens,
                max_reported_cost,
                max_native_agents,
            });
            let output_policy = outputs
                .as_deref()
                .map(crate::output_policy::read)
                .transpose()?;
            let input_artifacts = crate::task_artifact_inputs::parse(artifact_inputs)?;
            let task = operator
                .submit_task(request(
                    SubmitTaskRequest {
                        tag_id: tag,
                        session_id: session,
                        prompt,
                        operation_id: operation_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
                        execution_limits,
                        output_policy,
                        input_artifacts,
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            print_task(&task)?;
        }
        TaskCommand::Cancel { task_id } => {
            let (mut operator, token) = crate::operator(connection).await?;
            let task = operator
                .cancel_task(request(CancelTaskRequest { task_id }, &token)?)
                .await?
                .into_inner();
            print_task(&task)?;
        }
        TaskCommand::Trace {
            task_id,
            attempt,
            raw,
            host_storage,
        } => crate::traces::print(connection, task_id, attempt, raw, host_storage).await?,
        TaskCommand::Search {
            query,
            tag,
            session,
            harness,
            since,
            until,
            limit,
            before,
        } => {
            let time = |flag: &str, value: Option<String>| {
                value
                    .map(|value| crate::traces::time_ms(flag, &value))
                    .transpose()
            };
            let search = supertag_protocol::v2::SearchTracesRequest {
                query,
                tag_id: tag.unwrap_or_default(),
                session_id: session.unwrap_or_default(),
                harness: harness.unwrap_or_default(),
                since_ms: time("--since", since)?,
                until_ms: time("--until", until)?,
                limit,
                before,
            };
            crate::traces::search(connection, search).await?;
        }
        TaskCommand::Events { task_id, after } => {
            let (mut operator, token) = crate::operator(connection).await?;
            // The Control Plane returns a page at a time; read until a page comes back empty.
            let mut after = after;
            loop {
                let events = operator
                    .list_events(request(
                        ListEventsRequest {
                            task_id: task_id.clone(),
                            after_sequence: after,
                            limit: 100,
                        },
                        &token,
                    )?)
                    .await?
                    .into_inner()
                    .events;
                let Some(last) = events.last() else { break };
                after = last.sequence;
                for event in events {
                    crate::terminal::print_json(&event_json(&event))?;
                }
            }
        }
        TaskCommand::Usage {
            task_id,
            attempt_id,
            after,
        } => {
            let (mut operator, token) = crate::operator(connection).await?;
            let response = operator
                .list_native_usage(request(
                    ListNativeUsageRequest {
                        task_id,
                        attempt_id,
                        after_sequence: after,
                        limit: 100,
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            for report in response.reports {
                if let Some(usage) = report.native_usage {
                    crate::terminal::print_json(&json!({
                        "sequence": report.sequence,
                        "input_tokens": usage.input_tokens,
                        "cached_input_tokens": usage.cached_input_tokens,
                        "output_tokens": usage.output_tokens,
                        "total_tokens": usage.total_tokens,
                        "observed_model": usage.observed_model,
                        "reported_cost": report.amount_minor.zip(report.currency).map(|(amount_minor, currency)| json!({
                            "amount_minor": amount_minor, "currency": currency, "estimated": report.estimated,
                        })),
                    }))?;
                }
            }
        }
        TaskCommand::ResolveAttempt {
            task_id,
            attempt_id,
            decision,
            evidence,
            confirmed_stopped,
            operation_id,
        } => {
            let (mut operator, token) = crate::operator(connection).await?;
            let decision = match decision {
                RecoveryDecision::Failed => AttemptDecision::Failed,
                RecoveryDecision::Retry => AttemptDecision::Retry,
            };
            let resolution = operator
                .resolve_attempt(request(
                    ResolveAttemptRequest {
                        task_id,
                        attempt_id,
                        decision: decision as i32,
                        evidence,
                        confirmed_stopped,
                        operation_id: operation_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            crate::terminal::print_json(&json!({
                "task_id": resolution.task_id, "attempt_id": resolution.attempt_id,
                "decision": resolution.decision().as_str_name(),
                "operator_id": resolution.operator_id, "resolved_at_ms": resolution.resolved_at_ms,
            }))?;
        }
    }
    Ok(())
}

/// One line of `supertag task events`.
fn event_json(event: &supertag_protocol::v2::TaskEvent) -> Value {
    let kind = match event.kind() {
        TaskEventKind::Message => "message",
        TaskEventKind::Activity => "activity",
        TaskEventKind::Progress => "progress",
        TaskEventKind::ToolDecision => "tool_decision",
        TaskEventKind::Unspecified => "unspecified",
    };
    json!({
        "sequence": event.sequence,
        "recorded_at_ms": event.recorded_at_ms,
        "kind": kind,
        "text": event.text,
    })
}

/// A Session of a Tag's conversation, which only the Conversations service sends to.
fn conversation_session(session: &str) -> bool {
    session.starts_with("conversation/")
}

/// A queued Task also names what keeps every bound Worker Host from taking it, as
/// `supertag placement explain` does, when the caller may read placement.
/// `supertag get tasks`: recent Tasks, newest first.
#[derive(clap::Args)]
pub struct ListArgs {
    /// Only this Tag's Tasks.
    #[arg(long, conflicts_with = "id")]
    tag: Option<String>,
    /// Only this Session's Tasks.
    #[arg(long, conflicts_with = "id")]
    session: Option<String>,
    /// Most Tasks to return on one page, up to 100.
    #[arg(long, default_value_t = 20, conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

pub(crate) async fn list(connection: crate::Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = crate::connect_operator(connection).await?;
    let page = client(channel)
        .list_tasks(request(
            supertag_protocol::v2::ListTasksRequest {
                tag_id: args.tag.unwrap_or_default(),
                session_id: args.session.unwrap_or_default(),
                limit: args.limit,
                cursor: args.cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(serde_json::json!({
        "tasks": page.tasks.iter().map(task_json).collect::<Vec<_>>(),
        "next_cursor": page.next_cursor,
    }))
}

pub(crate) async fn fetch(channel: ProtocolChannel, token: &str, task_id: String) -> Result<Value> {
    let task = client(channel.clone())
        .get_task(request(GetTaskRequest { task_id }, token)?)
        .await?
        .into_inner();
    let mut value = task_json(&task);
    // A running Attempt that waits for the Worker Host holding its Session's last delivery.
    if let Some(holder) = &task.waiting_for_holder {
        value["waiting_for"] = json!({
            "requirement": "workspace-holder",
            "summary": supertag_protocol::waiting_for_holder(holder),
        });
    }
    if task.state() == TaskState::Queued
        && let Ok(diagnosis) = PlacementClient::new(channel)
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
            .diagnose_task(request(
                DiagnoseTaskPlacementRequest {
                    task_id: task.task_id.clone(),
                },
                token,
            )?)
            .await
    {
        let diagnosis = diagnosis.into_inner();
        if !diagnosis.requirement.is_empty() {
            value["waiting_for"] = json!({
                "requirement": diagnosis.requirement,
                "summary": diagnosis.summary,
            });
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_event_shows_when_it_was_recorded() {
        use supertag_protocol::v2::{TaskEvent, TaskEventKind};
        assert_eq!(
            super::event_json(&TaskEvent {
                sequence: 3,
                text: "Reading".into(),
                kind: TaskEventKind::Activity as i32,
                recorded_at_ms: Some(1_700_000_000_000),
            }),
            serde_json::json!({
                "sequence": 3,
                "recorded_at_ms": 1_700_000_000_000_i64,
                "kind": "activity",
                "text": "Reading",
            })
        );
    }

    #[test]
    fn conversation_sessions_are_refused_before_any_call() {
        assert!(super::conversation_session("conversation/8fa5d323"));
        assert!(!super::conversation_session("first-look"));
    }
}
