//! Authoritative storage for the first Rust execution slice.
//!
//! Writes take a database lock before reading state. This intentionally serializes
//! this first slice's mutations, including across multiple service instances. A
//! socket, Tokio mutex, or response acknowledgement never owns durable work.

mod attempt_credentials;
pub(crate) mod authority;
mod enrollments;
mod execution;
#[path = "github_events.rs"]
mod github_events;
mod hosts;
mod initial_work;
#[path = "lark_events.rs"]
mod lark_events;
#[path = "linear_events.rs"]
mod linear_events;
#[path = "microsoft_teams.rs"]
mod microsoft_teams;
#[cfg(test)]
mod progress_tests;
mod readiness;
#[cfg(test)]
mod replica_tests;
#[path = "slack_threads.rs"]
mod slack_threads;
mod sqlite_files;
pub(crate) mod users;
pub use attempt_credentials::{AttemptAccess, AttemptCall};
pub(crate) use authority::lease_is_live;
pub(crate) use authority::{ClaimScope, system_now_ms};
pub(crate) use authority::{
    NOT_REDELIVERED_SHOWN_MS, auto_resolve_at, held_for_person_in, not_redelivered_notice,
};
pub use enrollments::Role;
pub(crate) use enrollments::{client_tags_in, enrollee_name, operator as enrollments_operator};
pub(crate) use execution::lane_requirement;
pub use hosts::HostAuthority;
pub(crate) use hosts::current_scope_in;
pub(crate) use readiness::status_in as host_status_in;
pub(crate) use users::valid_user_name;

use std::{collections::BTreeMap, str::FromStr, sync::Arc, time::Duration};

use prost::Message;
use sha2::{Digest, Sha256};
use sqlx::{
    Any, AnyPool, Row, Transaction,
    any::{AnyConnectOptions, AnyPoolOptions, AnyRow},
};
use supertag_protocol::{
    v2::{
        AcceptEventRequest, AppendEventRequest, ApprovalRule, Assignment, AttemptMilestone,
        ContextContract, ExecutionLimits, ExecutionSelection, FinishRunRequest,
        HarnessExecutionProfile, HarnessKind, InspectAttemptRequest, ListRunsRequest,
        ListRunsResponse, PolicyExecutionSettings, PutTagRequest, Reply, ReplyDestination,
        ReplyState, ReportAttemptMilestoneRequest, Run, RunEvent, RunState, StartRunRequest,
        StartRunResponse, SubmitRunRequest, Tag, WorkspaceSpec,
    },
    valid_git_commit, valid_resource_id,
};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    InvalidArgument(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    FailedPrecondition(String),
    #[error("execution ownership does not match")]
    PermissionDenied,
    #[error("storage operation failed")]
    Storage(#[from] sqlx::Error),
    #[error("stored data is invalid")]
    Data(#[from] serde_json::Error),
}

impl From<supertag_messaging::Error> for StoreError {
    fn from(error: supertag_messaging::Error) -> Self {
        use supertag_messaging::Error;
        match error {
            Error::InvalidArgument(message) => Self::InvalidArgument(message),
            Error::NotFound(message) => Self::NotFound(message),
            Error::Conflict(message) => Self::Conflict(message),
            Error::Storage(error) => Self::Storage(error),
            Error::Data(error) => Self::Data(error),
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, StoreError>;
/// Every write holds the one `supertag_v2_write_order` row lock until commit, so a replica that
/// froze or lost its network inside a transaction would stall every replica. PostgreSQL ends a
/// session left idle inside a transaction after 15 seconds and probes a silent client, which
/// releases the lock. No Control Plane transaction waits on anything but its own statements.
/// The bus listener's connection, outside the pool, runs them too.
pub(crate) const POSTGRES_SESSION_LIMITS: &str = "SELECT \
     set_config('idle_in_transaction_session_timeout', '15s', false), \
     set_config('tcp_keepalives_idle', '15', false), \
     set_config('tcp_keepalives_interval', '5', false), \
     set_config('tcp_keepalives_count', '3', false)";
pub(crate) const MAX_RUN_PROMPT_BYTES: usize = 262_144;
// Reserve framing space for the enclosing conversation and execution messages.
pub(crate) const MAX_RUN_MESSAGE_BYTES: usize = supertag_protocol::MAX_MESSAGE_BYTES - 4096;
/// The most a page of a listing holds, leaving room for its cursor: a page stops before the next
/// item would pass it, and always holds at least one.
pub(crate) const PAGE_BYTES: usize = supertag_protocol::MAX_MESSAGE_BYTES - 1024;

#[derive(Clone)]
pub struct Store {
    pub(crate) pool: AnyPool,
    execution_clock: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
    /// How long a running Attempt's lease outlasts its last renewal, beyond the usual 30
    /// seconds, so a Worker Host cut off from the Control Plane keeps it (see
    /// [`Store::with_partition_grace`]). None unless set; the Control Plane service sets
    /// [`authority::DEFAULT_PARTITION_GRACE_MS`].
    pub(crate) partition_grace_ms: i64,
    /// When this process first swept ephemeral Worker Hosts.
    ephemeral_watch_since: Arc<std::sync::OnceLock<i64>>,
    /// Keeps a second process off a SQLite database while this Store lives.
    _process_lock: Option<Arc<std::fs::File>>,
    /// Where committed audit entries are also written, besides the database.
    pub(crate) audit_sink: Option<Arc<crate::AuditSink>>,
    /// The schema versions this process migrated an existing database from and to.
    migrated: Option<(i64, i64)>,
    /// Wakes open conversation follows after a change.
    pub(crate) live: Arc<crate::conversations::Live>,
    /// Which maintenance controllers last failed.
    pub(crate) controllers: Arc<crate::maintenance::ControllerLog>,
    /// The zone Schedules read times in when a request names none.
    pub(crate) time_zone: chrono_tz::Tz,
    /// Where the organization keeps traces; see [`crate::traces`].
    pub(crate) trace_store: supertag_protocol::v2::TraceStore,
    /// Where an operator leaves plans for Projects' initial Work Sessions; see
    /// `store/initial_work.rs`.
    initial_work_dir: Option<std::path::PathBuf>,
}

/// The named capabilities `GetServerInfo` reports, in name order: what clients may rely on
/// beyond the protocol minor. See "Server information" in docs/reference/control-plane-api.md.
pub const CAPABILITIES: &[&str] = &[
    "event-subscriptions",
    "harness-capabilities",
    "host-tag-bindings",
    "organization-directory",
    "report-turn-close",
    "resource-sets",
    "role-responsibilities",
    "session-continuation",
    "tag-context",
    "tag-policy-sets",
    "tag-sponsors",
    "trace-search",
    "triggers",
    "user-all-tags",
    "user-submit-run",
    "work-session-discard",
    "workspace-references",
];

/// The schema version this release migrates a database to, and the only one export and import
/// accept.
/// The line the Control Plane writes to standard error as it starts migrating an existing database.
pub const MIGRATING: &str = "Migrating the database schema from version";

pub const SCHEMA_VERSION: i64 = 182;

/// Connects to a database, and says how to listen to a PostgreSQL one and whether it is SQLite.
async fn connect(
    url: &str,
) -> anyhow::Result<(AnyPool, Option<sqlx::postgres::PgConnectOptions>, bool)> {
    sqlx::any::install_default_drivers();
    let sqlite = url.starts_with("sqlite:");
    anyhow::ensure!(
        sqlite || url.starts_with("postgres:") || url.starts_with("postgresql:"),
        "expected a SQLite or PostgreSQL database URL"
    );
    if sqlite {
        sqlite_files::make_private(url)?;
    }
    let options = AnyConnectOptions::from_str(url)?;
    // The tail's PostgreSQL listener connects on its own, outside the pool.
    let listen = if sqlite {
        None
    } else {
        Some(crate::bus::listener::options(url)?)
    };
    let mut pool = AnyPoolOptions::new()
        .max_connections(if sqlite { 1 } else { 8 })
        .acquire_timeout(Duration::from_secs(10));
    if !sqlite {
        pool = pool.after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::Executor::execute(&mut *connection, POSTGRES_SESSION_LIMITS).await?;
                Ok(())
            })
        });
    }
    Ok((pool.connect_with(options).await?, listen, sqlite))
}

impl Store {
    pub async fn open(url: &str) -> anyhow::Result<Self> {
        /// `pg_advisory_xact_lock` key that serializes schema checks and migrations.
        const SCHEMA_LOCK: i64 = 0x5375_7065_7254_6167;
        let (pool, listen, sqlite) = connect(url).await?;
        let process_lock = if sqlite {
            match sqlite_files::lock_single_process(url) {
                Ok(lock) => lock,
                Err(error) => {
                    pool.close().await;
                    return Err(error);
                }
            }
        } else {
            None
        };
        // An in-memory database has no file to log beside.
        if process_lock.is_some() {
            // A write-ahead log commits with one sync of the log, where a rollback journal syncs
            // the journal and the database file and then deletes the journal. Under a busy
            // disk that is the difference between hosts' writes keeping up and operator reads
            // waiting seconds behind them. `synchronous = FULL` keeps every commit durable.
            // Only after the process lock, so a second process fails on that lock instead.
            let mode: String = match sqlx::query_scalar("PRAGMA journal_mode=WAL")
                .fetch_one(&pool)
                .await
            {
                Ok(mode) => mode,
                Err(error) => {
                    pool.close().await;
                    return Err(error.into());
                }
            };
            if mode != "wal" {
                pool.close().await;
                anyhow::bail!("SQLite refused write-ahead logging ({mode})");
            }
        }
        // One transaction reads and migrates the schema. On PostgreSQL a transaction-scoped
        // advisory lock serializes Control Plane replicas that start together: each rereads the
        // schema only after any concurrent migration committed.
        let mut transaction = pool.begin().await?;
        if !sqlite {
            sqlx::query("SELECT pg_advisory_xact_lock($1)")
                .bind(SCHEMA_LOCK)
                .execute(&mut *transaction)
                .await?;
        }
        let tables: Vec<String> = if sqlite {
            sqlx::query_scalar(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .fetch_all(&mut *transaction)
            .await?
        } else {
            sqlx::query_scalar("SELECT CAST(table_name AS TEXT) FROM information_schema.tables WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'")
                .fetch_all(&mut *transaction).await?
        };
        if tables
            .iter()
            .any(|table| !table.starts_with("supertag_v2_"))
        {
            drop(transaction);
            pool.close().await;
            anyhow::bail!(
                "Rust services require a fresh database; existing non-Rust tables were found"
            );
        }
        // Check an existing store before issuing any schema mutation. An unknown
        // newer schema must not be modified by an older executable.
        let version = if tables.iter().any(|table| table == "supertag_v2_schema") {
            let versions: Vec<i64> = sqlx::query_scalar("SELECT version FROM supertag_v2_schema")
                .fetch_all(&mut *transaction)
                .await?;
            if let [version] = versions.as_slice()
                && *version > SCHEMA_VERSION
            {
                drop(transaction);
                pool.close().await;
                anyhow::bail!(
                    "the database's schema version {version} is newer than this SuperTag release ({}) understands ({SCHEMA_VERSION}): a newer release migrated it, and an older one cannot run against it. Install that release or a newer one",
                    supertag_protocol::negotiation::build_version()
                );
            }
            if !matches!(versions.as_slice(), [version] if (1..=SCHEMA_VERSION).contains(version)) {
                drop(transaction);
                pool.close().await;
                anyhow::bail!("unsupported Rust database schema");
            }
            versions[0]
        } else if !tables.is_empty() {
            drop(transaction);
            pool.close().await;
            anyhow::bail!("Rust schema marker is missing; refusing to initialize existing tables");
        } else {
            0
        };
        let migrations = if sqlite {
            [
                include_str!("../migrations/sqlite/0001_initial.sql"),
                include_str!("../migrations/sqlite/0002_connector_outbox.sql"),
                include_str!("../migrations/sqlite/0003_execution_authority.sql"),
                include_str!("../migrations/sqlite/0004_objectives.sql"),
                include_str!("../migrations/sqlite/0005_host_enrollment.sql"),
                include_str!("../migrations/sqlite/0006_session_checkpoints.sql"),
                include_str!("../migrations/sqlite/0007_workspace_delivery.sql"),
                include_str!("../migrations/sqlite/0008_live_input.sql"),
                include_str!("../migrations/sqlite/0009_slack_threads.sql"),
                include_str!("../migrations/sqlite/0010_github_events.sql"),
                include_str!("../migrations/sqlite/0011_harness_selection.sql"),
                include_str!("../migrations/sqlite/0012_linear_events.sql"),
                include_str!("../migrations/sqlite/0013_conversations.sql"),
                include_str!("../migrations/sqlite/0014_lark.sql"),
                include_str!("../migrations/sqlite/0015_team_workstreams.sql"),
                include_str!("../migrations/sqlite/0016_operator_watch.sql"),
                include_str!("../migrations/sqlite/0017_microsoft_teams.sql"),
                include_str!("../migrations/sqlite/0018_mailbox.sql"),
                include_str!("../migrations/sqlite/0019_host_readiness.sql"),
                include_str!("../migrations/sqlite/0020_objective_inbox.sql"),
                include_str!("../migrations/sqlite/0021_approvals.sql"),
                include_str!("../migrations/sqlite/0022_approval_coverage.sql"),
                include_str!("../migrations/sqlite/0023_policy.sql"),
                include_str!("../migrations/sqlite/0024_direct_mailbox.sql"),
                include_str!("../migrations/sqlite/0025_surface_policy.sql"),
                include_str!("../migrations/sqlite/0026_context_resolution.sql"),
                include_str!("../migrations/sqlite/0027_work_sessions.sql"),
                include_str!("../migrations/sqlite/0028_work_session_lifecycle.sql"),
                include_str!("../migrations/sqlite/0029_objective_runtime_actions.sql"),
                include_str!("../migrations/sqlite/0030_commit_reviews.sql"),
                include_str!("../migrations/sqlite/0031_execution_limits.sql"),
                include_str!("../migrations/sqlite/0032_attempt_usage.sql"),
                include_str!("../migrations/sqlite/0033_opencode_harness.sql"),
                include_str!("../migrations/sqlite/0034_cursor_harness.sql"),
                include_str!("../migrations/sqlite/0035_execution_selection.sql"),
                include_str!("../migrations/sqlite/0036_tag_execution.sql"),
                include_str!("../migrations/sqlite/0037_accepted_execution.sql"),
                include_str!("../migrations/sqlite/0038_reply_recovery.sql"),
                include_str!("../migrations/sqlite/0039_tag_retirement.sql"),
                include_str!("../migrations/sqlite/0040_github_workspaces.sql"),
                include_str!("../migrations/sqlite/0041_artifact_captures.sql"),
                include_str!("../migrations/sqlite/0042_github_publications.sql"),
                include_str!("../migrations/sqlite/0043_task_result_artifacts.sql"),
                include_str!("../migrations/sqlite/0044_github_source_pins.sql"),
                include_str!("../migrations/sqlite/0045_task_output_policy.sql"),
                include_str!("../migrations/sqlite/0046_artifact_acquisitions.sql"),
                include_str!("../migrations/sqlite/0047_mcp_effects.sql"),
                include_str!("../migrations/sqlite/0048_artifact_volumes.sql"),
                include_str!("../migrations/sqlite/0049_task_artifact_inputs.sql"),
                include_str!("../migrations/sqlite/0050_artifact_publications.sql"),
                include_str!("../migrations/sqlite/0051_artifact_context.sql"),
                include_str!("../migrations/sqlite/0052_artifact_volume_fallback.sql"),
                include_str!("../migrations/sqlite/0053_manifest_relationships.sql"),
                include_str!("../migrations/sqlite/0054_direct_artifact_transfer.sql"),
                include_str!("../migrations/sqlite/0055_workspace_volume_mounts.sql"),
                include_str!("../migrations/sqlite/0056_apply_set_members.sql"),
                include_str!("../migrations/sqlite/0057_host_disk_space.sql"),
                include_str!("../migrations/sqlite/0058_operator_access_audit.sql"),
                include_str!("../migrations/sqlite/0059_placement_auth_keys.sql"),
                include_str!("../migrations/sqlite/0060_host_harness_capacity.sql"),
                include_str!("../migrations/sqlite/0061_reply_progress.sql"),
                include_str!("../migrations/sqlite/0062_surface_objectives_connector_leases.sql"),
                include_str!("../migrations/sqlite/0063_attempt_claim_times.sql"),
                include_str!("../migrations/sqlite/0064_workspace_mcp.sql"),
                include_str!("../migrations/sqlite/0065_audit_calls.sql"),
                include_str!("../migrations/sqlite/0066_host_credentials_auth_key_names.sql"),
                include_str!("../migrations/sqlite/0067_coordination_safety.sql"),
                include_str!("../migrations/sqlite/0068_operator_notifications.sql"),
                include_str!("../migrations/sqlite/0069_maintenance_ticks.sql"),
                include_str!("../migrations/sqlite/0070_enrollment_roles.sql"),
                include_str!("../migrations/sqlite/0071_attempt_applied_limits.sql"),
                include_str!("../migrations/sqlite/0072_coordination_observation.sql"),
                include_str!("../migrations/sqlite/0073_objective_notice_homes.sql"),
                include_str!("../migrations/sqlite/0074_manifest_ownership.sql"),
                include_str!("../migrations/sqlite/0075_workspace_mount_writes.sql"),
                include_str!("../migrations/sqlite/0076_auth_key_join_operations.sql"),
                include_str!("../migrations/sqlite/0077_cleanup_failure.sql"),
                include_str!("../migrations/sqlite/0078_workspace_base_ref.sql"),
                include_str!("../migrations/sqlite/0079_delivery_holder.sql"),
                include_str!("../migrations/sqlite/0080_objective_home_task.sql"),
                include_str!("../migrations/sqlite/0081_task_event_kind.sql"),
                include_str!("../migrations/sqlite/0082_lead_tag.sql"),
                include_str!("../migrations/sqlite/0083_one_conversation_per_tag.sql"),
                include_str!("../migrations/sqlite/0084_schedules.sql"),
                include_str!("../migrations/sqlite/0085_checkpoint_garbage.sql"),
                include_str!("../migrations/sqlite/0086_work_session_limit.sql"),
                include_str!("../migrations/sqlite/0087_surface_delivery.sql"),
                include_str!("../migrations/sqlite/0088_tag_memories.sql"),
                include_str!("../migrations/sqlite/0089_quiet_results.sql"),
                include_str!("../migrations/sqlite/0090_attempt_network_logs.sql"),
                include_str!("../migrations/sqlite/0091_event_receipt_expiry.sql"),
                include_str!("../migrations/sqlite/0092_failure_detail.sql"),
                include_str!("../migrations/sqlite/0093_memory_watch.sql"),
                include_str!("../migrations/sqlite/0094_start_rate.sql"),
                include_str!("../migrations/sqlite/0095_waiting_holder.sql"),
                include_str!("../migrations/sqlite/0096_schedule_watch.sql"),
                include_str!("../migrations/sqlite/0097_git_delivery.sql"),
                include_str!("../migrations/sqlite/0098_workspace_review_sessions.sql"),
                include_str!("../migrations/sqlite/0099_attention_pacing.sql"),
                include_str!("../migrations/sqlite/0100_native_memory.sql"),
                include_str!("../migrations/sqlite/0101_checkpoints_on_hosts.sql"),
                include_str!("../migrations/sqlite/0102_tag_volume.sql"),
                include_str!("../migrations/sqlite/0103_checkpoint_volume.sql"),
                include_str!("../migrations/sqlite/0104_objective_idle_since.sql"),
                include_str!("../migrations/sqlite/0105_attempt_milestones.sql"),
                include_str!("../migrations/sqlite/0106_volume_garbage.sql"),
                include_str!("../migrations/sqlite/0107_task_file_locations.sql"),
                include_str!("../migrations/sqlite/0108_native_memory_volume_heads.sql"),
                include_str!("../migrations/sqlite/0109_host_landings.sql"),
                include_str!("../migrations/sqlite/0110_landing_verification.sql"),
                include_str!("../migrations/sqlite/0111_native_memory_garbage.sql"),
                include_str!("../migrations/sqlite/0112_native_memory_pending_objects.sql"),
                include_str!("../migrations/sqlite/0113_attempt_finalization.sql"),
                include_str!("../migrations/sqlite/0114_warm_sessions.sql"),
                include_str!("../migrations/sqlite/0115_attempt_credentials.sql"),
                include_str!("../migrations/sqlite/0116_watch_hints.sql"),
                include_str!("../migrations/sqlite/0117_unified_messages.sql"),
                include_str!("../migrations/sqlite/0118_person_conversations.sql"),
                include_str!("../migrations/sqlite/0119_messaging_rules.sql"),
                include_str!("../migrations/sqlite/0120_redelivery.sql"),
                include_str!("../migrations/sqlite/0121_native_memory_seeds.sql"),
                include_str!("../migrations/sqlite/0122_session_input_queue.sql"),
                include_str!("../migrations/sqlite/0123_memory_reviews.sql"),
                include_str!("../migrations/sqlite/0124_tag_session_boundaries.sql"),
                include_str!("../migrations/sqlite/0125_users.sql"),
                include_str!("../migrations/sqlite/0126_personal_tags.sql"),
                include_str!("../migrations/sqlite/0127_user_removal.sql"),
                include_str!("../migrations/sqlite/0128_work_session_hosts.sql"),
                include_str!("../migrations/sqlite/0129_work_session_capacity.sql"),
                include_str!("../migrations/sqlite/0130_work_session_harness.sql"),
                include_str!("../migrations/sqlite/0131_personal_questions.sql"),
                include_str!("../migrations/sqlite/0132_remove_artifact_publications.sql"),
                include_str!("../migrations/sqlite/0133_drop_unused_tables.sql"),
                include_str!("../migrations/sqlite/0134_landing_check_failures.sql"),
                include_str!("../migrations/sqlite/0135_tag_sponsors.sql"),
                include_str!("../migrations/sqlite/0136_waiting_claims.sql"),
                include_str!("../migrations/sqlite/0137_team_halts.sql"),
                include_str!("../migrations/sqlite/0138_team_structure.sql"),
                include_str!("../migrations/sqlite/0139_empty_landing_claims.sql"),
                include_str!("../migrations/sqlite/0140_tool_decision_events.sql"),
                include_str!("../migrations/sqlite/0141_local_landings.sql"),
                include_str!("../migrations/sqlite/0142_task_traces.sql"),
                include_str!("../migrations/sqlite/0143_open_questions.sql"),
                include_str!("../migrations/sqlite/0144_owed_turns.sql"),
                include_str!("../migrations/sqlite/0145_task_event_times.sql"),
                include_str!("../migrations/sqlite/0146_triggers.sql"),
                include_str!("../migrations/sqlite/0147_standing_objectives.sql"),
                include_str!("../migrations/sqlite/0148_trace_search.sql"),
                include_str!("../migrations/sqlite/0149_tag_policy_sets.sql"),
                include_str!("../migrations/sqlite/0150_workspace_references.sql"),
                include_str!("../migrations/sqlite/0151_user_reach.sql"),
                include_str!("../migrations/sqlite/0152_session_summaries.sql"),
                include_str!("../migrations/sqlite/0153_message_asks.sql"),
                include_str!("../migrations/sqlite/0154_projects.sql"),
                include_str!("../migrations/sqlite/0155_project_settings.sql"),
                include_str!("../migrations/sqlite/0156_project_context.sql"),
                include_str!("../migrations/sqlite/0157_project_triggers.sql"),
                include_str!("../migrations/sqlite/0158_session_conflicts.sql"),
                include_str!("../migrations/sqlite/0159_session_conflict_wakes.sql"),
                include_str!("../migrations/sqlite/0160_resource_sets.sql"),
                include_str!("../migrations/sqlite/0161_rename_tasks_to_runs.sql"),
                include_str!("../migrations/sqlite/0162_project_tasks.sql"),
                include_str!("../migrations/sqlite/0163_project_task_history.sql"),
                include_str!("../migrations/sqlite/0164_work_session_interventions.sql"),
                include_str!("../migrations/sqlite/0165_project_handoffs.sql"),
                include_str!("../migrations/sqlite/0166_role_duties.sql"),
                include_str!("../migrations/sqlite/0167_duty_events.sql"),
                include_str!("../migrations/sqlite/0168_duty_limits.sql"),
                include_str!("../migrations/sqlite/0169_delegation.sql"),
                include_str!("../migrations/sqlite/0170_success_criteria.sql"),
                include_str!("../migrations/sqlite/0171_work_session_replacements.sql"),
                include_str!("../migrations/sqlite/0172_event_sources.sql"),
                include_str!("../migrations/sqlite/0173_event_examples.sql"),
                include_str!("../migrations/sqlite/0174_subscription_inspection.sql"),
                include_str!("../migrations/sqlite/0175_tag_context.sql"),
                include_str!("../migrations/sqlite/0176_tag_context_workers.sql"),
                include_str!("../migrations/sqlite/0177_maintenance_failures.sql"),
                include_str!("../migrations/sqlite/0178_message_deliveries.sql"),
                include_str!("../migrations/sqlite/0179_credential_profiles.sql"),
                include_str!("../migrations/sqlite/0180_reconcile_capacity.sql"),
                include_str!("../migrations/sqlite/0181_session_targets.sql"),
                include_str!("../migrations/sqlite/0182_session_environment.sql"),
            ]
        } else {
            [
                include_str!("../migrations/postgresql/0001_initial.sql"),
                include_str!("../migrations/postgresql/0002_connector_outbox.sql"),
                include_str!("../migrations/postgresql/0003_execution_authority.sql"),
                include_str!("../migrations/postgresql/0004_objectives.sql"),
                include_str!("../migrations/postgresql/0005_host_enrollment.sql"),
                include_str!("../migrations/postgresql/0006_session_checkpoints.sql"),
                include_str!("../migrations/postgresql/0007_workspace_delivery.sql"),
                include_str!("../migrations/postgresql/0008_live_input.sql"),
                include_str!("../migrations/postgresql/0009_slack_threads.sql"),
                include_str!("../migrations/postgresql/0010_github_events.sql"),
                include_str!("../migrations/postgresql/0011_harness_selection.sql"),
                include_str!("../migrations/postgresql/0012_linear_events.sql"),
                include_str!("../migrations/postgresql/0013_conversations.sql"),
                include_str!("../migrations/postgresql/0014_lark.sql"),
                include_str!("../migrations/postgresql/0015_team_workstreams.sql"),
                include_str!("../migrations/postgresql/0016_operator_watch.sql"),
                include_str!("../migrations/postgresql/0017_microsoft_teams.sql"),
                include_str!("../migrations/postgresql/0018_mailbox.sql"),
                include_str!("../migrations/postgresql/0019_host_readiness.sql"),
                include_str!("../migrations/postgresql/0020_objective_inbox.sql"),
                include_str!("../migrations/postgresql/0021_approvals.sql"),
                include_str!("../migrations/postgresql/0022_approval_coverage.sql"),
                include_str!("../migrations/postgresql/0023_policy.sql"),
                include_str!("../migrations/postgresql/0024_direct_mailbox.sql"),
                include_str!("../migrations/postgresql/0025_surface_policy.sql"),
                include_str!("../migrations/postgresql/0026_context_resolution.sql"),
                include_str!("../migrations/postgresql/0027_work_sessions.sql"),
                include_str!("../migrations/postgresql/0028_work_session_lifecycle.sql"),
                include_str!("../migrations/postgresql/0029_objective_runtime_actions.sql"),
                include_str!("../migrations/postgresql/0030_commit_reviews.sql"),
                include_str!("../migrations/postgresql/0031_execution_limits.sql"),
                include_str!("../migrations/postgresql/0032_attempt_usage.sql"),
                include_str!("../migrations/postgresql/0033_opencode_harness.sql"),
                include_str!("../migrations/postgresql/0034_cursor_harness.sql"),
                include_str!("../migrations/postgresql/0035_execution_selection.sql"),
                include_str!("../migrations/postgresql/0036_tag_execution.sql"),
                include_str!("../migrations/postgresql/0037_accepted_execution.sql"),
                include_str!("../migrations/postgresql/0038_reply_recovery.sql"),
                include_str!("../migrations/postgresql/0039_tag_retirement.sql"),
                include_str!("../migrations/postgresql/0040_github_workspaces.sql"),
                include_str!("../migrations/postgresql/0041_artifact_captures.sql"),
                include_str!("../migrations/postgresql/0042_github_publications.sql"),
                include_str!("../migrations/postgresql/0043_task_result_artifacts.sql"),
                include_str!("../migrations/postgresql/0044_github_source_pins.sql"),
                include_str!("../migrations/postgresql/0045_task_output_policy.sql"),
                include_str!("../migrations/postgresql/0046_artifact_acquisitions.sql"),
                include_str!("../migrations/postgresql/0047_mcp_effects.sql"),
                include_str!("../migrations/postgresql/0048_artifact_volumes.sql"),
                include_str!("../migrations/postgresql/0049_task_artifact_inputs.sql"),
                include_str!("../migrations/postgresql/0050_artifact_publications.sql"),
                include_str!("../migrations/postgresql/0051_artifact_context.sql"),
                include_str!("../migrations/postgresql/0052_artifact_volume_fallback.sql"),
                include_str!("../migrations/postgresql/0053_manifest_relationships.sql"),
                include_str!("../migrations/postgresql/0054_direct_artifact_transfer.sql"),
                include_str!("../migrations/postgresql/0055_workspace_volume_mounts.sql"),
                include_str!("../migrations/postgresql/0056_apply_set_members.sql"),
                include_str!("../migrations/postgresql/0057_host_disk_space.sql"),
                include_str!("../migrations/postgresql/0058_operator_access_audit.sql"),
                include_str!("../migrations/postgresql/0059_placement_auth_keys.sql"),
                include_str!("../migrations/postgresql/0060_host_harness_capacity.sql"),
                include_str!("../migrations/postgresql/0061_reply_progress.sql"),
                include_str!(
                    "../migrations/postgresql/0062_surface_objectives_connector_leases.sql"
                ),
                include_str!("../migrations/postgresql/0063_attempt_claim_times.sql"),
                include_str!("../migrations/postgresql/0064_workspace_mcp.sql"),
                include_str!("../migrations/postgresql/0065_audit_calls.sql"),
                include_str!("../migrations/postgresql/0066_host_credentials_auth_key_names.sql"),
                include_str!("../migrations/postgresql/0067_coordination_safety.sql"),
                include_str!("../migrations/postgresql/0068_operator_notifications.sql"),
                include_str!("../migrations/postgresql/0069_maintenance_ticks.sql"),
                include_str!("../migrations/postgresql/0070_enrollment_roles.sql"),
                include_str!("../migrations/postgresql/0071_attempt_applied_limits.sql"),
                include_str!("../migrations/postgresql/0072_coordination_observation.sql"),
                include_str!("../migrations/postgresql/0073_objective_notice_homes.sql"),
                include_str!("../migrations/postgresql/0074_manifest_ownership.sql"),
                include_str!("../migrations/postgresql/0075_workspace_mount_writes.sql"),
                include_str!("../migrations/postgresql/0076_auth_key_join_operations.sql"),
                include_str!("../migrations/postgresql/0077_cleanup_failure.sql"),
                include_str!("../migrations/postgresql/0078_workspace_base_ref.sql"),
                include_str!("../migrations/postgresql/0079_delivery_holder.sql"),
                include_str!("../migrations/postgresql/0080_objective_home_task.sql"),
                include_str!("../migrations/postgresql/0081_task_event_kind.sql"),
                include_str!("../migrations/postgresql/0082_lead_tag.sql"),
                include_str!("../migrations/postgresql/0083_one_conversation_per_tag.sql"),
                include_str!("../migrations/postgresql/0084_schedules.sql"),
                include_str!("../migrations/postgresql/0085_checkpoint_garbage.sql"),
                include_str!("../migrations/postgresql/0086_work_session_limit.sql"),
                include_str!("../migrations/postgresql/0087_surface_delivery.sql"),
                include_str!("../migrations/postgresql/0088_tag_memories.sql"),
                include_str!("../migrations/postgresql/0089_quiet_results.sql"),
                include_str!("../migrations/postgresql/0090_attempt_network_logs.sql"),
                include_str!("../migrations/postgresql/0091_event_receipt_expiry.sql"),
                include_str!("../migrations/postgresql/0092_failure_detail.sql"),
                include_str!("../migrations/postgresql/0093_memory_watch.sql"),
                include_str!("../migrations/postgresql/0094_start_rate.sql"),
                include_str!("../migrations/postgresql/0095_waiting_holder.sql"),
                include_str!("../migrations/postgresql/0096_schedule_watch.sql"),
                include_str!("../migrations/postgresql/0097_git_delivery.sql"),
                include_str!("../migrations/postgresql/0098_workspace_review_sessions.sql"),
                include_str!("../migrations/postgresql/0099_attention_pacing.sql"),
                include_str!("../migrations/postgresql/0100_native_memory.sql"),
                include_str!("../migrations/postgresql/0101_checkpoints_on_hosts.sql"),
                include_str!("../migrations/postgresql/0102_tag_volume.sql"),
                include_str!("../migrations/postgresql/0103_checkpoint_volume.sql"),
                include_str!("../migrations/postgresql/0104_objective_idle_since.sql"),
                include_str!("../migrations/postgresql/0105_attempt_milestones.sql"),
                include_str!("../migrations/postgresql/0106_volume_garbage.sql"),
                include_str!("../migrations/postgresql/0107_task_file_locations.sql"),
                include_str!("../migrations/postgresql/0108_native_memory_volume_heads.sql"),
                include_str!("../migrations/postgresql/0109_host_landings.sql"),
                include_str!("../migrations/postgresql/0110_landing_verification.sql"),
                include_str!("../migrations/postgresql/0111_native_memory_garbage.sql"),
                include_str!("../migrations/postgresql/0112_native_memory_pending_objects.sql"),
                include_str!("../migrations/postgresql/0113_attempt_finalization.sql"),
                include_str!("../migrations/postgresql/0114_warm_sessions.sql"),
                include_str!("../migrations/postgresql/0115_attempt_credentials.sql"),
                include_str!("../migrations/postgresql/0116_watch_hints.sql"),
                include_str!("../migrations/postgresql/0117_unified_messages.sql"),
                include_str!("../migrations/postgresql/0118_person_conversations.sql"),
                include_str!("../migrations/postgresql/0119_messaging_rules.sql"),
                include_str!("../migrations/postgresql/0120_redelivery.sql"),
                include_str!("../migrations/postgresql/0121_native_memory_seeds.sql"),
                include_str!("../migrations/postgresql/0122_session_input_queue.sql"),
                include_str!("../migrations/postgresql/0123_memory_reviews.sql"),
                include_str!("../migrations/postgresql/0124_tag_session_boundaries.sql"),
                include_str!("../migrations/postgresql/0125_users.sql"),
                include_str!("../migrations/postgresql/0126_personal_tags.sql"),
                include_str!("../migrations/postgresql/0127_user_removal.sql"),
                include_str!("../migrations/postgresql/0128_work_session_hosts.sql"),
                include_str!("../migrations/postgresql/0129_work_session_capacity.sql"),
                include_str!("../migrations/postgresql/0130_work_session_harness.sql"),
                include_str!("../migrations/postgresql/0131_personal_questions.sql"),
                include_str!("../migrations/postgresql/0132_remove_artifact_publications.sql"),
                include_str!("../migrations/postgresql/0133_drop_unused_tables.sql"),
                include_str!("../migrations/postgresql/0134_landing_check_failures.sql"),
                include_str!("../migrations/postgresql/0135_tag_sponsors.sql"),
                include_str!("../migrations/postgresql/0136_waiting_claims.sql"),
                include_str!("../migrations/postgresql/0137_team_halts.sql"),
                include_str!("../migrations/postgresql/0138_team_structure.sql"),
                include_str!("../migrations/postgresql/0139_empty_landing_claims.sql"),
                include_str!("../migrations/postgresql/0140_tool_decision_events.sql"),
                include_str!("../migrations/postgresql/0141_local_landings.sql"),
                include_str!("../migrations/postgresql/0142_task_traces.sql"),
                include_str!("../migrations/postgresql/0143_open_questions.sql"),
                include_str!("../migrations/postgresql/0144_owed_turns.sql"),
                include_str!("../migrations/postgresql/0145_task_event_times.sql"),
                include_str!("../migrations/postgresql/0146_triggers.sql"),
                include_str!("../migrations/postgresql/0147_standing_objectives.sql"),
                include_str!("../migrations/postgresql/0148_trace_search.sql"),
                include_str!("../migrations/postgresql/0149_tag_policy_sets.sql"),
                include_str!("../migrations/postgresql/0150_workspace_references.sql"),
                include_str!("../migrations/postgresql/0151_user_reach.sql"),
                include_str!("../migrations/postgresql/0152_session_summaries.sql"),
                include_str!("../migrations/postgresql/0153_message_asks.sql"),
                include_str!("../migrations/postgresql/0154_projects.sql"),
                include_str!("../migrations/postgresql/0155_project_settings.sql"),
                include_str!("../migrations/postgresql/0156_project_context.sql"),
                include_str!("../migrations/postgresql/0157_project_triggers.sql"),
                include_str!("../migrations/postgresql/0158_session_conflicts.sql"),
                include_str!("../migrations/postgresql/0159_session_conflict_wakes.sql"),
                include_str!("../migrations/postgresql/0160_resource_sets.sql"),
                include_str!("../migrations/postgresql/0161_rename_tasks_to_runs.sql"),
                include_str!("../migrations/postgresql/0162_project_tasks.sql"),
                include_str!("../migrations/postgresql/0163_project_task_history.sql"),
                include_str!("../migrations/postgresql/0164_work_session_interventions.sql"),
                include_str!("../migrations/postgresql/0165_project_handoffs.sql"),
                include_str!("../migrations/postgresql/0166_role_duties.sql"),
                include_str!("../migrations/postgresql/0167_duty_events.sql"),
                include_str!("../migrations/postgresql/0168_duty_limits.sql"),
                include_str!("../migrations/postgresql/0169_delegation.sql"),
                include_str!("../migrations/postgresql/0170_success_criteria.sql"),
                include_str!("../migrations/postgresql/0171_work_session_replacements.sql"),
                include_str!("../migrations/postgresql/0172_event_sources.sql"),
                include_str!("../migrations/postgresql/0173_event_examples.sql"),
                include_str!("../migrations/postgresql/0174_subscription_inspection.sql"),
                include_str!("../migrations/postgresql/0175_tag_context.sql"),
                include_str!("../migrations/postgresql/0176_tag_context_workers.sql"),
                include_str!("../migrations/postgresql/0177_maintenance_failures.sql"),
                include_str!("../migrations/postgresql/0178_message_deliveries.sql"),
                include_str!("../migrations/postgresql/0179_credential_profiles.sql"),
                include_str!("../migrations/postgresql/0180_reconcile_capacity.sql"),
                include_str!("../migrations/postgresql/0181_session_targets.sql"),
                include_str!("../migrations/postgresql/0182_session_environment.sql"),
            ]
        };
        // A messaging service beside this process reads the schema of the release it is, so none
        // may run while it changes.
        let _alone = if sqlite && version > 0 && version < SCHEMA_VERSION {
            sqlite_files::lock_companions(url, sqlite_files::Companions::Refuse)?
        } else {
            None
        };
        if version < SCHEMA_VERSION {
            if version > 0 {
                // Before the work, which can take minutes on a large database: `supertag up` keeps
                // waiting for a Control Plane that said this, rather than stop it mid-migration.
                // terminal-safe: a fixed sentence and two schema version numbers.
                eprintln!("{MIGRATING} {version} to {SCHEMA_VERSION}.");
            }
            // Development builds of event subscriptions left the schema marker at
            // 171. Each migration ran transactionally, so its table identifies
            // the last complete step. Never replay ALTER TABLE on existing data.
            // The environment preview applied today's 182 directly after 170, marked
            // it 171 and never created the replacement table. Verify both columns
            // before filling in 171. Keep the existing placement data and index.
            let preview = version == 171
                && !tables
                    .iter()
                    .any(|name| name == "supertag_v2_work_session_replacements");
            let mut applied = version;
            if preview {
                sqlx::query(
                    "SELECT environment, environment_host FROM supertag_v2_work_sessions LIMIT 0",
                )
                .execute(&mut *transaction)
                .await?;
                sqlx::raw_sql(migrations[170])
                    .execute(&mut *transaction)
                    .await?;
            } else if version == 171 {
                for table in [
                    "supertag_v2_event_sources",
                    "supertag_v2_event_examples",
                    "supertag_v2_subscription_history",
                ] {
                    if !tables.iter().any(|name| name == table) {
                        break;
                    }
                    applied += 1;
                }
                if applied != version {
                    sqlx::query("UPDATE supertag_v2_schema SET version=$1 WHERE version=171")
                        .bind(applied)
                        .execute(&mut *transaction)
                        .await?;
                }
            }
            for (index, migration) in migrations.iter().enumerate().skip(applied as usize) {
                if preview && index + 1 == 182 {
                    sqlx::query("UPDATE supertag_v2_schema SET version=182 WHERE version=181")
                        .execute(&mut *transaction)
                        .await?;
                } else {
                    sqlx::raw_sql(migration).execute(&mut *transaction).await?;
                }
            }
            if version < 166 {
                Box::pin(crate::standing_projects::migrate_in(&mut transaction)).await?;
            }
            if version < 52 {
                Box::pin(crate::artifact_volumes::backfill_file_paths(
                    &mut transaction,
                ))
                .await?;
            }
            if version < 16 {
                sqlx::query("UPDATE supertag_v2_watch_state SET feed_id=$1 WHERE singleton=1")
                    .bind(Uuid::new_v4().simple().to_string())
                    .execute(&mut *transaction)
                    .await?;
            }
        }
        transaction.commit().await?;
        let versions: Vec<i64> = sqlx::query_scalar("SELECT version FROM supertag_v2_schema")
            .fetch_all(&pool)
            .await?;
        anyhow::ensure!(
            versions == [SCHEMA_VERSION],
            "unsupported Rust database schema"
        );
        Ok(Self {
            migrated: (version > 0 && version < SCHEMA_VERSION)
                .then_some((version, SCHEMA_VERSION)),
            ..Self::over(pool, listen, process_lock)
        })
    }

    /// Opens the database a Control Plane keeps, beside it, for a messaging service: the same
    /// rows under the same rules, with none of the Control Plane's own work. It neither creates
    /// nor migrates a database, and refuses one of any other schema version. A SQLite database
    /// needs both processes on one machine; while this one runs, a newer Control Plane does not
    /// migrate it.
    pub async fn open_beside(url: &str) -> anyhow::Result<Self> {
        let lock = if url.starts_with("sqlite:") {
            Some(
                sqlite_files::lock_companions(url, sqlite_files::Companions::Join)?
                    .ok_or_else(|| anyhow::anyhow!("a messaging service cannot share an in-memory database; use a SQLite file or PostgreSQL"))?,
            )
        } else {
            None
        };
        let (pool, listen, sqlite) = connect(url).await?;
        let store = Self::over(pool, listen, lock);
        let ready = async {
            store.check_schema().await?;
            if sqlite {
                let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
                    .fetch_one(&store.pool)
                    .await?;
                anyhow::ensure!(
                    mode == "wal",
                    "the SQLite database is not one a Control Plane keeps (journal mode {mode})"
                );
            }
            Ok(())
        }
        .await;
        if let Err(error) = ready {
            store.close().await;
            return Err(error);
        }
        Ok(store)
    }

    /// Fails unless the database has exactly this release's schema.
    async fn check_schema(&self) -> anyhow::Result<()> {
        let versions = match self.schema_versions().await {
            Ok(versions) => versions,
            Err(StoreError::Storage(sqlx::Error::Database(error))) => anyhow::bail!(
                "the database holds no SuperTag schema; start the Control Plane on it first ({error})"
            ),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            versions == [SCHEMA_VERSION],
            "the database's schema version is {versions:?} and this SuperTag release ({}) needs {SCHEMA_VERSION}: run the messaging service and the Control Plane from the same release",
            supertag_protocol::negotiation::build_version()
        );
        Ok(())
    }

    pub(crate) async fn schema_versions(&self) -> Result<Vec<i64>> {
        Ok(sqlx::query_scalar("SELECT version FROM supertag_v2_schema")
            .fetch_all(&self.pool)
            .await?)
    }

    fn over(
        pool: AnyPool,
        listen: Option<sqlx::postgres::PgConnectOptions>,
        process_lock: Option<Arc<std::fs::File>>,
    ) -> Self {
        Self {
            controllers: Arc::default(),
            pool,
            execution_clock: None,
            partition_grace_ms: 0,
            ephemeral_watch_since: Arc::default(),
            _process_lock: process_lock,
            audit_sink: None,
            initial_work_dir: None,
            migrated: None,
            live: Arc::new(crate::conversations::Live::new(crate::bus::Bus::new(
                listen,
            ))),
            time_zone: crate::schedules::default_zone(),
            trace_store: supertag_protocol::v2::TraceStore {
                backend: supertag_protocol::v2::TraceBackend::Database.into(),
                volume_id: String::new(),
                search_index: true,
            },
        }
    }

    /// What this Control Plane is, for `GetServerInfo`.
    pub async fn server_info(&self) -> Result<supertag_protocol::v2::ServerInfo> {
        let version: i64 = sqlx::query_scalar("SELECT version FROM supertag_v2_schema")
            .fetch_one(&self.pool)
            .await?;
        let database = {
            let connection = self.pool.acquire().await?;
            if connection.backend_name().eq_ignore_ascii_case("sqlite") {
                "sqlite"
            } else {
                "postgresql"
            }
        };
        Ok(supertag_protocol::v2::ServerInfo {
            release: supertag_protocol::negotiation::build_version().into(),
            protocol: supertag_protocol::negotiation::PROTOCOL.to_string(),
            schema_version: u32::try_from(version).unwrap_or(0),
            database: database.into(),
            capabilities: CAPABILITIES.iter().map(|name| (*name).into()).collect(),
        })
    }

    /// The schema versions this process migrated an existing database from and to, if it did.
    pub fn migrated(&self) -> Option<(i64, i64)> {
        self.migrated
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }

    /// Claims the maintenance pass due now. Each sweep is correct on any replica at any time; the
    /// claim only keeps replicas from repeating the same pass. A claim further ahead than
    /// this replica's clock allows is clock skew, so this replica takes it over.
    pub async fn claim_maintenance(&self, interval: Duration) -> Result<bool> {
        let interval = i64::try_from(interval.as_millis()).unwrap_or(i64::MAX);
        let now = self.execution_now_ms();
        // A tick that fires a little early must still find its pass due.
        let next = now.saturating_add(interval - interval / 10);
        let claimed = sqlx::query(
            "UPDATE supertag_v2_maintenance_ticks SET due_at_ms=$1
             WHERE singleton=1 AND (due_at_ms<=$2 OR due_at_ms>$3)",
        )
        .bind(next)
        .bind(now)
        .bind(now.saturating_add(interval.saturating_mul(2)))
        .execute(&self.pool)
        .await?;
        Ok(claimed.rows_affected() == 1)
    }

    pub(crate) async fn write(&self) -> Result<(Transaction<'_, Any>, i64)> {
        let mut transaction = self.pool.begin().await?;
        // PostgreSQL takes a row lock; SQLite takes its write lock before any reads.
        let order = next_order(&mut transaction).await?;
        Ok((transaction, order))
    }

    pub async fn put_tag(
        &self,
        tag_id: &str,
        instructions: &str,
        allowed_actions: Vec<String>,
    ) -> Result<Tag> {
        self.put_tag_with_workspace(tag_id, instructions, allowed_actions, None)
            .await
    }

    pub async fn put_tag_with_workspace(
        &self,
        tag_id: &str,
        instructions: &str,
        allowed_actions: Vec<String>,
        workspace: Option<WorkspaceSpec>,
    ) -> Result<Tag> {
        self.put_tag_configured(
            tag_id,
            instructions,
            allowed_actions,
            workspace,
            HarnessKind::Unspecified,
        )
        .await
    }

    pub async fn put_tag_configured(
        &self,
        tag_id: &str,
        instructions: &str,
        allowed_actions: Vec<String>,
        workspace: Option<WorkspaceSpec>,
        harness: HarnessKind,
    ) -> Result<Tag> {
        self.put_tag_spec(PutTagRequest {
            tag_id: tag_id.into(),
            instructions: instructions.into(),
            allowed_actions,
            workspace,
            harness_kind: harness as i32,
            approval_rules: vec![],
            execution: None,
            name: None,
            expected_revision: None,
            lead: None,
            max_work_sessions: None,
            work_session_harness: None,
            memory: None,
            start_rate: None,
            volume: None,
            sponsor: None,
            home_team: None,
            permission_sets: None,
            context_sets: None,
            resource_sets: None,
        })
        .await
    }

    pub async fn put_tag_spec(&self, input: PutTagRequest) -> Result<Tag> {
        let (mut tx, _) = self.write().await?;
        let tag = Self::put_tag_in(&mut tx, input).await?;
        tx.commit().await?;
        Ok(tag)
    }

    pub(crate) async fn put_tag_in(
        transaction: &mut Transaction<'_, Any>,
        input: PutTagRequest,
    ) -> Result<Tag> {
        let PutTagRequest {
            tag_id,
            instructions,
            mut allowed_actions,
            mut workspace,
            harness_kind,
            approval_rules,
            execution,
            name: display_name,
            expected_revision,
            lead,
            max_work_sessions,
            work_session_harness,
            memory,
            start_rate,
            volume,
            sponsor,
            home_team,
            permission_sets,
            context_sets,
            resource_sets,
        } = input;
        let tag_id = tag_id.as_str();
        let instructions = instructions.as_str();
        let harness =
            HarnessKind::try_from(harness_kind).map_err(|_| invalid("unknown harness kind"))?;
        let (harness, execution) = crate::policy::normalize_tag_execution(harness, execution)?;
        resource_id("Tag ID", tag_id)?;
        if let Some(display_name) = &display_name {
            crate::tags::validate_display_name(display_name)?;
        }
        if let Some(spec) = &workspace {
            validate_workspace_binding(spec)?;
        }
        text("instructions", instructions, 65_536)?;
        if allowed_actions.len() > 256 {
            return Err(invalid("too many allowed actions"));
        }
        for action in &allowed_actions {
            name("allowed action", action)?;
        }
        allowed_actions.sort();
        allowed_actions.dedup();
        let actions = serde_json::to_string(&allowed_actions)?;
        let approval_rules = normalize_approval_rules(approval_rules, &allowed_actions)?;
        let stored_rules = stored_approval_rules(&approval_rules)?;
        if let Some(expected) = expected_revision {
            let revision: Option<i64> =
                sqlx::query_scalar("SELECT revision FROM supertag_v2_tags WHERE tag_id=$1")
                    .bind(tag_id)
                    .fetch_optional(&mut **transaction)
                    .await?;
            if revision.unwrap_or(0) as u64 != expected {
                return Err(StoreError::Conflict("Tag revision changed".into()));
            }
        }
        // The Tag as it was, for the harness gaps this write may add.
        let before = sqlx::query(&format!("SELECT {} WHERE t.tag_id=$1", crate::tags::READ))
            .bind(tag_id)
            .fetch_optional(&mut **transaction)
            .await?
            .as_ref()
            .map(crate::tags::tag_from_row)
            .transpose()?;
        let prior_harness: Option<i64> =
            sqlx::query_scalar("SELECT harness_kind FROM supertag_v2_tags WHERE tag_id=$1")
                .bind(tag_id)
                .fetch_optional(&mut **transaction)
                .await?;
        // A Tag that names no harness may choose its first one, as a User's personal Tag does
        // once its owner picks a harness, even after it has run: a checkpoint from another
        // harness is skipped for the Session recap. After that it keeps its harness.
        if let Some(reason) = prior_harness.and_then(|prior| {
            supertag_protocol::harness_change_refusal(
                tag_id,
                HarnessKind::try_from(prior as i32).unwrap_or_default(),
                harness,
            )
        }) {
            return Err(StoreError::FailedPrecondition(reason));
        }
        crate::remote_workspaces::follow_shared_branch_in(transaction, tag_id, &mut workspace)
            .await?;
        crate::remote_workspaces::validate_binding_in(transaction, workspace.as_ref(), "Tag")
            .await?;
        crate::workspace_references::validate_binding_in(transaction, workspace.as_ref(), "Tag")
            .await?;
        crate::workspace_mounts::configure_in(transaction, &mut workspace).await?;
        if let Some(spec) = workspace.as_mut()
            && !supertag_protocol::mcp::normalize_workspace_servers(&mut spec.mcp_servers)
        {
            return Err(invalid("invalid Workspace MCP server names"));
        }
        let display_name =
            crate::tags::active_name_in(transaction, tag_id, display_name.as_deref()).await?;
        let lead = crate::tags::lead_in(transaction, tag_id, lead).await?;
        let max_work_sessions =
            crate::work_sessions::max_work_sessions_in(transaction, tag_id, max_work_sessions)
                .await?;
        if work_session_harness
            .as_deref()
            .is_some_and(|value| !value.is_empty() && value != "any")
        {
            return Err(invalid("work_session_harness must be empty or 'any'"));
        }
        let work_session_harness = match work_session_harness {
            Some(value) => value,
            None => sqlx::query_scalar::<_, String>(
                "SELECT work_session_harness FROM supertag_v2_tags WHERE tag_id=$1",
            )
            .bind(tag_id)
            .fetch_optional(&mut **transaction)
            .await?
            .unwrap_or_default(),
        };
        let memory = crate::memories::enabled_in(transaction, tag_id, memory).await?;
        let start_rate = crate::start_rates::requested_in(transaction, tag_id, start_rate).await?;
        let volume = crate::artifact_volumes::tag_volume_in(transaction, tag_id, volume).await?;
        let former_sponsor = crate::tags::effective_sponsor_in(transaction, tag_id).await?;
        let sponsor = crate::tags::sponsor_in(transaction, tag_id, sponsor).await?;
        let permission_set_ids =
            crate::policy::tag_sets_in::<supertag_protocol::v2::PermissionSet>(
                transaction,
                tag_id,
                permission_sets,
            )
            .await?;
        let context_set_ids = crate::policy::tag_sets_in::<supertag_protocol::v2::ContextSet>(
            transaction,
            tag_id,
            context_sets,
        )
        .await?;
        let resource_set_ids = crate::policy::tag_sets_in::<supertag_protocol::v2::ResourceSet>(
            transaction,
            tag_id,
            resource_sets,
        )
        .await?;
        crate::resources::bind_in(transaction, "Tag", tag_id, &resource_set_ids).await?;
        let row = sqlx::query("INSERT INTO supertag_v2_tags (tag_id, instructions, allowed_actions, revision, workspace_id, workspace_base_commit, harness_kind, approval_rules, execution, name, workspace_mounts, workspace_mcp_servers, workspace_base_ref, lead, max_work_sessions, memory, start_rate_starts, start_rate_per_ms, volume, work_session_harness, sponsor_user, permission_set_ids, context_set_ids, workspace_references, resource_set_ids) VALUES ($1,$2,$3,1,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24) ON CONFLICT(tag_id) DO UPDATE SET instructions = excluded.instructions, allowed_actions = excluded.allowed_actions, revision = supertag_v2_tags.revision + 1, workspace_id = excluded.workspace_id, workspace_base_commit = excluded.workspace_base_commit, harness_kind = excluded.harness_kind, approval_rules = excluded.approval_rules, execution = excluded.execution, name = excluded.name, workspace_mounts=excluded.workspace_mounts, workspace_mcp_servers=excluded.workspace_mcp_servers, workspace_base_ref=excluded.workspace_base_ref, lead=excluded.lead, max_work_sessions=excluded.max_work_sessions, memory=excluded.memory, start_rate_starts=excluded.start_rate_starts, start_rate_per_ms=excluded.start_rate_per_ms, volume=excluded.volume, work_session_harness=excluded.work_session_harness, sponsor_user=excluded.sponsor_user, permission_set_ids=excluded.permission_set_ids, context_set_ids=excluded.context_set_ids, workspace_references=excluded.workspace_references, resource_set_ids=excluded.resource_set_ids RETURNING revision, memory_reviewed_at_ms, owner_user")
            .bind(tag_id).bind(instructions).bind(actions)
            .bind(workspace.as_ref().map(|spec| &spec.workspace_id))
            .bind(workspace.as_ref().map(|spec| &spec.base_commit))
            .bind(harness as i64)
            .bind(stored_rules)
            .bind(execution.as_ref().map(Message::encode_to_vec))
            .bind(&display_name)
            .bind(crate::workspace_mounts::encode(workspace.as_ref()))
            .bind(crate::workspaces::encode_mcp_servers(workspace.as_ref()))
            .bind(crate::workspaces::encode_base_ref(workspace.as_ref()))
            .bind(i64::from(lead))
            .bind(i64::from(max_work_sessions))
            .bind(i64::from(memory))
            .bind(start_rate.as_ref().map(|rate| i64::from(rate.starts)))
            .bind(start_rate.as_ref().map(|rate| rate.per_ms as i64))
            .bind(volume.as_deref())
            .bind(&work_session_harness)
            .bind(sponsor.as_deref())
            .bind(serde_json::to_string(&permission_set_ids)?)
            .bind(serde_json::to_string(&context_set_ids)?)
            .bind(crate::workspace_references::encode(workspace.as_ref()))
            .bind(serde_json::to_string(&resource_set_ids)?)
            .fetch_one(&mut **transaction).await?;
        let revision: i64 = row.try_get("revision")?;
        crate::policy::check_tag_execution_in(transaction, tag_id).await?;
        if let Some(home_team) = home_team {
            crate::teams::name_home_in(transaction, tag_id, &home_team).await?;
        }
        // The questions the Tag still waits on follow it to its new Sponsor.
        if crate::tags::effective_sponsor_in(transaction, tag_id).await? != former_sponsor {
            crate::tags::follow_sponsors_in(transaction, Some(tag_id)).await?;
        }
        let mut tag = Tag {
            harness_support: None,
            tag_id: tag_id.into(),
            instructions: instructions.into(),
            allowed_actions,
            revision: revision as u64,
            workspace,
            harness_kind: harness as i32,
            approval_rules,
            execution,
            name: display_name,
            retired_at_ms: None,
            runs_on: crate::placement::runs_on_in(transaction, tag_id).await?,
            lead,
            max_work_sessions,
            work_session_harness,
            open_work_sessions: crate::work_sessions::open_count_in(transaction, tag_id)
                .await?
                .0,
            memory,
            memory_reviewed_at_ms: row.try_get("memory_reviewed_at_ms")?,
            attention: None,
            start_rate,
            starts_in_window: 0,
            native_memory: vec![],
            idle_projects: vec![],
            volume: volume.unwrap_or_default(),
            owner: row
                .try_get::<Option<String>, _>("owner_user")?
                .unwrap_or_default(),
            sponsor: sponsor.unwrap_or_default(),
            home_team: crate::tags::home_team_in(transaction, tag_id)
                .await?
                .unwrap_or_default(),
            permission_set_ids,
            context_set_ids,
            resource_set_ids,
        };
        // A write may not add a Permission Set or approval rule no host of the harness can
        // enforce; placement would refuse every Run of the Tag.
        tag.harness_support = crate::harness_support::check_write_in(
            transaction,
            before.as_ref(),
            &tag,
            crate::store::authority::system_now_ms(),
        )
        .await?;
        Ok(tag)
    }

    pub async fn submit_run(&self, principal: &str, input: &SubmitRunRequest) -> Result<Run> {
        let execution_limits = crate::budget_pool::normalize(input.execution_limits.as_ref())?;
        let output_policy =
            supertag_protocol::output_policy::normalize(input.output_policy.as_ref())
                .map_err(|error| invalid(error.message()))?;
        let artifact_inputs = crate::run_artifact_inputs::normalize(&input.input_artifacts)?;
        name("principal", principal)?;
        name("operation ID", &input.operation_id)?;
        name("Tag ID", &input.tag_id)?;
        name("Session ID", &input.session_id)?;
        if crate::conversations::private_session(&input.session_id) {
            return Err(StoreError::FailedPrecondition(
                "send messages through the conversation".into(),
            ));
        }
        if crate::mailbox::private_session(&input.session_id) {
            return Err(invalid("Mailbox Sessions are reserved for delivery"));
        }
        if crate::memories::review_session(&input.session_id) {
            return Err(invalid("memory Sessions are reserved for the Tag's review"));
        }
        text("prompt", &input.prompt, MAX_RUN_PROMPT_BYTES)?;
        let mut digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                &input.tag_id,
                &input.session_id,
                &input.prompt
            ))?)
        );
        if let Some(limits) = &execution_limits {
            digest = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(&digest, limits.encode_to_vec()))?)
            );
        }
        let digest = output_policy_digest(digest, output_policy.as_ref())?;
        let digest = crate::run_artifact_inputs::digest(digest, &artifact_inputs);
        let (mut transaction, order) = self.write().await?;
        let prior = sqlx::query("SELECT request_digest, run_id FROM supertag_v2_admissions WHERE principal = $1 AND operation_id = $2")
            .bind(principal).bind(&input.operation_id).fetch_optional(&mut *transaction).await?;
        if let Some(prior) = prior {
            if prior.try_get::<String, _>("request_digest")? != digest {
                return Err(StoreError::Conflict(
                    "operation ID was used with different work".into(),
                ));
            }
            let run = run_in(&mut transaction, &prior.try_get::<String, _>("run_id")?).await?;
            transaction.commit().await?;
            return Ok(run);
        }
        if principal.starts_with("user:") {
            own_session_in(
                &mut transaction,
                principal,
                &input.tag_id,
                &input.session_id,
            )
            .await?;
        }
        crate::projects::project_admission_in(
            &mut transaction,
            &input.tag_id,
            &input.session_id,
            self.execution_now_ms(),
        )
        .await?;
        let mut run = insert_run_with_requirements(
            &mut transaction,
            order,
            &input.tag_id,
            &input.session_id,
            &input.prompt,
            (execution_limits.as_ref(), output_policy.as_ref()),
        )
        .await?;
        crate::projects::project_link_run_in(&mut transaction, &run).await?;
        if !artifact_inputs.is_empty() {
            Box::pin(crate::run_artifact_inputs::accept_in(
                &mut transaction,
                principal,
                &mut run,
                &artifact_inputs,
            ))
            .await?;
        }
        let id = &run.run_id;
        sqlx::query("INSERT INTO supertag_v2_admissions (principal, operation_id, request_digest, run_id) VALUES ($1,$2,$3,$4)")
            .bind(principal).bind(&input.operation_id).bind(digest).bind(id).execute(&mut *transaction).await?;
        let (_, audience) = crate::session_inputs::requester_of_in(&mut transaction, id).await?;
        crate::session_inputs::admit_in(
            &mut transaction,
            &run,
            crate::session_inputs::NewInput {
                kind: crate::session_inputs::InputKind::Request,
                source_key: crate::session_inputs::key(&[
                    "request",
                    principal,
                    &input.operation_id,
                ]),
                requester: principal,
                audience: &audience,
            },
            self.execution_now_ms(),
        )
        .await?;
        supertag_protocol::crash_point("control-plane.submit", "before-commit");
        transaction.commit().await?;
        Ok(run)
    }

    /// The Runs `principal` may see, newest first, optionally of one Tag or Session.
    pub async fn list_runs(
        &self,
        principal: &str,
        input: &ListRunsRequest,
    ) -> Result<ListRunsResponse> {
        let limit = match input.limit {
            0 => 20,
            1..=100 => input.limit,
            _ => return Err(invalid("limit must be between 1 and 100")),
        };
        let before: i64 = if input.cursor.is_empty() {
            i64::MAX
        } else {
            input
                .cursor
                .parse()
                .map_err(|_| invalid("invalid Run list cursor"))?
        };
        // Direct equalities let SQLite seek into supertag_v2_runs_session_order.
        let filters = if !input.tag_id.is_empty() && !input.session_id.is_empty() {
            "t.tag_id=$1 AND t.session_id=$2"
        } else {
            "($1='' OR t.tag_id=$1) AND ($2='' OR t.session_id=$2)"
        };
        let rows = sqlx::query(&format!(
            "SELECT t.* FROM supertag_v2_runs t
             WHERE {filters} AND t.accepted_order<$3
               AND EXISTS (SELECT 1 FROM supertag_v2_run_audience a WHERE a.run_id=t.run_id AND {})
             ORDER BY t.accepted_order DESC LIMIT $5",
            sees_owner_sql("a.owner", "$4")
        ))
        .bind(&input.tag_id)
        .bind(&input.session_id)
        .bind(before)
        .bind(principal)
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await?;
        let mut runs = rows
            .iter()
            .take(limit as usize)
            .map(|row| {
                let mut run = run_row(row)?;
                run.finished_at_ms = row.try_get("completed_at_ms")?;
                Ok(run)
            })
            .collect::<Result<Vec<_>>>()?;
        crate::run_times::fill(&self.pool, &mut runs).await?;
        // A Run may hold nearly a whole message, so a page stops before the response would
        // outgrow one; the next page starts after its last Run.
        let mut response = ListRunsResponse::default();
        let mut bytes = 0;
        let more = rows.len() > limit as usize;
        let count = runs.len();
        for run in runs {
            let entry = 1 + prost::length_delimiter_len(run.encoded_len()) + run.encoded_len();
            if !response.runs.is_empty() && bytes + entry > PAGE_BYTES {
                break;
            }
            bytes += entry;
            response.runs.push(run);
        }
        if more || response.runs.len() < count {
            let last = &rows[response.runs.len() - 1];
            response.next_cursor = last.try_get::<i64, _>("accepted_order")?.to_string();
        }
        Ok(response)
    }

    pub async fn get_run(&self, run_id: &str) -> Result<Run> {
        Ok(self.get_run_row(run_id).await?.0)
    }

    /// The Run as `GetRun` returns it to `principal`: with when it and each of its Attempts
    /// ran, what each Attempt reported it cost, and its execution report.
    pub async fn read_run(&self, principal: &str, run_id: &str) -> Result<Run> {
        // The access check runs beside the reads; nothing read is returned unless it passes.
        let ((), (mut run, row), attempts) = tokio::try_join!(
            self.ensure_run_access(principal, run_id),
            self.get_run_row(run_id),
            crate::run_times::attempts_for(&self.pool, run_id),
        )?;
        run.finished_at_ms = row.try_get("completed_at_ms")?;
        crate::run_times::set_attempts(&mut run, attempts);
        if principal.starts_with("operator:") {
            run.provenance = Some(crate::run_times::provenance(&self.pool, &run, principal).await?);
        }
        run.execution_report = Some(self.run_row_execution_report(&row, &run, principal).await?);
        Ok(run)
    }

    /// The Run with its mount writes, network logs and traces, and its row. The reads are
    /// independent and run together: against a distant database each costs a round trip, and
    /// in sequence they made `GetRun` take seconds.
    async fn get_run_row(&self, run_id: &str) -> Result<(Run, AnyRow)> {
        name("Run ID", run_id)?;
        let (row, workspace_mount_writes, network_logs, traces) = tokio::try_join!(
            async {
                sqlx::query("SELECT * FROM supertag_v2_runs WHERE run_id = $1")
                    .bind(run_id)
                    .fetch_optional(&self.pool)
                    .await?
                    .ok_or_else(|| StoreError::NotFound("Run was not found".into()))
            },
            crate::workspace_mounts::writes_for(&self.pool, run_id),
            crate::network_logs::logs_for(&self.pool, run_id),
            crate::traces::for_run(&self.pool, run_id),
        )?;
        let mut run = run_row(&row)?;
        run.workspace_mount_writes = workspace_mount_writes;
        run.network_logs = network_logs;
        run.traces = traces;
        Ok((run, row))
    }

    pub async fn cancel_run(&self, run_id: &str) -> Result<Run> {
        self.cancel_run_for(None, run_id).await
    }

    pub async fn cancel_run_as(&self, principal: &str, run_id: &str) -> Result<Run> {
        actor(principal)?;
        self.cancel_run_for(Some(principal), run_id).await
    }

    async fn cancel_run_for(&self, principal: Option<&str>, run_id: &str) -> Result<Run> {
        let _wake = self.hint_after_commit();
        name("Run ID", run_id)?;
        let (mut transaction, order) = self.write().await?;
        if let Some(actor) = principal
            && !crate::conversations::run_access_in(&mut transaction, actor, run_id).await?
        {
            return Err(StoreError::NotFound("Run was not found".into()));
        }
        let run = run_in(&mut transaction, run_id).await?;
        if [
            RunState::Queued as i32,
            RunState::Claimed as i32,
            RunState::Running as i32,
        ]
        .contains(&run.state)
        {
            sqlx::query("UPDATE supertag_v2_runs SET state = $1 WHERE run_id = $2")
                .bind(RunState::Cancelled as i64)
                .bind(run_id)
                .execute(&mut *transaction)
                .await?;
            if let Some(actor) = principal
                && crate::work_sessions::reserved_session(&run.session_id)
                && let Some(scope) =
                    crate::work_sessions::run_scope_in(&mut transaction, run_id).await?
                && scope.kind == crate::work_sessions::CHILD
            {
                crate::work_sessions::interventions::record_in(
                    &mut transaction,
                    order,
                    &scope.work_session_id,
                    run_id,
                    actor,
                    "cancelled",
                    self.execution_now_ms(),
                )
                .await?;
            }
        }
        // Cancelling a Run a halt stopped keeps it cancelled after its Attempt stops.
        sqlx::query("UPDATE supertag_v2_runs SET halt_requeue = 0 WHERE run_id = $1")
            .bind(run_id)
            .execute(&mut *transaction)
            .await?;
        let run = run_in(&mut transaction, run_id).await?;
        let now = self.execution_now_ms();
        crate::work_sessions::reports::settle_in(&mut transaction, &run, now).await?;
        if run.state() == RunState::Cancelled {
            crate::mailbox::run_ended_in(&mut transaction, run_id, now).await?;
        }
        transaction.commit().await?;
        self.text_finished(run_id);
        Ok(run)
    }

    pub async fn claim_run(
        &self,
        host: &HostAuthority,
        operation_id: &str,
    ) -> Result<Option<Assignment>> {
        self.claim_run_with_workspaces(host, operation_id, &[])
            .await
    }

    pub async fn claim_run_with_workspaces(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        workspace_ids: &[String],
    ) -> Result<Option<Assignment>> {
        self.claim_run_for_host(host, operation_id, workspace_ids, HarnessKind::Unspecified)
            .await
    }

    pub async fn claim_run_for_host(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        workspace_ids: &[String],
        harness: HarnessKind,
    ) -> Result<Option<Assignment>> {
        self.claim_run_with_context(host, operation_id, workspace_ids, harness, &[])
            .await
    }

    pub async fn claim_run_with_context(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        workspace_ids: &[String],
        harness: HarnessKind,
        context_contracts: &[ContextContract],
    ) -> Result<Option<Assignment>> {
        self.claim_run_with_profile(
            host,
            operation_id,
            workspace_ids,
            harness,
            context_contracts,
            None,
        )
        .await
    }

    pub async fn claim_run_with_profile(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        workspace_ids: &[String],
        harness: HarnessKind,
        context_contracts: &[ContextContract],
        execution_profile: Option<&HarnessExecutionProfile>,
    ) -> Result<Option<Assignment>> {
        self.claim_run_with_sources(
            host,
            operation_id,
            (workspace_ids, &[]),
            harness,
            context_contracts,
            execution_profile,
        )
        .await
    }

    pub async fn claim_run_with_sources(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        sources: (&[String], &[String]),
        harness: HarnessKind,
        context_contracts: &[ContextContract],
        execution_profile: Option<&HarnessExecutionProfile>,
    ) -> Result<Option<Assignment>> {
        self.claim_scoped(
            host,
            operation_id,
            // Callers of the Store run current hosts, which check out references.
            (sources.0, sources.1, true),
            (harness, context_contracts, execution_profile),
            &mut None,
        )
        .await
    }

    /// Claims as `claim_run_with_sources` does, and says what the claim can run. The claim is
    /// one short transaction; the sweeps a claim used to run follow it in their own.
    pub(crate) async fn claim_scoped(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        sources: (&[String], &[String], bool),
        capabilities: (
            HarnessKind,
            &[ContextContract],
            Option<&HarnessExecutionProfile>,
        ),
        claimed_scope: &mut Option<ClaimScope>,
    ) -> Result<Option<Assignment>> {
        let assignment = self
            .claim_once(host, operation_id, sources, capabilities, claimed_scope)
            .await?;
        if assignment.is_some() {
            // The Run is handed out at once; the sweeps follow without delaying it.
            let store = self.clone();
            tokio::spawn(async move { store.sweep_after_claim().await });
        } else {
            self.sweep_after_claim().await;
        }
        Ok(assignment)
    }

    /// The Project, Mailbox and Work Session report sweeps, at most every 250 ms whoever
    /// claims. They create or settle work rather than decide what a claim may take, and the
    /// periodic maintenance pass runs them too. A Run one creates wakes the claims waiting. A sweep
    /// that fails is reported and stops neither the others nor the claim.
    async fn sweep_after_claim(&self) {
        const EVERY_MS: i64 = 250;
        // Paced by the wall clock; the sweeps themselves use the execution clock.
        let wall = authority::system_now_ms();
        let last = self
            .live
            .claim_sweep
            .load(std::sync::atomic::Ordering::Relaxed);
        if (0..EVERY_MS).contains(&(wall - last))
            || self
                .live
                .claim_sweep
                .compare_exchange(
                    last,
                    wall,
                    std::sync::atomic::Ordering::Relaxed,
                    std::sync::atomic::Ordering::Relaxed,
                )
                .is_err()
        {
            return;
        }
        self.controllers
            .note(crate::maintenance::MAILBOX, self.sweep_mailbox().await);
        self.controllers.note(
            crate::maintenance::PROJECTS,
            self.sweep_project_limits().await,
        );
        self.controllers.note(
            crate::maintenance::WORK_SESSION_REPORTS,
            self.sweep_work_session_reports().await,
        );
    }

    async fn claim_once(
        &self,
        host: &HostAuthority,
        operation_id: &str,
        (workspace_ids, gateway_workspace_ids, workspace_references): (&[String], &[String], bool),
        (harness, context_contracts, execution_profile): (
            HarnessKind,
            &[ContextContract],
            Option<&HarnessExecutionProfile>,
        ),
        claimed_scope: &mut Option<ClaimScope>,
    ) -> Result<Option<Assignment>> {
        let _wake = self.hint_after_commit();
        name("operation ID", operation_id)?;
        let profile = execution::normalize_profile(execution_profile)?;
        if profile.command_sandbox && harness != HarnessKind::ClaudeCode {
            return Err(invalid("only a Claude Code lane runs a command sandbox"));
        }
        let profile_bytes = profile.encode_to_vec();
        if workspace_ids.len() > 128 || workspace_ids.iter().any(|id| !valid_resource_id(id)) {
            return Err(invalid("invalid Worker Host workspace capabilities"));
        }
        let mut workspace_ids = workspace_ids.to_vec();
        workspace_ids.sort();
        workspace_ids.dedup();
        let workspace_scope = serde_json::to_string(&workspace_ids)?;
        if gateway_workspace_ids.len() > 128
            || gateway_workspace_ids
                .iter()
                .any(|id| !valid_resource_id(id))
        {
            return Err(invalid("invalid Gateway workspace capabilities"));
        }
        let mut gateway_workspace_ids = gateway_workspace_ids.to_vec();
        gateway_workspace_ids.sort();
        gateway_workspace_ids.dedup();
        let gateway_workspace_scope = serde_json::to_string(&gateway_workspace_ids)?;
        if context_contracts.len() > 64 {
            return Err(invalid("too many Worker Host Context Item capabilities"));
        }
        let mut contracts = context_contracts.to_vec();
        for contract in &contracts {
            name("Context Item type", &contract.r#type)?;
            if contract.version == 0 {
                return Err(invalid("Context Item version is required"));
            }
        }
        contracts.sort_by(|left, right| {
            (&left.r#type, left.version).cmp(&(&right.r#type, right.version))
        });
        contracts.dedup();
        let context_scope = serde_json::to_string(
            &contracts
                .iter()
                .map(|contract| (&contract.r#type, contract.version))
                .collect::<Vec<_>>(),
        )?;
        let (mut transaction, claim_order) = self.write().await?;
        let all_tags = hosts::current_scope_in(&mut transaction, host).await?;
        let now = self.execution_now_ms();
        // Only what decides which Runs may be claimed now runs inside the claim: expired
        // reservations go back to the queue, and live inputs that can no longer be delivered
        // release their messages. The other sweeps run after it; see `sweep_after_claim`.
        authority::expire_due_attempts(&mut transaction, now).await?;
        crate::inputs::sweep_in(&mut transaction, now).await?;
        let prior = sqlx::query("SELECT run_id, attempt_id, lease_token, workspace_scope, gateway_workspace_scope, harness_kind, context_scope, execution_profile, attempt_execution FROM supertag_v2_claims WHERE principal = $1 AND operation_id = $2")
            .bind(&host.principal).bind(operation_id).fetch_optional(&mut *transaction).await?;
        if let Some(prior) = prior {
            let previous: Option<String> = prior.try_get("workspace_scope")?;
            if previous.as_deref().unwrap_or("[]") != workspace_scope
                || prior.try_get::<String, _>("gateway_workspace_scope")? != gateway_workspace_scope
                || prior.try_get::<i64, _>("harness_kind")? != harness as i64
                || prior.try_get::<String, _>("context_scope")? != context_scope
                || prior
                    .try_get::<Option<Vec<u8>>, _>("execution_profile")?
                    .unwrap_or_default()
                    != profile_bytes
            {
                return Err(StoreError::Conflict(
                    "claim operation used different Worker Host capabilities".into(),
                ));
            }
            let id: Option<String> = prior.try_get("run_id")?;
            let assignment = match id {
                Some(id) => {
                    let mut run = run_in(&mut transaction, &id).await?;
                    crate::workspace_landings::with_author_in(&mut transaction, &mut run).await?;
                    crate::projects::hand_over_in(&mut transaction, &mut run, host.id()).await?;
                    let attempt_id: String = prior.try_get("attempt_id")?;
                    if run.attempt_id.as_deref() == Some(attempt_id.as_str())
                        && matches!(run.state(), RunState::Claimed | RunState::Running)
                    {
                        if run.attempt_execution
                            != execution::read_attempt(prior.try_get("attempt_execution")?)?
                        {
                            return Err(invalid(
                                "Attempt differs from its execution selection receipt",
                            ));
                        }
                        let mut joined =
                            crate::inputs::joined_in(&mut transaction, &run.run_id, &attempt_id)
                                .await?;
                        joined.extend(
                            crate::work_sessions::reports::carried_in(&mut transaction, &run)
                                .await?,
                        );
                        Some(Assignment {
                            joined,
                            native_memory: crate::native_memory::grant_in(&mut transaction, &run)
                                .await?,
                            volume: crate::artifact_volumes::assigned_in(
                                &mut transaction,
                                &run.tag_id,
                            )
                            .await?,
                            redelivery: authority::redelivery_in(&mut transaction, &id).await?,
                            trace_store: Some(self.trace_store.clone()),
                            run: Some(run),
                            attempt_id,
                            lease_token: prior.try_get("lease_token")?,
                        })
                    } else {
                        None
                    }
                }
                None => None,
            };
            transaction.commit().await?;
            return Ok(assignment);
        }
        if !readiness::accepting_in(&mut transaction, host.id()).await? {
            transaction.commit().await?;
            return Ok(None);
        }
        let scope = ClaimScope {
            host_id: host.id().to_owned(),
            generation: host.generation,
            all_tags,
            workspace_ids,
            gateway_workspace_ids,
            harness,
            profile,
            contracts,
            workspace_references,
        };
        *claimed_scope = Some(scope.clone());
        let (waiting, sandboxed) =
            crate::claims::waiting_in(&mut transaction, &host.principal).await?;
        let Some((id, attempt_execution, resource_sets)) = authority::claim_candidate(
            &mut transaction,
            claim_order,
            now,
            &scope,
            (&waiting, &sandboxed),
        )
        .await?
        else {
            // Commit maintenance transitions. An empty poll retains no claim receipt.
            transaction.commit().await?;
            return Ok(None);
        };
        if !crate::duty_limits::claim_in(&mut transaction, &id, harness, now).await? {
            transaction.commit().await?;
            return Ok(None);
        }
        let attempt = Uuid::new_v4().to_string();
        let lease = Uuid::new_v4().to_string();
        let attempt_execution = attempt_execution.encode_to_vec();
        sqlx::query("UPDATE supertag_v2_runs SET state = $1, attempt_id = $2, host_principal = $3, host_generation = $4, lease_token = $5, lease_expires_at_ms = $6, event_sequence_base = next_sequence - 1, attempt_execution = $7, applied_execution_limits = NULL, cleanup_failure = NULL, failure_detail = NULL, waiting_holder = NULL, result = NULL, redeliver_after_ms = NULL WHERE run_id = $8")
            .bind(RunState::Claimed as i64).bind(&attempt).bind(&host.principal).bind(host.generation).bind(&lease)
            .bind(authority::lease_deadline(now)).bind(&attempt_execution).bind(&id).execute(&mut *transaction).await?;
        // Later messages from the person join this run, so one reply answers them all.
        let mut run = run_in(&mut transaction, &id).await?;
        if run.session_id.starts_with("work/") && run.harness_kind() == HarnessKind::Unspecified {
            retarget_harness_in(&mut transaction, &mut run, harness).await?;
        }
        crate::workspace_landings::with_author_in(&mut transaction, &mut run).await?;
        crate::projects::hand_over_in(&mut transaction, &mut run, host.id()).await?;
        // The claimed Run binds the input it was admitted for.
        crate::session_inputs::bind_own_in(&mut transaction, &id, now).await?;
        let mut joined =
            crate::inputs::join_at_claim_in(&mut transaction, &run, &attempt, now).await?;
        // Posts held for this person's thread arrive before the Tag answers them.
        crate::attention::claimed_in(&mut transaction, &run, now).await?;
        crate::reply_progress::claimed_in(&mut transaction, &run, !joined.is_empty()).await?;
        // A report or landing notice whose turn failed arrives with this one.
        joined.extend(crate::work_sessions::reports::carried_in(&mut transaction, &run).await?);
        sqlx::query("INSERT INTO supertag_v2_claims (principal, operation_id, run_id, attempt_id, lease_token, workspace_scope, harness_kind, context_scope, execution_profile, attempt_execution, gateway_workspace_scope, claimed_at_ms) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
            .bind(&host.principal).bind(operation_id).bind(&id).bind(&attempt).bind(&lease).bind(workspace_scope).bind(harness as i64).bind(context_scope).bind(profile_bytes).bind(attempt_execution).bind(gateway_workspace_scope).bind(now).execute(&mut *transaction).await?;
        crate::resources::reserve_in(
            &mut transaction,
            &resource_sets,
            &run,
            &attempt,
            claim_order,
            now,
        )
        .await?;
        let native_memory = crate::native_memory::grant_in(&mut transaction, &run).await?;
        let volume = crate::artifact_volumes::assigned_in(&mut transaction, &run.tag_id).await?;
        let redelivery = authority::redelivery_in(&mut transaction, &id).await?;
        supertag_protocol::crash_point("control-plane.claim", "before-commit");
        transaction.commit().await?;
        Ok(Some(Assignment {
            native_memory,
            volume,
            redelivery,
            trace_store: Some(self.trace_store.clone()),
            run: Some(run),
            attempt_id: attempt,
            lease_token: lease,
            joined,
        }))
    }

    pub async fn inspect_attempt(
        &self,
        host: &HostAuthority,
        run_id: &str,
        attempt_id: &str,
        lease_token: &str,
    ) -> Result<Run> {
        let mut transaction = self.pool.begin().await?;
        let row = owned(&mut transaction, host, run_id, attempt_id, lease_token).await?;
        let mut run = run_row(&row)?;
        crate::workspace_landings::with_author_in(&mut transaction, &mut run).await?;
        crate::projects::hand_over_in(&mut transaction, &mut run, host.id()).await?;
        transaction.commit().await?;
        Ok(run)
    }

    /// Starts the claimed Attempt, or answers again for one already started, and mints the
    /// Attempt credential its data calls carry. A repeated start replaces the credential.
    pub async fn start_run(
        &self,
        host: &HostAuthority,
        input: &StartRunRequest,
    ) -> Result<StartRunResponse> {
        let _wake = self.hint_after_commit();
        let (mut transaction, _) = self.write().await?;
        let now = self.execution_now_ms();
        crate::projects::run_project_sweep_in(&mut transaction, &input.run_id, now).await?;
        let row = owned(
            &mut transaction,
            host,
            &input.run_id,
            &input.attempt_id,
            &input.lease_token,
        )
        .await?;
        let state = row.try_get::<i64, _>("state")?;
        if state != RunState::Claimed as i64 && state != RunState::Running as i64 {
            transaction.commit().await?;
            return Err(StoreError::FailedPrecondition(
                "Run is no longer eligible to start".into(),
            ));
        }
        if !lease_is_live(&row, now)? {
            return Err(StoreError::FailedPrecondition(
                "execution lease expired".into(),
            ));
        }
        if state == RunState::Claimed as i64 {
            if !crate::workspace_mounts::current_in(&mut transaction, &run_row(&row)?).await? {
                return Err(StoreError::FailedPrecondition(
                    "accepted Workspace Volume changed before start".into(),
                ));
            }
            if !crate::duty_limits::can_start_in(&mut transaction, &run_row(&row)?).await?
                || !crate::projects::project_run_can_start_in(
                    &mut transaction,
                    &run_row(&row)?,
                    now,
                )
                .await?
                || crate::teams::halted_team_in(&mut transaction, &run_row(&row)?.tag_id)
                    .await?
                    .is_some()
            {
                // This reservation never authorized native execution. Retire it
                // immediately so a paused Project cannot occupy its host until
                // lease expiry. Its durable claim receipt remains bound to the old
                // Attempt and cannot acquire the replacement reservation.
                sqlx::query("UPDATE supertag_v2_runs SET state=$1, attempt_id=NULL, host_principal=NULL, host_generation=NULL, lease_token=NULL, lease_expires_at_ms=NULL, event_sequence_base=0 WHERE run_id=$2")
                    .bind(RunState::Queued as i64).bind(&input.run_id)
                    .execute(&mut *transaction).await?;
                transaction.commit().await?;
                return Err(StoreError::FailedPrecondition(
                    "its Project, duty or Team does not allow this Run to start".into(),
                ));
            }
            let deadline = crate::projects::project_lease_deadline_in(
                &mut transaction,
                &run_row(&row)?,
                self.running_lease_deadline(now),
            )
            .await?;
            sqlx::query("UPDATE supertag_v2_runs SET state = $1, cleanup_pending = 1, cleanup_observed = 0, lease_expires_at_ms = $2 WHERE run_id = $3")
                .bind(RunState::Running as i64).bind(deadline).bind(&input.run_id)
                .execute(&mut *transaction).await?;
            crate::mailbox::started_in(&mut transaction, &input.run_id, now).await?;
            sqlx::query("UPDATE supertag_v2_claims SET started_at_ms=$1 WHERE attempt_id=$2 AND started_at_ms IS NULL")
                .bind(now).bind(&input.attempt_id)
                .execute(&mut *transaction).await?;
        }
        let mut run = run_in(&mut transaction, &input.run_id).await?;
        if state == RunState::Claimed as i64 {
            crate::projects::project_started_in(&mut transaction, &run).await?;
            supertag_protocol::crash_point("control-plane.start", "before-commit");
        }
        crate::workspace_landings::with_author_in(&mut transaction, &mut run).await?;
        crate::projects::hand_over_in(&mut transaction, &mut run, host.id()).await?;
        let attempt_credential = attempt_credentials::mint_in(
            &mut transaction,
            host,
            &InspectAttemptRequest {
                run_id: input.run_id.clone(),
                attempt_id: input.attempt_id.clone(),
                lease_token: input.lease_token.clone(),
            },
            now,
        )
        .await?;
        transaction.commit().await?;
        let started = StartRunResponse {
            run: Some(run),
            attempt_credential,
        };
        if let Some(directory) = &self.initial_work_dir {
            Box::pin(self.start_initial_work(directory, host, &started)).await;
        }
        Ok(started)
    }

    /// Stamps when the running Attempt reached `milestone`, by this Control Plane's clock. The first
    /// stamp wins, so a retried report keeps the original time.
    pub async fn report_attempt_milestone(
        &self,
        authority: &AttemptAccess,
        input: &ReportAttemptMilestoneRequest,
    ) -> Result<()> {
        let host = authority.host();
        // A reply shown now reaches the turn's followers at once.
        let _wake = self.hint_after_commit();
        let column = match AttemptMilestone::try_from(input.milestone) {
            Ok(AttemptMilestone::WorkspaceReady) => "workspace_ready_at_ms",
            Ok(AttemptMilestone::AdapterAttached) => "attached_at_ms",
            Ok(AttemptMilestone::HarnessFinished) => "harness_finished_at_ms",
            Ok(AttemptMilestone::Unspecified) | Err(_) => {
                return Err(invalid("Attempt milestone is required"));
            }
        };
        let attempt = authority.lease();
        let (mut transaction, _) = self.write().await?;
        owned(
            &mut transaction,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        let stamped = sqlx::query(&format!(
            "UPDATE supertag_v2_claims SET {column} = $1 WHERE attempt_id = $2 AND {column} IS NULL"
        ))
        .bind(self.execution_now_ms())
        .bind(&attempt.attempt_id)
        .execute(&mut *transaction)
        .await?
        .rows_affected()
            > 0;
        if column == "harness_finished_at_ms" {
            if let Some(reply) = input.reply.as_deref().filter(|_| stamped) {
                self.reply_ready_in(&mut transaction, attempt, reply)
                    .await?;
            }
        } else if input.reply.is_some() {
            return Err(invalid("only a finished harness reports its reply"));
        }
        transaction.commit().await?;
        Ok(())
    }

    /// Shows a person's turn's reply as soon as its harness finished: it becomes the running
    /// Run's result, which clients show as the reply, while the Worker Host captures and
    /// delivers the Workspace. A turn no person waits on, which may stay quiet or be held, shows
    /// its reply only when it finishes.
    async fn reply_ready_in(
        &self,
        transaction: &mut Transaction<'_, Any>,
        attempt: &supertag_protocol::v2::InspectAttemptRequest,
        reply: &str,
    ) -> Result<()> {
        text("result", reply, 262_144)?;
        let row = sqlx::query(
            "SELECT * FROM supertag_v2_runs WHERE run_id=$1 AND attempt_id=$2 AND state=$3",
        )
        .bind(&attempt.run_id)
        .bind(&attempt.attempt_id)
        .bind(RunState::Running as i64)
        .fetch_optional(&mut **transaction)
        .await?;
        let Some(row) = row else {
            return Ok(());
        };
        if !crate::attention::person_turn_in(transaction, &run_row(&row)?).await? {
            return Ok(());
        }
        sqlx::query(
            "UPDATE supertag_v2_runs SET result=$1 WHERE run_id=$2 AND attempt_id=$3 AND state=$4",
        )
        .bind(reply)
        .bind(&attempt.run_id)
        .bind(&attempt.attempt_id)
        .bind(RunState::Running as i64)
        .execute(&mut **transaction)
        .await?;
        // A surface thread gets the reply now too, replacing its acknowledgement. FinishRun
        // queues no second one, and a failure to deliver the changes follows it.
        let run = run_in(transaction, &attempt.run_id).await?;
        let order = next_order(transaction).await?;
        enqueue_reply(transaction, &run, order).await?;
        Ok(())
    }

    pub async fn append_event(
        &self,
        authority: &AttemptAccess,
        input: &AppendEventRequest,
    ) -> Result<RunEvent> {
        let (host, attempt) = (authority.host(), authority.lease());
        let _wake = self.hint_after_commit();
        let sequence =
            i64::try_from(input.sequence).map_err(|_| invalid("event sequence is too large"))?;
        if sequence == 0 {
            return Err(invalid("event sequence starts at one"));
        }
        text("event", &input.text, 16_384)?;
        let kind = match supertag_protocol::v2::RunEventKind::try_from(input.kind) {
            Ok(supertag_protocol::v2::RunEventKind::Unspecified) | Err(_) => {
                return Err(invalid("event kind is required"));
            }
            Ok(kind) => kind,
        };
        let (mut transaction, _) = self.write().await?;
        let row = owned(
            &mut transaction,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        let sequence = row
            .try_get::<i64, _>("event_sequence_base")?
            .checked_add(sequence)
            .ok_or_else(|| invalid("event sequence is too large"))?;
        let prior = sqlx::query(
            "SELECT text, kind, recorded_at_ms FROM supertag_v2_run_events WHERE run_id = $1 AND sequence = $2",
        )
        .bind(&attempt.run_id)
        .bind(sequence)
        .fetch_optional(&mut *transaction)
        .await?;
        let now = self.execution_now_ms();
        let mut recorded_at_ms = Some(now);
        if let Some(prior) = prior {
            recorded_at_ms = prior.try_get("recorded_at_ms")?;
            if prior.try_get::<String, _>("text")? != input.text
                || prior.try_get::<i64, _>("kind")? != kind as i64
            {
                return Err(StoreError::Conflict(
                    "event sequence was used with different content".into(),
                ));
            }
        } else if kind == supertag_protocol::v2::RunEventKind::Progress
            && sequence < row.try_get::<i64, _>("next_sequence")?
            && matches!(
                RunState::try_from(row.try_get::<i64, _>("state")? as i32),
                Ok(RunState::Succeeded | RunState::Failed | RunState::Cancelled)
            )
        {
            // A retried progress update that sweep_run_progress removed after the Run ended.
        } else {
            if row.try_get::<i64, _>("state")? != RunState::Running as i64 {
                return Err(StoreError::FailedPrecondition("Run is not running".into()));
            }
            if !lease_is_live(&row, self.execution_now_ms())? {
                return Err(StoreError::FailedPrecondition(
                    "execution lease expired".into(),
                ));
            }
            if row.try_get::<i64, _>("next_sequence")? != sequence {
                return Err(StoreError::FailedPrecondition(
                    "event sequence has a gap".into(),
                ));
            }
            sqlx::query(
                "INSERT INTO supertag_v2_run_events (run_id, sequence, text, kind, recorded_at_ms) VALUES ($1,$2,$3,$4,$5)",
            )
            .bind(&attempt.run_id)
            .bind(sequence)
            .bind(&input.text)
            .bind(kind as i64)
            .bind(now)
            .execute(&mut *transaction)
            .await?;
            sqlx::query(
                "UPDATE supertag_v2_runs SET next_sequence = next_sequence + 1 WHERE run_id = $1",
            )
            .bind(&attempt.run_id)
            .execute(&mut *transaction)
            .await?;
            sqlx::query(
                "UPDATE supertag_v2_claims SET first_event_at_ms = $1 \
                 WHERE attempt_id = $2 AND first_event_at_ms IS NULL",
            )
            .bind(self.execution_now_ms())
            .bind(&attempt.attempt_id)
            .execute(&mut *transaction)
            .await?;
            supertag_protocol::crash_point("control-plane.append-event", "before-commit");
            crate::reply_progress::record_in(
                &mut transaction,
                &attempt.run_id,
                sequence,
                kind,
                &input.text,
            )
            .await?;
        }
        transaction.commit().await?;
        if kind == supertag_protocol::v2::RunEventKind::Message {
            self.text_recorded(&attempt.run_id, input.sequence);
        }
        Ok(RunEvent {
            sequence: input.sequence,
            text: input.text.clone(),
            kind: kind as i32,
            recorded_at_ms,
        })
    }

    pub async fn finish_run(&self, host: &HostAuthority, input: &FinishRunRequest) -> Result<Run> {
        let _wake = self.hint_after_commit();
        text("result", &input.result, 262_144)?;
        if input.succeeded && !input.failure_detail.is_empty() {
            return Err(invalid("only a failed Attempt has failure detail"));
        }
        if input.failure_detail.len() > crate::execution_report::MAX_REASONS {
            return Err(invalid("at most eight failure detail reasons are allowed"));
        }
        let failure_detail =
            crate::execution_report::checked_reasons(&input.failure_detail, "failure detail")?;
        let failure_detail = (!failure_detail.is_empty())
            .then(|| serde_json::to_string(&failure_detail))
            .transpose()?;
        if !input.succeeded && input.checkpoint_sha256.is_some() {
            return Err(invalid(
                "only a successful Attempt can advance a checkpoint",
            ));
        }
        let (mut transaction, order) = self.write().await?;
        let row = owned(
            &mut transaction,
            host,
            &input.run_id,
            &input.attempt_id,
            &input.lease_token,
        )
        .await?;
        let now = self.execution_now_ms();
        // The first report's time, for the finalization time in `supertag metrics`.
        sqlx::query(
            "UPDATE supertag_v2_claims SET reported_at_ms=$1 WHERE attempt_id=$2 AND reported_at_ms IS NULL",
        )
        .bind(now)
        .bind(&input.attempt_id)
        .execute(&mut *transaction)
        .await?;
        let mut state = run_row(&row)?.state();
        if state == RunState::Running {
            crate::projects::run_project_sweep_in(&mut transaction, &input.run_id, now).await?;
            state = run_in(&mut transaction, &input.run_id).await?.state();
        }
        if state == RunState::Running && !lease_is_live(&row, now)? {
            authority::mark_uncertain(&mut transaction, &input.run_id).await?;
            state = RunState::Uncertain;
        }
        let desired = if input.succeeded {
            RunState::Succeeded
        } else {
            RunState::Failed
        };
        if state == RunState::Cancelled {
            // Finish is also the host's receipt that execution has stopped. Cancellation
            // remains authoritative; a late outcome cannot replace it.
            sqlx::query("UPDATE supertag_v2_runs SET cleanup_pending = 0, cleanup_observed = 1, cleanup_failure = NULL WHERE run_id = $1")
                .bind(&input.run_id)
                .execute(&mut *transaction)
                .await?;
            // A Run its Team's halt cancelled runs again after the Team resumes.
            crate::teams::requeue_halted_in(&mut transaction, now).await?;
        } else if state == RunState::Uncertain {
            // The host can confirm cleanup after its execution authority expired.
            // The recovery decision remains with the operator.
            sqlx::query("UPDATE supertag_v2_runs SET cleanup_observed = 1, cleanup_failure = NULL WHERE run_id = $1")
                .bind(&input.run_id)
                .execute(&mut *transaction)
                .await?;
        } else if matches!(state, RunState::Succeeded | RunState::Failed) {
            if state != desired
                || row.try_get::<Option<String>, _>("result")?.as_deref()
                    != Some(input.result.as_str())
                || row.try_get::<i64, _>("finish_project_signal")?
                    != i64::from(input.project_signal)
                || row.try_get::<Option<String>, _>("finish_checkpoint_sha256")?
                    != input.checkpoint_sha256
                || crate::workspaces::delivery_from_row(&row)? != input.workspace_delivery
                || crate::artifact_captures::submitted_from_row(&row)?
                    != crate::artifact_captures::normalize_submissions(&input.artifacts)?
            {
                return Err(StoreError::Conflict(
                    "Run already has a different outcome".into(),
                ));
            }
            crate::approvals::finish_replay_in(&mut transaction, &run_row(&row)?, input).await?;
        } else {
            if state != RunState::Running {
                return Err(StoreError::FailedPrecondition("Run is not running".into()));
            }
            if input.succeeded {
                crate::workspaces::finish_in(&mut transaction, &row, input).await?;
                let output_policy = output_policy_from_row(&row)?;
                if !input.artifacts.is_empty() || output_policy.is_some() {
                    Box::pin(crate::artifact_captures::submit_in(
                        &mut transaction,
                        input,
                        output_policy.as_ref(),
                    ))
                    .await?;
                }
            } else if !input.artifacts.is_empty() {
                return Err(invalid("only a successful Run can submit artifacts"));
            }
            let quiet =
                crate::attention::quiet_finish_in(&mut transaction, &run_row(&row)?, input).await?;
            sqlx::query("UPDATE supertag_v2_runs SET state = $1, result = $2, cleanup_pending = 0, cleanup_observed = 1, cleanup_failure = NULL, finish_project_signal = $3, finish_checkpoint_sha256 = $4, quiet = $5, failure_detail = $6, waiting_holder = NULL WHERE run_id = $7")
                .bind(desired as i64).bind(&input.result).bind(i64::from(input.project_signal)).bind(&input.checkpoint_sha256).bind(i64::from(quiet)).bind(&failure_detail).bind(&input.run_id)
                .execute(&mut *transaction).await?;
        }
        let run = run_in(&mut transaction, &input.run_id).await?;
        if !run.artifacts.is_empty() && run.encoded_len() > MAX_RUN_MESSAGE_BYTES {
            return Err(invalid("Run result exceeds its message size limit"));
        }
        if state == RunState::Running {
            crate::approvals::finish_in(&mut transaction, &run, input, now).await?;
            crate::work_sessions::questions::finish_in(&mut transaction, &run, input, now).await?;
            crate::schedules::finish_in(&mut transaction, &run, now).await?;
            crate::attention::finish_in(&mut transaction, &run, input, now).await?;
        }
        if state == RunState::Running && run.state() == RunState::Succeeded {
            sqlx::query("UPDATE supertag_v2_runs SET completed_at_ms=$1 WHERE run_id=$2")
                .bind(now)
                .bind(&run.run_id)
                .execute(&mut *transaction)
                .await?;
            crate::checkpoints::finish_in(&mut transaction, &run, input).await?;
            crate::inbox::finish_in(&mut transaction, &run, input.project_signal, now).await?;
            crate::memories::finish_in(&mut transaction, &run, now).await?;
        }
        crate::work_sessions::reports::settle_in(&mut transaction, &run, now).await?;
        if state == RunState::Running && run.state() == RunState::Succeeded {
            // Project settlement can admit a continuation under the owner's policy.
            Box::pin(crate::projects::project_finish_in(
                &mut transaction,
                &run,
                input.project_signal,
                now,
            ))
            .await?;
        }
        if state == RunState::Running && run.state() == RunState::Failed {
            crate::projects::project_failed_in(&mut transaction, &run, now).await?;
        }
        if run.state == RunState::Succeeded as i32 {
            enqueue_reply(&mut transaction, &run, order).await?;
            crate::workspace_landings::finish_in(&mut transaction, &run).await?;
        } else if matches!(run.state(), RunState::Failed | RunState::Cancelled) {
            crate::reply_progress::after_reply_in(&mut transaction, &run).await?;
        }
        if matches!(
            run.state(),
            RunState::Succeeded | RunState::Failed | RunState::Cancelled
        ) {
            crate::mailbox::run_ended_in(&mut transaction, &run.run_id, now).await?;
        }
        crate::projects::run_project_sweep_in(&mut transaction, &run.run_id, now).await?;
        if state == RunState::Running {
            supertag_protocol::crash_point("control-plane.finish", "before-commit");
        }
        // The Session's next Run is offered to this host first for a while, by every replica.
        authority::warm_in(&mut transaction, &run, host.id(), self.execution_now_ms()).await?;
        transaction.commit().await?;
        self.text_finished(&input.run_id);
        Ok(run)
    }

    pub async fn accept_event(&self, principal: &str, input: &AcceptEventRequest) -> Result<Run> {
        let account = connector_account(principal)?;
        if input.account_id != account {
            return Err(StoreError::PermissionDenied);
        }
        name("event ID", &input.event_id)?;
        name("Tag ID", &input.tag_id)?;
        name("Session ID", &input.session_id)?;
        if crate::mailbox::private_session(&input.session_id)
            || crate::memories::review_session(&input.session_id)
        {
            return Err(invalid("Mailbox and memory Sessions are reserved"));
        }
        if crate::conversations::private_session(&input.session_id) {
            return Err(StoreError::FailedPrecondition(
                "send messages through the conversation".into(),
            ));
        }
        text("prompt", &input.prompt, MAX_RUN_PROMPT_BYTES)?;
        let destination = input
            .destination
            .as_ref()
            .ok_or_else(|| invalid("reply destination is required"))?;
        name("conversation ID", &destination.conversation_id)?;
        if let Some(thread) = &destination.thread_id {
            name("thread ID", thread)?;
        }
        let requested_execution = execution::normalize_request(input.requested_execution.as_ref())?;
        let delivery = (
            &input.tag_id,
            &input.session_id,
            &input.prompt,
            &destination.conversation_id,
            &destination.thread_id,
        );
        let digest_input = match &requested_execution {
            Some(selection) => serde_json::to_vec(&(delivery, selection.encode_to_vec()))?,
            None => serde_json::to_vec(&delivery)?,
        };
        let digest = format!("{:x}", Sha256::digest(digest_input));
        let (mut transaction, order) = self.write().await?;
        let prior = sqlx::query("SELECT request_digest, run_id FROM supertag_v2_inbound_events WHERE account_id = $1 AND event_id = $2")
            .bind(account).bind(&input.event_id).fetch_optional(&mut *transaction).await?;
        if let Some(prior) = prior {
            if prior.try_get::<String, _>("request_digest")? != digest {
                return Err(StoreError::Conflict(
                    "event ID was used with different content, routing, or execution".into(),
                ));
            }
            let run = run_in(&mut transaction, &prior.try_get::<String, _>("run_id")?).await?;
            transaction.commit().await?;
            return Ok(run);
        }
        crate::surface_policy::reject_generic_in(&mut transaction, account).await?;
        crate::projects::project_admission_in(
            &mut transaction,
            &input.tag_id,
            &input.session_id,
            self.execution_now_ms(),
        )
        .await?;
        let run = Box::pin(insert_run_options(
            &mut transaction,
            order,
            &input.tag_id,
            &input.session_id,
            &input.prompt,
            RunAdmission {
                requested_execution: requested_execution.as_ref(),
                ..Default::default()
            },
        ))
        .await?;
        crate::projects::project_link_run_in(&mut transaction, &run).await?;
        sqlx::query("INSERT INTO supertag_v2_inbound_events (account_id, event_id, request_digest, run_id, conversation_id, thread_id) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(account).bind(&input.event_id).bind(digest).bind(&run.run_id).bind(&destination.conversation_id).bind(&destination.thread_id)
            .execute(&mut *transaction).await?;
        let requester = format!("connector:{account}");
        let (_, audience) =
            crate::session_inputs::requester_of_in(&mut transaction, &run.run_id).await?;
        crate::session_inputs::admit_in(
            &mut transaction,
            &run,
            crate::session_inputs::NewInput {
                kind: crate::session_inputs::InputKind::SurfaceEvent,
                source_key: crate::session_inputs::key(&["surface", account, &input.event_id]),
                requester: &requester,
                audience: &audience,
            },
            self.execution_now_ms(),
        )
        .await?;
        transaction.commit().await?;
        Ok(run)
    }

    pub async fn list_events(
        &self,
        run_id: &str,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<RunEvent>> {
        self.get_run(run_id).await?;
        self.read_events(run_id, after_sequence, limit).await
    }

    /// A Run's events after `after_sequence` that `principal` may see: one query authorizes the
    /// read, and a Run it may not see is not found.
    pub async fn list_visible_events(
        &self,
        principal: &str,
        run_id: &str,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<RunEvent>> {
        name("Run ID", run_id)?;
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner FROM supertag_v2_run_audience WHERE run_id=$1")
                .bind(run_id)
                .fetch_optional(&self.pool)
                .await?;
        if !owner.is_some_and(|owner| sees_owner(principal, &owner)) {
            return Err(StoreError::NotFound("Run was not found".into()));
        }
        self.read_events(run_id, after_sequence, limit).await
    }

    /// Keeps only the latest progress update of each ended Run; its other events stay.
    pub async fn sweep_run_progress(&self) -> Result<u64> {
        let (mut tx, _) = self.write().await?;
        let removed = sqlx::query(
            "DELETE FROM supertag_v2_run_events WHERE kind=$1
             AND run_id IN (SELECT run_id FROM supertag_v2_runs WHERE state IN ($2,$3,$4))
             AND sequence < (SELECT MAX(l.sequence) FROM supertag_v2_run_events l
                 WHERE l.run_id=supertag_v2_run_events.run_id AND l.kind=$1)",
        )
        .bind(supertag_protocol::v2::RunEventKind::Progress as i64)
        .bind(RunState::Succeeded as i64)
        .bind(RunState::Failed as i64)
        .bind(RunState::Cancelled as i64)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(removed)
    }

    async fn read_events(
        &self,
        run_id: &str,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<RunEvent>> {
        let after =
            i64::try_from(after_sequence).map_err(|_| invalid("event cursor is too large"))?;
        let limit = if limit == 0 { 32 } else { limit.min(32) } as i64;
        sqlx::query("SELECT sequence, text, kind, recorded_at_ms FROM supertag_v2_run_events WHERE run_id = $1 AND sequence > $2 ORDER BY sequence LIMIT $3")
            .bind(run_id).bind(after).bind(limit).fetch_all(&self.pool).await?.into_iter()
            .map(|row| Ok(RunEvent {
                sequence: row.try_get::<i64, _>("sequence")? as u64,
                text: row.try_get("text")?,
                kind: row.try_get::<i64, _>("kind")? as i32,
                recorded_at_ms: row.try_get("recorded_at_ms")?,
            }))
            .collect()
    }
}

pub(crate) async fn insert_run(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
) -> Result<Run> {
    insert_run_with_surface(transaction, order, tag_id, session_id, prompt, None).await
}

pub(crate) async fn insert_run_with_surface(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
    surface: Option<&crate::surface_policy::AdmissionSurface>,
) -> Result<Run> {
    Box::pin(insert_run_options(
        transaction,
        order,
        tag_id,
        session_id,
        prompt,
        RunAdmission {
            surface,
            ..Default::default()
        },
    ))
    .await
}

/// A surface message's Run.
pub(crate) async fn insert_surface_message_run(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
    surface: Option<&crate::surface_policy::AdmissionSurface>,
) -> Result<Run> {
    Box::pin(insert_run_options(
        transaction,
        order,
        tag_id,
        session_id,
        prompt,
        RunAdmission {
            surface,
            ..Default::default()
        },
    ))
    .await
}

pub(crate) async fn insert_run_with_requirements(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
    (execution_limits, output_policy): (
        Option<&ExecutionLimits>,
        Option<&supertag_protocol::v2::RunOutputPolicy>,
    ),
) -> Result<Run> {
    Box::pin(insert_run_options(
        transaction,
        order,
        tag_id,
        session_id,
        prompt,
        RunAdmission {
            execution_limits,
            output_policy,
            ..Default::default()
        },
    ))
    .await
}

pub(crate) async fn insert_owed_run(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
) -> Result<Run> {
    Box::pin(insert_run_options(
        transaction,
        order,
        tag_id,
        session_id,
        prompt,
        RunAdmission {
            owed: true,
            ..Default::default()
        },
    ))
    .await
}

/// Checks a Workspace binding as an operator writes it on a Tag or a Project: a Workspace ID
/// with at most one of a full base commit and a branch, and nothing admission sets.
pub(crate) fn validate_workspace_binding(spec: &WorkspaceSpec) -> Result<()> {
    resource_id("Workspace ID", &spec.workspace_id)?;
    if (!spec.base_commit.is_empty() && !valid_git_commit(&spec.base_commit))
        || (!spec.base_ref.is_empty() && !supertag_protocol::valid_git_branch(&spec.base_ref))
        || spec.remote.is_some()
        || !spec.merge_commit.is_empty()
        || !spec.author_name.is_empty()
        || !spec.author_email.is_empty()
        || !spec.co_author.is_empty()
    {
        return Err(invalid(
            "a Workspace binding needs a full Git base commit or branch name",
        ));
    }
    if !spec.base_commit.is_empty() && !spec.base_ref.is_empty() {
        return Err(invalid(
            "a Workspace pins a base commit or follows a branch, not both",
        ));
    }
    Ok(())
}

#[derive(Default)]
struct RunAdmission<'a> {
    event_source: Option<&'a str>,
    duty: Option<(&'a str, &'a str)>,
    surface: Option<&'a crate::surface_policy::AdmissionSurface>,
    execution_limits: Option<&'a ExecutionLimits>,
    output_policy: Option<&'a supertag_protocol::v2::RunOutputPolicy>,
    requested_execution: Option<&'a ExecutionSelection>,
    owed: bool,
}

pub(crate) async fn insert_duty_run(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
    role: &str,
    id: &str,
) -> Result<Run> {
    Box::pin(insert_run_options(
        transaction,
        order,
        tag_id,
        session_id,
        prompt,
        RunAdmission {
            duty: Some((role, id)),
            ..Default::default()
        },
    ))
    .await
}

pub(crate) async fn insert_event_run(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    tag: &str,
    session: &str,
    prompt: &str,
    source: &str,
) -> Result<Run> {
    Box::pin(insert_run_options(
        tx,
        order,
        tag,
        session,
        prompt,
        RunAdmission {
            event_source: Some(source),
            ..Default::default()
        },
    ))
    .await
}
async fn insert_run_options(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
    options: RunAdmission<'_>,
) -> Result<Run> {
    let surface = options.surface;
    if session_id.starts_with("trigger/duty/") && options.duty.is_none() {
        return Err(invalid(
            "a duty Session only accepts work for its original duty",
        ));
    }
    if crate::work_sessions::reserved_session(session_id) {
        return Err(invalid(
            "Work Session IDs are reserved for internal admission",
        ));
    }
    let project = sqlx::query("SELECT o.project_id,o.revision,o.runtime_actions,o.workspace FROM supertag_v2_project_sessions s JOIN supertag_v2_projects o ON o.project_id=s.project_id WHERE s.tag_id=$1 AND s.session_id=$2")
        .bind(tag_id)
        .bind(session_id)
        .fetch_optional(&mut **transaction)
        .await?;
    let project_surface = surface.filter(|_| project.is_some()).map(|surface| {
        crate::surface_policy::AdmissionSurface {
            origin: surface.origin.clone(),
            permission_set_ids: Vec::new(),
            context_set_ids: Vec::new(),
        }
    });
    // A Project that names a Workspace works there; any other Run works in its Tag's.
    let project_workspace = project
        .as_ref()
        .map(|row| row.try_get::<Option<Vec<u8>>, _>("workspace"))
        .transpose()?
        .flatten()
        .as_deref()
        .map(crate::policy::decode)
        .transpose()?;
    let mut accepted = tag_policy_in(
        transaction,
        tag_id,
        project_surface.as_ref().or(surface),
        project_workspace,
    )
    .await?;
    if surface.is_none() {
        let project_id = project
            .as_ref()
            .map(|r| r.try_get::<String, _>("project_id"))
            .transpose()?;
        if options.event_source.is_some() || project_id.is_some() {
            Box::pin(crate::tag_context::bind(
                transaction,
                tag_id,
                options.event_source,
                project_id.as_deref(),
                &mut accepted.policy,
            ))
            .await?;
        }
    }
    if let Some((role, id)) = options.duty {
        crate::policy::apply_duty_runtime(&mut accepted.policy, role, id)?;
    }
    if let Some(project) = project {
        let project_id: String = project.try_get("project_id")?;
        crate::policy::apply_project_runtime(
            &mut accepted.policy,
            &project_id,
            project.try_get::<i64, _>("revision")? as u64,
            serde_json::from_str(&project.try_get::<String, _>("runtime_actions")?)?,
        )?;
    }
    crate::remote_workspaces::pins::bind_in(
        transaction,
        tag_id,
        session_id,
        &mut accepted.workspace,
    )
    .await?;
    if options.output_policy.is_some()
        && (accepted.workspace.is_none()
            || !accepted
                .policy
                .allowed_actions
                .iter()
                .any(|action| action == "files:read"))
    {
        return Err(StoreError::FailedPrecondition(
            "declared Run outputs require a Workspace and accepted file read access".into(),
        ));
    }
    // A Run of a Tag that follows a branch keeps the commit its Session already resolved.
    crate::workspaces::bind_session_ref_in(
        transaction,
        (tag_id, session_id),
        &mut accepted.workspace,
    )
    .await?;
    if let Some(previous) = sqlx::query("SELECT workspace_id,workspace_base_commit,workspace_base_ref,workspace_remote,workspace_merge_commit,workspace_mounts,workspace_mcp_servers,workspace_references,harness_kind,policy_snapshot FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 ORDER BY accepted_order LIMIT 1")
        .bind(tag_id).bind(session_id).fetch_optional(&mut **transaction).await? {
        // A Session keeps one harness. A Tag keeps its harness, so only a Role naming the
        // harness of a Tag that names none can change it. A Session begun without a harness
        // keeps the first one its Tag names later.
        let mut prior_harness = previous.try_get::<i64, _>("harness_kind")?;
        if prior_harness == HarnessKind::Unspecified as i64 {
            prior_harness = sqlx::query_scalar("SELECT harness_kind FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 AND harness_kind<>0 ORDER BY accepted_order LIMIT 1")
                .bind(tag_id).bind(session_id).fetch_optional(&mut **transaction).await?
                .unwrap_or(accepted.policy.harness_kind as i64);
        }
        let prior_harness = HarnessKind::try_from(prior_harness as i32).unwrap_or_default();
        if prior_harness as i32 != accepted.policy.harness_kind {
            return Err(StoreError::FailedPrecondition(format!(
                "this Session runs on {}, and a Session keeps its harness; restore the Tag's Role or start another Session",
                supertag_protocol::harness_name(prior_harness).unwrap_or("no named harness")
            )));
        }
        if !crate::workspaces::same_session_workspace(
            crate::workspaces::workspace_from_row(&previous)?.as_ref(),
            accepted.workspace.as_ref(),
        ) {
            return Err(StoreError::FailedPrecondition("workspace changed; start a new Session".into()));
        }
    }
    // A requested limit the Tag's harness cannot enforce would leave the Run queued forever.
    if let Some(reason) = options.execution_limits.and_then(|limits| {
        crate::placement::unsupported_execution_limits(
            HarnessKind::try_from(accepted.policy.harness_kind).unwrap_or_default(),
            limits,
        )
    }) {
        return Err(StoreError::FailedPrecondition(format!(
            "{reason}. Submit it without that limit, or to a Tag whose harness enforces it"
        )));
    }
    let limits = crate::budget_pool::root_in(
        transaction,
        tag_id,
        session_id,
        options.execution_limits,
        options.owed,
    )
    .await?;
    let mut run = insert_accepted_run(
        transaction,
        order,
        tag_id,
        session_id,
        prompt,
        accepted,
        options.requested_execution,
    )
    .await?;
    crate::budget_pool::set_in(transaction, &mut run, limits).await?;
    if let Some(policy) = options.output_policy {
        sqlx::query("UPDATE supertag_v2_runs SET output_policy=$1 WHERE run_id=$2")
            .bind(policy.encode_to_vec())
            .bind(&run.run_id)
            .execute(&mut **transaction)
            .await?;
        run.output_policy = Some(policy.clone());
        if run.encoded_len() > MAX_RUN_MESSAGE_BYTES {
            return Err(invalid("accepted Run exceeds the transport limit"));
        }
    }
    Ok(run)
}

struct AcceptedTag {
    revision: i64,
    workspace: Option<WorkspaceSpec>,
    policy: crate::policy::AdmissionPolicy,
}

/// The policy and Workspace a Tag's new Run is accepted with. `project_workspace` is the
/// Workspace of the Project the Run belongs to, which replaces the Tag's when it names one;
/// permissions come from the Tag either way.
async fn tag_policy_in(
    transaction: &mut Transaction<'_, Any>,
    tag_id: &str,
    surface: Option<&crate::surface_policy::AdmissionSurface>,
    project_workspace: Option<WorkspaceSpec>,
) -> Result<AcceptedTag> {
    let tag = sqlx::query("SELECT * FROM supertag_v2_tags WHERE tag_id = $1")
        .bind(tag_id)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or_else(|| StoreError::NotFound("Tag was not found".into()))?;
    crate::tags::ensure_active(&tag, tag_id)?;
    let mut workspace = match project_workspace {
        Some(workspace) => Some(workspace),
        None => crate::workspaces::workspace_from_row(&tag)?,
    };
    let instructions: String = tag.try_get("instructions")?;
    let allowed_actions: Vec<String> =
        serde_json::from_str(&tag.try_get::<String, _>("allowed_actions")?)?;
    let approval_rules = approval_rules_from_row(&tag)?;
    let execution = tag_execution_from_row(&tag)?;
    let base_harness: i64 = tag.try_get("harness_kind")?;
    let policy = crate::policy::admission_in(
        transaction,
        tag_id,
        crate::policy::AdmissionBase {
            instructions: &instructions,
            allowed_actions: &allowed_actions,
            harness_kind: base_harness as i32,
            execution: execution.as_ref(),
            approval_rules: &approval_rules,
        },
        surface,
    )
    .await?;
    crate::remote_workspaces::admission_in(transaction, &mut workspace).await?;
    crate::workspace_mounts::admission_in(
        transaction,
        &mut workspace,
        &policy.allowed_actions,
        policy.harness_kind,
    )
    .await?;
    let accepted = AcceptedTag {
        revision: tag.try_get("revision")?,
        workspace,
        policy,
    };
    Ok(accepted)
}

pub(crate) fn tag_execution_from_row(row: &AnyRow) -> Result<Option<PolicyExecutionSettings>> {
    row.try_get::<Option<Vec<u8>>, _>("execution")?
        .as_deref()
        .map(crate::policy::decode)
        .transpose()
}

/// The runtime actions a verified surface origin would grant this Tag's turn.
pub(crate) async fn surface_runtime_actions_in(
    transaction: &mut Transaction<'_, Any>,
    tag_id: &str,
    surface: Option<&crate::surface_policy::AdmissionSurface>,
) -> Result<Vec<String>> {
    let tag = tag_policy_in(transaction, tag_id, surface, None).await?;
    Ok(tag
        .policy
        .snapshot
        .runtime_authority
        .unwrap_or_default()
        .actions)
}

/// A standing delegation grant cannot bypass a new approval rule.
pub(crate) async fn delegation_sender_in(tx: &mut Transaction<'_, Any>, tag: &str) -> Result<bool> {
    let policy = tag_policy_in(tx, tag, None, None).await?.policy;
    Ok(policy
        .allowed_actions
        .iter()
        .any(|a| a == MAILBOX_SEND_ACTION)
        && !policy
            .approval_rules
            .iter()
            .any(|r| r.action == MAILBOX_SEND_ACTION))
}

pub(crate) async fn owner_runtime_actions_in(
    transaction: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<Vec<String>> {
    let tag = tag_policy_in(transaction, tag_id, None, None).await?;
    Ok(tag
        .policy
        .snapshot
        .runtime_authority
        .unwrap_or_default()
        .actions)
}

/// Resolve current authority for an approval-driven child continuation without
/// inserting a Run. The original surface must still exist and accept this Tag.
pub(crate) async fn current_work_policy_in(
    tx: &mut Transaction<'_, Any>,
    source: &Run,
    starter: &Run,
    project: Option<&str>,
) -> Result<Run> {
    use supertag_protocol::v2::{SurfaceAccount, SurfaceLocation, SurfacePolicyOrigin};
    let mut surface = None;
    if let Some(origin) = source
        .policy_snapshot
        .as_ref()
        .and_then(|s| s.origin.as_ref())
    {
        let row=sqlx::query("SELECT l.payload AS location,a.payload AS account FROM supertag_v2_surface_locations l JOIN supertag_v2_surface_accounts a ON a.account_id=l.account_id WHERE l.location_id=$1")
            .bind(&origin.location_id).fetch_optional(&mut **tx).await?.ok_or(StoreError::PermissionDenied)?;
        let location: SurfaceLocation =
            crate::policy::decode(&row.try_get::<Vec<u8>, _>("location")?)?;
        let account: SurfaceAccount =
            crate::policy::decode(&row.try_get::<Vec<u8>, _>("account")?)?;
        if !account.enabled
            || !location.enabled
            || location.tag_id != source.tag_id
            || location.account_id != origin.account_id
            || location.scope != origin.scope
        {
            return Err(StoreError::PermissionDenied);
        }
        surface = Some(crate::surface_policy::AdmissionSurface {
            origin: SurfacePolicyOrigin {
                location_id: location.location_id,
                location_revision: location.revision,
                account_id: location.account_id,
                connector_account_id: location.connector_account_id,
                scope: location.scope,
                origin_actions: origin.origin_actions.clone(),
            },
            permission_set_ids: if project.is_some() {
                vec![]
            } else {
                location.permission_set_ids
            },
            context_set_ids: if project.is_some() {
                vec![]
            } else {
                location.context_set_ids
            },
        });
    }
    // A Work Session delegated to another Tag before Work Sessions always ran on their parent's
    // Tag finishes what it was doing, but an approval does not resume it.
    if source.tag_id != starter.tag_id {
        return Err(StoreError::PermissionDenied);
    }
    // A Work Session beneath a Project that names a Workspace works there, as its parent does.
    let project_workspace = match project {
        Some(_) => {
            crate::projects::session_workspace_in(tx, &starter.tag_id, &starter.session_id).await?
        }
        None => None,
    };
    let mut accepted =
        tag_policy_in(tx, &source.tag_id, surface.as_ref(), project_workspace).await?;
    crate::artifact_context::inherit(source, &mut accepted.policy)?;
    if let Some((role, id)) = crate::duty_limits::by_run_in(tx, &source.run_id).await? {
        crate::policy::apply_duty_runtime(&mut accepted.policy, &role, &id)?;
    }
    if let Some(id) = project {
        let row = sqlx::query(
            "SELECT revision,runtime_actions FROM supertag_v2_projects WHERE project_id=$1",
        )
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
        let actions = serde_json::from_str(&row.try_get::<String, _>("runtime_actions")?)?;
        crate::policy::apply_project_runtime(
            &mut accepted.policy,
            id,
            row.try_get::<i64, _>("revision")? as u64,
            actions,
        )?;
    }
    crate::remote_workspaces::pins::inherit(&mut accepted.workspace, &source.workspace);
    crate::workspaces::inherit_resolved_ref(&mut accepted.workspace, source.workspace.as_ref());
    let mut result = source.clone();
    result.instructions = accepted.policy.instructions;
    result.allowed_actions = accepted.policy.allowed_actions;
    result.approval_rules = accepted.policy.approval_rules;
    // A Work Session keeps the harness it started on, which may differ from its Tag's.
    result.policy_snapshot = Some(accepted.policy.snapshot);
    result.workspace = accepted.workspace;
    result.tag_revision = accepted.revision as u64;
    Ok(result)
}

async fn insert_accepted_run(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    tag_id: &str,
    session_id: &str,
    prompt: &str,
    accepted: AcceptedTag,
    requested_execution: Option<&ExecutionSelection>,
) -> Result<Run> {
    text("Run prompt", prompt, MAX_RUN_PROMPT_BYTES)?;
    let AcceptedTag {
        revision,
        workspace,
        policy,
    } = accepted;
    let selection = execution::select(&policy.snapshot, requested_execution)?;
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO supertag_v2_runs (run_id, tag_id, session_id, prompt, instructions, allowed_actions, tag_revision, state, accepted_order, workspace_id, workspace_base_commit,harness_kind,approval_rules,policy_snapshot,policy_effective_digest,execution_selection,workspace_remote,workspace_mounts,workspace_mcp_servers,accepted_at_ms,workspace_base_ref,workspace_references,target_host) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,COALESCE((SELECT bound.target_host FROM supertag_v2_session_targets bound WHERE bound.tag_id=$2 AND bound.session_id=$3),''))")
        .bind(&id).bind(tag_id).bind(session_id).bind(prompt)
        .bind(policy.instructions).bind(serde_json::to_string(&policy.allowed_actions)?)
        .bind(revision).bind(RunState::Queued as i64).bind(order)
        .bind(workspace.as_ref().map(|spec| &spec.workspace_id))
        .bind(workspace.as_ref().map(|spec| &spec.base_commit))
        .bind(i64::from(policy.harness_kind))
        .bind(stored_approval_rules(&policy.approval_rules)?)
        .bind(policy.snapshot.encode_to_vec())
        .bind(policy.effective_digest)
        .bind(selection.encode_to_vec())
        .bind(workspace.as_ref().and_then(|spec| spec.remote.as_ref()).map(Message::encode_to_vec).unwrap_or_default())
        .bind(crate::workspace_mounts::encode(workspace.as_ref()))
        .bind(crate::workspaces::encode_mcp_servers(workspace.as_ref()))
        .bind(authority::system_now_ms())
        .bind(crate::workspaces::encode_base_ref(workspace.as_ref()))
        .bind(crate::workspace_references::encode(workspace.as_ref()))
        .execute(&mut **transaction).await?;
    bounded_run_in(transaction, &id).await
}

pub(crate) async fn insert_run_from_snapshot(
    transaction: &mut Transaction<'_, Any>,
    order: i64,
    source: &Run,
    session_id: &str,
    prompt: &str,
) -> Result<Run> {
    crate::tags::require_active(transaction, &source.tag_id).await?;
    text("Run prompt", prompt, MAX_RUN_PROMPT_BYTES)?;
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO supertag_v2_runs
           (run_id,tag_id,session_id,prompt,instructions,allowed_actions,tag_revision,state,accepted_order,
            workspace_id,workspace_base_commit,harness_kind,approval_rules,policy_snapshot,policy_effective_digest,execution_limits,execution_selection,workspace_remote,workspace_mounts,workspace_mcp_servers,accepted_at_ms,workspace_base_ref,workspace_references,target_host)
         SELECT $1, tag_id, $2, $3, instructions, allowed_actions, tag_revision, $4, $5,
                workspace_id, workspace_base_commit, harness_kind, approval_rules, policy_snapshot, policy_effective_digest,execution_limits,execution_selection,workspace_remote,workspace_mounts,workspace_mcp_servers,$7,workspace_base_ref,workspace_references,
                COALESCE((SELECT bound.target_host FROM supertag_v2_session_targets bound WHERE bound.tag_id=supertag_v2_runs.tag_id AND bound.session_id=$2),'')
         FROM supertag_v2_runs WHERE run_id=$6",
    )
    .bind(&id).bind(session_id).bind(prompt).bind(RunState::Queued as i64).bind(order)
    .bind(&source.run_id).bind(authority::system_now_ms()).execute(&mut **transaction).await?;
    crate::duty_limits::inherit_in(transaction, &source.run_id, &id).await?;
    sqlx::query("INSERT INTO supertag_v2_artifact_context_grants(run_id,artifact_id) SELECT $1,artifact_id FROM supertag_v2_artifact_context_grants WHERE run_id=$2").bind(&id).bind(&source.run_id).execute(&mut **transaction).await?;
    bounded_run_in(transaction, &id).await
}

/// Runs a just-accepted Work Session Run on another harness. The Tag's model range was chosen
/// for its own harness, so the Run keeps its effort but no model: the host's default runs.
pub(crate) async fn retarget_harness_in(
    transaction: &mut Transaction<'_, Any>,
    run: &mut Run,
    harness: HarnessKind,
) -> Result<()> {
    if run.harness_kind() == harness {
        return Ok(());
    }
    let mut snapshot = run.policy_snapshot.clone().unwrap_or_default();
    if let Some(execution) = snapshot.execution.as_mut() {
        execution.harness = supertag_protocol::harness_name(harness).map(str::to_owned);
        execution.models.clear();
    }
    let digest = crate::policy::effective_digest(&snapshot)?;
    let selection = ExecutionSelection {
        model: None,
        effort: run
            .execution_selection
            .as_ref()
            .and_then(|selection| selection.effort.clone()),
    };
    sqlx::query("UPDATE supertag_v2_runs SET harness_kind=$1,policy_snapshot=$2,policy_effective_digest=$3,execution_selection=$4 WHERE run_id=$5")
        .bind(harness as i64)
        .bind(snapshot.encode_to_vec())
        .bind(digest)
        .bind(selection.encode_to_vec())
        .bind(&run.run_id)
        .execute(&mut **transaction)
        .await?;
    *run = bounded_run_in(transaction, &run.run_id).await?;
    Ok(())
}

pub(crate) async fn next_order(transaction: &mut Transaction<'_, Any>) -> Result<i64> {
    let order = increment_order(transaction).await?;
    // An audited operator call records its entries in each transaction that can change state, so
    // an entry commits exactly when the change it describes does.
    crate::audit::record_call_in(transaction).await?;
    Ok(order)
}

/// Takes the next write order without recording anything else.
pub(crate) async fn increment_order(transaction: &mut Transaction<'_, Any>) -> Result<i64> {
    Ok(sqlx::query_scalar("UPDATE supertag_v2_write_order SET revision = revision + 1 WHERE singleton = 1 RETURNING revision")
        .fetch_one(&mut **transaction).await?)
}

pub(crate) async fn bounded_run_in(
    transaction: &mut Transaction<'_, Any>,
    id: &str,
) -> Result<Run> {
    let run = run_in(transaction, id).await?;
    if run.encoded_len() > MAX_RUN_MESSAGE_BYTES {
        return Err(invalid(
            "accepted Run policy and prompt exceed the transport limit",
        ));
    }
    Ok(run)
}

/// The surface thread a Run's reply goes to, if any.
pub(crate) async fn reply_route_in(
    transaction: &mut Transaction<'_, Any>,
    run: &Run,
) -> Result<Option<AnyRow>> {
    let route = sqlx::query("SELECT account_id, conversation_id, thread_id FROM supertag_v2_inbound_events WHERE run_id = $1")
        .bind(&run.run_id).fetch_optional(&mut **transaction).await?;
    if route.is_some() {
        return Ok(route);
    }
    // A Project started from a surface thread answers there from its own Session.
    Ok(sqlx::query("SELECT home.account_id, home.conversation_id, home.thread_id FROM supertag_v2_surface_projects home JOIN supertag_v2_projects o ON o.project_id=home.project_id WHERE o.owner_tag_id=$1 AND o.session_id=$2")
        .bind(&run.tag_id).bind(&run.session_id).fetch_optional(&mut **transaction).await?)
}

pub(crate) async fn enqueue_reply(
    transaction: &mut Transaction<'_, Any>,
    run: &Run,
    order: i64,
) -> Result<()> {
    if crate::attention::attention(run) == crate::attention::Attention::Quiet
        || crate::attention::held_in(transaction, &run.run_id).await?
    {
        return Ok(());
    }
    let result = run
        .result
        .as_deref()
        .ok_or_else(|| StoreError::FailedPrecondition("succeeded Run has no result".into()))?;
    enqueue_reply_text(transaction, run, order, result).await
}

/// Queues `result` as the Run's reply in its surface thread, if it has one.
pub(crate) async fn enqueue_reply_text(
    transaction: &mut Transaction<'_, Any>,
    run: &Run,
    order: i64,
    result: &str,
) -> Result<()> {
    let Some(route) = reply_route_in(transaction, run).await? else {
        return Ok(());
    };
    sqlx::query("INSERT INTO supertag_v2_replies (reply_id, run_id, account_id, conversation_id, thread_id, text, state, ready_order) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(run_id) DO NOTHING")
        .bind(Uuid::new_v4().to_string()).bind(&run.run_id).bind(route.try_get::<String, _>("account_id")?)
        .bind(route.try_get::<String, _>("conversation_id")?).bind(route.try_get::<Option<String>, _>("thread_id")?)
        .bind(result).bind(ReplyState::Pending as i64).bind(order).execute(&mut **transaction).await?;
    Ok(())
}

pub(crate) fn connector_account(principal: &str) -> Result<&str> {
    name("principal", principal)?;
    let account = principal
        .strip_prefix("connector:")
        .ok_or(StoreError::PermissionDenied)?;
    name("connector account", account)?;
    Ok(account)
}

pub(crate) async fn reply_in(
    transaction: &mut Transaction<'_, Any>,
    account: &str,
    reply_id: &str,
) -> Result<AnyRow> {
    sqlx::query("SELECT * FROM supertag_v2_replies WHERE reply_id = $1 AND account_id = $2")
        .bind(reply_id)
        .bind(account)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or_else(|| StoreError::NotFound("reply was not found".into()))
}

pub(crate) fn reply_row(row: &AnyRow) -> Result<Reply> {
    Ok(Reply {
        reply_id: row.try_get("reply_id")?,
        // A notice reply answers no Run.
        run_id: row
            .try_get::<Option<String>, _>("run_id")?
            .unwrap_or_default(),
        account_id: row.try_get("account_id")?,
        destination: Some(ReplyDestination {
            conversation_id: row.try_get("conversation_id")?,
            thread_id: row.try_get("thread_id")?,
        }),
        text: row.try_get("text")?,
        state: row.try_get::<i64, _>("state")? as i32,
        provider_receipt: row.try_get("provider_receipt")?,
        ..Default::default()
    })
}

/// How many IDs one `IN (...)` list binds. Both databases accept far more parameters.
pub(crate) const ID_BATCH: usize = 256;

/// `$first, $first+1, ...`: `count` numbered parameters for an `IN (...)` list.
pub(crate) fn placeholders(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|index| format!("${index}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// A Run and when it was accepted and completed, as the Control Plane recorded them.
pub(crate) struct RunRow {
    pub(crate) run: Run,
    pub(crate) accepted_at_ms: Option<i64>,
    pub(crate) completed_at_ms: Option<i64>,
}

/// The Runs with these IDs, by ID, in one query per [`ID_BATCH`]. A missing Run is absent.
pub(crate) async fn runs_in(
    transaction: &mut Transaction<'_, Any>,
    ids: &[&str],
) -> Result<std::collections::HashMap<String, RunRow>> {
    let mut runs = std::collections::HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(ID_BATCH) {
        let sql = format!(
            "SELECT * FROM supertag_v2_runs WHERE run_id IN ({})",
            placeholders(1, chunk.len())
        );
        let mut query = sqlx::query(&sql);
        for id in chunk {
            query = query.bind(*id);
        }
        for row in query.fetch_all(&mut **transaction).await? {
            let run = run_row(&row)?;
            runs.insert(
                run.run_id.clone(),
                RunRow {
                    accepted_at_ms: row.try_get("accepted_at_ms")?,
                    completed_at_ms: row.try_get("completed_at_ms")?,
                    run,
                },
            );
        }
    }
    Ok(runs)
}

pub(crate) async fn run_in(transaction: &mut Transaction<'_, Any>, id: &str) -> Result<Run> {
    let row = sqlx::query("SELECT * FROM supertag_v2_runs WHERE run_id = $1")
        .bind(id)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or_else(|| StoreError::NotFound("Run was not found".into()))?;
    run_row(&row)
}

pub(crate) async fn owned(
    transaction: &mut Transaction<'_, Any>,
    host: &HostAuthority,
    run_id: &str,
    attempt_id: &str,
    lease_token: &str,
) -> Result<AnyRow> {
    name("Run ID", run_id)?;
    name("Attempt ID", attempt_id)?;
    name("lease token", lease_token)?;
    hosts::current_scope_in(transaction, host).await?;
    let row = sqlx::query("SELECT * FROM supertag_v2_runs WHERE run_id = $1")
        .bind(run_id)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or_else(|| StoreError::NotFound("Run was not found".into()))?;
    if row
        .try_get::<Option<String>, _>("host_principal")?
        .as_deref()
        != Some(host.principal.as_str())
        || row.try_get::<Option<i64>, _>("host_generation")? != Some(host.generation)
        || row.try_get::<Option<String>, _>("attempt_id")?.as_deref() != Some(attempt_id)
        || row.try_get::<Option<String>, _>("lease_token")?.as_deref() != Some(lease_token)
    {
        return Err(StoreError::PermissionDenied);
    }
    Ok(row)
}

pub(crate) fn read_host_profile(
    bytes: Option<Vec<u8>>,
) -> Result<Option<supertag_protocol::v2::HarnessExecutionProfile>> {
    execution::read_profile(bytes)
}

pub(crate) fn run_row(row: &AnyRow) -> Result<Run> {
    let policy_snapshot = crate::policy::snapshot_from_row(row)?;
    let stored_selection = row.try_get::<Option<Vec<u8>>, _>("execution_selection")?;
    let execution_selection = Some(
        stored_selection
            .as_deref()
            .map(crate::policy::decode)
            .transpose()?
            .unwrap_or_else(|| execution::accepted(policy_snapshot.as_ref())),
    );
    let attempt_id: Option<String> = row.try_get("attempt_id")?;
    let attempt_execution = if attempt_id.is_some() {
        execution::read_attempt(row.try_get("attempt_execution")?)?
    } else {
        None
    };
    Ok(Run {
        provenance: None,
        execution_limits: crate::budget_pool::from_row(row)?,
        run_id: row.try_get("run_id")?,
        tag_id: row.try_get("tag_id")?,
        session_id: row.try_get("session_id")?,
        prompt: row.try_get("prompt")?,
        instructions: row.try_get("instructions")?,
        allowed_actions: serde_json::from_str(&row.try_get::<String, _>("allowed_actions")?)?,
        tag_revision: row.try_get::<i64, _>("tag_revision")? as u64,
        state: row.try_get::<i64, _>("state")? as i32,
        result: row.try_get("result")?,
        attempt_id,
        workspace: crate::workspaces::workspace_from_row(row)?,
        workspace_delivery: crate::workspaces::delivery_from_row(row)?,
        harness_kind: row.try_get::<i64, _>("harness_kind")? as i32,
        approval_rules: approval_rules_from_row(row)?,
        policy_snapshot,
        execution_selection,
        attempt_execution,
        artifacts: crate::artifact_captures::submitted_from_row(row)?,
        output_policy: output_policy_from_row(row)?,
        input_artifacts: crate::run_artifact_inputs::from_row(row)?,
        waiting_for_holder: row.try_get("waiting_holder")?,
        revoked_actions: vec![],
        applied_execution_limits: row
            .try_get::<Option<Vec<u8>>, _>("applied_execution_limits")?
            .as_deref()
            .map(crate::policy::decode)
            .transpose()?,
        workspace_mount_writes: vec![],
        execution_report: None,
        quiet: row.try_get::<i64, _>("quiet")? != 0,
        network_logs: vec![],
        traces: vec![],
        accepted_at_ms: row.try_get("accepted_at_ms")?,
        // Reads that report when the Run ran add these (`run_times`).
        claimed_at_ms: None,
        started_at_ms: None,
        finished_at_ms: None,
        attempts: vec![],
        project_context: None,
        target_host: row.try_get("target_host")?,
    })
}

fn output_policy_from_row(row: &AnyRow) -> Result<Option<supertag_protocol::v2::RunOutputPolicy>> {
    row.try_get::<Option<Vec<u8>>, _>("output_policy")?
        .as_deref()
        .map(crate::policy::decode)
        .transpose()
}

pub(crate) fn output_policy_digest(
    digest: String,
    policy: Option<&supertag_protocol::v2::RunOutputPolicy>,
) -> Result<String> {
    let Some(policy) = policy else {
        return Ok(digest);
    };
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            digest,
            "run-output-policy",
            policy.encode_to_vec(),
        ))?)
    ))
}

pub(crate) const WORKSTREAM_POST_ACTION: &str = "workstream:post";
pub(crate) const MAILBOX_SEND_ACTION: &str = "mailbox:send";

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredApprovalRule {
    action: String,
    operator_ids: Vec<String>,
}

fn stored_approval_rules(rules: &[ApprovalRule]) -> Result<String> {
    Ok(serde_json::to_string(
        &rules
            .iter()
            .map(|rule| StoredApprovalRule {
                action: rule.action.clone(),
                operator_ids: rule.operator_ids.clone(),
            })
            .collect::<Vec<_>>(),
    )?)
}

pub(crate) fn approval_rules_from_row(row: &AnyRow) -> Result<Vec<ApprovalRule>> {
    let stored: Vec<StoredApprovalRule> =
        serde_json::from_str(&row.try_get::<String, _>("approval_rules")?)?;
    Ok(stored
        .into_iter()
        .map(|rule| ApprovalRule {
            action: rule.action,
            operator_ids: rule.operator_ids,
        })
        .collect())
}

fn normalize_approval_rules(
    rules: Vec<ApprovalRule>,
    allowed: &[String],
) -> Result<Vec<ApprovalRule>> {
    let mut normalized = BTreeMap::new();
    for rule in rules {
        if !matches!(
            rule.action.as_str(),
            WORKSTREAM_POST_ACTION | MAILBOX_SEND_ACTION
        ) || !allowed.contains(&rule.action)
        {
            return Err(invalid(
                "approval rules require an allowed workstream:post or mailbox:send action",
            ));
        }
        let mut operators = rule.operator_ids;
        if operators.len() > 64 {
            return Err(invalid("too many approval operators"));
        }
        for operator in &operators {
            name("approval operator ID", operator)?;
            if operator.len() > 247
                || operator.starts_with("operator:")
                || operator.trim() != operator
            {
                return Err(invalid("use the operator ID without the operator: prefix"));
            }
        }
        operators.sort();
        operators.dedup();
        if normalized.insert(rule.action, operators).is_some() {
            return Err(invalid("duplicate approval rule"));
        }
    }
    Ok(normalized
        .into_iter()
        .map(|(action, operator_ids)| ApprovalRule {
            action,
            operator_ids,
        })
        .collect())
}

pub(crate) fn invalid(message: &str) -> StoreError {
    StoreError::InvalidArgument(message.into())
}

pub(crate) fn name(kind: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(invalid(&format!(
            "{kind} must contain 1–256 bytes without control characters"
        )));
    }
    Ok(())
}

/// A user-named resource's ID, such as a Tag or Role ID, created or referenced in a write: a
/// DNS-1123 label (see `supertag_protocol::valid_resource_id`).
pub(crate) fn resource_id(kind: &str, value: &str) -> Result<()> {
    if supertag_protocol::valid_resource_id(value) {
        Ok(())
    } else {
        Err(StoreError::InvalidArgument(
            supertag_protocol::resource_id_error(kind),
        ))
    }
}

pub(crate) fn text(kind: &str, value: &str, maximum: usize) -> Result<()> {
    if value.len() > maximum {
        return Err(invalid(&format!("{kind} exceeds its size limit")));
    }
    Ok(())
}

/// Refuses a User's Run outside their own Sessions. A User's Sessions are named
/// `user/NAME/...`, so no Session a Tag, Schedule, Trigger, or collaboration surface names is
/// ever theirs. Within that namespace, a User starts a new Session or continues one whose first
/// Run they submitted; an operator's Session there stays the operator's.
async fn own_session_in(
    tx: &mut Transaction<'_, Any>,
    user: &str,
    tag: &str,
    session: &str,
) -> Result<()> {
    let name = user.strip_prefix("user:").unwrap_or(user);
    let refused = || {
        StoreError::FailedPrecondition(format!(
            "Session {session} is not yours: a User's device starts Runs only in a new Session named user/{name}/ID or one its User started there"
        ))
    };
    if session
        .strip_prefix("user/")
        .and_then(|rest| rest.strip_prefix(name))
        .and_then(|rest| rest.strip_prefix('/'))
        .is_none_or(str::is_empty)
    {
        return Err(refused());
    }
    match crate::tag_sessions::audience_in(tx, tag, session).await? {
        crate::tag_sessions::Audience::Private(Some(owner)) if owner == user => Ok(()),
        crate::tag_sessions::Audience::Private(None) => {
            let used: Option<String> = sqlx::query_scalar(
                "SELECT run_id FROM supertag_v2_runs WHERE tag_id=$1 AND session_id=$2 LIMIT 1",
            )
            .bind(tag)
            .bind(session)
            .fetch_optional(&mut **tx)
            .await?;
            if used.is_some() {
                Err(refused())
            } else {
                Ok(())
            }
        }
        _ => Err(refused()),
    }
}

/// Whether `principal` is a person who owns their own work: a User (`user:NAME`), as every
/// client device acts, or a client device itself.
pub(crate) fn person(principal: &str) -> bool {
    principal.starts_with("user:") || principal.starts_with("client:")
}

/// An operator or a person: the principals that converse and own work.
pub(crate) fn actor(principal: &str) -> Result<()> {
    name("principal", principal)?;
    if ["operator:", "client:", "user:"].iter().any(|prefix| {
        principal
            .strip_prefix(prefix)
            .is_some_and(|id| !id.is_empty())
    }) {
        Ok(())
    } else {
        Err(StoreError::PermissionDenied)
    }
}

/// Whether `principal` sees work owned by `owner`. Everyone sees their own work. Work with no
/// owner (surface threads, submitted Runs, operators' Projects) and every person's work are
/// visible to operators only; a person sees nothing but their own.
pub(crate) fn sees_owner(principal: &str, owner: &str) -> bool {
    owner == principal
        || (principal.starts_with("operator:") && (owner.is_empty() || person(owner)))
}

/// The SQL form of [`sees_owner`] for an owner column and the parameter holding the principal.
pub(crate) fn sees_owner_sql(owner: &str, principal: &str) -> String {
    format!(
        "({owner}={principal} OR (substr(CAST({principal} AS TEXT),1,9)='operator:' AND ({owner}='' OR substr({owner},1,7)='client:' OR substr({owner},1,5)='user:')))"
    )
}

#[cfg(test)]
mod durability_tests {
    use super::Store;

    /// A process kill cannot lose a commit SQLite has written, but power loss can lose one
    /// that is still in the operating system's cache. With `synchronous = FULL` SQLite
    /// syncs the journal and the database file before a commit returns. This guards the
    /// setting (sqlx's default, and SQLite's as TypeScript used it) against a regression;
    /// it does not observe an `fsync`, and a real power cut is not simulated.
    #[tokio::test]
    async fn sqlite_store_opens_with_full_synchronous_commits() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("state.db").display()
        );
        let store = Store::open(&url).await.unwrap();
        let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(synchronous, 2, "SQLite commits must use synchronous = FULL");
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(
            journal, "wal",
            "the store commits through a write-ahead log"
        );
    }

    /// A database an earlier release left in rollback-journal mode switches to the write-ahead
    /// log when the store opens it, keeping its rows; its log is owner-only like the database.
    #[tokio::test]
    async fn sqlite_store_switches_an_existing_rollback_journal_database_to_wal() {
        use sqlx::Connection;
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.db");
        let url = format!("sqlite://{}?mode=rwc", path.display());
        Store::open(&url).await.unwrap().close().await;
        {
            let mut connection = sqlx::SqliteConnection::connect(&url).await.unwrap();
            let mode: String = sqlx::query_scalar("PRAGMA journal_mode=DELETE")
                .fetch_one(&mut connection)
                .await
                .unwrap();
            assert_eq!(mode, "delete");
            connection.close().await.unwrap();
        }
        assert!(!directory.path().join("state.db-wal").exists());
        let store = Store::open(&url).await.unwrap();
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(journal, "wal");
        let versions: Vec<i64> = sqlx::query_scalar("SELECT version FROM supertag_v2_schema")
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert_eq!(versions.len(), 1, "the migrated schema survives the switch");
        for file in ["state.db", "state.db-wal", "state.db-shm"] {
            let mode = std::fs::metadata(directory.path().join(file))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "{file} is owner-only");
        }
        store.close().await;
    }
}

#[cfg(test)]
mod schema_upgrade_tests {
    use sqlx::{AnyConnection, Connection, Executor};

    use super::Store;

    /// Every migration file of one dialect, in order.
    fn migrations(dialect: &str) -> Vec<String> {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join(dialect);
        let mut paths: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        paths.sort();
        paths
            .iter()
            .map(|path| std::fs::read_to_string(path).unwrap())
            .collect()
    }

    async fn environment_preview(url: &str, dialect: &str) {
        sqlx::any::install_default_drivers();
        let migrations = migrations(dialect);
        let mut db = AnyConnection::connect(url).await.unwrap();
        for migration in &migrations[..170] {
            sqlx::raw_sql(migration).execute(&mut db).await.unwrap();
        }
        let preview = migrations[181].replace(
            "version=182 WHERE version=181",
            "version=171 WHERE version=170",
        );
        sqlx::raw_sql(&preview).execute(&mut db).await.unwrap();
        let store = Store::open(url).await.unwrap();
        assert_eq!(store.migrated(), Some((171, super::SCHEMA_VERSION)));
        store.close().await;
        db.execute("SELECT environment, environment_host FROM supertag_v2_work_sessions LIMIT 0")
            .await
            .unwrap();
        db.execute("SELECT original_session_id FROM supertag_v2_work_session_replacements LIMIT 0")
            .await
            .unwrap();
        let reopened = Store::open(url).await.unwrap();
        assert_eq!(reopened.migrated(), None);
        reopened.close().await;
    }

    /// An upgrade migrates the database a previous release left and says so once; an older
    /// release refuses a database a newer one migrated, naming why.
    async fn contract(url: &str, dialect: &str, legacy_events: bool) {
        sqlx::any::install_default_drivers();
        let migrations = migrations(dialect);
        let latest = migrations.len() as i64;
        // The database as the release before the latest migration left it.
        let mut connection = AnyConnection::connect(url).await.unwrap();
        let prior = if legacy_events {
            174
        } else {
            migrations.len() - 1
        };
        for migration in &migrations[..prior] {
            sqlx::raw_sql(migration)
                .execute(&mut connection)
                .await
                .unwrap();
        }
        if legacy_events {
            connection.execute("INSERT INTO supertag_v2_event_grants(source,tag_id,instructions) VALUES('ci','watch','triage')").await.unwrap();
            connection
                .execute("UPDATE supertag_v2_schema SET version=171")
                .await
                .unwrap();
            let recovered = Store::open(url).await.unwrap();
            assert_eq!(recovered.migrated(), Some((171, latest)));
            recovered.close().await;
            drop(recovered);
            let instructions: String = sqlx::query_scalar("SELECT instructions FROM supertag_v2_event_grants WHERE source='ci' AND tag_id='watch'").fetch_one(&mut connection).await.unwrap();
            assert_eq!(instructions, "triage");
            return;
        }
        let store = Store::open(url).await.unwrap();
        assert_eq!(store.migrated(), Some((latest - 1, latest)));
        store.close().await;
        drop(store);
        let store = Store::open(url).await.unwrap();
        assert_eq!(
            store.migrated(),
            None,
            "an unchanged database is not migrated"
        );
        store.close().await;
        drop(store);

        connection
            .execute("UPDATE supertag_v2_schema SET version=version+1")
            .await
            .unwrap();
        connection.close().await.unwrap();
        let refused = Store::open(url)
            .await
            .err()
            .expect("an older release opened a newer database");
        let message = format!("{refused:#}");
        assert!(
            message.contains(&format!(
                "the database's schema version {} is newer than this SuperTag release ({}) understands ({latest})",
                latest + 1,
                env!("CARGO_PKG_VERSION")
            )),
            "{message}"
        );
    }

    #[tokio::test]
    async fn sqlite_upgrade_reports_its_migration_and_an_older_release_refuses_a_newer_schema() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("state.db").display()
        );
        environment_preview(&url.replace("state.db", "preview.db"), "sqlite").await;
        contract(&url, "sqlite", false).await;
        contract(&url.replace("state.db", "events.db"), "sqlite", true).await;
    }

    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
    async fn postgres_upgrade_reports_its_migration_and_an_older_release_refuses_a_newer_schema() {
        let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
            .expect("PostgreSQL test URL file required");
        let admin_url = std::fs::read_to_string(path).unwrap();
        let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
        for legacy in [Some(false), Some(true), None] {
            let name = format!("supertag_rust_upgrade_{}", uuid::Uuid::new_v4().simple());
            admin
                .execute(format!("CREATE DATABASE {name}").as_str())
                .await
                .unwrap();
            let mut url = url::Url::parse(admin_url.trim()).unwrap();
            url.set_path(&name);
            let local = tokio::task::LocalSet::new();
            let result = local
                .run_until(async move {
                    tokio::task::spawn_local(async move {
                        if let Some(events) = legacy {
                            contract(url.as_str(), "postgresql", events).await
                        } else {
                            environment_preview(url.as_str(), "postgresql").await
                        }
                    })
                    .await
                })
                .await;
            admin
                .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
                .await
                .unwrap();
            result.expect("PostgreSQL upgrade contract failed");
        }
        admin.close().await.unwrap();
    }
}
