//! Authority belongs to an Objective's owner Session, not to the turn: every turn of it, whatever
//! started it (a person, a Work Session's report, a resume, an answer, a landing notice), may ask,
//! report the Objective's status, and start, continue, or close Work Sessions. And the owner's
//! question stays open until it is answered, replaced by its next question, superseded by a
//! reported status, or the Objective closes; every later turn is told it still waits. A report
//! turn continues any of the Objective's Work Sessions, not only the one it reports.
mod support;

use sha2::{Digest, Sha256};
use sqlx::Connection;
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";
const LANDED: &str = "3333333333333333333333333333333333333333";

async fn start(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_task_with_workspaces(host, &Uuid::new_v4().to_string(), &["repo".into()])
        .await
        .unwrap()
        .expect("expected Task");
    assert_eq!(assignment.task.unwrap().task_id, expected);
    let attempt = InspectAttemptRequest {
        task_id: expected.into(),
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    store
        .start_task(
            host,
            &StartTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    attempt
}

async fn finish(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    signal: ObjectiveSignal,
    head: Option<&str>,
) {
    let delivery = Some(deliver(store, host, attempt, head).await);
    store
        .finish_task(
            host,
            &FinishTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded: true,
                result: "Turn finished.".into(),
                objective_signal: signal as i32,
                workspace_delivery: delivery,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn deliver(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    head: Option<&str>,
) -> WorkspaceDeliveryReference {
    let start = store
        .get_workspace_continuation(host, attempt)
        .await
        .unwrap()
        .map_or(BASE.to_owned(), |prior| prior.head_commit);
    let head = head.map_or(start.clone(), str::to_owned);
    let changed = start != head;
    let blob = BlobReference {
        sha256: "a".repeat(64),
        byte_length: 10,
    };
    let delivery = WorkspaceDeliveryRequest {
        attempt: Some(attempt.clone()),
        delivery: Some(WorkspaceDeliveryReference {
            workspace_id: "repo".into(),
            delivery_id: format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&(&attempt.task_id, &attempt.attempt_id)).unwrap()
                )
            ),
            base_commit: BASE.into(),
            start_commit: start,
            head_commit: head,
            committed: changed,
            changed_files: u64::from(changed),
            patch: Some(BlobReference {
                byte_length: if changed { 10 } else { 0 },
                ..blob.clone()
            }),
            bundle: Some(blob),
        }),
    };
    store
        .reserve_workspace_delivery(host, &delivery)
        .await
        .unwrap();
    store
        .commit_workspace_delivery(host, &delivery)
        .await
        .unwrap();
    delivery.delivery.unwrap()
}

/// The one queued Task of the Objective's Session.
async fn queued(url: &str, session: &str) -> String {
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT task_id FROM supertag_v2_tasks WHERE session_id=$1 AND state=1 ORDER BY accepted_order",
    )
    .bind(session)
    .fetch_all(&mut database)
    .await
    .unwrap();
    database.close().await.unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows[0].clone()
}

/// The questions the operator's Inbox shows for the Objective, by asking Task.
async fn questions(store: &Store) -> Vec<String> {
    store
        .list_inbox_items(
            OPERATOR,
            &ListInboxItemsRequest {
                objective_id: "authority".into(),
                kind: InboxItemKind::Question as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.task_id)
        .collect()
}

async fn ask(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest, text: &str) {
    store
        .ask_question(
            &AttemptAccess::new(host, attempt),
            &AskQuestionRequest {
                operation_id: format!("ask-{}", attempt.task_id),
                text: text.into(),
            },
        )
        .await
        .unwrap();
}

async fn answer(store: &Store, question: &str, operation: &str) -> Result<Task, StoreError> {
    store
        .answer_question(
            OPERATOR,
            &AnswerQuestionRequest {
                task_id: question.into(),
                operation_id: operation.into(),
                text: "Use the first design.".into(),
            },
        )
        .await
}

/// The turn has the owner Session's whole coordination authority.
async fn full_authority(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
) -> AttemptCapabilities {
    let caps = store
        .attempt_capabilities(&AttemptAccess::new(host, attempt))
        .await
        .unwrap();
    assert!(caps.may_ask_objective_question, "{caps:?}");
    assert!(caps.may_start_work_session, "{caps:?}");
    assert!(caps.may_continue_work_session, "{caps:?}");
    assert!(caps.may_close_work_session, "{caps:?}");
    assert!(caps.may_ask_tag, "{caps:?}");
    assert!(caps.may_read_tag_sessions, "{caps:?}");
    assert!(!caps.delivery_note.contains("This turn has no"), "{caps:?}");
    caps
}

fn landing(operation: &str, session: &str) -> RecordLocalLandingRequest {
    RecordLocalLandingRequest {
        operation_id: operation.into(),
        tag_id: "lead".into(),
        session_id: session.into(),
        target: "main".into(),
        landed_commit: LANDED.into(),
        reason: String::new(),
    }
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_tag_with_workspace(
            "lead",
            "Integrate",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let host = support::register_host(&store, "authority-host").await;
    let objective = store
        .create_objective(
            OPERATOR,
            &CreateObjectiveRequest {
                operation_id: "authority".into(),
                objective_id: "authority".into(),
                owner_tag_id: "lead".into(),
                outcome: "Ship the redesign".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let session = objective.session_id.clone();

    // The first turn asks.
    let first = start(&store, &host, &objective.starting_task_id).await;
    full_authority(&store, &host, &first).await;
    ask(&store, &host, &first, "Which design?").await;
    finish(&store, &host, &first, ObjectiveSignal::Progress, None).await;
    assert_eq!(questions(&store).await, [first.task_id.as_str()]);

    // An operator's message does not retire it, and its turn is told it still waits.
    let message = store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: "lead".into(),
                session_id: session.clone(),
                operation_id: "message".into(),
                prompt: "Also keep the old API working.".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(questions(&store).await, [first.task_id.as_str()]);
    let turn = start(&store, &host, &message.task_id).await;
    let caps = full_authority(&store, &host, &turn).await;
    assert!(caps.delivery_note.contains("Which design?"), "{caps:?}");
    assert!(caps.delivery_note.contains("still waits for an answer"));
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &turn),
            &StartWorkSessionRequest {
                operation_id: "redesign".into(),
                title: "Redesign".into(),
                instruction: "Build the redesign".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &turn, ObjectiveSignal::Progress, None).await;
    assert_eq!(questions(&store).await, [first.task_id.as_str()]);

    // A Work Session's report turn has the same tools and does not retire the question either.
    let child = start(&store, &host, &work.latest_task_id).await;
    finish(&store, &host, &child, ObjectiveSignal::Progress, Some(HEAD)).await;
    let report = store
        .get_work_session(OPERATOR, &work.work_session_id)
        .await
        .unwrap()
        .report_task_id
        .expect("a report turn");
    let reported = start(&store, &host, &report).await;
    let caps = full_authority(&store, &host, &reported).await;
    assert!(caps.delivery_note.contains("Which design?"));
    finish(&store, &host, &reported, ObjectiveSignal::Progress, None).await;
    assert_eq!(questions(&store).await, [first.task_id.as_str()]);

    // Pausing and resuming keep it; the resume turn has the same tools.
    for (action, operation) in [("pause", "pause-1"), ("resume", "resume-1")] {
        let input = ObjectiveActionRequest {
            objective_id: "authority".into(),
            operation_id: operation.into(),
            reason: String::new(),
        };
        if action == "pause" {
            store.pause_objective(OPERATOR, &input).await.unwrap();
        } else {
            store.resume_objective(OPERATOR, &input).await.unwrap();
        }
        assert_eq!(questions(&store).await, [first.task_id.as_str()]);
    }
    let resumed = start(&store, &host, &queued(url, &session).await).await;
    full_authority(&store, &host, &resumed).await;
    finish(&store, &host, &resumed, ObjectiveSignal::Progress, None).await;
    assert_eq!(questions(&store).await, [first.task_id.as_str()]);

    // The answer closes it, and its turn asks again.
    let answered = answer(&store, &first.task_id, "answer-1").await.unwrap();
    assert!(questions(&store).await.is_empty());
    let answer_turn = start(&store, &host, &answered.task_id).await;
    let caps = full_authority(&store, &host, &answer_turn).await;
    assert!(!caps.delivery_note.contains("Which design?"));
    ask(&store, &host, &answer_turn, "Which release?").await;
    finish(&store, &host, &answer_turn, ObjectiveSignal::Progress, None).await;
    assert_eq!(questions(&store).await, [answer_turn.task_id.as_str()]);

    // A landing notice turn has the same tools: its question replaces the one before.
    assert!(
        store
            .record_local_landing(OPERATOR, &landing("landed-1", &work.work_session_id))
            .await
            .unwrap()
            .notified
    );
    let notice = start(&store, &host, &queued(url, &session).await).await;
    let caps = full_authority(&store, &host, &notice).await;
    assert!(caps.delivery_note.contains("Which release?"));
    ask(&store, &host, &notice, "Release now?").await;
    finish(&store, &host, &notice, ObjectiveSignal::Progress, None).await;
    assert_eq!(questions(&store).await, [notice.task_id.as_str()]);
    assert!(matches!(
        answer(&store, &answer_turn.task_id, "answer-replaced").await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // A reported status supersedes the open question.
    let message = store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: "lead".into(),
                session_id: session.clone(),
                operation_id: "message-2".into(),
                prompt: "Where are we?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let turn = start(&store, &host, &message.task_id).await;
    finish(&store, &host, &turn, ObjectiveSignal::Blocked, None).await;
    assert!(questions(&store).await.is_empty());
    assert!(matches!(
        answer(&store, &notice.task_id, "answer-superseded").await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // The turn that learns the last landing reports the Objective done itself.
    assert!(
        store
            .record_local_landing(OPERATOR, &landing("landed-2", &work.work_session_id))
            .await
            .unwrap()
            .notified
    );
    let notice = start(&store, &host, &queued(url, &session).await).await;
    full_authority(&store, &host, &notice).await;
    finish(&store, &host, &notice, ObjectiveSignal::Completed, None).await;
    assert_eq!(
        store
            .get_objective(OPERATOR, "authority")
            .await
            .unwrap()
            .status(),
        ObjectiveStatus::Completed
    );

    // One Work Session's report turn continues another Work Session of the Objective.
    let fanout = store
        .create_objective(
            OPERATOR,
            &CreateObjectiveRequest {
                operation_id: "fanout".into(),
                objective_id: "fanout".into(),
                owner_tag_id: "lead".into(),
                outcome: "Build two parts".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let first = start(&store, &host, &fanout.starting_task_id).await;
    let mut parts = vec![];
    for part in ["part-a", "part-b"] {
        parts.push(
            store
                .start_work_session(
                    &AttemptAccess::new(&host, &first),
                    &StartWorkSessionRequest {
                        operation_id: part.into(),
                        title: part.into(),
                        instruction: format!("Build {part}"),
                        ..Default::default()
                    },
                )
                .await
                .unwrap(),
        );
    }
    finish(&store, &host, &first, ObjectiveSignal::Progress, None).await;
    for part in &parts {
        let child = start(&store, &host, &part.latest_task_id).await;
        finish(&store, &host, &child, ObjectiveSignal::Progress, Some(HEAD)).await;
    }
    let mut reports = vec![];
    for part in &parts {
        reports.push(
            store
                .get_work_session(OPERATOR, &part.work_session_id)
                .await
                .unwrap()
                .report_task_id
                .expect("a report turn"),
        );
    }
    let report_a = start(&store, &host, &reports[0]).await;
    finish(&store, &host, &report_a, ObjectiveSignal::Progress, None).await;
    let report_b = start(&store, &host, &reports[1]).await;
    let continued = store
        .continue_work_session(
            &AttemptAccess::new(&host, &report_b),
            &ContinueWorkSessionRequest {
                operation_id: "continue-a".into(),
                work_session_id: parts[0].work_session_id.clone(),
                message: "Match part B's interface".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(continued.work_session_id, parts[0].work_session_id);
    store
        .cancel_objective(
            OPERATOR,
            &ObjectiveActionRequest {
                objective_id: "fanout".into(),
                operation_id: "cancel-fanout".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    store.close().await;
}

#[tokio::test]
async fn sqlite_owner_session_authority_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("authority.sqlite3").display()
    );
    contract(&url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_owner_session_authority_contract() {
    use sqlx::Executor;
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_owner_authority_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    contract(url.as_str()).await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
}
