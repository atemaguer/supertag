//! An ended Run keeps only its latest progress update; a running one keeps them all.

use sqlx::{Connection, Executor};
use supertag_protocol::v2::{RunEventKind, RunState, SubmitRunRequest};

use super::Store;

#[tokio::test]
async fn sqlite_ended_run_keeps_latest_progress() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("progress.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_ended_run_keeps_latest_progress() {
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
    let mut runs = Vec::new();
    for session in ["ended", "running"] {
        let run = store
            .submit_run(
                "operator:alice",
                &SubmitRunRequest {
                    tag_id: "alpha".into(),
                    session_id: session.into(),
                    operation_id: session.into(),
                    prompt: "Work".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        runs.push(run.run_id);
    }
    let progress = RunEventKind::Progress as i64;
    let message = RunEventKind::Message as i64;
    for run in &runs {
        for (sequence, kind) in [(1, progress), (2, message), (3, progress), (4, progress)] {
            sqlx::query("INSERT INTO supertag_v2_run_events (run_id,sequence,text,kind) VALUES ($1,$2,$3,$4)")
                .bind(run)
                .bind(sequence as i64)
                .bind(format!("event {sequence}"))
                .bind(kind)
                .execute(&store.pool)
                .await
                .unwrap();
        }
    }
    sqlx::query("UPDATE supertag_v2_runs SET state=$1 WHERE run_id=$2")
        .bind(RunState::Succeeded as i64)
        .bind(&runs[0])
        .execute(&store.pool)
        .await
        .unwrap();
    assert_eq!(store.sweep_run_progress().await.unwrap(), 2);
    assert_eq!(store.sweep_run_progress().await.unwrap(), 0);
    let left = |run: String| {
        let pool = store.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT sequence FROM supertag_v2_run_events WHERE run_id=$1 ORDER BY sequence",
            )
            .bind(run)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(left(runs[0].clone()).await, vec![2, 4]);
    assert_eq!(left(runs[1].clone()).await, vec![1, 2, 3, 4]);
}
