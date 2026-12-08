//! An ended Task keeps only its latest progress update; a running one keeps them all.

use sqlx::{Connection, Executor};
use supertag_protocol::v2::{SubmitTaskRequest, TaskEventKind, TaskState};

use super::Store;

#[tokio::test]
async fn sqlite_ended_task_keeps_latest_progress() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("progress.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_ended_task_keeps_latest_progress() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_progress_{}", uuid::Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let url = url.to_string();
    let outcome = tokio::task::LocalSet::new()
        .run_until(
            async move { tokio::task::spawn_local(async move { contract(&url).await }).await },
        )
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL progress retention contract failed");
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store.put_tag("alpha", "Coordinate", vec![]).await.unwrap();
    let mut tasks = Vec::new();
    for session in ["ended", "running"] {
        let task = store
            .submit_task(
                "operator:alice",
                &SubmitTaskRequest {
                    tag_id: "alpha".into(),
                    session_id: session.into(),
                    operation_id: session.into(),
                    prompt: "Work".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        tasks.push(task.task_id);
    }
    let progress = TaskEventKind::Progress as i64;
    let message = TaskEventKind::Message as i64;
    for task in &tasks {
        for (sequence, kind) in [(1, progress), (2, message), (3, progress), (4, progress)] {
            sqlx::query("INSERT INTO supertag_v2_task_events (task_id,sequence,text,kind) VALUES ($1,$2,$3,$4)")
                .bind(task)
                .bind(sequence as i64)
                .bind(format!("event {sequence}"))
                .bind(kind)
                .execute(&store.pool)
                .await
                .unwrap();
        }
    }
    sqlx::query("UPDATE supertag_v2_tasks SET state=$1 WHERE task_id=$2")
        .bind(TaskState::Succeeded as i64)
        .bind(&tasks[0])
        .execute(&store.pool)
        .await
        .unwrap();
    assert_eq!(store.sweep_task_progress().await.unwrap(), 2);
    assert_eq!(store.sweep_task_progress().await.unwrap(), 0);
    let left = |task: String| {
        let pool = store.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT sequence FROM supertag_v2_task_events WHERE task_id=$1 ORDER BY sequence",
            )
            .bind(task)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(left(tasks[0].clone()).await, vec![2, 4]);
    assert_eq!(left(tasks[1].clone()).await, vec![1, 2, 3, 4]);
}
