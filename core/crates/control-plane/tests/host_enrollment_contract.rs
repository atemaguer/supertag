use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Role, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const NOW: i64 = 1_790_000_000_000;

fn digest(secret: &str) -> Vec<u8> {
    Sha256::digest(secret).to_vec()
}

/// The host a presented credential resolves to, and its generation.
async fn authenticated(store: &Store, token: &[u8]) -> Option<(String, u64)> {
    store
        .resolve_credential(token)
        .await
        .unwrap()
        .filter(|resolved| resolved.role == PrincipalRole::Host as i32)
        .map(|resolved| (resolved.name, resolved.generation))
}

fn join(name: &str, operation: &str, candidate: &str) -> EnrollRequest {
    EnrollRequest {
        role: PrincipalRole::Host.into(),
        name: name.into(),
        operation_id: operation.into(),
        token_digest: digest(candidate),
    }
}

async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let clock = clock.clone();
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || clock.load(Ordering::SeqCst))
}

async fn submit(store: &Store, tag: &str, session: &str, operation: &str) -> Run {
    store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: tag.into(),
                session_id: session.into(),
                operation_id: operation.into(),
                prompt: "Check the patch".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap()
}

fn claim_identity(assignment: &Assignment) -> InspectAttemptRequest {
    InspectAttemptRequest {
        run_id: assignment.run.as_ref().unwrap().run_id.clone(),
        attempt_id: assignment.attempt_id.clone(),
        lease_token: assignment.lease_token.clone(),
    }
}

fn start(identity: &InspectAttemptRequest) -> StartRunRequest {
    StartRunRequest {
        run_id: identity.run_id.clone(),
        attempt_id: identity.attempt_id.clone(),
        lease_token: identity.lease_token.clone(),
    }
}

fn finish(identity: &InspectAttemptRequest) -> FinishRunRequest {
    FinishRunRequest {
        workspace_delivery: None,
        run_id: identity.run_id.clone(),
        attempt_id: identity.attempt_id.clone(),
        lease_token: identity.lease_token.clone(),
        result: "Done".into(),
        succeeded: true,
        ..Default::default()
    }
}

async fn host_enrollment_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    for tag in ["engineering", "out-of-scope"] {
        store.put_tag(tag, "Review requests", vec![]).await.unwrap();
    }
    let key = CreateAuthKeyRequest {
        name: "review".into(),
        role: PrincipalRole::Host.into(),
        operation_id: "issue-join".into(),
        key_digest: digest("one-time-review-key"),
        expires_in_ms: 1_000,
        allowed_tag_ids: vec!["engineering".into(), "engineering".into()],
        all_tags: false,
        ..Default::default()
    };
    let issued = store.create_auth_key("operator:alice", &key).await.unwrap();
    assert_eq!(issued.allowed_tag_ids, ["engineering"]);
    assert_eq!(issued.expires_at_ms, NOW + 1_000);
    assert_eq!(
        store.create_auth_key("operator:alice", &key).await.unwrap(),
        issued
    );
    let mut conflicting_key = key.clone();
    conflicting_key.expires_in_ms += 1;
    assert!(matches!(
        store
            .create_auth_key("operator:alice", &conflicting_key)
            .await,
        Err(StoreError::Conflict(_))
    ));

    let expired = CreateAuthKeyRequest {
        name: "expired".into(),
        role: PrincipalRole::Host.into(),
        operation_id: "issue-expired".into(),
        key_digest: digest("expired-key"),
        expires_in_ms: 1,
        allowed_tag_ids: vec![],
        all_tags: true,
        ..Default::default()
    };
    store
        .create_auth_key("operator:alice", &expired)
        .await
        .unwrap();
    clock.store(NOW + 1, Ordering::SeqCst);
    let expired_join = join("expired", "too-late", "expired-candidate");
    assert!(matches!(
        store.enroll(&expired.key_digest, &expired_join).await,
        Err(StoreError::PermissionDenied)
    ));

    let join_first = join("review-host", "join-first", "first-private-candidate");
    // The key's role is fixed: a request for another role is refused, not granted.
    let wrong_role = EnrollRequest {
        role: PrincipalRole::Gateway.into(),
        ..join_first.clone()
    };
    assert!(matches!(
        store.enroll(&key.key_digest, &wrong_role).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    // A one-time key admits a single enrollee, which chooses its own name.
    let rival = EnrollRequest {
        name: "rival-host".into(),
        ..join("rival-host", "join-rival", "second-private-candidate")
    };
    let (first, second) = tokio::join!(
        store.enroll(&key.key_digest, &join_first),
        store.enroll(&key.key_digest, &rival),
    );
    let (winner, loser, joined) = match (first, second) {
        (Ok(record), Err(StoreError::PermissionDenied)) => (&join_first, &rival, record),
        (Err(StoreError::PermissionDenied), Ok(record)) => (&rival, &join_first, record),
        outcome => panic!("one enrollment must succeed: {outcome:?}"),
    };
    assert_eq!(joined.name, winner.name);
    assert_eq!(joined.principal, format!("host:{}", winner.name));
    assert_eq!(joined.auth_key_name, "review");
    assert_eq!(joined.credential_revision, 1);
    assert_eq!(
        authenticated(&store, &winner.token_digest).await,
        Some((joined.name.clone(), 0))
    );
    assert_eq!(authenticated(&store, &loser.token_digest).await, None);
    assert_eq!(authenticated(&store, &key.key_digest).await, None);
    clock.store(issued.expires_at_ms, Ordering::SeqCst);
    // A replay answers the same enrollment; only its use time moved.
    assert_eq!(
        Enrollment {
            last_used_at_ms: None,
            ..store.enroll(&key.key_digest, winner).await.unwrap()
        },
        joined
    );
    let modified_join = EnrollRequest {
        token_digest: loser.token_digest.clone(),
        ..winner.clone()
    };
    assert!(matches!(
        store.enroll(&key.key_digest, &modified_join).await,
        Err(StoreError::PermissionDenied)
    ));
    struct Joined {
        host_id: String,
    }
    let joined = Joined {
        host_id: joined.name,
    };

    let principal = format!("host:{}", joined.host_id);
    let unregistered = HostAuthority::new(&principal, 1).unwrap();
    assert!(matches!(
        store.claim_run(&unregistered, "before-register").await,
        Err(StoreError::PermissionDenied)
    ));
    let first = store
        .register_host(&joined.host_id, "first-incarnation")
        .await
        .unwrap();
    assert_eq!(first.generation, 1);
    assert_eq!(
        store
            .register_host(&joined.host_id, "first-incarnation")
            .await
            .unwrap(),
        first
    );
    let original = HostAuthority::new(&principal, first.generation).unwrap();
    let forbidden = submit(&store, "out-of-scope", "another-team", "out-of-scope").await;
    let running = submit(&store, "engineering", "shared-session", "running").await;
    let following = submit(&store, "engineering", "shared-session", "following").await;
    let reserved = submit(&store, "engineering", "different-session", "reserved").await;
    let old = claim_identity(
        &store
            .claim_run(&original, "claim-running")
            .await
            .unwrap()
            .unwrap(),
    );
    assert_eq!(old.run_id, running.run_id);
    store.start_run(&original, &start(&old)).await.unwrap();
    let pending = claim_identity(
        &store
            .claim_run(&original, "claim-reserved")
            .await
            .unwrap()
            .unwrap(),
    );
    assert_eq!(pending.run_id, reserved.run_id);
    store.close().await;

    let store = open(url, &clock).await;
    assert_eq!(
        store
            .register_host(&joined.host_id, "first-incarnation")
            .await
            .unwrap(),
        first
    );
    let replacement = store
        .register_host(&joined.host_id, "replacement-incarnation")
        .await
        .unwrap();
    assert_eq!(replacement.generation, first.generation + 1);
    assert!(matches!(
        store
            .register_host(&joined.host_id, "first-incarnation")
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert_eq!(
        authenticated(&store, &winner.token_digest).await,
        Some((joined.host_id.clone(), replacement.generation))
    );
    let current = HostAuthority::new(&principal, replacement.generation).unwrap();
    assert_eq!(
        store.get_run(&running.run_id).await.unwrap().state(),
        RunState::Uncertain
    );
    assert_eq!(
        store.get_run(&reserved.run_id).await.unwrap().state(),
        RunState::Queued
    );
    assert_eq!(
        store.get_run(&forbidden.run_id).await.unwrap().state(),
        RunState::Queued
    );
    assert!(matches!(
        store.claim_run(&original, "stale-claim").await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store.start_run(&original, &start(&pending)).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store.renew_attempt(&original, &old).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store.finish_run(&original, &finish(&old)).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store.finish_run(&current, &finish(&old)).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store
            .report_attempt_usage(
                &supertag_control_plane::AttemptAccess::new(&original, &old),
                &ReportAttemptUsageRequest {
                    sequence: 1,
                    ..Default::default()
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(
        store
            .claim_run(&current, "claim-reserved")
            .await
            .unwrap()
            .is_none()
    );
    let reclaimed = claim_identity(
        &store
            .claim_run(&current, "reclaim-reserved")
            .await
            .unwrap()
            .unwrap(),
    );
    assert_eq!(reclaimed.run_id, reserved.run_id);
    assert_ne!(reclaimed.attempt_id, pending.attempt_id);
    assert!(
        store
            .claim_run(&current, "wait-on-session")
            .await
            .unwrap()
            .is_none()
    );

    let mut decision = ResolveAttemptRequest {
        run_id: old.run_id.clone(),
        attempt_id: old.attempt_id.clone(),
        operation_id: "recover-replaced-attempt".into(),
        decision: AttemptDecision::Failed.into(),
        evidence: "Verified original process exited".into(),
        confirmed_stopped: false,
    };
    assert!(matches!(
        store.resolve_attempt("operator:alice", &decision).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    decision.confirmed_stopped = true;
    let resolution = store
        .resolve_attempt("operator:alice", &decision)
        .await
        .unwrap();
    assert_eq!(
        store.get_attempt_resolution(&current, &old).await.unwrap(),
        Some(resolution)
    );
    assert!(matches!(
        store.get_attempt_resolution(&original, &old).await,
        Err(StoreError::PermissionDenied)
    ));
    let next = claim_identity(
        &store
            .claim_run(&current, "wait-on-session")
            .await
            .unwrap()
            .unwrap(),
    );
    assert_eq!(next.run_id, following.run_id);
    store.start_run(&current, &start(&next)).await.unwrap();

    let revoked = store.revoke_host(&joined.host_id).await.unwrap();
    assert!(revoked.revoked);
    assert_eq!(revoked.generation, replacement.generation + 1);
    assert_eq!(store.revoke_host(&joined.host_id).await.unwrap(), revoked);
    assert_eq!(authenticated(&store, &winner.token_digest).await, None);
    assert!(matches!(
        store
            .register_host(&joined.host_id, "third-incarnation")
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store.finish_run(&current, &finish(&next)).await,
        Err(StoreError::PermissionDenied)
    ));
    assert_eq!(
        store.get_run(&next.run_id).await.unwrap().state(),
        RunState::Uncertain
    );
    assert_eq!(
        store.get_run(&reclaimed.run_id).await.unwrap().state(),
        RunState::Queued
    );

    let token = digest("private-local-bootstrap");
    assert_eq!(
        store.seed_host("local", &token).await.unwrap().generation,
        0
    );
    let local = store
        .register_host("local", "local-incarnation")
        .await
        .unwrap();
    assert_eq!(store.seed_host("local", &token).await.unwrap(), local);
    assert!(matches!(
        store.seed_host("local", &digest("changed")).await,
        Err(StoreError::Conflict(_))
    ));
    let revoked_local = store.revoke_host("local").await.unwrap();
    assert_eq!(
        store.seed_host("local", &token).await.unwrap(),
        revoked_local
    );
    store.close().await;
}

/// A Gateway seeded with credential A, then B by another deployment of the same database, is
/// seeded with A again when the deployment moves back: A becomes its current credential as a new
/// revision. A digest another enrollee or an Auth Key holds is still refused.
async fn gateway_reseed_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    let laptop = digest("laptop gateway");
    let hosted = digest("hosted gateway");
    store
        .seed_enrollment(Role::Gateway, "local", &laptop)
        .await
        .unwrap();
    store
        .seed_enrollment(Role::Gateway, "local", &hosted)
        .await
        .unwrap();
    assert!(store.resolve_credential(&laptop).await.unwrap().is_none());
    store
        .seed_enrollment(Role::Gateway, "local", &laptop)
        .await
        .unwrap();
    let resolved = store.resolve_credential(&laptop).await.unwrap().unwrap();
    assert_eq!(resolved.role, PrincipalRole::Gateway as i32);
    assert_eq!(resolved.name, "local");
    assert!(store.resolve_credential(&hosted).await.unwrap().is_none());
    store
        .seed_enrollment(Role::Gateway, "local", &laptop)
        .await
        .unwrap();
    store
        .seed_enrollment(Role::Gateway, "local", &hosted)
        .await
        .unwrap();
    assert!(store.resolve_credential(&hosted).await.unwrap().is_some());

    let other = digest("other gateway");
    store
        .seed_enrollment(Role::Gateway, "other", &other)
        .await
        .unwrap();
    let key = digest("edge gateway key");
    store
        .create_auth_key(
            "operator:local",
            &CreateAuthKeyRequest {
                name: "edge".into(),
                role: PrincipalRole::Gateway.into(),
                operation_id: "edge-key".into(),
                key_digest: key.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    for (taken, what) in [(&other, "another enrollee's"), (&key, "an Auth Key's")] {
        let error = store
            .seed_enrollment(Role::Gateway, "local", taken)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, StoreError::Conflict(message) if message.contains("already in use")),
            "{what} credential: {error}"
        );
    }
    assert!(store.resolve_credential(&hosted).await.unwrap().is_some());
    assert_eq!(
        store
            .resolve_credential(&other)
            .await
            .unwrap()
            .unwrap()
            .name,
        "other"
    );
    store.close().await;
}

#[tokio::test]
async fn sqlite_gateway_reseed_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("gateways.db").display()
    );
    gateway_reseed_contract(&url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_gateway_reseed_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_gateway_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { gateway_reseed_contract(url.as_str()).await })
                .await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL Gateway reseed contract failed");
}

#[tokio::test]
async fn sqlite_host_enrollment_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("hosts.db").display()
    );
    host_enrollment_contract(&url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_host_enrollment_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_host_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { host_enrollment_contract(url.as_str()).await })
                .await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL enrollment contract failed");
}
