//! Moving a Session to a named Worker Host: one Run in a fresh native conversation, checked
//! and started in one transaction, at most once per operation ID, with an absence that is final.
mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const BASE: i64 = 1_893_456_000_000;
const OPERATOR: &str = "operator:controller";

struct Host {
    authority: HostAuthority,
    harness: HarnessKind,
    profile: HarnessExecutionProfile,
}

impl Host {
    async fn new(store: &Store, id: &str, harness: HarnessKind) -> Self {
        let host = Self {
            authority: support::register_host(store, id).await,
            harness,
            profile: Default::default(),
        };
        host.report(store, 1).await;
        host
    }

    async fn report(&self, store: &Store, sequence: u64) {
        store
            .report_host(
                &self.authority,
                &ReportHostRequest {
                    sequence,
                    capacity: 1,
                    available_slots: 1,
                    readiness: HostReadiness::Ready.into(),
                    harness_kind: self.harness.into(),
                    execution_profile: Some(self.profile.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    /// Claims and starts the next Run it may take.
    async fn claim(&self, store: &Store) -> Option<(Assignment, InspectAttemptRequest)> {
        let assignment = store
            .claim_run_with_sources(
                &self.authority,
                &Uuid::new_v4().to_string(),
                (&[], &[]),
                self.harness,
                &[],
                Some(&self.profile),
            )
            .await
            .unwrap()?;
        let attempt = InspectAttemptRequest {
            run_id: assignment.run.as_ref().unwrap().run_id.clone(),
            attempt_id: assignment.attempt_id.clone(),
            lease_token: assignment.lease_token.clone(),
        };
        store
            .start_run(
                &self.authority,
                &StartRunRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                },
            )
            .await
            .unwrap();
        Some((assignment, attempt))
    }

    async fn finish(
        &self,
        store: &Store,
        attempt: &InspectAttemptRequest,
        succeeded: bool,
        conversation: Option<&str>,
    ) {
        let reference = conversation.map(|text| CheckpointReference {
            harness: "claude-code".into(),
            format: "claude-agent-sdk-v2".into(),
            byte_length: text.len() as u64,
            sha256: format!("{:x}", Sha256::digest(text)),
        });
        if let Some(reference) = &reference {
            let request = CommitCheckpointRequest {
                attempt: Some(attempt.clone()),
                reference: Some(reference.clone()),
            };
            store
                .reserve_checkpoint(&self.authority, &request)
                .await
                .unwrap();
            store
                .commit_checkpoint(&self.authority, &request)
                .await
                .unwrap();
        }
        store
            .finish_run(
                &self.authority,
                &FinishRunRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                    result: if succeeded { "Done" } else { "usage limit" }.into(),
                    succeeded,
                    checkpoint_sha256: reference.map(|reference| reference.sha256),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    async fn turn(&self, store: &Store, run: &str, succeeded: bool, conversation: Option<&str>) {
        let (_, attempt) = self.claim(store).await.expect("a Run to claim");
        assert_eq!(attempt.run_id, run);
        self.finish(store, &attempt, succeeded, conversation).await;
    }
}

async fn submit(store: &Store, tag: &str, session: &str) -> String {
    store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Change the code".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .run_id
}

fn route(
    operation: &str,
    session: &str,
    expected: &str,
    target_host: &str,
) -> StartSessionRouteRequest {
    StartSessionRouteRequest {
        operation_id: operation.into(),
        session_id: session.into(),
        expected_run_id: expected.into(),
        target_host: target_host.into(),
        conversation: NativeConversation::Fresh.into(),
        prompt: "Continue the change".into(),
    }
}

async fn observe(store: &Store, operation: &str, fence: bool) -> SessionRouteObservation {
    store
        .get_session_route(
            OPERATOR,
            &GetSessionRouteRequest {
                operation_id: operation.into(),
                fence,
            },
        )
        .await
        .unwrap()
}

async fn runs(store: &Store, session: &str) -> usize {
    store
        .list_runs(
            OPERATOR,
            &ListRunsRequest {
                session_id: session.into(),
                limit: 100,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .runs
        .len()
}

/// The refusal's reason; the request must have changed nothing.
async fn refusal(store: &Store, request: &StartSessionRouteRequest) -> String {
    let before = runs(store, &request.session_id).await;
    let error = store
        .start_session_route(OPERATOR, request)
        .await
        .expect_err("a refused route");
    assert_eq!(runs(store, &request.session_id).await, before);
    assert_eq!(
        observe(store, &request.operation_id, false).await.state(),
        SessionRouteState::Unknown,
        "a refusal leaves the operation ID free: {error}"
    );
    error.to_string()
}

async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let source = clock.clone();
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || source.load(Ordering::SeqCst))
}

async fn exercise(url: &str) {
    let clock = Arc::new(AtomicI64::new(BASE));
    let store = open(url, &clock).await;
    for (tag, harness) in [
        ("lead", HarnessKind::ClaudeCode),
        ("coder", HarnessKind::Codex),
    ] {
        store
            .put_tag_spec(PutTagRequest {
                tag_id: tag.into(),
                instructions: "Change the code".into(),
                harness_kind: harness.into(),
                allowed_actions: vec!["files:read".into()],
                ..Default::default()
            })
            .await
            .unwrap();
    }
    let plain = Host::new(&store, "plain", HarnessKind::ClaudeCode).await;
    let mac = Host::new(&store, "mac", HarnessKind::ClaudeCode).await;
    let codex = Host::new(&store, "codex", HarnessKind::Codex).await;

    // The host's own account: a turn with native memory, which leaves a native conversation.
    let first = submit(&store, "lead", "feature").await;
    let queued = refusal(&store, &route("early", "feature", &first, "mac")).await;
    assert!(queued.contains("has not finished"), "{queued}");
    let (assignment, attempt) = mac.claim(&store).await.unwrap();
    assert_eq!(assignment.run.as_ref().unwrap().target_host, "");
    assert!(assignment.native_memory.is_some());
    let running = refusal(&store, &route("early", "feature", &first, "mac")).await;
    assert!(running.contains("has not finished"), "{running}");
    mac.finish(&store, &attempt, true, Some("account A conversation"))
        .await;

    for (mut request, reason) in [
        (
            route("r", "feature", &first, "unknown"),
            "at target unknown",
        ),
        (route("r", "feature", &first, "Not-A-Name"), "Worker Host"),
        (route("r", "other", &first, "mac"), "no such Run"),
        (route("r", "feature", "missing", "mac"), "no such Run"),
        (route("", "feature", &first, "mac"), "operation ID"),
    ] {
        if request.operation_id.is_empty() {
            let error = store.start_session_route(OPERATOR, &request).await;
            assert!(error.unwrap_err().to_string().contains(reason));
            continue;
        }
        let refused = refusal(&store, &request).await;
        assert!(refused.contains(reason), "{refused}");
        // Without the explicit authorization of a new conversation, nothing is looked up at all.
        request.conversation = NativeConversation::Unspecified.into();
        let refused = refusal(&store, &request).await;
        assert!(
            refused.contains("new native conversation") || refused.contains(reason),
            "{refused}"
        );
    }
    let mut resume = route("r", "feature", &first, "mac");
    resume.conversation = NativeConversation::Unspecified.into();
    assert!(refusal(&store, &resume).await.contains("authorization"));
    // Only operators start or query a route.
    for principal in ["client:laptop", "user:ada", "host:mac", "gateway:edge"] {
        assert!(matches!(
            store
                .start_session_route(principal, &route("r", "feature", &first, "mac"))
                .await,
            Err(StoreError::PermissionDenied)
        ));
        for fence in [false, true] {
            assert!(matches!(
                store
                    .get_session_route(
                        principal,
                        &GetSessionRouteRequest {
                            operation_id: "r".into(),
                            fence
                        }
                    )
                    .await,
                Err(StoreError::PermissionDenied)
            ));
        }
    }
    // The target must support the harness. Codex also supports continuation.
    let codex_run = submit(&store, "coder", "codex-session").await;
    codex.turn(&store, &codex_run, true, None).await;
    let refused = refusal(&store, &route("r", "codex-session", &codex_run, "mac")).await;
    assert!(refused.contains("at target mac"), "{refused}");
    let moved = store
        .start_session_route(
            OPERATOR,
            &route("codex-move", "codex-session", &codex_run, "codex"),
        )
        .await
        .unwrap();
    codex.turn(&store, &moved.run_id, true, None).await;

    // Two different operations and a repeat of one race for the same expected Run: one starts.
    let request = route("op-1", "feature", &first, "mac");
    let rival = route("op-rival", "feature", &first, "mac");
    let (one, two, other) = tokio::join!(
        store.start_session_route(OPERATOR, &request),
        store.start_session_route(OPERATOR, &request),
        store.start_session_route(OPERATOR, &rival),
    );
    assert_eq!(
        runs(&store, "feature").await,
        2,
        "exactly one route started"
    );
    let (request, receipt) = match other {
        Ok(receipt) => {
            for loser in [one, two] {
                assert!(loser.unwrap_err().to_string().contains("no longer"));
            }
            (rival, receipt)
        }
        Err(loser) => {
            assert!(loser.to_string().contains("no longer"), "{loser}");
            let receipt = one.unwrap();
            assert_eq!(two.unwrap(), receipt);
            (request, receipt)
        }
    };
    assert_eq!(receipt.operation_id, request.operation_id);
    assert_eq!(receipt.session_id, "feature");
    assert_eq!(receipt.target_host, request.target_host);
    assert_eq!(receipt.conversation(), NativeConversation::Fresh);
    assert_eq!(receipt.expected_run_id, first);
    assert!(!receipt.not_carried.is_empty() && !receipt.carried.is_empty());

    // Only a host matching the target takes it, with no native conversation and no native memory.
    assert!(plain.claim(&store).await.is_none());
    let (assignment, attempt) = mac.claim(&store).await.unwrap();
    let run = assignment.run.unwrap();
    assert_eq!(run.run_id, receipt.run_id);
    assert_eq!(run.target_host, request.target_host);
    assert!(assignment.native_memory.is_none());
    let checkpoint = store
        .get_checkpoint(&mac.authority, &attempt)
        .await
        .unwrap();
    assert!(checkpoint.reference.is_none(), "{checkpoint:?}");
    mac.finish(&store, &attempt, true, Some("account B conversation"))
        .await;

    // The next turn stays on the host and resumes the new conversation.
    let next = submit(&store, "lead", "feature").await;
    assert!(plain.claim(&store).await.is_none());
    let (assignment, attempt) = mac.claim(&store).await.unwrap();
    assert_eq!(attempt.run_id, next);
    assert_eq!(assignment.run.unwrap().target_host, request.target_host);
    let checkpoint = store
        .get_checkpoint(&mac.authority, &attempt)
        .await
        .unwrap();
    assert_eq!(
        checkpoint.reference.unwrap().sha256,
        format!("{:x}", Sha256::digest("account B conversation"))
    );
    mac.finish(
        &store,
        &attempt,
        true,
        Some("account B conversation, longer"),
    )
    .await;
    // Another Session of the Tag is untouched.
    let sibling = submit(&store, "lead", "sibling").await;
    let (assignment, attempt) = plain.claim(&store).await.unwrap();
    assert_eq!(attempt.run_id, sibling);
    assert_eq!(assignment.run.unwrap().target_host, "");
    plain.finish(&store, &attempt, true, None).await;

    // An ID that nothing used is unknown until a fence retires it, and absent for good after.
    assert_eq!(
        observe(&store, "never", false).await.state(),
        SessionRouteState::Unknown
    );
    let absent = observe(&store, "never", true).await;
    assert_eq!(absent.state(), SessionRouteState::Absent);
    assert!(absent.receipt.is_none());

    // The whole record survives a restart: dedup, the fence, and the binding.
    store.close().await;
    let store = open(url, &clock).await;
    assert_eq!(
        store.start_session_route(OPERATOR, &request).await.unwrap(),
        receipt,
        "a repeat returns the first receipt even though its expected Run is stale by now"
    );
    for fence in [false, true] {
        let started = observe(&store, &request.operation_id, fence).await;
        assert_eq!(started.state(), SessionRouteState::Started);
        assert_eq!(started.receipt.as_ref(), Some(&receipt));
        assert_eq!(
            observe(&store, "never", fence).await.state(),
            SessionRouteState::Absent
        );
    }
    let mut changed = request.clone();
    changed.prompt = "Something else".into();
    assert!(matches!(
        store.start_session_route(OPERATOR, &changed).await,
        Err(StoreError::Conflict(_))
    ));
    let late = store
        .start_session_route(OPERATOR, &route("never", "feature", &next, "mac"))
        .await
        .unwrap_err();
    assert!(late.to_string().contains("retired"), "{late}");
    let stale = refusal(&store, &route("stale", "feature", &first, "mac")).await;
    assert!(stale.contains("no longer"), "{stale}");
    let third = submit(&store, "lead", "feature").await;
    let (assignment, attempt) = mac.claim(&store).await.unwrap();
    assert_eq!(attempt.run_id, third);
    assert_eq!(assignment.run.unwrap().target_host, request.target_host);
    mac.finish(&store, &attempt, false, None).await;

    // A failed Run is asked again when the route gives no prompt; a successful one is not.
    let mut again = route("again", "feature", &third, "mac");
    again.prompt.clear();
    let again = store.start_session_route(OPERATOR, &again).await.unwrap();
    let run = store.get_run(&again.run_id).await.unwrap();
    assert!(run.prompt.ends_with("Change the code"), "{}", run.prompt);
    assert_eq!(run.target_host, "mac");
    mac.turn(&store, &again.run_id, true, None).await;
    let mut empty = route("empty", "feature", &again.run_id, "mac");
    empty.prompt.clear();
    assert!(refusal(&store, &empty).await.contains("give a prompt"));

    observation_races_start(&store, &mac).await;
    unsettled_sessions_are_refused(url, &store, &mac, &clock).await;
    work_sessions_keep_their_parent(&store, &mac).await;
    a_withdrawn_lane_waits(&store, &plain, &mac).await;
    store.close().await;

    // Recreate the experimental schema with an alias that matches a real host ID.
    // Upgrading must never translate it into permission to run on that host.
    let mut raw = sqlx::AnyConnection::connect(url).await.unwrap();
    for sql in [
        "DROP INDEX supertag_v2_environment_sessions",
        "ALTER TABLE supertag_v2_work_sessions DROP COLUMN environment_host",
        "ALTER TABLE supertag_v2_work_sessions DROP COLUMN environment",
        "ALTER TABLE supertag_v2_session_targets RENAME TO supertag_v2_session_credential_profiles",
        "ALTER TABLE supertag_v2_session_credential_profiles RENAME COLUMN target_host TO profile",
        "ALTER TABLE supertag_v2_session_routes RENAME COLUMN target_host TO profile",
        "ALTER TABLE supertag_v2_runs RENAME COLUMN target_host TO credential_profile",
        "UPDATE supertag_v2_schema SET version=180",
    ] {
        raw.execute(sql).await.unwrap();
    }
    raw.close().await.unwrap();
    let migrated = open(url, &clock).await;
    assert_eq!(
        migrated.get_run(&again.run_id).await.unwrap().target_host,
        ":unassigned:"
    );
    let blocked = submit(&migrated, "lead", "feature").await;
    assert_eq!(
        migrated.get_run(&blocked).await.unwrap().target_host,
        ":unassigned:"
    );
    assert!(mac.claim(&migrated).await.is_none());
    migrated.close().await;
}

/// A fence and a Start with the same ID, at once: whichever commits first decides, and both agree.
async fn observation_races_start(store: &Store, mac: &Host) {
    let mut outcomes = [0, 0];
    for round in 0..24 {
        let session = format!("race-{round}");
        let run = submit(store, "lead", &session).await;
        mac.turn(store, &run, true, None).await;
        let request = route(&format!("race-op-{round}"), &session, &run, "mac");
        let start = async {
            if round % 2 == 0 {
                tokio::task::yield_now().await;
            }
            store.start_session_route(OPERATOR, &request).await
        };
        let query = async {
            if round % 2 == 1 {
                tokio::task::yield_now().await;
            }
            observe(store, &request.operation_id, true).await
        };
        let (started, observed) = tokio::join!(start, query);
        match observed.state() {
            SessionRouteState::Absent => {
                outcomes[0] += 1;
                let refused = started.expect_err("nothing starts after an absent answer");
                assert!(refused.to_string().contains("retired"), "{refused}");
                assert!(store.start_session_route(OPERATOR, &request).await.is_err());
                assert_eq!(runs(store, &session).await, 1);
            }
            SessionRouteState::Started => {
                outcomes[1] += 1;
                let receipt = started.unwrap();
                assert_eq!(observed.receipt, Some(receipt.clone()));
                assert_eq!(runs(store, &session).await, 2);
                mac.turn(store, &receipt.run_id, true, None).await;
            }
            state => panic!("a fence never answers {state:?}"),
        }
    }
    assert!(
        outcomes.iter().all(|count| *count > 0),
        "both orders were exercised: {outcomes:?}"
    );
}

async fn unsettled_sessions_are_refused(
    url: &str,
    store: &Store,
    mac: &Host,
    clock: &Arc<AtomicI64>,
) {
    sqlx::any::install_default_drivers();
    let mut raw = sqlx::AnyConnection::connect(url).await.unwrap();
    let session = "unsettled";
    let run = submit(store, "lead", session).await;
    let (_, attempt) = mac.claim(store).await.unwrap();
    mac.finish(store, &attempt, false, None).await;
    let request = route("unsettled-op", session, &run, "mac");
    let attempt_id = &attempt.attempt_id;
    // Each state left behind by an Attempt whose outcome is not known, and how to clear it again.
    for (set, clear, reason) in [
        (
            format!("UPDATE supertag_v2_runs SET cleanup_pending=1 WHERE run_id='{run}'"),
            format!("UPDATE supertag_v2_runs SET cleanup_pending=0 WHERE run_id='{run}'"),
            "not known to have stopped",
        ),
        (
            format!("UPDATE supertag_v2_runs SET cleanup_observed=0 WHERE run_id='{run}'"),
            format!("UPDATE supertag_v2_runs SET cleanup_observed=1 WHERE run_id='{run}'"),
            "stopped cleanly",
        ),
        (
            format!(
                "UPDATE supertag_v2_runs SET cleanup_failure='[\"process\"]' WHERE run_id='{run}'"
            ),
            format!("UPDATE supertag_v2_runs SET cleanup_failure=NULL WHERE run_id='{run}'"),
            "stopped cleanly",
        ),
        (
            format!("UPDATE supertag_v2_runs SET halt_requeue=1 WHERE run_id='{run}'"),
            format!("UPDATE supertag_v2_runs SET halt_requeue=0 WHERE run_id='{run}'"),
            "has not ended",
        ),
        (
            format!(
                "INSERT INTO supertag_v2_effect_receipts (tag_id,idempotency_key,fingerprint,operation,state,run_id,attempt_id,started_at_ms) VALUES ('lead','k','f','post',1,'{run}','{attempt_id}',1)"
            ),
            "DELETE FROM supertag_v2_effect_receipts WHERE idempotency_key='k'".into(),
            "external write",
        ),
        (
            format!(
                "INSERT INTO supertag_v2_approvals (approval_id,run_id,attempt_id,tag_id,session_id,action,resource,canonical_arguments_json,arguments_digest,rule_digest,summary,operator_ids,state,requested_at_ms,requested_order) VALUES ('a','{run}','{attempt_id}','lead','{session}','x','y','{{}}','d','r','s','[]',1,1,999999)"
            ),
            "DELETE FROM supertag_v2_approvals WHERE approval_id='a'".into(),
            "approval decision",
        ),
        (
            format!(
                "UPDATE supertag_v2_session_inputs SET kind=2, offer_state=5, offer_run_id='{run}', offer_attempt_id='{attempt_id}' WHERE admitted_run_id='{run}'"
            ),
            format!(
                "UPDATE supertag_v2_session_inputs SET offer_state=NULL, offer_run_id=NULL, offer_attempt_id=NULL WHERE admitted_run_id='{run}'"
            ),
            "unknown delivery",
        ),
    ] {
        let changed = raw.execute(sqlx::raw_sql(&set.clone())).await;
        assert_eq!(
            changed
                .unwrap_or_else(|error| panic!("{set}: {error}"))
                .rows_affected(),
            1,
            "{set}"
        );
        let refused = refusal(store, &request).await;
        assert!(refused.contains(reason), "{reason}: {refused}");
        raw.execute(sqlx::raw_sql(&clear)).await.unwrap();
    }
    raw.close().await.unwrap();
    store.start_session_route(OPERATOR, &request).await.unwrap();
    let (_, attempt) = mac.claim(store).await.unwrap();
    let routed = attempt.run_id.clone();

    // The routed Attempt's lease lapses with nobody to confirm it stopped: an unknown outcome.
    clock.fetch_add(60 * 60 * 1000, Ordering::SeqCst);
    mac.report(store, 100).await;
    store.sweep_expired_attempts().await.unwrap();
    let refused = refusal(store, &route("lost", session, &routed, "mac")).await;
    assert!(refused.contains("unknown outcome"), "{refused}");
    store
        .resolve_attempt(
            OPERATOR,
            &ResolveAttemptRequest {
                operation_id: "resolve-lost".into(),
                run_id: routed.clone(),
                attempt_id: attempt.attempt_id.clone(),
                decision: AttemptDecision::Failed.into(),
                evidence: "The process is gone".into(),
                confirmed_stopped: true,
            },
        )
        .await
        .unwrap();
    // An operator settled it, so the Session can move again: failure recovery.
    let recovered = store
        .start_session_route(OPERATOR, &route("recovered", session, &routed, "mac"))
        .await
        .unwrap();
    // A person cancels it: nothing restarts what a person stopped.
    store
        .cancel_run_as(OPERATOR, &recovered.run_id)
        .await
        .unwrap();
    let refused = refusal(
        store,
        &route("cancelled", session, &recovered.run_id, "mac"),
    )
    .await;
    assert!(refused.contains("cancelled"), "{refused}");
}

/// A Work Session keeps its parent, its place, and its report when it moves.
async fn work_sessions_keep_their_parent(store: &Store, mac: &Host) {
    let parent = submit(store, "lead", "parent").await;
    let (_, attempt) = mac.claim(store).await.unwrap();
    assert_eq!(attempt.run_id, parent);
    let started = store
        .start_work_session(
            &AttemptAccess::new(&mac.authority, &attempt),
            &StartWorkSessionRequest {
                operation_id: "work".into(),
                title: "Fix the parser".into(),
                instruction: "Fix the parser".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    mac.finish(store, &attempt, true, None).await;
    mac.turn(store, &started.latest_run_id, false, None).await;
    let session = started.work_session_id;
    let mut request = route("work-route", &session, &started.latest_run_id, "mac");
    request.prompt.clear();
    let receipt = store.start_session_route(OPERATOR, &request).await.unwrap();
    let moved = store.get_work_session(OPERATOR, &session).await.unwrap();
    assert_eq!(moved.latest_run_id, receipt.run_id);
    assert_eq!(moved.starter_run_id, parent);
    let run = store.get_run(&receipt.run_id).await.unwrap();
    assert!(run.prompt.ends_with("Fix the parser"), "{}", run.prompt);
    // The failed turn's report and the moved turn are both queued; the moved one runs on the
    // host, and its result reaches the parent as any Work Session's does.
    for _ in 0..2 {
        let (assignment, attempt) = mac.claim(store).await.unwrap();
        let run = assignment.run.unwrap();
        assert_eq!(
            run.target_host,
            if run.session_id == session { "mac" } else { "" }
        );
        mac.finish(store, &attempt, true, None).await;
    }
    let done = store.get_work_session(OPERATOR, &session).await.unwrap();
    assert_eq!(done.latest_run_state(), RunState::Succeeded);
    mac.turn(store, &done.report_run_id.unwrap(), true, None)
        .await;
    store
        .close_work_session(
            OPERATOR,
            &CloseWorkSessionRequest {
                work_session_id: session.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let refused = refusal(store, &route("closed", &session, &receipt.run_id, "mac")).await;
    assert!(refused.contains("closed"), "{refused}");
}

/// A bound Session waits for its lane, and never runs on a host's own sign-in.
async fn a_withdrawn_lane_waits(store: &Store, plain: &Host, mac: &Host) {
    let run = submit(store, "lead", "withdrawn").await;
    mac.turn(store, &run, true, None).await;
    let receipt = store
        .start_session_route(OPERATOR, &route("withdrawn", "withdrawn", &run, "mac"))
        .await
        .unwrap();
    let without = Host {
        authority: mac.authority.clone(),
        harness: HarnessKind::Codex,
        profile: Default::default(),
    };
    without.report(store, 200).await;
    plain.report(store, 200).await;
    assert!(without.claim(store).await.is_none());
    assert!(plain.claim(store).await.is_none());
    let waiting = store.diagnose_run_placement(&receipt.run_id).await.unwrap();
    assert!(!waiting.requirement.is_empty(), "{waiting:?}");
    mac.report(store, 201).await;
    mac.turn(store, &receipt.run_id, true, None).await;
}

#[tokio::test]
async fn sqlite_session_routes_contract() {
    let dir = tempfile::tempdir().unwrap();
    exercise(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("routes.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_session_routes_contract() {
    let path =
        std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("test database file");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_session_routes_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { exercise(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
