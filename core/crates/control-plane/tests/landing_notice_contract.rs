//! A local Workspace's landing reaches the Objective its Work Session serves: when the Session
//! merges, or stops and waits for a person, `RecordLocal` queues a notice turn for the
//! Objective's owner, once per operation, and a blocked Objective works again.
mod support;

use sha2::{Digest, Sha256};
use sqlx::Connection;
use supertag_control_plane::{AttemptAccess, HostAuthority, Store};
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
                result: "Waiting for the Work Session to land.".into(),
                objective_signal: signal as i32,
                workspace_delivery: delivery,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// Commits a delivery whose head is `head` for the Attempt, from wherever its Session starts.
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

/// The queued Tasks in the Objective's Session, by prompt.
async fn queued(url: &str, session: &str) -> Vec<(String, String)> {
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT task_id, prompt FROM supertag_v2_tasks WHERE session_id=$1 AND state=1 ORDER BY accepted_order",
    )
    .bind(session)
    .fetch_all(&mut database)
    .await
    .unwrap();
    database.close().await.unwrap();
    rows
}

fn landing(
    operation: &str,
    session: &str,
    landed: &str,
    reason: &str,
) -> RecordLocalLandingRequest {
    RecordLocalLandingRequest {
        operation_id: operation.into(),
        tag_id: "lead".into(),
        session_id: session.into(),
        target: "main".into(),
        landed_commit: landed.into(),
        reason: reason.into(),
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
    let host = support::register_host(&store, "landing-host").await;
    let objective = store
        .create_objective(
            OPERATOR,
            &CreateObjectiveRequest {
                operation_id: "retention".into(),
                objective_id: "retention".into(),
                owner_tag_id: "lead".into(),
                outcome: "Land the retention change".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // The owner starts a Work Session and waits for it.
    let first = start(&store, &host, &objective.starting_task_id).await;
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &first),
            &StartWorkSessionRequest {
                operation_id: "retention-a".into(),
                title: "Retention".into(),
                instruction: "Keep only the latest progress update".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &first, ObjectiveSignal::Progress, None).await;

    // The Work Session delivers; its report turn reaches the owner, who reports it is blocked
    // on the landing it cannot see.
    let child = start(&store, &host, &work.latest_task_id).await;
    finish(&store, &host, &child, ObjectiveSignal::Progress, Some(HEAD)).await;
    let report = store
        .get_work_session(OPERATOR, &work.work_session_id)
        .await
        .unwrap()
        .report_task_id
        .expect("a report turn");
    let reported = start(&store, &host, &report).await;
    finish(&store, &host, &reported, ObjectiveSignal::Blocked, None).await;
    assert_eq!(
        store
            .get_objective(OPERATOR, "retention")
            .await
            .unwrap()
            .status(),
        ObjectiveStatus::Blocked
    );
    assert!(queued(url, &objective.session_id).await.is_empty());

    // The merge lands: the owner is told, and the Objective works again.
    let landed = landing("landed-1", &work.work_session_id, LANDED, "");
    assert!(
        store
            .record_local_landing(OPERATOR, &landed)
            .await
            .unwrap()
            .notified
    );
    assert_eq!(
        store
            .get_objective(OPERATOR, "retention")
            .await
            .unwrap()
            .status(),
        ObjectiveStatus::Working
    );
    let told = queued(url, &objective.session_id).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].1.contains(&format!(
            "Work Session \"Retention\" ({}) landed: main now names commit {LANDED}",
            work.work_session_id
        )),
        "{}",
        told[0].1
    );
    // A replay tells no one again.
    assert!(
        store
            .record_local_landing(OPERATOR, &landed)
            .await
            .unwrap()
            .notified
    );
    assert_eq!(queued(url, &objective.session_id).await.len(), 1);

    // A landing that waits for a person is news too, once.
    let waiting = landing(
        "waiting-1",
        &work.work_session_id,
        "",
        "its follow-up Tasks failed 3 times",
    );
    assert!(
        store
            .record_local_landing(OPERATOR, &waiting)
            .await
            .unwrap()
            .notified
    );
    let told = queued(url, &objective.session_id).await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(
        told[1].1.contains(
            "did not land on main and waits for a person: its follow-up Tasks failed 3 times"
        ),
        "{}",
        told[1].1
    );

    // A landing names a commit or a reason, never both or neither.
    for invalid in [
        landing("both", &work.work_session_id, LANDED, "why"),
        landing("neither", &work.work_session_id, "", ""),
    ] {
        assert!(matches!(
            store.record_local_landing(OPERATOR, &invalid).await,
            Err(supertag_control_plane::StoreError::InvalidArgument(_))
        ));
    }
    // A Session outside any Objective has no one to tell.
    assert!(
        store
            .record_local_landing(OPERATOR, &landing("none", "missing", LANDED, ""))
            .await
            .is_err()
    );
    store.close().await;
}

#[tokio::test]
async fn sqlite_landing_notice_contract() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("landing.sqlite3").display()
    );
    contract(&url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_landing_notice_contract() {
    use sqlx::Executor;
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_landing_notice_{}", Uuid::new_v4().simple());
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
