//! `supertag trigger test|deliveries`, and the Trigger rows of `get` and `delete`. A Trigger lets
//! another system wake a Tag, or a Project's conversation, by posting a signed JSON event to
//! `<gateway>/triggers/<id>`; operators declare one with a `kind: Trigger` manifest.
use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES, MAX_TRIGGER_EVENT_BYTES, TRIGGER_SIGNATURE_HEADER, TriggerSecret,
    v2::{
        GetTriggerRequest, ListTriggerDeliveriesRequest, ListTriggersRequest, Trigger,
        TriggerDelivery, triggers_client::TriggersClient,
    },
};

use crate::{Connection, connect_operator, request};

#[derive(Subcommand)]
pub enum TriggerCommand {
    /// Enroll a signed event source or replace its full set of eligible Tags.
    ConfigureSource {
        /// Event source ID.
        id: String,
        /// Exact type accepted in signed events.
        #[arg(long)]
        event_type: String,
        /// Exact upstream resource accepted in signed events.
        #[arg(long)]
        resource: String,
        /// Absolute Gateway file path or credential:NAME. Never pass a secret value.
        #[arg(long)]
        secret_ref: String,
        /// Repeat for each Tag allowed to subscribe. Omit to revoke all.
        #[arg(long)]
        tag: Vec<String>,
        /// JSON field definitions for event data. Omit to preserve the existing schema.
        #[arg(long)]
        schema: Option<PathBuf>,
        /// Allow this eligible Tag to inspect projected examples and test filters. Repeat for each.
        #[arg(long)]
        example_tag: Vec<String>,
        /// Current revision when replacing grants or rotating the credential reference.
        #[arg(long, default_value_t = 0)]
        revision: u64,
    },
    /// Import recent historical examples without delivering events or waking Tags.
    ImportExamples {
        /// Event source ID.
        id: String,
        /// Expected source revision.
        #[arg(long)]
        revision: u64,
        /// JSON array of 1 to 10 objects with id, occurred_at_ms and data.
        #[arg(long)]
        file: PathBuf,
    },
    /// Inspect a Tag's active rule, recent changes, preview evidence and deliveries.
    Subscription {
        /// Event source ID.
        id: String,
        /// Tag ID.
        #[arg(long)]
        tag: String,
    },
    /// Inspect event grants, active subscribers and the latest receipts.
    Source {
        /// Event source ID.
        id: String,
    },
    /// Send a signed event to an enrolled source with the local secret reference.
    Publish {
        /// Event source ID.
        id: String,
        /// File containing the signed event input as JSON, at most 64 KB.
        #[arg(long)]
        body: PathBuf,
        #[command(flatten)]
        deployment: crate::gateway_credentials::Deployment,
    },
    /// Post an event to a Trigger as another system would: sign the body with the Trigger's
    /// secret and send it to the Gateway's Trigger endpoint. An accepted event wakes the Tag. The
    /// secret is read on this machine: its secret file, or its credential in the credential
    /// store this machine's environment selects, as the Gateway's own.
    Test {
        /// Trigger ID.
        trigger_id: String,
        /// A file holding the JSON event to post, at most 64 KB.
        #[arg(long, value_name = "FILE")]
        body: PathBuf,
        /// For a Trigger whose secret is a credential.
        #[command(flatten)]
        deployment: crate::gateway_credentials::Deployment,
    },
    /// List a Trigger's recent deliveries, newest first: accepted, filtered, duplicate, refused
    /// by its Project with the reason, or with a bad signature, from the last 7 days.
    Deliveries {
        /// Trigger ID.
        trigger_id: String,
    },
}

/// Options for `supertag get triggers`.
#[derive(Args)]
pub struct ListArgs {
    /// Only this Tag's Triggers.
    #[arg(long, conflicts_with = "id")]
    tag: Option<String>,
    /// Only the Triggers that name this Project.
    #[arg(long, conflicts_with = "id")]
    project: Option<String>,
}

/// Options for `supertag delete trigger`.
#[derive(Args)]
pub struct DeleteArgs {
    /// Check that the Trigger exists and show what would be deleted, without deleting it.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

pub(crate) fn client(channel: ProtocolChannel) -> TriggersClient<ProtocolChannel> {
    TriggersClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

pub async fn run(connection: Connection, command: TriggerCommand) -> Result<()> {
    match command {
        TriggerCommand::ConfigureSource {
            id,
            event_type,
            resource,
            secret_ref,
            tag,
            schema,
            example_tag,
            revision,
        } => {
            let (channel, token) = connect_operator(connection).await?;
            let source = client(channel)
                .configure_source(request(
                    supertag_protocol::v2::EventSource {
                        id,
                        event_type,
                        resource,
                        secret: secret_ref,
                        allowed_tags: tag,
                        data_schema: schema
                            .map(std::fs::read_to_string)
                            .transpose()?
                            .unwrap_or_default(),
                        example_tags: example_tag,
                        revision,
                        ..Default::default()
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            show_source(source)
        }
        TriggerCommand::ImportExamples { id, revision, file } => {
            use supertag_protocol::v2::{HistoricalExample, ImportExamplesRequest};
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Example {
                id: String,
                occurred_at_ms: i64,
                data: Value,
            }
            let items: Vec<Example> = serde_json::from_slice(&std::fs::read(file)?)?;
            let examples = items
                .into_iter()
                .map(|item| HistoricalExample {
                    event_id: item.id,
                    occurred_at_ms: item.occurred_at_ms,
                    data_json: item.data.to_string(),
                })
                .collect();
            let (channel, token) = connect_operator(connection).await?;
            let result = client(channel)
                .import_examples(request(
                    ImportExamplesRequest {
                        source: id,
                        revision,
                        examples,
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            crate::terminal::print_json(&json!({"available":result.available}))?;
            Ok(())
        }
        TriggerCommand::Subscription { id, tag } => {
            let (channel, token) = connect_operator(connection).await?;
            let result = client(channel)
                .inspect_subscription(request(
                    supertag_protocol::v2::InspectSubscriptionRequest {
                        source: id,
                        tag_id: tag,
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            show_subscription(result)
        }
        TriggerCommand::Source { id } => {
            let (channel, token) = connect_operator(connection).await?;
            show_source(
                client(channel)
                    .get_source(request(GetTriggerRequest { trigger_id: id }, &token)?)
                    .await?
                    .into_inner(),
            )
        }
        TriggerCommand::Publish {
            id,
            body,
            deployment,
        } => test(connection, id, body, deployment, true).await,
        TriggerCommand::Test {
            trigger_id,
            body,
            deployment,
        } => test(connection, trigger_id, body, deployment, false).await,
        TriggerCommand::Deliveries { trigger_id } => {
            let (channel, token) = connect_operator(connection).await?;
            let listed = client(channel)
                .list_deliveries(request(
                    ListTriggerDeliveriesRequest { trigger_id },
                    &token,
                )?)
                .await?
                .into_inner();
            crate::terminal::print_json(&json!({
                "deliveries": listed.deliveries.iter().map(delivery_json).collect::<Vec<_>>(),
            }))?;
            Ok(())
        }
    }
}

fn show_subscription(result: supertag_protocol::v2::SubscriptionInspection) -> Result<()> {
    let change = |c: &supertag_protocol::v2::SubscriptionChange| {
        json!({
            "position":c.position,"action":c.action,"revision":c.revision,"changed_at_ms":c.changed_at_ms,
            "instructions":c.instructions,"filter":c.filter,"run_id":c.run_id,"project_id":c.project_id,
            "evidence":c.evidence.as_ref().map(|e|json!({
                "tested_at_ms":e.tested_at_ms,"samples":e.samples,"matched":e.matched,"imported":e.imported
            }))
        })
    };
    let deliveries = result
        .deliveries
        .iter()
        .map(|d| {
            json!({
                "event_id":d.event_id,"received_at_ms":d.received_at_ms,"outcome":d.outcome,
                "run_id":d.run_id,"change_position":d.change_position
            })
        })
        .collect::<Vec<_>>();
    crate::terminal::print_json(&json!({
        "source":result.source,"tag":result.tag_id,"revision":result.revision,
        "granted":result.granted,"examples":result.examples,"active":result.active.as_ref().map(change),
        "history":result.history.iter().map(change).collect::<Vec<_>>(),"deliveries":deliveries
    }))?;
    Ok(())
}

fn show_source(source: supertag_protocol::v2::EventSource) -> Result<()> {
    let recent = source
        .recent
        .iter()
        .map(|r| json!({"id":r.event_id,"runs":r.run_ids,"throttled":r.throttled}))
        .collect::<Vec<_>>();
    crate::terminal::print_json(&json!({
        "source": source.id,
        "revision": source.revision,
        "resource": source.resource,
        "type": source.event_type,
        "allowed": source.allowed_tags,
        "schema": serde_json::from_str::<Value>(&source.data_schema).ok(),
        "example_tags":source.example_tags,
        "subscribers": source.subscribers,
        "recent": recent
    }))?;
    Ok(())
}

async fn test(
    connection: Connection,
    trigger_id: String,
    body: PathBuf,
    deployment: crate::gateway_credentials::Deployment,
    source: bool,
) -> Result<()> {
    let target = crate::resolve_target(connection)?;
    let channel =
        crate::network::operator_channel(&target.endpoint(Duration::from_secs(15)).await?).await?;
    let req = request(
        GetTriggerRequest {
            trigger_id: trigger_id.clone(),
        },
        &target.token,
    )?;
    let reference = if source {
        client(channel).get_source(req).await?.into_inner().secret
    } else {
        client(channel).get(req).await?.into_inner().secret
    };
    let body = std::fs::read(&body).with_context(|| format!("read {}", body.display()))?;
    anyhow::ensure!(
        body.len() <= MAX_TRIGGER_EVENT_BYTES,
        "a Trigger event holds at most 64 KB"
    );
    let secret = match TriggerSecret::parse(&reference) {
        Some(TriggerSecret::File(path)) => supertag_gateway::triggers::read_secret_file(path)
            .await
            .with_context(|| {
                format!(
                    "read the Trigger's secret file {}",
                    crate::terminal::text(path)
                )
            })?,
        Some(TriggerSecret::Credential(name)) => {
            let (vault, _) = deployment.vault()?;
            supertag_gateway::triggers::credential_secret(&vault, name)
                .await
                .with_context(|| {
                    format!(
                        "read the Trigger's secret from credential {name} on this machine; store it with `supertag gateway credential store {name}`, or pass the deployment's --config"
                    )
                })?
        }
        None => anyhow::bail!(
            "the Trigger names neither a secret file nor a credential: {}",
            crate::terminal::text(&reference)
        ),
    };
    let route = if source { "event-sources" } else { "triggers" };
    let url = format!("{}/{route}/{trigger_id}", target.url.trim_end_matches('/'));
    let mut http = reqwest::Client::builder().timeout(Duration::from_secs(15));
    let server_ca = target
        .tls
        .as_ref()
        .and_then(|files| files.server_ca.clone())
        .or_else(|| std::env::var_os("SUPERTAG_SERVER_CA_FILE").map(PathBuf::from));
    if let Some(path) = server_ca {
        let pem = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        http = http.add_root_certificate(reqwest::Certificate::from_pem(&pem)?);
    }
    let response = http
        .build()?
        .post(&url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(
            TRIGGER_SIGNATURE_HEADER,
            supertag_gateway::triggers::sign(&secret, &body),
        )
        .body(body)
        .send()
        .await
        .with_context(|| format!("post to {}", crate::terminal::text(&url)))?;
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    crate::terminal::print_json(&json!({
        "status": status.as_u16(),
        "delivery": answer.get("delivery"),
        "error": answer.get("error"),
        "reason": answer.get("reason"),
    }))?;
    anyhow::ensure!(
        status.is_success(),
        "the Gateway refused the event ({status})"
    );
    Ok(())
}

pub(crate) async fn fetch(
    channel: ProtocolChannel,
    token: &str,
    trigger_id: String,
) -> Result<Value> {
    Ok(trigger_json(
        &client(channel)
            .get(request(GetTriggerRequest { trigger_id }, token)?)
            .await?
            .into_inner(),
    ))
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let listed = client(channel)
        .list(request(
            ListTriggersRequest {
                tag_id: args.tag,
                project_id: args.project,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(json!({
        "triggers": listed.triggers.iter().map(trigger_json).collect::<Vec<_>>(),
    }))
}

/// Deletes a Trigger and its deliveries. A turn it already queued stays queued.
pub(crate) async fn delete(connection: Connection, id: String, args: DeleteArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel);
    let input = request(GetTriggerRequest { trigger_id: id }, &token)?;
    let trigger = if args.dry_run {
        client.get(input).await?
    } else {
        client.delete(input).await?
    };
    Ok(trigger_json(&trigger.into_inner()))
}

fn at(ms: i64) -> Value {
    chrono::DateTime::from_timestamp_millis(ms).map_or(Value::Null, |time| {
        json!(time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    })
}

/// As a manifest declares it: `{"file": PATH}` or `{"credential": NAME}`.
fn secret_json(reference: &str) -> Value {
    match TriggerSecret::parse(reference) {
        Some(TriggerSecret::Credential(name)) => json!({ "credential": name }),
        _ => json!({ "file": reference }),
    }
}

fn trigger_json(trigger: &Trigger) -> Value {
    json!({
        "trigger_id": trigger.trigger_id,
        "tag_id": trigger.tag_id,
        "session_id": trigger.session_id,
        "project_id": trigger.project_id,
        "role_id": trigger.role_id,
        "responsibility_id": trigger.responsibility_id,
        "project_closed": trigger.project_closed,
        "secret": secret_json(&trigger.secret),
        "dedupe": trigger.dedupe,
        "prompt": trigger.prompt,
        "filter": trigger.filter,
        "enabled": trigger.enabled,
        "created_at": at(trigger.created_at_ms),
        "updated_at": at(trigger.updated_at_ms),
    })
}

fn delivery_json(delivery: &TriggerDelivery) -> Value {
    json!({
        "delivery_id": delivery.delivery_id,
        "outcome": delivery
            .outcome()
            .as_str_name()
            .trim_start_matches("TRIGGER_DELIVERY_OUTCOME_")
            .to_ascii_lowercase(),
        "received_at": at(delivery.received_at_ms),
        "dedupe_id": delivery.dedupe_id,
        "run_id": delivery.run_id,
        "body_bytes": delivery.body_bytes,
        "reason": (!delivery.reason.is_empty()).then_some(&delivery.reason),
    })
}
