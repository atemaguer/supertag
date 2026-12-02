//! An ended Task keeps only its latest `progress.updated` event; messages, activity lines, and a
//! running Task's events stay.
mod support;

use sqlx::{Connection, Executor, Row};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:compaction-test";

async fn start(store: &Store, host: &HostAuthority, session: &str) -> InspectAttemptRequest {
    let task = store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "owner".into(),
                session_id: session.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Work".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let assigned = store
        .claim_task(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    let attempt = InspectAttemptRequest {
        task_id: task.task_id,
        attempt_id: assigned.attempt_id,
        lease_token: assigned.lease_token,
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

async fn events(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    events: &[(TaskEventKind, &str)],
) {
    for (index, (kind, text)) in events.iter().enumerate() {
        store
            .append_event(
                &AttemptAccess::new(host, attempt),
                &AppendEventRequest {
                    sequence: index as u64 + 1,
                    text: (*text).into(),
                    kind: *kind as i32,
                },
            )
            .await
            .unwrap();
    }
}

async fn sequences(url: &str, task: &str) -> Vec<i64> {
    let mut connection = sqlx::AnyConnection::connect(url).await.unwrap();
    let rows = sqlx::query(&format!(
        "SELECT sequence FROM supertag_v2_task_events WHERE task_id='{task}' ORDER BY sequence"
    ))
    .fetch_all(&mut connection)
    .await
    .unwrap();
    connection.close().await.unwrap();
    rows.iter().map(|row| row.try_get(0).unwrap()).collect()
}

fn plan(step: &str) -> String {
    format!(r#"{{"type":"progress.updated","progress":{{"summary":"{step}","items":[]}}}}"#)
}

async fn contract(url: String) {
    sqlx::any::install_default_drivers();
    let store = Store::open(&url).await.unwrap();
    let host = support::register_host(&store, "compaction-host").await;
    store
        .put_tag("owner", "Inspect carefully", vec!["files:read".into()])
        .await
        .unwrap();
    let (one, two, three) = (plan("one"), plan("two"), plan("three"));

    let ended = start(&store, &host, "ended").await;
    events(
        &store,
        &host,
        &ended,
        &[
            (TaskEventKind::Message, "Starting"),
            (TaskEventKind::Progress, &one),
            (TaskEventKind::Activity, "Running cargo test"),
            (TaskEventKind::Progress, &two),
            (TaskEventKind::Progress, &three),
            (TaskEventKind::Message, "Done"),
        ],
    )
    .await;
    store
        .finish_task(
            &host,
            &FinishTaskRequest {
                task_id: ended.task_id.clone(),
                attempt_id: ended.attempt_id.clone(),
                lease_token: ended.lease_token.clone(),
                result: "Done".into(),
                succeeded: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let running = start(&store, &host, "running").await;
    events(
        &store,
        &host,
        &running,
        &[
            (TaskEventKind::Progress, &one),
            (TaskEventKind::Progress, &two),
        ],
    )
    .await;

    assert_eq!(store.sweep_task_events().await.unwrap(), 2);
    assert_eq!(
        sequences(&url, &ended.task_id).await,
        vec![1, 3, 5, 6],
        "messages, activity, and the latest plan stay"
    );
    let kept = store.list_events(&ended.task_id, 0, 32).await.unwrap();
    assert_eq!(kept[2].text, three);
    assert_eq!(
        sequences(&url, &running.task_id).await,
        vec![1, 2],
        "a running Task keeps every event"
    );
    assert_eq!(
        store.sweep_task_events().await.unwrap(),
        0,
        "a compacted Task is not compacted again"
    );
    store.close().await;
}

#[tokio::test]
async fn sqlite_task_event_compaction() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("compaction.db").display()
    );
    contract(url).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_task_event_compaction() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_compaction_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let local = tokio::task::LocalSet::new();
    let outcome = local
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL compaction contract failed");
}
