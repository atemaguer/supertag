mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sqlx::{Connection, Executor, Row};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const BASE: i64 = 1_893_456_000_000;
const OPERATOR: &str = "operator:alice";

fn create(id: &str) -> CreateProjectRequest {
    CreateProjectRequest {
        project_id: id.into(),
        operation_id: format!("create-{id}"),
        owner_tag_id: "owner".into(),
        outcome: "Deliver a tested change".into(),
        ongoing: false,
        deadline_ms: None,
        budget_limit_minor: None,
        budget_currency: None,
        runtime_actions: None,
        notification_run_id: None,
        ..Default::default()
    }
}

fn action(id: &str, operation: &str) -> ProjectActionRequest {
    ProjectActionRequest {
        project_id: id.into(),
        operation_id: operation.into(),
        reason: String::new(),
    }
}

async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let clock = Arc::clone(clock);
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || clock.load(Ordering::SeqCst))
}

async fn claim_start(
    store: &Store,
    host: &HostAuthority,
    expected_run: &str,
) -> InspectAttemptRequest {
    let claim = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.run.as_ref().unwrap().run_id, expected_run);
    let identity = InspectAttemptRequest {
        run_id: expected_run.into(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: identity.run_id.clone(),
                attempt_id: identity.attempt_id.clone(),
                lease_token: identity.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    identity
}

fn finish(identity: &InspectAttemptRequest, signal: ProjectSignal) -> FinishRunRequest {
    FinishRunRequest {
        failure_detail: vec![],
        waiting_approval_ids: vec![],
        artifacts: vec![],
        workspace_delivery: None,
        run_id: identity.run_id.clone(),
        attempt_id: identity.attempt_id.clone(),
        lease_token: identity.lease_token.clone(),
        result: "Verified result".into(),
        succeeded: true,
        project_signal: signal as i32,
        checkpoint_sha256: None,
        quiet: false,
    }
}

async fn assert_no_claim(store: &Store, host: &HostAuthority) {
    assert!(
        store
            .claim_run(host, &Uuid::new_v4().to_string())
            .await
            .unwrap()
            .is_none()
    );
}

async fn seed_v3(url: &str) {
    sqlx::any::install_default_drivers();
    let mut connection = sqlx::AnyConnection::connect(url).await.unwrap();
    let migrations = if url.starts_with("sqlite:") {
        [
            include_str!("../migrations/sqlite/0001_initial.sql"),
            include_str!("../migrations/sqlite/0002_connector_outbox.sql"),
            include_str!("../migrations/sqlite/0003_execution_authority.sql"),
        ]
    } else {
        [
            include_str!("../migrations/postgresql/0001_initial.sql"),
            include_str!("../migrations/postgresql/0002_connector_outbox.sql"),
            include_str!("../migrations/postgresql/0003_execution_authority.sql"),
        ]
    };
    for migration in migrations {
        sqlx::raw_sql(migration)
            .execute(&mut connection)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO supertag_v2_tags (tag_id,instructions,allowed_actions,revision) VALUES ('prior','Original instructions','[]',1)").execute(&mut connection).await.unwrap();
    connection.close().await.unwrap();
}

async fn contract(url: String) {
    seed_v3(&url).await;
    let clock = Arc::new(AtomicI64::new(BASE));
    let store = open(&url, &clock).await;
    let host = support::register_host(&store, "worker").await;
    store
        .put_tag("owner", "Inspect the result", vec!["files:read".into()])
        .await
        .unwrap();

    let store = review_lifecycle(&url, &clock, &host, store).await;
    let deadline_run = budget_and_deadline(&url, &clock, &host, store).await;
    let unknown_attempt = idle_and_unstarted_claims(&url, &clock, &host).await;
    pause_and_recovery(&url, &clock, &host).await;
    audit_projects(&url, &clock, &deadline_run, &unknown_attempt).await;
}

async fn review_lifecycle(
    url: &str,
    clock: &Arc<AtomicI64>,
    host: &HostAuthority,
    store: Store,
) -> Store {
    let request = create("finite");
    let (one, two) = tokio::join!(
        store.create_project(OPERATOR, &request),
        store.create_project(OPERATOR, &request)
    );
    let project = one.unwrap();
    assert_eq!(project, two.unwrap());
    assert_eq!(project.status, ProjectStatus::Working as i32);
    let starting = store.get_run(&project.starting_run_id).await.unwrap();
    assert_eq!(starting.state, RunState::Queued as i32);
    assert_eq!(starting.session_id, project.session_id);
    assert_eq!(starting.allowed_actions, ["files:read"]);
    let mut changed = request.clone();
    changed.outcome = "Different work".into();
    assert!(matches!(
        store.create_project(OPERATOR, &changed).await,
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.create_project("host:forged", &request).await,
        Err(StoreError::PermissionDenied)
    ));
    store.close().await;

    let store = open(url, clock).await;
    assert_eq!(
        store.create_project(OPERATOR, &request).await.unwrap(),
        project
    );
    let paused = store
        .pause_project(OPERATOR, &action("finite", "pause"))
        .await
        .unwrap();
    assert_eq!(paused.paused_at_ms, Some(BASE));
    assert_eq!(
        store
            .pause_project(OPERATOR, &action("finite", "pause"))
            .await
            .unwrap(),
        paused
    );
    assert_no_claim(&store, host).await;
    // A paused Project cannot starve unrelated runnable work.
    let direct = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "owner".into(),
                session_id: "direct".into(),
                operation_id: "direct".into(),
                prompt: "Independent run".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let direct_attempt = claim_start(&store, host, &direct.run_id).await;
    store
        .finish_run(host, &finish(&direct_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    let resumed = store
        .resume_project(OPERATOR, &action("finite", "resume"))
        .await
        .unwrap();
    assert!(resumed.paused_at_ms.is_none());
    assert_eq!(
        store
            .resume_project(OPERATOR, &action("finite", "resume"))
            .await
            .unwrap(),
        resumed
    );
    let running = claim_start(&store, host, &project.starting_run_id).await;
    // Pause during execution leaves this exact Attempt running.
    store
        .pause_project(OPERATOR, &action("finite", "pause-running"))
        .await
        .unwrap();
    assert_eq!(
        store.get_run(&running.run_id).await.unwrap().state,
        RunState::Running as i32
    );
    let ready = finish(&running, ProjectSignal::ReadyForReview);
    store.finish_run(host, &ready).await.unwrap();
    assert_eq!(
        store
            .get_project("operator:local", "finite")
            .await
            .unwrap()
            .status,
        ProjectStatus::ReadyForReview as i32
    );
    store
        .resume_project(OPERATOR, &action("finite", "resume-review"))
        .await
        .unwrap();
    let rejected = store
        .review_project(
            OPERATOR,
            &ReviewProjectRequest {
                project_id: "finite".into(),
                operation_id: "changes".into(),
                approved: false,
                feedback: "Add failure coverage".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(rejected.status, ProjectStatus::Working as i32);
    let cancelled = store
        .cancel_project(OPERATOR, &action("finite", "cancel"))
        .await
        .unwrap();
    assert_eq!(cancelled.status, ProjectStatus::Cancelled as i32);
    assert_eq!(
        store
            .cancel_project(OPERATOR, &action("finite", "cancel"))
            .await
            .unwrap(),
        cancelled
    );
    assert_no_claim(&store, host).await;
    assert!(matches!(
        store
            .submit_run(
                OPERATOR,
                &SubmitRunRequest {
                    output_policy: None,
                    execution_limits: None,
                    tag_id: "owner".into(),
                    session_id: project.session_id,
                    operation_id: "closed-bypass".into(),
                    prompt: "Cannot escape the closed Project".into(),
                    input_artifacts: vec![],
                }
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    let mut ongoing_input = create("ongoing");
    ongoing_input.ongoing = true;
    let ongoing = store
        .create_project(OPERATOR, &ongoing_input)
        .await
        .unwrap();
    let identity = claim_start(&store, host, &ongoing.starting_run_id).await;
    assert!(matches!(
        store
            .finish_run(host, &finish(&identity, ProjectSignal::Completed))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert_eq!(
        store.get_run(&identity.run_id).await.unwrap().state,
        RunState::Running as i32
    );
    store
        .finish_run(host, &finish(&identity, ProjectSignal::ReadyForReview))
        .await
        .unwrap();
    let approval = ReviewProjectRequest {
        project_id: "ongoing".into(),
        operation_id: "approve".into(),
        approved: true,
        feedback: String::new(),
    };
    let completed = store.review_project(OPERATOR, &approval).await.unwrap();
    assert_eq!(completed.status, ProjectStatus::Completed as i32);
    assert_eq!(
        store.review_project(OPERATOR, &approval).await.unwrap(),
        completed
    );

    let finite = store
        .create_project(OPERATOR, &create("owner-completion"))
        .await
        .unwrap();
    let identity = claim_start(&store, host, &finite.starting_run_id).await;
    let completion = finish(&identity, ProjectSignal::Completed);
    store.finish_run(host, &completion).await.unwrap();
    assert_eq!(
        store
            .get_project("operator:local", &finite.project_id)
            .await
            .unwrap()
            .status,
        ProjectStatus::Completed as i32
    );
    assert_eq!(
        store.finish_run(host, &completion).await.unwrap().state,
        RunState::Succeeded as i32
    );

    store
}

async fn budget_and_deadline(
    url: &str,
    clock: &Arc<AtomicI64>,
    host: &HostAuthority,
    store: Store,
) -> String {
    let mut budget_input = create("budget");
    budget_input.ongoing = true;
    budget_input.budget_limit_minor = Some(1_000);
    budget_input.budget_currency = Some("USD".into());
    let budget = store.create_project(OPERATOR, &budget_input).await.unwrap();
    let identity = claim_start(&store, host, &budget.starting_run_id).await;
    let mut usage = ReportAttemptUsageRequest {
        sequence: 1,
        amount_minor: Some(500),
        currency: Some("USD".into()),
        estimated: false,
        native_usage: None,
    };
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &identity),
            &usage,
        )
        .await
        .unwrap();
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &identity),
            &usage,
        )
        .await
        .unwrap();
    let mut conflict = usage.clone();
    conflict.amount_minor = Some(501);
    assert!(matches!(
        store
            .report_attempt_usage(
                &supertag_control_plane::AttemptAccess::new(host, &identity),
                &conflict
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    let forged = InspectAttemptRequest {
        lease_token: "forged".into(),
        ..identity.clone()
    };
    assert!(matches!(
        store
            .report_attempt_usage(
                &supertag_control_plane::AttemptAccess::new(host, &forged),
                &usage
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    usage.sequence = 2;
    usage.amount_minor = Some(700);
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &identity),
            &usage,
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .get_project("operator:local", "budget")
            .await
            .unwrap()
            .reported_spend_minor,
        Some(700)
    );
    usage.sequence = 3;
    usage.amount_minor = Some(1_200);
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &identity),
            &usage,
        )
        .await
        .unwrap();
    let exhausted = store.get_project("operator:local", "budget").await.unwrap();
    assert_eq!(exhausted.reported_spend_minor, Some(1_200));
    assert_eq!(exhausted.status, ProjectStatus::Working as i32);
    assert_eq!(
        store
            .renew_attempt(host, &identity)
            .await
            .unwrap()
            .valid_for_ms,
        30_000,
        "reported budget exhaustion does not revoke running authority"
    );
    assert_eq!(
        store.get_run(&identity.run_id).await.unwrap().state,
        RunState::Running as i32
    );
    assert!(matches!(
        store
            .submit_run(
                OPERATOR,
                &SubmitRunRequest {
                    output_policy: None,
                    execution_limits: None,
                    tag_id: "owner".into(),
                    session_id: budget.session_id.clone(),
                    operation_id: "over-budget".into(),
                    prompt: "More work".into(),
                    input_artifacts: vec![],
                }
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    store
        .finish_run(host, &finish(&identity, ProjectSignal::Progress))
        .await
        .unwrap();
    assert_eq!(
        store
            .get_project("operator:local", "budget")
            .await
            .unwrap()
            .status,
        ProjectStatus::Limited as i32
    );
    store.close().await;

    let store = open(url, clock).await;
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &identity),
            &usage,
        )
        .await
        .unwrap(); // Exact durable evidence replay after settlement.
    let limited = store
        .pause_project(OPERATOR, &action("budget", "pause-limited"))
        .await
        .unwrap();
    let raise = SetProjectLimitsRequest {
        project_id: "budget".into(),
        operation_id: "raise".into(),
        budget_limit_minor: Some(2_000),
        expected_revision: Some(limited.revision),
        ..Default::default()
    };
    let resumed = store.set_project_limits(OPERATOR, &raise).await.unwrap();
    assert_eq!(resumed.status, ProjectStatus::Working as i32);
    assert_eq!(resumed.paused_at_ms, Some(BASE));
    assert_no_claim(&store, host).await;
    assert_eq!(
        store.set_project_limits(OPERATOR, &raise).await.unwrap(),
        resumed
    );
    let stale = SetProjectLimitsRequest {
        operation_id: "stale-revision".into(),
        budget_limit_minor: Some(3_000),
        ..raise
    };
    assert!(matches!(
        store.set_project_limits(OPERATOR, &stale).await,
        Err(StoreError::Conflict(_))
    ));
    store
        .cancel_project(OPERATOR, &action("budget", "end-budget"))
        .await
        .unwrap();

    let mut deadline_input = create("deadline");
    deadline_input.ongoing = true;
    deadline_input.deadline_ms = Some(BASE + 120_000);
    let deadline = store
        .create_project(OPERATOR, &deadline_input)
        .await
        .unwrap();
    let identity = claim_start(&store, host, &deadline.starting_run_id).await;
    for elapsed in [20_000, 40_000, 60_000, 80_000, 100_000, 120_000] {
        clock.store(BASE + elapsed, Ordering::SeqCst);
        assert!(
            store
                .renew_attempt(host, &identity)
                .await
                .unwrap()
                .valid_for_ms
                > 0
        );
    }
    store.sweep_projects().await.unwrap();
    assert_eq!(
        store.get_run(&identity.run_id).await.unwrap().state,
        RunState::Running as i32
    );
    assert!(matches!(
        store
            .submit_run(
                OPERATOR,
                &SubmitRunRequest {
                    output_policy: None,
                    execution_limits: None,
                    tag_id: "owner".into(),
                    session_id: deadline.session_id.clone(),
                    operation_id: "past-deadline".into(),
                    prompt: "New work".into(),
                    input_artifacts: vec![],
                }
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    for (elapsed, expected_authority) in [(140_000, 30_000), (160_000, 20_000), (179_999, 1)] {
        clock.store(BASE + elapsed, Ordering::SeqCst);
        assert_eq!(
            store
                .renew_attempt(host, &identity)
                .await
                .unwrap()
                .valid_for_ms,
            expected_authority
        );
    }
    // Finish arrives exactly when the capped lease expires. The Project stop
    // wins over generic lease uncertainty, and this receipt confirms cleanup.
    clock.store(BASE + 180_000, Ordering::SeqCst);
    let after_cancel = store
        .finish_run(host, &finish(&identity, ProjectSignal::Progress))
        .await
        .unwrap();
    assert_eq!(after_cancel.state, RunState::Cancelled as i32);
    assert!(after_cancel.result.is_none());
    assert_eq!(
        store
            .get_project("operator:local", "deadline")
            .await
            .unwrap()
            .status,
        ProjectStatus::Limited as i32
    );
    store.sweep_projects().await.unwrap();
    assert_no_claim(&store, host).await;
    store.close().await;

    identity.run_id
}

async fn idle_and_unstarted_claims(
    url: &str,
    clock: &Arc<AtomicI64>,
    host: &HostAuthority,
) -> String {
    let store = open(url, clock).await;
    let idle = store
        .create_project(OPERATOR, &create("idle"))
        .await
        .unwrap();
    let first_attempt = claim_start(&store, host, &idle.starting_run_id).await;
    let first_finish = finish(&first_attempt, ProjectSignal::Progress);
    let idle_at = clock.load(Ordering::SeqCst);
    store.finish_run(host, &first_finish).await.unwrap();
    let first_idle = store.get_project("operator:local", "idle").await.unwrap();
    assert_eq!(first_idle.status, ProjectStatus::Working as i32);
    // It shows as idle from the turn that left nothing running and asked nothing.
    assert_eq!(first_idle.idle_since_ms, Some(idle_at));
    store.close().await;
    let store = open(url, clock).await;
    // A lost Finish response cannot enqueue a second idle continuation after restart.
    store.finish_run(host, &first_finish).await.unwrap();
    let continuation = store
        .claim_run(host, "idle-continuation")
        .await
        .unwrap()
        .unwrap();
    let second_run = continuation.run.unwrap();
    assert_ne!(second_run.run_id, idle.starting_run_id);
    assert!(
        second_run
            .prompt
            .contains("Your last turn ended with nothing running")
    );
    assert!(!second_run.prompt.contains("becomes blocked"));
    let second_attempt = InspectAttemptRequest {
        run_id: second_run.run_id,
        attempt_id: continuation.attempt_id,
        lease_token: continuation.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: second_attempt.run_id.clone(),
                attempt_id: second_attempt.attempt_id.clone(),
                lease_token: second_attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    store
        .finish_run(host, &finish(&second_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    // A second idle turn changes nothing: only report_project changes the status from a turn.
    // The Project stays working, idle since the first such turn, and waits for a person.
    let still = store.get_project("operator:local", "idle").await.unwrap();
    assert_eq!(still.status, ProjectStatus::Working as i32);
    assert_eq!(still.idle_since_ms, Some(idle_at));
    let shown = store.get_tag("owner").await.unwrap();
    assert!(
        shown.idle_projects.is_empty(),
        "GetTag fills them per caller"
    );
    let idle_projects = store
        .idle_projects("operator:local", "owner")
        .await
        .unwrap();
    assert_eq!(
        idle_projects
            .iter()
            .map(|idle| (idle.project_id.as_str(), idle.idle_since_ms))
            .collect::<Vec<_>>(),
        [("idle", idle_at)]
    );
    assert!(
        store
            .idle_projects("client:someone-else", "owner")
            .await
            .unwrap()
            .is_empty(),
        "a client sees only Projects it created"
    );
    assert_no_claim(&store, host).await;
    let directed = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "owner".into(),
                session_id: idle.session_id,
                operation_id: "direct-idle-owner".into(),
                prompt: "Here is the missing decision".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    // A person's message is new work: the Project is no longer idle.
    let directed_on = store.get_project("operator:local", "idle").await.unwrap();
    assert_eq!(directed_on.status, ProjectStatus::Working as i32);
    assert_eq!(directed_on.idle_since_ms, None);
    let directed_attempt = claim_start(&store, host, &directed.run_id).await;
    store
        .finish_run(host, &finish(&directed_attempt, ProjectSignal::Completed))
        .await
        .unwrap();

    let mut ongoing_idle_input = create("ongoing-idle");
    ongoing_idle_input.ongoing = true;
    let ongoing_idle = store
        .create_project(OPERATOR, &ongoing_idle_input)
        .await
        .unwrap();
    let ongoing_attempt = claim_start(&store, host, &ongoing_idle.starting_run_id).await;
    store
        .finish_run(host, &finish(&ongoing_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    assert_eq!(
        store
            .get_project("operator:local", "ongoing-idle")
            .await
            .unwrap()
            .status,
        ProjectStatus::Working as i32
    );
    assert_no_claim(&store, host).await;
    store
        .cancel_project(OPERATOR, &action("ongoing-idle", "end-ongoing-idle"))
        .await
        .unwrap();

    let never_started = store
        .create_project(OPERATOR, &create("never-started"))
        .await
        .unwrap();
    let unstarted_claim = store
        .claim_run(host, "never-started-claim")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        unstarted_claim.run.unwrap().run_id,
        never_started.starting_run_id
    );
    store
        .cancel_project(OPERATOR, &action("never-started", "end-unstarted"))
        .await
        .unwrap();
    let mut unknown_input = create("unknown-cost");
    unknown_input.ongoing = true;
    unknown_input.budget_limit_minor = Some(100);
    unknown_input.budget_currency = Some("USD".into());
    let unknown = store
        .create_project(OPERATOR, &unknown_input)
        .await
        .unwrap();
    let unknown_attempt = claim_start(&store, host, &unknown.starting_run_id).await;
    store
        .finish_run(host, &finish(&unknown_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    assert_no_claim(&store, host).await;
    store
        .cancel_project(OPERATOR, &action("unknown-cost", "end-unknown"))
        .await
        .unwrap();
    store.close().await;

    unknown_attempt.attempt_id
}

async fn pause_and_recovery(url: &str, clock: &Arc<AtomicI64>, host: &HostAuthority) {
    let store = open(url, clock).await;
    let paused_race = store
        .create_project(OPERATOR, &create("pause-race"))
        .await
        .unwrap();
    let reserved = store
        .claim_run(host, "paused-reservation")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reserved.run.as_ref().unwrap().run_id,
        paused_race.starting_run_id
    );
    let stale_start = StartRunRequest {
        run_id: paused_race.starting_run_id.clone(),
        attempt_id: reserved.attempt_id.clone(),
        lease_token: reserved.lease_token,
    };
    store
        .pause_project(OPERATOR, &action("pause-race", "pause-before-start"))
        .await
        .unwrap();
    assert!(matches!(
        store.start_run(host, &stale_start).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let waiting = store.get_run(&paused_race.starting_run_id).await.unwrap();
    assert_eq!(waiting.state, RunState::Queued as i32);
    assert!(waiting.attempt_id.is_none());
    assert!(
        store
            .claim_run(host, "paused-reservation")
            .await
            .unwrap()
            .is_none()
    );
    let unrelated = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "owner".into(),
                session_id: "pause-race-unrelated".into(),
                operation_id: "pause-race-unrelated".into(),
                prompt: "Do other work while the Project waits".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let other_attempt = claim_start(&store, host, &unrelated.run_id).await;
    store
        .finish_run(host, &finish(&other_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    // The clock has not advanced: retiring the reservation does not wait for its 30s lease.
    assert_eq!(clock.load(Ordering::SeqCst), BASE + 180_000);
    store.close().await;
    let store = open(url, clock).await;
    assert!(matches!(
        store.start_run(host, &stale_start).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(
        store
            .claim_run(host, "paused-reservation")
            .await
            .unwrap()
            .is_none()
    );
    store
        .resume_project(OPERATOR, &action("pause-race", "resume-reservation"))
        .await
        .unwrap();
    let replacement = claim_start(&store, host, &paused_race.starting_run_id).await;
    assert_ne!(replacement.attempt_id, reserved.attempt_id);
    assert!(matches!(
        store.start_run(host, &stale_start).await,
        Err(StoreError::PermissionDenied)
    ));
    store
        .finish_run(host, &finish(&replacement, ProjectSignal::Completed))
        .await
        .unwrap();
    // A queued summary of the resume is redundant once the owner succeeds.
    assert_eq!(
        store
            .get_project(OPERATOR, "pause-race")
            .await
            .unwrap()
            .status(),
        ProjectStatus::Completed
    );
    assert_no_claim(&store, host).await;
    store.close().await;

    let store = open(url, clock).await;
    let mut denied_input = create("denied-owner-signal");
    denied_input.ongoing = true;
    let denied = store.create_project(OPERATOR, &denied_input).await.unwrap();
    let denied_attempt = claim_start(&store, host, &denied.starting_run_id).await;
    assert!(matches!(
        store
            .finish_run(host, &finish(&denied_attempt, ProjectSignal::Completed))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    let mut controlled_failure = finish(&denied_attempt, ProjectSignal::Progress);
    controlled_failure.succeeded = false;
    assert_eq!(
        store
            .finish_run(host, &controlled_failure)
            .await
            .unwrap()
            .state,
        RunState::Failed as i32
    );
    // The failed owner turn brings one more turn that says so.
    let retry = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    let retry_run = retry.run.clone().unwrap();
    assert!(
        retry_run.prompt.contains("Your last turn failed"),
        "{}",
        retry_run.prompt
    );
    let retry_attempt = InspectAttemptRequest {
        run_id: retry_run.run_id.clone(),
        attempt_id: retry.attempt_id.clone(),
        lease_token: retry.lease_token.clone(),
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: retry_attempt.run_id.clone(),
                attempt_id: retry_attempt.attempt_id.clone(),
                lease_token: retry_attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    store
        .finish_run(host, &finish(&retry_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    let after_denial = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "owner".into(),
                session_id: denied.session_id,
                operation_id: "after-denied-signal".into(),
                prompt: "Continue the ongoing responsibility".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let after_denial_attempt = claim_start(&store, host, &after_denial.run_id).await;
    store
        .finish_run(
            host,
            &finish(&after_denial_attempt, ProjectSignal::Progress),
        )
        .await
        .unwrap();
    store
        .cancel_project(
            OPERATOR,
            &action("denied-owner-signal", "end-denied-signal"),
        )
        .await
        .unwrap();

    let mut recovery_input = create("failed-recovery");
    recovery_input.ongoing = true;
    let recovery = store
        .create_project(OPERATOR, &recovery_input)
        .await
        .unwrap();
    let recovery_attempt = claim_start(&store, host, &recovery.starting_run_id).await;
    let lost_finish = finish(&recovery_attempt, ProjectSignal::Progress);
    clock.store(BASE + 210_000, Ordering::SeqCst);
    assert_eq!(
        store.finish_run(host, &lost_finish).await.unwrap().state,
        RunState::Uncertain as i32
    );
    let resolve = ResolveAttemptRequest {
        run_id: recovery_attempt.run_id.clone(),
        attempt_id: recovery_attempt.attempt_id.clone(),
        operation_id: "resolve-failed".into(),
        decision: AttemptDecision::Failed as i32,
        confirmed_stopped: false,
        evidence: "The host confirmed cleanup; preserve the uncertain outcome as failed".into(),
    };
    let receipt = store.resolve_attempt(OPERATOR, &resolve).await.unwrap();
    store.close().await;
    let store = open(url, clock).await;
    assert!(matches!(
        store.finish_run(host, &lost_finish).await,
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(
        store
            .get_attempt_resolution(host, &recovery_attempt)
            .await
            .unwrap(),
        Some(receipt.clone())
    );
    assert_eq!(
        store.resolve_attempt(OPERATOR, &resolve).await.unwrap(),
        receipt
    );
    let after_recovery = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "owner".into(),
                session_id: recovery.session_id,
                operation_id: "after-failed-recovery".into(),
                prompt: "New work after explicit settlement".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let after_recovery_attempt = claim_start(&store, host, &after_recovery.run_id).await;
    store
        .finish_run(
            host,
            &finish(&after_recovery_attempt, ProjectSignal::Progress),
        )
        .await
        .unwrap();
    store
        .cancel_project(OPERATOR, &action("failed-recovery", "end-failed-recovery"))
        .await
        .unwrap();

    let renew_base = clock.load(Ordering::SeqCst);
    let mut renew_input = create("renew-grace");
    renew_input.ongoing = true;
    renew_input.deadline_ms = Some(renew_base + 120_000);
    let renew_project = store.create_project(OPERATOR, &renew_input).await.unwrap();
    let renew_attempt = claim_start(&store, host, &renew_project.starting_run_id).await;
    for elapsed in [
        20_000, 40_000, 60_000, 80_000, 100_000, 120_000, 140_000, 160_000, 170_000,
    ] {
        clock.store(renew_base + elapsed, Ordering::SeqCst);
        assert!(
            store
                .renew_attempt(host, &renew_attempt)
                .await
                .unwrap()
                .valid_for_ms
                > 0
        );
    }
    store
        .finish_run(host, &finish(&renew_attempt, ProjectSignal::Progress))
        .await
        .unwrap();
    let notice = store
        .claim_run(host, "late-grace-notice")
        .await
        .unwrap()
        .unwrap();
    let notice_attempt = InspectAttemptRequest {
        run_id: notice.run.unwrap().run_id,
        attempt_id: notice.attempt_id,
        lease_token: notice.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: notice_attempt.run_id.clone(),
                attempt_id: notice_attempt.attempt_id.clone(),
                lease_token: notice_attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let mut inspect = sqlx::AnyConnection::connect(url).await.unwrap();
    let start_deadline: i64 =
        sqlx::query_scalar("SELECT lease_expires_at_ms FROM supertag_v2_runs WHERE run_id=$1")
            .bind(&notice_attempt.run_id)
            .fetch_one(&mut inspect)
            .await
            .unwrap();
    assert_eq!(
        start_deadline,
        renew_base + 180_000,
        "Start authority is capped for a notice launched during grace"
    );
    inspect.close().await.unwrap();
    assert_eq!(
        store
            .renew_attempt(host, &notice_attempt)
            .await
            .unwrap()
            .valid_for_ms,
        10_000
    );
    clock.store(renew_base + 180_000, Ordering::SeqCst);
    let ended = store.renew_attempt(host, &notice_attempt).await.unwrap();
    assert_eq!(ended.valid_for_ms, 0);
    assert_eq!(ended.run.unwrap().state, RunState::Cancelled as i32);
    assert_eq!(
        store
            .finish_run(host, &finish(&notice_attempt, ProjectSignal::Progress))
            .await
            .unwrap()
            .state,
        RunState::Cancelled as i32
    );
    assert_eq!(
        store
            .get_project("operator:local", "renew-grace")
            .await
            .unwrap()
            .status,
        ProjectStatus::Limited as i32
    );
    assert_no_claim(&store, host).await;
    store.close().await;
}

async fn audit_projects(
    url: &str,
    clock: &Arc<AtomicI64>,
    deadline_run: &str,
    unknown_attempt: &str,
) {
    // Notices are distinct Runs and are accepted once across all repeated sweeps/restarts.
    let mut connection = sqlx::AnyConnection::connect(url).await.unwrap();
    let notices = sqlx::query(
        "SELECT run_id,notice_key FROM supertag_v2_project_notices WHERE project_id='deadline'",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap();
    assert_eq!(
        notices.len(),
        3,
        "one set, approaching, and passed notice survive all sweeps and renewals"
    );
    assert!(notices.iter().any(|row| {
        row.get::<String, _>("notice_key")
            .starts_with("deadline-passed-")
    }));
    assert!(
        notices
            .iter()
            .all(|row| row.get::<String, _>("run_id") != deadline_run)
    );
    let prior: String =
        sqlx::query_scalar("SELECT instructions FROM supertag_v2_tags WHERE tag_id='prior'")
            .fetch_one(&mut connection)
            .await
            .unwrap();
    assert_eq!(prior, "Original instructions");
    let idle_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_notices WHERE project_id='idle' AND notice_key LIKE 'idle:%'").fetch_one(&mut connection).await.unwrap();
    assert_eq!(idle_count, 1);
    let unstarted_costs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_attempt_usage u JOIN supertag_v2_project_runs ot ON ot.run_id=u.run_id WHERE ot.project_id='never-started'",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_eq!(
        unstarted_costs, 0,
        "claims that never authorized execution are not unknown cost"
    );
    let unknown_state: String = sqlx::query_scalar(
        "SELECT limit_state FROM supertag_v2_projects WHERE project_id='unknown-cost'",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    let state: supertag_control_plane::project_limits::LimitState =
        serde_json::from_str(&unknown_state).unwrap();
    assert_eq!(
        state.reported_spend.unwrap().spend.unknown_attempt_ids,
        [unknown_attempt]
    );
    connection.close().await.unwrap();
    let store = open(url, clock).await;
    let all = store
        .list_projects(
            "operator:local",
            &ListProjectsRequest {
                limit: 100,
                after_id: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(all.projects.len(), 13);
    assert_eq!(all.next_cursor, "", "the last page names no next one");
    // A page carries each Project's summary and times, as reading it by ID does.
    for listed in &all.projects {
        assert_eq!(
            listed,
            &store
                .get_project("operator:local", &listed.project_id)
                .await
                .unwrap()
        );
        assert!(listed.created_at_ms >= BASE && listed.updated_at_ms >= listed.created_at_ms);
        let closed = matches!(
            listed.status(),
            ProjectStatus::Completed | ProjectStatus::Cancelled
        );
        assert_eq!(listed.closed_at_ms.is_some(), closed, "{listed:?}");
    }
    assert!(
        all.projects
            .iter()
            .any(|project| project.completion_summary.is_some())
    );
    let all = all.projects;
    let first = store
        .list_projects(
            "operator:local",
            &ListProjectsRequest {
                limit: 12,
                after_id: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(first.projects, all[..12]);
    assert_eq!(first.next_cursor, all[11].project_id);
    let tail = store
        .list_projects(
            "operator:local",
            &ListProjectsRequest {
                limit: 100,
                after_id: first.next_cursor,
            },
        )
        .await
        .unwrap();
    assert_eq!((tail.projects.len(), tail.next_cursor.as_str()), (1, ""));
    let page = store
        .list_projects(
            "operator:local",
            &ListProjectsRequest {
                limit: 2,
                after_id: all[1].project_id.clone(),
            },
        )
        .await
        .unwrap()
        .projects;
    assert_eq!(page, all[2..4]);
    store.close().await;
}

#[tokio::test]
async fn sqlite_projects_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("state.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_projects_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_projects_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL Project contract failed");
}
