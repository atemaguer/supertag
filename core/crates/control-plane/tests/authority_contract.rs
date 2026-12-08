mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sqlx::{Connection, Executor};
use supertag_control_plane::{Store, StoreError};
use supertag_protocol::v2::{
    AppendEventRequest, Assignment, AttemptDecision, ExecutionLimits, FinishTaskRequest,
    HarnessKind, InspectAttemptRequest, ObjectiveSignal, PutTagRequest, ReportedCostLimit,
    ResolveAttemptRequest, StartTaskRequest, SubmitTaskRequest, TaskEventKind, TaskState,
};
use uuid::Uuid;

const BASE: i64 = 1_790_000_000_000;
const LEASE: i64 = 30_000;
/// The default partition grace a running Attempt's lease adds to [`LEASE`].
const GRACE: i64 = 300_000;

/// A Store as tests open it: without partition grace, so a running lease lasts [`LEASE`].
async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let clock = clock.clone();
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || clock.load(Ordering::SeqCst))
}

/// A Store with the Control Plane's default partition grace.
async fn open_with_grace(url: &str, clock: &Arc<AtomicI64>) -> Store {
    open(url, clock)
        .await
        .with_partition_grace(std::time::Duration::from_millis(GRACE as u64))
}

/// A Worker Host cut off from the Control Plane for two minutes keeps its running Attempt: the
/// Control Plane neither reclaims nor redelivers it, and the late renewal resumes it. Past the
/// grace it counts as lost: the host's renewal ends its authority, and once the Attempt is
/// settled and another host claims the Task, the old host's calls are refused.
async fn partition_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(BASE));
    let store = open_with_grace(url, &clock).await;
    let host = support::register_host(&store, "partitioned").await;
    let other = support::register_host(&store, "standby").await;
    store
        .put_tag("reviewer", "Check the patch", vec![])
        .await
        .unwrap();

    // A two-minute partition mid-Attempt: the Attempt resumes and completes.
    let task = store
        .submit_task("operator:alice", &turn("partitioned", "partition"))
        .await
        .unwrap();
    let claim = store
        .claim_task(&host, "partitioned")
        .await
        .unwrap()
        .unwrap();
    let attempt = inspect(&claim);
    store.start_task(&host, &start(&attempt)).await.unwrap();
    clock.store(BASE + 120_000, Ordering::SeqCst);
    assert_eq!(store.sweep_expired_attempts().await.unwrap(), 0);
    assert_eq!(
        store.get_task(&task.task_id).await.unwrap().state(),
        TaskState::Running
    );
    assert!(store.claim_task(&other, "standby").await.unwrap().is_none());
    let renewed = store.renew_attempt(&host, &attempt).await.unwrap();
    assert_eq!(renewed.task.unwrap().state(), TaskState::Running);
    assert_eq!(renewed.valid_for_ms, (LEASE + GRACE) as u64);
    let done = store.finish_task(&host, &finish(&attempt)).await.unwrap();
    assert_eq!(done.state(), TaskState::Succeeded);

    // Out of touch past the grace: the Attempt is lost and the Task goes to another host.
    let start_at = BASE + 120_000;
    let task = store
        .submit_task("operator:alice", &turn("lost", "partition"))
        .await
        .unwrap();
    let claim = store.claim_task(&host, "lost").await.unwrap().unwrap();
    let lost = inspect(&claim);
    store.start_task(&host, &start(&lost)).await.unwrap();
    clock.store(start_at + LEASE + GRACE - 1, Ordering::SeqCst);
    assert_eq!(store.sweep_expired_attempts().await.unwrap(), 0);
    clock.store(start_at + LEASE + GRACE, Ordering::SeqCst);
    assert_eq!(store.sweep_expired_attempts().await.unwrap(), 1);
    assert_eq!(
        store.get_task(&task.task_id).await.unwrap().state(),
        TaskState::Uncertain
    );
    // The reconnected Worker learns its authority ended, stops its harness, and reports so.
    let ended = store.renew_attempt(&host, &lost).await.unwrap();
    assert_eq!(ended.valid_for_ms, 0);
    assert_eq!(ended.task.unwrap().state(), TaskState::Uncertain);
    store.finish_task(&host, &finish(&lost)).await.unwrap();
    // The stopped, effect-free Attempt is redelivered after the automatic grace, to any host.
    clock.store(start_at + LEASE + GRACE + 60_000 + 30_000, Ordering::SeqCst);
    assert_eq!(store.sweep_expired_attempts().await.unwrap(), 1);
    // After the first redelivery's 5 second backoff.
    clock.store(start_at + LEASE + GRACE + 60_000 + 35_000, Ordering::SeqCst);
    let taken = store
        .claim_task(&other, "takeover")
        .await
        .unwrap()
        .expect("the redelivered Task is claimed by another host");
    assert_eq!(taken.task.as_ref().unwrap().task_id, task.task_id);
    assert!(matches!(
        store.renew_attempt(&host, &lost).await,
        Err(StoreError::PermissionDenied)
    ));
    store.close().await;
}

async fn version_two_inflight_upgrade(url: &str, sqlite: bool) {
    sqlx::any::install_default_drivers();
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let migrations = if sqlite {
        [
            include_str!("../migrations/sqlite/0001_initial.sql"),
            include_str!("../migrations/sqlite/0002_connector_outbox.sql"),
        ]
    } else {
        [
            include_str!("../migrations/postgresql/0001_initial.sql"),
            include_str!("../migrations/postgresql/0002_connector_outbox.sql"),
        ]
    };
    for migration in migrations {
        sqlx::raw_sql(migration)
            .execute(&mut database)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO supertag_v2_tags VALUES ('upgrade', 'Original instructions', '[]', 1);
         INSERT INTO supertag_v2_tasks (task_id, tag_id, session_id, prompt, instructions, allowed_actions,
           tag_revision, state, attempt_id, host_principal, lease_token, accepted_order, cleanup_pending)
         VALUES ('upgrade-claimed','upgrade','claimed','Pending','Original instructions','[]',1,6,
           'claimed-attempt','host:upgrade','claimed-token',1,0),
           ('upgrade-running','upgrade','running','Started','Original instructions','[]',1,2,
           'running-attempt','host:upgrade','running-token',2,1);
         INSERT INTO supertag_v2_claims VALUES
           ('host:upgrade','claimed-operation','upgrade-claimed','claimed-attempt','claimed-token'),
           ('host:upgrade','running-operation','upgrade-running','running-attempt','running-token');
         UPDATE supertag_v2_write_order SET revision=2 WHERE singleton=1;",
    ).execute(&mut database).await.unwrap();
    database.close().await.unwrap();

    let store = Store::open(url).await.unwrap();
    let upgrade_host = support::register_host(&store, "upgrade").await;
    let claimed = store.get_task("upgrade-claimed").await.unwrap();
    assert_eq!(claimed.state(), TaskState::Queued);
    assert_eq!(claimed.instructions, "Original instructions");
    assert!(claimed.attempt_id.is_none());
    assert!(
        store
            .claim_task(&upgrade_host, "claimed-operation")
            .await
            .unwrap()
            .is_none()
    );
    store.cancel_task(&claimed.task_id).await.unwrap();
    let running = store.get_task("upgrade-running").await.unwrap();
    assert_eq!(running.state(), TaskState::Uncertain);
    assert_eq!(running.attempt_id.as_deref(), Some("running-attempt"));
    store
        .resolve_attempt(
            "operator:upgrade",
            &ResolveAttemptRequest {
                task_id: running.task_id,
                attempt_id: "running-attempt".into(),
                operation_id: "confirm-upgrade-cleanup".into(),
                decision: AttemptDecision::Failed.into(),
                evidence: "Verified original process exited.".into(),
                confirmed_stopped: true,
            },
        )
        .await
        .unwrap();
    store.close().await;
}

fn turn(operation_id: &str, session_id: &str) -> SubmitTaskRequest {
    SubmitTaskRequest {
        output_policy: None,
        execution_limits: None,
        tag_id: "reviewer".into(),
        session_id: session_id.into(),
        operation_id: operation_id.into(),
        prompt: "Review the patch".into(),
        input_artifacts: vec![],
    }
}

fn inspect(assignment: &Assignment) -> InspectAttemptRequest {
    InspectAttemptRequest {
        task_id: assignment.task.as_ref().unwrap().task_id.clone(),
        attempt_id: assignment.attempt_id.clone(),
        lease_token: assignment.lease_token.clone(),
    }
}

fn start(identity: &InspectAttemptRequest) -> StartTaskRequest {
    StartTaskRequest {
        task_id: identity.task_id.clone(),
        attempt_id: identity.attempt_id.clone(),
        lease_token: identity.lease_token.clone(),
    }
}

fn event(text: &str) -> AppendEventRequest {
    AppendEventRequest {
        sequence: 1,
        text: text.into(),
        kind: TaskEventKind::Message as i32,
    }
}

fn finish(identity: &InspectAttemptRequest) -> FinishTaskRequest {
    FinishTaskRequest {
        failure_detail: vec![],
        waiting_approval_ids: vec![],
        artifacts: vec![],
        workspace_delivery: None,
        task_id: identity.task_id.clone(),
        attempt_id: identity.attempt_id.clone(),
        lease_token: identity.lease_token.clone(),
        result: "Native turn completed".into(),
        succeeded: true,
        objective_signal: ObjectiveSignal::Progress.into(),
        checkpoint_sha256: None,
        quiet: false,
    }
}

async fn route_execution_limits(store: &Store) {
    let host = support::register_host(store, "bounded-work").await;
    let cost_request = SubmitTaskRequest {
        execution_limits: Some(ExecutionLimits {
            max_reported_cost: Some(ReportedCostLimit {
                amount_minor: 200,
                currency: "USD".into(),
            }),
            ..Default::default()
        }),
        ..turn("cost-limit", "cost")
    };
    let cost = store
        .submit_task("operator:alice", &cost_request)
        .await
        .unwrap();
    assert_eq!(
        store
            .submit_task("operator:alice", &cost_request)
            .await
            .unwrap(),
        cost
    );
    assert!(matches!(
        store
            .submit_task("operator:alice", &turn("cost-limit", "cost"))
            .await,
        Err(StoreError::Conflict(_))
    ));
    assert!(
        store
            .claim_task_for_host(&host, "cost-codex", &[], HarnessKind::Codex)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store.get_task(&cost.task_id).await.unwrap().state(),
        TaskState::Queued
    );
    let claim = store
        .claim_task_for_host(&host, "cost-claude", &[], HarnessKind::ClaudeCode)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.unwrap().task_id, cost.task_id);

    let tokens = store
        .submit_task(
            "operator:alice",
            &SubmitTaskRequest {
                execution_limits: Some(ExecutionLimits {
                    max_reported_tokens: Some(2_000_000),
                    max_native_agents: Some(0),
                    ..Default::default()
                }),
                ..turn("token-limit", "tokens")
            },
        )
        .await
        .unwrap();
    for (operation, harness) in [
        ("tokens-claude", HarnessKind::ClaudeCode),
        ("tokens-agents", HarnessKind::OpenaiAgents),
    ] {
        assert!(
            store
                .claim_task_for_host(&host, operation, &[], harness)
                .await
                .unwrap()
                .is_none()
        );
    }
    let claim = store
        .claim_task_for_host(&host, "tokens-codex", &[], HarnessKind::Codex)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.unwrap().task_id, tokens.task_id);
    store.cancel_task(&cost.task_id).await.unwrap();
    store.cancel_task(&tokens.task_id).await.unwrap();

    // A Tag fixes its harness, so a limit that harness cannot enforce is refused at admission
    // rather than left queued with no lane able to claim it.
    let token_limit = || ExecutionLimits {
        max_reported_tokens: Some(200_000),
        ..Default::default()
    };
    for (tag, harness) in [
        ("claude-bounded", HarnessKind::ClaudeCode),
        ("codex-bounded", HarnessKind::Codex),
    ] {
        store
            .put_tag_spec(PutTagRequest {
                tag_id: tag.into(),
                instructions: "Bounded work".into(),
                harness_kind: harness.into(),
                ..Default::default()
            })
            .await
            .unwrap();
    }
    let refused = store
        .submit_task(
            "operator:alice",
            &SubmitTaskRequest {
                tag_id: "claude-bounded".into(),
                execution_limits: Some(token_limit()),
                ..turn("claude-tokens", "claude-tokens")
            },
        )
        .await;
    assert!(
        matches!(&refused, Err(StoreError::FailedPrecondition(reason)) if reason
            == "Claude Code cannot enforce a reported token limit; it supports only a reported \
                cost limit in USD. Submit it without that limit, or to a Tag whose harness \
                enforces it"),
        "{refused:?}"
    );
    let accepted = store
        .submit_task(
            "operator:alice",
            &SubmitTaskRequest {
                tag_id: "codex-bounded".into(),
                execution_limits: Some(token_limit()),
                ..turn("codex-tokens", "codex-tokens")
            },
        )
        .await
        .unwrap();
    let diagnosis = store
        .diagnose_task_placement(&accepted.task_id)
        .await
        .unwrap();
    assert_eq!(diagnosis.requirement, "");
    store.cancel_task(&accepted.task_id).await.unwrap();
}

async fn authority_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(BASE));
    let store = open(url, &clock).await;
    let old_host = support::register_host(&store, "old").await;
    let new_host = support::register_host(&store, "new").await;
    let other_host = support::register_host(&store, "other").await;
    let waiting_host = support::register_host(&store, "waiting").await;
    let intruder_host = support::register_host(&store, "intruder").await;

    // The Tag names no harness and may read files, so a Codex lane may run it too.
    store
        .put_tag("reviewer", "Check the patch", vec!["files:read".into()])
        .await
        .unwrap();
    route_execution_limits(&store).await;

    let task = store
        .submit_task("operator:alice", &turn("first", "review"))
        .await
        .unwrap();
    let old_claim = store
        .claim_task(&old_host, "lost-claim")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.claim_task(&old_host, "lost-claim").await.unwrap(),
        Some(old_claim.clone())
    );
    clock.store(BASE + LEASE - 1, Ordering::SeqCst);
    assert!(
        store
            .claim_task(&new_host, "new-claim")
            .await
            .unwrap()
            .is_none()
    );

    clock.store(BASE + LEASE, Ordering::SeqCst);
    let old = inspect(&old_claim);
    assert!(matches!(
        store.start_task(&old_host, &start(&old)).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert_eq!(store.sweep_expired_attempts().await.unwrap(), 1);
    assert_eq!(
        store.get_task(&task.task_id).await.unwrap().state(),
        TaskState::Queued
    );
    assert!(
        store
            .claim_task(&old_host, "lost-claim")
            .await
            .unwrap()
            .is_none()
    );
    let new_claim = store
        .claim_task(&new_host, "new-claim")
        .await
        .unwrap()
        .unwrap();
    let current = inspect(&new_claim);
    assert_eq!(current.task_id, old.task_id);
    assert_ne!(current.attempt_id, old.attempt_id);
    assert_ne!(current.lease_token, old.lease_token);
    assert!(matches!(
        store.start_task(&old_host, &start(&old)).await,
        Err(StoreError::PermissionDenied)
    ));

    store.start_task(&new_host, &start(&current)).await.unwrap();
    let first = store
        .append_event(
            &supertag_control_plane::AttemptAccess::new(&new_host, &current),
            &event("First attempt progress"),
        )
        .await
        .unwrap();
    assert_eq!(first.sequence, 1);
    clock.store(BASE + 2 * LEASE - 1, Ordering::SeqCst);
    let authority = store.renew_attempt(&new_host, &current).await.unwrap();
    assert_eq!(authority.task.unwrap().state(), TaskState::Running);
    assert_eq!(authority.valid_for_ms, LEASE as u64);
    assert!(matches!(
        store.renew_attempt(&intruder_host, &current).await,
        Err(StoreError::PermissionDenied)
    ));

    let waiting = store
        .submit_task("operator:alice", &turn("second", "review"))
        .await
        .unwrap();
    clock.store(BASE + 3 * LEASE - 2, Ordering::SeqCst);
    store.start_task(&new_host, &start(&current)).await.unwrap(); // Replay cannot extend a running lease.
    clock.store(BASE + 3 * LEASE - 1, Ordering::SeqCst);
    assert!(
        store
            .claim_task(&other_host, "wait-for-cleanup")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.sweep_expired_attempts().await.unwrap(), 0);
    assert_eq!(
        store.get_task(&task.task_id).await.unwrap().state(),
        TaskState::Uncertain
    );
    assert_eq!(
        store
            .renew_attempt(&new_host, &current)
            .await
            .unwrap()
            .valid_for_ms,
        0
    );
    assert_eq!(
        store
            .append_event(
                &supertag_control_plane::AttemptAccess::new(&new_host, &current),
                &event(&first.text)
            )
            .await
            .unwrap(),
        first
    );
    let expired_event = AppendEventRequest {
        sequence: 2,
        ..event("Expired event")
    };
    assert!(matches!(
        store
            .append_event(
                &supertag_control_plane::AttemptAccess::new(&new_host, &current),
                &expired_event
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    let resolve = ResolveAttemptRequest {
        task_id: task.task_id.clone(),
        attempt_id: current.attempt_id.clone(),
        operation_id: "operator-recovery".into(),
        decision: AttemptDecision::Retry.into(),
        evidence: "Host confirmed native execution stopped. Retry requested.".into(),
        confirmed_stopped: false,
    };
    assert!(matches!(
        store.resolve_attempt("operator:alice", &resolve).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    // An old result can supply verified cleanup, but cannot replace uncertainty or release the Session.
    let late = store
        .finish_task(&new_host, &finish(&current))
        .await
        .unwrap();
    assert_eq!(late.state(), TaskState::Uncertain);
    assert!(late.result.is_none());
    assert!(
        store
            .claim_task(&other_host, "wait-for-cleanup")
            .await
            .unwrap()
            .is_none()
    );
    store.close().await;

    let store = open(url, &clock).await;
    assert!(
        store
            .get_attempt_resolution(&new_host, &current)
            .await
            .unwrap()
            .is_none()
    );
    let (resolution, replay) = tokio::join!(
        store.resolve_attempt("operator:alice", &resolve),
        store.resolve_attempt("operator:alice", &resolve),
    );
    let resolution = resolution.unwrap();
    assert_eq!(resolution.operator_id, "alice");
    assert_eq!(resolution.evidence, resolve.evidence);
    assert_eq!(resolution.resolved_at_ms, BASE + 3 * LEASE - 1);
    assert_eq!(replay.unwrap(), resolution);
    let mut conflict = resolve.clone();
    conflict.evidence = "Different operation content".into();
    assert!(matches!(
        store.resolve_attempt("operator:alice", &conflict).await,
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.get_attempt_resolution(&intruder_host, &current).await,
        Err(StoreError::PermissionDenied)
    ));

    let retried = store
        .claim_task(&other_host, "wait-for-cleanup")
        .await
        .unwrap()
        .unwrap();
    let retried = inspect(&retried);
    assert_eq!(retried.task_id, task.task_id);
    assert_ne!(retried.attempt_id, current.attempt_id);
    assert_eq!(
        store
            .get_attempt_resolution(&new_host, &current)
            .await
            .unwrap(),
        Some(resolution)
    );
    assert!(matches!(
        store.finish_task(&new_host, &finish(&current)).await,
        Err(StoreError::PermissionDenied)
    ));

    store
        .start_task(&other_host, &start(&retried))
        .await
        .unwrap();
    let repeated = event("Replacement attempt progress");
    let accepted = store
        .append_event(
            &supertag_control_plane::AttemptAccess::new(&other_host, &retried),
            &repeated,
        )
        .await
        .unwrap();
    assert_eq!(accepted.sequence, 1);
    assert_eq!(
        store
            .append_event(
                &supertag_control_plane::AttemptAccess::new(&other_host, &retried),
                &repeated
            )
            .await
            .unwrap(),
        accepted
    );
    let events = store.list_events(&task.task_id, 0, 10).await.unwrap();
    assert_eq!(
        events.iter().map(|item| item.sequence).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(events[0].text, first.text);
    assert_eq!(events[1].text, repeated.text);

    // An explicit stopped observation can resolve an expired, cancelled Attempt.
    store.cancel_task(&task.task_id).await.unwrap();
    clock.store(BASE + 4 * LEASE, Ordering::SeqCst);
    assert!(
        store
            .claim_task(&waiting_host, "waiting-claim")
            .await
            .unwrap()
            .is_none()
    );
    let cancel_resolve = ResolveAttemptRequest {
        task_id: task.task_id.clone(),
        attempt_id: retried.attempt_id,
        operation_id: "stopped-cancelled-turn".into(),
        decision: AttemptDecision::Failed.into(),
        evidence: "Observed that the cancelled execution has no surviving processes.".into(),
        confirmed_stopped: true,
    };
    let retry_cancelled = ResolveAttemptRequest {
        decision: AttemptDecision::Retry.into(),
        ..cancel_resolve.clone()
    };
    assert!(matches!(
        store
            .resolve_attempt("operator:alice", &retry_cancelled)
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    store
        .resolve_attempt("operator:alice", &cancel_resolve)
        .await
        .unwrap();
    assert_eq!(
        store.get_task(&task.task_id).await.unwrap().state(),
        TaskState::Cancelled
    );
    let next = store
        .claim_task(&waiting_host, "waiting-claim")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.task.unwrap().task_id, waiting.task_id);
    store.close().await;
}

#[tokio::test]
async fn sqlite_execution_authority_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("authority.db").display()
    );
    version_two_inflight_upgrade(&url, true).await;
    authority_contract(&url).await;
}

#[tokio::test]
async fn sqlite_partition_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("partition.db").display()
    );
    partition_contract(&url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_partition_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_partition_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let local = tokio::task::LocalSet::new();
    let outcome = local
        .run_until(async move {
            tokio::task::spawn_local(async move { partition_contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL partition contract failed");
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_execution_authority_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_authority_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let local = tokio::task::LocalSet::new();
    let outcome = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                version_two_inflight_upgrade(url.as_str(), false).await;
                authority_contract(url.as_str()).await;
            })
            .await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL authority contract failed");
}
