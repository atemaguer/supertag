use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};

use crate::{Connection, connect_operator, request};

#[derive(Subcommand)]
pub enum HostCommand {
    /// Stop assigning new Runs while the Worker Host finishes current work.
    Drain { host_id: String },
    /// Assign new Runs to the Worker Host again.
    Resume { host_id: String },
    /// Bind an enrolled Worker Host to more Tags without enrolling it again. A personal Tag runs
    /// only on hosts bound to it, even a host for every Tag.
    #[command(group(clap::ArgGroup::new("binding").required(true).multiple(true).args(["tags", "work_sessions_of"])))]
    Bind {
        host_id: String,
        /// A Tag the host runs. Repeat for more Tags.
        #[arg(long = "tag", value_name = "TAG")]
        tags: Vec<String>,
        /// A Tag whose Work Sessions the host runs, and nothing else of that Tag: not its
        /// conversations, inbox, or Projects. Repeat for more Tags.
        #[arg(long, value_name = "TAG")]
        work_sessions_of: Vec<String>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Remove Tags from a Worker Host's bindings. It claims no new Run of them; Attempts
    /// it already holds run to the end.
    Unbind {
        host_id: String,
        /// A Tag to unbind. Repeat for more Tags.
        #[arg(long = "tag", value_name = "TAG", required = true)]
        tags: Vec<String>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Enroll this installation with a host Auth Key. Its own --control-plane and
    /// --state-directory name the Control Plane to enroll with and the new Worker Host's state.
    Enroll {
        /// Control Plane URL to enroll with.
        #[arg(long)]
        control_plane: String,
        /// Private directory for this Worker Host's enrollment and execution journal.
        #[arg(long)]
        state_directory: PathBuf,
        /// The host's ID: it acts as host:ID. IDs are never reused.
        host_id: String,
        /// Auth Key or file:PATH. Also reads SUPERTAG_AUTH_KEY.
        #[arg(long)]
        auth_key: Option<String>,
    },
    /// Revoke a Worker Host and its execution authority.
    Revoke { host_id: String },
    /// Replace a Worker Host's credential: this machine's own stopped host with
    /// --host-state-directory, or any host as an operator with HOST and --out. The previous one
    /// stops working at once.
    RotateCredential {
        /// The host to rotate as an operator.
        #[arg(required_unless_present = "host_state_directory")]
        host_id: Option<String>,
        /// Write the new credential to this new owner-only file, for a host that reads
        /// SUPERTAG_HOST_TOKEN from its own secret manager.
        #[arg(
            long,
            required_unless_present = "host_state_directory",
            conflicts_with = "host_state_directory"
        )]
        out: Option<PathBuf>,
        /// Rotate the credential in the state directory of this machine's stopped, enrolled
        /// Worker Host, presenting its current one. It uses the new one when it next starts.
        #[arg(long)]
        host_state_directory: Option<PathBuf>,
    },
}

// Options for `supertag get hosts`.
#[derive(Args)]
pub struct ListArgs {
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 32, conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

fn client(channel: ProtocolChannel) -> operator_client::OperatorClient<ProtocolChannel> {
    operator_client::OperatorClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

pub async fn run(connection: Connection, command: HostCommand) -> Result<()> {
    let output = match command {
        HostCommand::Drain { host_id } => set_draining(connection, host_id, true).await?,
        HostCommand::Resume { host_id } => set_draining(connection, host_id, false).await?,
        HostCommand::Bind {
            host_id,
            tags,
            work_sessions_of,
            operation_id,
        } => {
            let (channel, token) = connect_operator(connection).await?;
            status_json(
                client(channel)
                    .bind_host_tags(request(
                        BindHostTagsRequest {
                            operation_id: operation_id
                                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                            host_id,
                            tag_ids: tags,
                            work_session_tag_ids: work_sessions_of,
                        },
                        &token,
                    )?)
                    .await?
                    .into_inner(),
            )
        }
        HostCommand::Unbind {
            host_id,
            tags,
            operation_id,
        } => {
            let (channel, token) = connect_operator(connection).await?;
            status_json(
                client(channel)
                    .unbind_host_tags(request(
                        UnbindHostTagsRequest {
                            operation_id: operation_id
                                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                            host_id,
                            tag_ids: tags,
                        },
                        &token,
                    )?)
                    .await?
                    .into_inner(),
            )
        }
        HostCommand::Enroll {
            control_plane,
            state_directory,
            host_id,
            auth_key,
        } => {
            let control_plane = crate::network::endpoint(control_plane).await?;
            let auth_key = crate::enrollments::auth_key(auth_key).await?;
            let enrollment = supertag_worker_host::enroll(
                control_plane,
                &state_directory,
                supertag_worker_host::EnrolledRole::Host,
                host_id,
                auth_key.as_deref(),
            )
            .await?;
            json!({ "host_id": enrollment.name, "principal": enrollment.principal })
        }
        HostCommand::Revoke { host_id } => {
            let (channel, token) = connect_operator(connection).await?;
            let enrollment =
                supertag_protocol::v2::enrollments_client::EnrollmentsClient::new(channel)
                    .revoke_enrollment(request(
                        RevokeEnrollmentRequest {
                            role: PrincipalRole::Host.into(),
                            name: host_id,
                        },
                        &token,
                    )?)
                    .await?
                    .into_inner();
            json!({ "host_id": enrollment.name, "revoked": enrollment.revoked_at_ms.is_some() })
        }
        HostCommand::RotateCredential {
            host_id,
            out,
            host_state_directory,
        } => match host_state_directory {
            Some(directory) => {
                crate::enrollments::rotate_own(
                    &directory,
                    supertag_worker_host::EnrolledRole::Host,
                    host_id,
                )
                .await?
            }
            None => {
                crate::enrollments::rotate_other(
                    connection,
                    PrincipalRole::Host,
                    host_id.context("name the Worker Host to rotate")?,
                    &out.context("choose --out or --host-state-directory")?,
                )
                .await?
            }
        },
    };
    crate::terminal::print_json(&output)?;
    Ok(())
}

async fn set_draining(connection: Connection, host_id: String, draining: bool) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    Ok(status_json(
        client(channel)
            .set_host_draining(request(
                SetHostDrainingRequest { host_id, draining },
                &token,
            )?)
            .await?
            .into_inner(),
    ))
}

pub(crate) async fn fetch(channel: ProtocolChannel, token: &str, host_id: String) -> Result<Value> {
    Ok(status_json(
        client(channel)
            .get_host(request(GetHostRequest { host_id }, token)?)
            .await?
            .into_inner(),
    ))
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let page = client(channel)
        .list_hosts(request(
            ListHostsRequest {
                limit: args.limit,
                cursor: args.cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(json!({
        "hosts": page.hosts.into_iter().map(status_json).collect::<Vec<_>>(),
        "next_cursor": page.next_cursor,
    }))
}

pub(crate) fn status_json(host: WorkerHostStatus) -> Value {
    let phase = host
        .phase()
        .as_str_name()
        .trim_start_matches("HOST_PHASE_")
        .to_ascii_lowercase();
    let reason = host
        .reason()
        .as_str_name()
        .trim_start_matches("HOST_READINESS_REASON_")
        .to_ascii_lowercase();
    json!({
        "host_id": host.host_id,
        "generation": host.generation,
        "phase": phase,
        "draining": host.draining,
        "capacity": host.capacity,
        "available_slots": host.available_slots,
        "active_attempts": host.active_attempts,
        "disk_space": host.disk_space.as_ref().map(|disk| json!({
            "free_bytes": disk.free_bytes,
            "total_bytes": disk.total_bytes,
        })),
        "disk_warning": supertag_worker_host::environment::low_disk_warning(host.disk_space.as_ref()),
        "reason": reason,
        "harness_kind": host.harness_kind().as_str_name(),
        "harnesses": host.harnesses.iter().map(|harness| json!({
            "harness_kind": harness.harness_kind().as_str_name(),
            "capacity": harness.capacity,
            "available_slots": harness.available_slots,
            "model_ids": harness.execution_profile.as_ref().map(|profile| profile.model_ids.clone()).unwrap_or_default(),
            // Names only: what `supertag session route` may move a Session to.
            "credential_profiles": harness.execution_profile.as_ref().map(|profile| profile.credential_profiles.clone()).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "workspace_ids": host.workspace_ids,
        "enrolled_at_ms": host.enrolled_at_ms,
        "last_seen_at_ms": host.last_seen_at_ms,
        "presence_expires_at_ms": host.presence_expires_at_ms,
        "revoked_at_ms": host.revoked_at_ms,
        "labels": host.labels,
        "granted_labels": host.granted_labels,
        "all_tags": host.all_tags,
        "tag_ids": host.tag_ids,
        "work_session_tag_ids": host.work_session_tag_ids,
        "ephemeral": host.ephemeral,
        "removed_at_ms": host.removed_at_ms,
        "credential_revision": host.credential_revision,
        // `get host NAME` only: what the host delivered, for crediting whose machine did the work.
        "contribution": host.contribution.map(|contribution| json!({
            "deliveries": contribution.deliveries,
            "work_session_deliveries": contribution.work_session_deliveries,
            "landed": contribution.landed,
            "last_delivered_at_ms": contribution.last_delivered_at_ms,
        })),
    })
}
