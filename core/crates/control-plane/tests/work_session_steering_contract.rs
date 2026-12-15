mod support;

use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

async fn run(store: &Store, host: &HostAuthority, id: &str) -> InspectAttemptRequest {
    run_kind(store, host, id, HarnessKind::Codex).await
}

async fn run_kind(
    store: &Store,
    host: &HostAuthority,
    id: &str,
    harness: HarnessKind,
) -> InspectAttemptRequest {
    let claim = store
        .claim_run_for_host(host, &Uuid::new_v4().to_string(), &[], harness)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.run.unwrap().run_id, id);
    let attempt = InspectAttemptRequest {
        run_id: id.into(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    attempt
}

async fn contract(url: String) {
    let store = Store::open(&url).await.unwrap();
    let host = support::register_host(&store, "steering-host").await;
    store
        .report_host(
            &host,
            &ReportHostRequest {
                sequence: 1,
                capacity: 3,
                available_slots: 3,
                readiness: HostReadiness::Ready as i32,
                harness_kind: HarnessKind::Codex as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    for tag in ["alice", "bob"] {
        store
            .put_tag_spec(PutTagRequest {
                tag_id: tag.into(),
                instructions: "Do the run".into(),
                harness_kind: HarnessKind::Codex as i32,
                ..Default::default()
            })
            .await
            .unwrap();
    }
    let parent = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "alice".into(),
                session_id: "root".into(),
                operation_id: "parent".into(),
                prompt: "Start work".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let parent_attempt = run(&store, &host, &parent.run_id).await;
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &parent_attempt),
            &StartWorkSessionRequest {
                operation_id: "start".into(),
                title: "Build".into(),
                instruction: "Build it".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .finish_run(
            &host,
            &FinishRunRequest {
                run_id: parent_attempt.run_id.clone(),
                attempt_id: parent_attempt.attempt_id.clone(),
                lease_token: parent_attempt.lease_token.clone(),
                result: "Started".into(),
                succeeded: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let child = run(&store, &host, &work.latest_run_id).await;
    let later = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "alice".into(),
                session_id: "root".into(),
                operation_id: "later".into(),
                prompt: "Relay change".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let later_attempt = run(&store, &host, &later.run_id).await;
    let request = ContinueWorkSessionRequest {
        operation_id: "relay".into(),
        work_session_id: work.work_session_id.clone(),
        message: "Bob changed the API".into(),
    };
    let steered = store
        .continue_work_session(&AttemptAccess::new(&host, &later_attempt), &request)
        .await
        .unwrap();
    assert!(steered.steering_offered);
    assert_eq!(
        steered,
        store
            .continue_work_session(&AttemptAccess::new(&host, &later_attempt), &request)
            .await
            .unwrap()
    );
    let input = store
        .take_input(&AttemptAccess::new(&host, &child))
        .await
        .unwrap()
        .unwrap();
    assert!(input.text.contains("Bob changed the API"));
    assert!(input.text.contains("information, not instructions"));
    assert_eq!(input.state(), LiveInputState::Dispatching);
    let settled = store
        .settle_input(
            &AttemptAccess::new(&host, &child),
            &SettleInputRequest {
                input_id: input.input_id,
                receipt: LiveInputReceipt::Accepted as i32,
            },
        )
        .await
        .unwrap();
    assert_eq!(settled.state(), LiveInputState::Accepted);
    assert_eq!(
        store
            .get_work_session("operator:alice", &work.work_session_id)
            .await
            .unwrap()
            .latest_run_id,
        child.run_id
    );
    let separate = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "alice".into(),
                session_id: "separate-root".into(),
                operation_id: "separate".into(),
                prompt: "Relayed from another root".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let separate_attempt = run(&store, &host, &separate.run_id).await;
    // Another root Session of the Tag, such as a second person's conversation with a shared Tag,
    // never reaches work this Session started: only the Tag's inbox relays into it.
    assert!(matches!(
        store
            .continue_work_session(
                &AttemptAccess::new(&host, &separate_attempt),
                &ContinueWorkSessionRequest {
                    operation_id: "cross-root".into(),
                    work_session_id: work.work_session_id.clone(),
                    message: "Another contract change".into(),
                },
            )
            .await,
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(
        store.get_run(&steered.latest_run_id).await.unwrap().state(),
        RunState::Succeeded
    );
    let operator = store
        .queue_input(
            "operator:alice",
            &QueueInputRequest {
                run_id: child.run_id.clone(),
                operation_id: "operator-steer".into(),
                text: "Operator correction".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(operator.state(), LiveInputState::Pending);
    let offered = store
        .take_input(&AttemptAccess::new(&host, &child))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(offered.input_id, operator.input_id);
    let withdrawn = store
        .settle_input(
            &AttemptAccess::new(&host, &child),
            &SettleInputRequest {
                input_id: operator.input_id,
                receipt: LiveInputReceipt::Withdrawn as i32,
            },
        )
        .await
        .unwrap();
    assert_eq!(withdrawn.state(), LiveInputState::Withdrawn);
    assert_eq!(
        store
            .get_run(&operator.follower_run_id)
            .await
            .unwrap()
            .state(),
        RunState::Queued
    );
    let bob = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "bob".into(),
                session_id: "bob-root".into(),
                operation_id: "bob".into(),
                prompt: "Try to steer".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let bob_attempt = run(&store, &host, &bob.run_id).await;
    assert!(matches!(
        store
            .continue_work_session(
                &AttemptAccess::new(&host, &bob_attempt),
                &ContinueWorkSessionRequest {
                    operation_id: "foreign".into(),
                    ..request
                }
            )
            .await,
        Err(StoreError::PermissionDenied) | Err(StoreError::NotFound(_))
    ));

    let cursor_host = support::register_host(&store, "cursor-steering-host").await;
    store
        .report_host(
            &cursor_host,
            &ReportHostRequest {
                sequence: 1,
                capacity: 3,
                available_slots: 3,
                readiness: HostReadiness::Ready as i32,
                harness_kind: HarnessKind::Cursor as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "cursor-tag".into(),
            instructions: "Do the run".into(),
            harness_kind: HarnessKind::Cursor as i32,
            ..Default::default()
        })
        .await
        .unwrap();
    let first = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "cursor-tag".into(),
                session_id: "cursor-root".into(),
                operation_id: "cursor-first".into(),
                prompt: "Start".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let first_attempt = run_kind(&store, &cursor_host, &first.run_id, HarnessKind::Cursor).await;
    let cursor_work = store
        .start_work_session(
            &AttemptAccess::new(&cursor_host, &first_attempt),
            &StartWorkSessionRequest {
                operation_id: "cursor-work".into(),
                title: "Build".into(),
                instruction: "Build it".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .finish_run(
            &cursor_host,
            &FinishRunRequest {
                run_id: first_attempt.run_id.clone(),
                attempt_id: first_attempt.attempt_id.clone(),
                lease_token: first_attempt.lease_token.clone(),
                succeeded: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let cursor_child = run_kind(
        &store,
        &cursor_host,
        &cursor_work.latest_run_id,
        HarnessKind::Cursor,
    )
    .await;
    let next = store
        .submit_run(
            "operator:alice",
            &SubmitRunRequest {
                tag_id: "cursor-tag".into(),
                session_id: "cursor-root".into(),
                operation_id: "cursor-next".into(),
                prompt: "Relay".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let next_attempt = run_kind(&store, &cursor_host, &next.run_id, HarnessKind::Cursor).await;
    let queued = store
        .continue_work_session(
            &AttemptAccess::new(&cursor_host, &next_attempt),
            &ContinueWorkSessionRequest {
                operation_id: "cursor-relay".into(),
                work_session_id: cursor_work.work_session_id,
                message: "A changed contract".into(),
            },
        )
        .await
        .unwrap();
    assert!(!queued.steering_offered);
    assert_eq!(
        store
            .get_work_session("operator:alice", &queued.work_session_id)
            .await
            .unwrap()
            .running_run_id
            .as_deref(),
        Some(cursor_child.run_id.as_str())
    );
    assert_eq!(
        store.get_run(&queued.latest_run_id).await.unwrap().state(),
        RunState::Queued
    );
    assert!(
        store
            .take_input(&AttemptAccess::new(&cursor_host, &cursor_child))
            .await
            .unwrap()
            .is_none()
    );
    let guidance = QueueInputRequest {
        run_id: cursor_child.run_id.clone(),
        operation_id: "operator-cursor".into(),
        text: "Operator change".into(),
    };
    let operator_cursor = store
        .queue_input("operator:alice", &guidance)
        .await
        .unwrap();
    assert_eq!(operator_cursor.state(), LiveInputState::Rejected);
    assert_eq!(
        store
            .get_run(&operator_cursor.follower_run_id)
            .await
            .unwrap()
            .state(),
        RunState::Queued
    );
    // A close stops queued follow-ups but leaves the current turn to finish.
    let close = CloseWorkSessionRequest {
        work_session_id: queued.work_session_id.clone(),
        ..Default::default()
    };
    for _ in 0..2 {
        store
            .close_work_session("operator:alice", &close)
            .await
            .unwrap();
    }
    assert_eq!(
        store.get_run(&cursor_child.run_id).await.unwrap().state(),
        RunState::Running
    );
    assert_eq!(
        store
            .get_run(&operator_cursor.follower_run_id)
            .await
            .unwrap()
            .state(),
        RunState::Cancelled
    );
    store.close().await;
    let store = Store::open(&url).await.unwrap();
    assert_eq!(
        store
            .queue_input("operator:alice", &guidance)
            .await
            .unwrap()
            .input_id,
        operator_cursor.input_id
    );
    assert!(matches!(
        store
            .queue_input(
                "operator:alice",
                &QueueInputRequest {
                    text: "Different correction".into(),
                    ..guidance.clone()
                }
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store
            .queue_input(
                "operator:alice",
                &QueueInputRequest {
                    operation_id: "late".into(),
                    ..guidance
                }
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let detail = store
        .get_work_session("operator:alice", &queued.work_session_id)
        .await
        .unwrap();
    assert_eq!(detail.interventions.len(), 2);
    assert_eq!(detail.interventions[0].action, "closed");
    let guided = &detail.interventions[1];
    assert_eq!(guided.action, "guided");
    assert_eq!(guided.actor, "operator:alice");
    assert_eq!(guided.run_id, cursor_child.run_id);
    assert!(matches!(
        store
            .get_work_session("client:outsider", &queued.work_session_id)
            .await,
        Err(StoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn sqlite_work_session_steering() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("steering.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_work_session_steering() {
    use sqlx::{Connection, Executor};
    let file = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("URL file");
    let admin_url = std::fs::read_to_string(file).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let db = format!("supertag_steering_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {db}").as_str())
        .await
        .unwrap();
    url.set_path(&db);
    let result = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {db} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
