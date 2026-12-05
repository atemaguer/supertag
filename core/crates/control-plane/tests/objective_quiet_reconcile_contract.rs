//! Renewing, starting and finishing a Task Attempt reconciles only that Task's Objective, and a
//! reconcile that observes nothing new writes nothing. Before, every lease renewal rewrote every
//! open Objective's row (a new `limit_state` timestamp), took the write order for it, and
//! published a watch notice: on the dogfood, 285,000 Objective updates in a day for 19 rows.
mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use supertag_control_plane::Store;
use supertag_protocol::v2::*;
use uuid::Uuid;

const BASE: i64 = 1_893_456_000_000;
const OPERATOR: &str = "operator:alice";

fn create(id: &str) -> CreateObjectiveRequest {
    CreateObjectiveRequest {
        objective_id: id.into(),
        operation_id: format!("create-{id}"),
        owner_tag_id: "owner".into(),
        outcome: "Deliver a tested change".into(),
        ongoing: false,
        deadline_ms: None,
        budget_limit_minor: Some(10_000),
        budget_currency: Some("USD".into()),
        runtime_actions: None,
        notification_task_id: None,
    }
}

/// Objective change notices for `objective` and its stored limit state.
async fn observed(url: &str, objective: &str) -> (i64, String, String) {
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect(url).await.unwrap();
    let notices: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_watch_notices WHERE kind=4 AND reason=2 AND resource_id=$1",
    )
    .bind(objective)
    .fetch_one(&pool)
    .await
    .unwrap();
    let state: String =
        sqlx::query_scalar("SELECT limit_state FROM supertag_v2_objectives WHERE objective_id=$1")
            .bind(objective)
            .fetch_one(&pool)
            .await
            .unwrap();
    let row: (i64, i64, Option<i64>) = sqlx::query_as(
        "SELECT revision, status, idle_since_ms FROM supertag_v2_objectives WHERE objective_id=$1",
    )
    .bind(objective)
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    (notices, state, format!("{row:?}"))
}

async fn contract(url: String) {
    let clock = Arc::new(AtomicI64::new(BASE));
    let tick = Arc::clone(&clock);
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(move || tick.load(Ordering::SeqCst));
    let host = support::register_host(&store, "worker").await;
    store
        .put_tag("owner", "Inspect the result", vec!["files:read".into()])
        .await
        .unwrap();
    let first = store
        .create_objective(OPERATOR, &create("first"))
        .await
        .unwrap();
    store
        .create_objective(OPERATOR, &create("second"))
        .await
        .unwrap();

    // Run the first Objective's starting turn; the second's waits, queued.
    let claim = loop {
        let claim = store
            .claim_task(&host, &Uuid::new_v4().to_string())
            .await
            .unwrap()
            .unwrap();
        if claim.task.as_ref().unwrap().task_id == first.starting_task_id {
            break claim;
        }
    };
    let identity = InspectAttemptRequest {
        task_id: first.starting_task_id.clone(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_task(
            &host,
            &StartTaskRequest {
                task_id: identity.task_id.clone(),
                attempt_id: identity.attempt_id.clone(),
                lease_token: identity.lease_token.clone(),
            },
        )
        .await
        .unwrap();

    // A claim runs the fleet-wide sweep after it answers, and that sweep records each
    // Objective's first spend observation. Let it finish, and sweep once more, so only what
    // the renewals below write is measured.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    store.sweep_objectives().await.unwrap();
    let before = observed(&url, "second").await;
    for _ in 0..5 {
        clock.fetch_add(5_000, Ordering::SeqCst);
        store.renew_attempt(&host, &identity).await.unwrap();
    }
    // The first Objective's Attempt says nothing about the second: no write, no notice.
    assert_eq!(observed(&url, "second").await, before);

    // Its own Objective's reconcile keeps the stored row as it was while nothing new is
    // observed.
    let own = observed(&url, "first").await;
    for _ in 0..5 {
        clock.fetch_add(5_000, Ordering::SeqCst);
        store.renew_attempt(&host, &identity).await.unwrap();
    }
    assert_eq!(observed(&url, "first").await, own);
    store.close().await;
}

#[tokio::test]
async fn sqlite_objective_quiet_reconcile_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("state.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_objective_quiet_reconcile_contract() {
    use sqlx::{Connection, Executor};
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_quiet_reconcile_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    contract(url.to_string()).await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
}
