mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;

async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let clock = clock.clone();
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || clock.load(Ordering::SeqCst))
}

fn report(sequence: u64) -> ReportHostRequest {
    ReportHostRequest {
        sequence,
        capacity: 1,
        available_slots: 1,
        readiness: HostReadiness::Ready as i32,
        reason: HostReadinessReason::Unspecified as i32,
        harness_kind: HarnessKind::Codex as i32,
        workspace_ids: vec!["project".into()],
        execution_profile: Some(HarnessExecutionProfile {
            mcp_login_servers: vec![],
            network_credentials: vec![],
            network_sandbox: false,
            command_sandbox: false,
            unverified_workspace_provider: false,
            volumes: vec![],
            remote_egress_relay: false,
            capabilities: vec![],
            credential_profiles: vec![],
            workspace_mounts: vec![],
            declared_run_outputs: false,
            model_ids: vec!["codex-alpha".into(), "codex-beta".into()],
            default_model: Some("codex-alpha".into()),
            allow_unsandboxed_commands: false,
            remote_file_workspace: false,
            mcp_servers: vec![],
            run_artifact_inputs: false,
        }),
        disk_space: Some(HostDiskSpace {
            free_bytes: 40 << 30,
            total_bytes: 500 << 30,
        }),
        ..Default::default()
    }
}

/// A pool of four slots that Codex and OpenAI Agents share, with Codex limited to two.
fn shared_report(
    sequence: u64,
    available: u32,
    codex_ready: u32,
    agents_ready: u32,
) -> ReportHostRequest {
    let profile = |model: &str| HarnessExecutionProfile {
        model_ids: vec![model.into()],
        default_model: Some(model.into()),
        ..Default::default()
    };
    ReportHostRequest {
        sequence,
        capacity: 4,
        available_slots: available,
        readiness: HostReadiness::Ready as i32,
        reason: HostReadinessReason::Unspecified as i32,
        harness_kind: HarnessKind::Unspecified as i32,
        workspace_ids: vec![],
        execution_profile: None,
        // Reported out of order; the stored form is ordered by harness.
        harnesses: vec![
            HostHarnessCapacity {
                harness_kind: HarnessKind::OpenaiAgents as i32,
                execution_profile: Some(profile("agents-model")),
                capacity: 4,
                available_slots: agents_ready,
            },
            HostHarnessCapacity {
                harness_kind: HarnessKind::Codex as i32,
                execution_profile: Some(profile("codex-model")),
                capacity: 2,
                available_slots: codex_ready,
            },
        ],
        ..Default::default()
    }
}

/// One registration advertises several harnesses sharing one pool, each with what it may run
/// within it, and the totals and summary fields stay consistent with them.
async fn shared_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    let registered = support::register_host(&store, "shared").await;
    let ready = store
        .report_host(&registered, &shared_report(1, 3, 2, 3))
        .await
        .unwrap();
    assert_eq!(ready.phase(), HostPhase::Ready);
    // The host's figures are its pool, not the sum of its harnesses'.
    assert_eq!((ready.capacity, ready.available_slots), (4, 3));
    assert_eq!(ready.harness_kind(), HarnessKind::Unspecified);
    let slots = ready
        .harnesses
        .iter()
        .map(|h| (h.harness_kind(), h.capacity, h.available_slots))
        .collect::<Vec<_>>();
    assert_eq!(
        slots,
        [
            (HarnessKind::Codex, 2, 2),
            (HarnessKind::OpenaiAgents, 4, 3)
        ]
    );
    // An exact replay is idempotent; the same sequence with other slots conflicts.
    assert_eq!(
        store
            .report_host(&registered, &shared_report(1, 3, 2, 3))
            .await
            .unwrap(),
        ready
    );
    assert!(matches!(
        store
            .report_host(&registered, &shared_report(1, 3, 1, 3))
            .await,
        Err(StoreError::Conflict(_))
    ));
    for invalid in [
        // A harness may run more than the pool, or start more than it has free.
        {
            let mut beyond = shared_report(2, 3, 2, 3);
            beyond.harnesses[0].capacity = 5;
            beyond
        },
        shared_report(2, 2, 2, 3),
        // The pool holds more than its harnesses together may run, or have free.
        ReportHostRequest {
            capacity: 7,
            ..shared_report(2, 3, 2, 3)
        },
        shared_report(2, 3, 1, 1),
        // Several harnesses never claim one summary harness or profile.
        ReportHostRequest {
            harness_kind: HarnessKind::Codex as i32,
            ..shared_report(2, 3, 2, 3)
        },
        {
            let mut duplicate = shared_report(2, 3, 2, 3);
            duplicate.harnesses[0].harness_kind = HarnessKind::Codex as i32;
            duplicate
        },
        {
            let mut overfull = shared_report(2, 4, 2, 4);
            overfull.harnesses[1].available_slots = 3;
            overfull
        },
    ] {
        assert!(matches!(
            store.report_host(&registered, &invalid).await,
            Err(StoreError::InvalidArgument(_))
        ));
    }
    store.close().await;

    // Slots survive a restart and stop being available once presence is not Ready.
    let store = open(url, &clock).await;
    let stored = store.get_host("shared").await.unwrap();
    assert_eq!(stored.harnesses, ready.harnesses);
    store.set_host_draining("shared", true).await.unwrap();
    let drained = store.get_host("shared").await.unwrap();
    assert_eq!(drained.phase(), HostPhase::Draining);
    assert!(drained.harnesses.iter().all(|h| h.available_slots == 0));
    assert_eq!(drained.capacity, 4);
    assert_eq!(
        drained
            .harnesses
            .iter()
            .map(|h| h.capacity)
            .collect::<Vec<_>>(),
        [2, 4]
    );
    // A single-harness Host may also report its slots, with a matching summary.
    let single = support::register_host(&store, "single").await;
    let mut one = report(1);
    one.capacity = 3;
    one.available_slots = 2;
    one.harnesses = vec![HostHarnessCapacity {
        harness_kind: HarnessKind::Codex as i32,
        execution_profile: one.execution_profile.clone(),
        capacity: 3,
        available_slots: 2,
    }];
    assert_eq!(
        store
            .report_host(&single, &one)
            .await
            .unwrap()
            .harnesses
            .len(),
        1
    );
    one.sequence = 2;
    one.harness_kind = HarnessKind::ClaudeCode as i32;
    assert!(matches!(
        store.report_host(&single, &one).await,
        Err(StoreError::InvalidArgument(_))
    ));

    // An occupying Attempt holds its own harness's slot even when the host still reports it
    // free, and no harness shows more than the Host's clamped free slots.
    store.set_host_draining("shared", false).await.unwrap();
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "coder".into(),
            instructions: "Code".into(),
            harness_kind: HarnessKind::Codex as i32,
            ..Default::default()
        })
        .await
        .unwrap();
    store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "coder".into(),
                session_id: "occupied".into(),
                operation_id: "occupied".into(),
                prompt: "Hold a slot".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let claimed = store
        .claim_run_for_host(&registered, "occupy", &[], HarnessKind::Codex)
        .await
        .unwrap();
    assert!(claimed.is_some());
    let stale = store
        .report_host(&registered, &shared_report(2, 4, 2, 4))
        .await
        .unwrap();
    assert_eq!(stale.phase(), HostPhase::Ready);
    assert_eq!((stale.active_attempts, stale.available_slots), (1, 3));
    let slots = stale
        .harnesses
        .iter()
        .map(|h| (h.harness_kind(), h.available_slots))
        .collect::<Vec<_>>();
    assert_eq!(
        slots,
        [(HarnessKind::Codex, 1), (HarnessKind::OpenaiAgents, 3)]
    );
    store.close().await;
}

#[tokio::test]
async fn sqlite_host_reports_several_harness_slots_under_one_registration() {
    let directory = tempfile::tempdir().unwrap();
    shared_contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("shared.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_host_reports_several_harness_slots_under_one_registration() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_shared_slots_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { shared_contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL shared Host contract failed");
}

async fn contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    store
        .seed_host("host-a", &Sha256::digest(b"synthetic credential a"))
        .await
        .unwrap();
    let pending = store.get_host("host-a").await.unwrap();
    assert_eq!(pending.phase(), HostPhase::Pending);
    assert_eq!(pending.last_seen_at_ms, None);
    assert_eq!(pending.available_slots, 0);
    let registration = store
        .register_host("host-a", "incarnation-a")
        .await
        .unwrap();
    let host = HostAuthority::new("host:host-a", registration.generation).unwrap();
    let ready = store.report_host(&host, &report(1)).await.unwrap();
    assert_eq!(ready.phase(), HostPhase::Ready);
    assert_eq!(ready.available_slots, 1);
    assert_eq!(ready.last_seen_at_ms, Some(NOW));
    assert_eq!(ready.presence_expires_at_ms, Some(NOW + 30_000));
    assert_eq!(ready.execution_profile, report(1).execution_profile);
    assert_eq!(ready.disk_space, report(1).disk_space);
    // Disk space is part of the report's identity and must be internally consistent.
    let mut changed_disk = report(1);
    changed_disk.disk_space.as_mut().unwrap().free_bytes -= 1;
    assert!(matches!(
        store.report_host(&host, &changed_disk).await,
        Err(StoreError::Conflict(_))
    ));
    for (free_bytes, total_bytes) in [(2, 1), (0, 0), (u64::MAX, u64::MAX)] {
        let mut invalid = report(2);
        invalid.disk_space = Some(HostDiskSpace {
            free_bytes,
            total_bytes,
        });
        assert!(matches!(
            store.report_host(&host, &invalid).await,
            Err(StoreError::InvalidArgument(_))
        ));
    }
    clock.store(NOW + 5_000, Ordering::SeqCst);
    let mut replay = report(1);
    replay
        .execution_profile
        .as_mut()
        .unwrap()
        .model_ids
        .reverse();
    assert_eq!(store.report_host(&host, &replay).await.unwrap(), ready);
    replay.execution_profile.as_mut().unwrap().default_model = Some("codex-beta".into());
    assert!(matches!(
        store.report_host(&host, &replay).await,
        Err(StoreError::Conflict(_))
    ));
    let mut conflict = report(1);
    conflict.available_slots = 0;
    assert!(matches!(
        store.report_host(&host, &conflict).await,
        Err(StoreError::Conflict(_))
    ));
    let mut invalid = report(2);
    invalid.available_slots = 2;
    assert!(matches!(
        store.report_host(&host, &invalid).await,
        Err(StoreError::InvalidArgument(_))
    ));
    invalid = report(2);
    invalid.reason = HostReadinessReason::RecoveryRequired as i32;
    assert!(matches!(
        store.report_host(&host, &invalid).await,
        Err(StoreError::InvalidArgument(_))
    ));
    invalid = report(2);
    invalid.workspace_ids = vec!["../private".into()];
    assert!(matches!(
        store.report_host(&host, &invalid).await,
        Err(StoreError::InvalidArgument(_))
    ));

    store.set_host_draining("host-a", true).await.unwrap();
    assert_eq!(
        store.report_host(&host, &report(2)).await.unwrap().phase(),
        HostPhase::Draining
    );
    assert_eq!(store.get_host("host-a").await.unwrap().available_slots, 0);
    store
        .put_tag("engineering", "Review", vec![])
        .await
        .unwrap();
    let run = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "engineering".into(),
                session_id: "session".into(),
                operation_id: "turn".into(),
                prompt: "Review this change".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    assert!(
        store
            .claim_run(&host, "drained-claim")
            .await
            .unwrap()
            .is_none()
    );
    store.close().await;

    let store = open(url, &clock).await;
    assert!(store.get_host("host-a").await.unwrap().draining);
    store.set_host_draining("host-a", false).await.unwrap();
    let claim = store
        .claim_run(&host, "working-claim")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.run.as_ref().unwrap().run_id, run.run_id);
    let occupied = store.get_host("host-a").await.unwrap();
    assert_eq!(occupied.active_attempts, 1);
    assert_eq!(occupied.available_slots, 0);
    assert_eq!(occupied.phase(), HostPhase::Busy);
    store.set_host_draining("host-a", true).await.unwrap();
    // A drain does not erase the receipt of already accepted work.
    assert_eq!(
        store.claim_run(&host, "working-claim").await.unwrap(),
        Some(claim)
    );
    clock.store(NOW + 35_000, Ordering::SeqCst);
    let offline = store.get_host("host-a").await.unwrap();
    assert_eq!(offline.phase(), HostPhase::Offline);
    assert_eq!(offline.available_slots, 0);
    // A delayed exact replay cannot resurrect an expired presence lease.
    let delayed_replay = store.report_host(&host, &report(2)).await.unwrap();
    assert_eq!(delayed_replay.phase(), HostPhase::Offline);
    assert_eq!(delayed_replay.last_seen_at_ms, offline.last_seen_at_ms);
    assert_eq!(
        delayed_replay.presence_expires_at_ms,
        offline.presence_expires_at_ms
    );
    store.close().await;

    let store = open(url, &clock).await;
    assert_eq!(
        store.get_host("host-a").await.unwrap().phase(),
        HostPhase::Offline
    );
    let mut suppressed = report(3);
    suppressed.readiness = HostReadiness::Suppressed as i32;
    suppressed.reason = HostReadinessReason::RecoveryRequired as i32;
    suppressed.available_slots = 0;
    store.set_host_draining("host-a", false).await.unwrap();
    assert_eq!(
        store.report_host(&host, &suppressed).await.unwrap().phase(),
        HostPhase::Suppressed
    );
    assert!(matches!(
        store.report_host(&host, &report(2)).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let second = store
        .register_host("host-a", "incarnation-b")
        .await
        .unwrap();
    let replacement = HostAuthority::new("host:host-a", second.generation).unwrap();
    let pending = store.get_host("host-a").await.unwrap();
    assert_eq!(pending.phase(), HostPhase::Pending);
    assert!(pending.execution_profile.is_none());
    assert!(matches!(
        store.report_host(&host, &report(4)).await,
        Err(StoreError::PermissionDenied)
    ));
    let ready = store.report_host(&replacement, &report(1)).await.unwrap();
    assert_eq!(ready.execution_profile, report(1).execution_profile);
    let host_b = support::register_host(&store, "host-b").await;
    let page = store
        .list_hosts(&ListHostsRequest {
            limit: 1,
            cursor: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(page.hosts[0].host_id, "host-a");
    assert!(!page.next_cursor.is_empty());
    let next = store
        .list_hosts(&ListHostsRequest {
            limit: 1,
            cursor: page.next_cursor,
        })
        .await
        .unwrap();
    assert_eq!(next.hosts[0].host_id, "host-b");
    assert!(next.next_cursor.is_empty());
    store.revoke_host("host-a").await.unwrap();
    assert_eq!(
        store.get_host("host-a").await.unwrap().phase(),
        HostPhase::Revoked
    );
    assert!(matches!(
        store.report_host(&replacement, &report(2)).await,
        Err(StoreError::PermissionDenied)
    ));
    assert_eq!(
        store
            .list_hosts(&ListHostsRequest::default())
            .await
            .unwrap()
            .hosts
            .len(),
        2
    );
    // Fresh presence cannot extend an Attempt's authority or clear unresolved work.
    let claim = store
        .claim_run(&host_b, "authority-check")
        .await
        .unwrap()
        .unwrap();
    let run_id = claim.run.as_ref().unwrap().run_id.clone();
    store
        .start_run(
            &host_b,
            &StartRunRequest {
                run_id: run_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    clock.store(NOW + 60_000, Ordering::SeqCst);
    store.report_host(&host_b, &report(1)).await.unwrap();
    clock.store(NOW + 65_000, Ordering::SeqCst);
    let authority = store
        .renew_attempt(
            &host_b,
            &InspectAttemptRequest {
                run_id: run_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(authority.valid_for_ms, 0);
    assert_eq!(authority.run.unwrap().state(), RunState::Uncertain);
    let observed = store.get_host("host-b").await.unwrap();
    assert_eq!(observed.active_attempts, 1);
    assert_eq!(observed.available_slots, 0);
    assert_eq!(observed.phase(), HostPhase::Busy);
    let stopped = store
        .finish_run(
            &host_b,
            &FinishRunRequest {
                run_id,
                attempt_id: claim.attempt_id,
                lease_token: claim.lease_token,
                succeeded: false,
                result: "Execution stopped after authority expired".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(stopped.state(), RunState::Uncertain);
    let observed = store.get_host("host-b").await.unwrap();
    assert_eq!(observed.active_attempts, 0);
    assert_eq!(observed.available_slots, 1);
    assert_eq!(observed.phase(), HostPhase::Ready);
    store.close().await;
}

#[tokio::test]
async fn sqlite_host_readiness_is_fenced_and_expires_across_restart() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("hosts.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_host_readiness_is_fenced_and_expires_across_restart() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_readiness_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL readiness contract failed");
}

/// A database that refuses connections is an outage, not a verdict: the Control Plane answers
/// Unavailable, which a Worker Host retries under the same registration once storage returns.
/// Only a newer registration fences it.
async fn outage_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    let host = support::register_host(&store, "host-a").await;
    store.report_host(&host, &report(1)).await.unwrap();
    store.close().await;
    let refused = store.report_host(&host, &report(2)).await.unwrap_err();
    assert!(matches!(refused, StoreError::Storage(_)), "{refused:?}");
    assert_eq!(
        tonic::Status::from(refused).code(),
        tonic::Code::Unavailable
    );
    let claim = store.claim_run(&host, "outage-claim").await.unwrap_err();
    assert_eq!(tonic::Status::from(claim).code(), tonic::Code::Unavailable);

    let store = open(url, &clock).await;
    let resumed = store.report_host(&host, &report(2)).await.unwrap();
    assert_eq!(resumed.phase(), HostPhase::Ready);
    store
        .register_host("host-a", "incarnation-b")
        .await
        .unwrap();
    let fenced = store.report_host(&host, &report(3)).await.unwrap_err();
    assert!(matches!(fenced, StoreError::PermissionDenied), "{fenced:?}");
    assert_eq!(
        tonic::Status::from(fenced).code(),
        tonic::Code::PermissionDenied
    );
    store.close().await;
}

#[tokio::test]
async fn sqlite_storage_outage_is_unavailable_and_keeps_the_registration() {
    let directory = tempfile::tempdir().unwrap();
    outage_contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("hosts.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_storage_outage_is_unavailable_and_keeps_the_registration() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_outage_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { outage_contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL storage outage contract failed");
}
