//! Upgrading a database that holds Tasks reads them back as Runs. The tables, columns, views and
//! triggers take the new name, the inbox keys that code matches by prefix are rewritten, and a
//! change to the Run still reaches its watch.
use std::future::Future;

use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::Store;
use supertag_protocol::v2::RunState;
use uuid::Uuid;

/// The schema version just before `0161_rename_tasks_to_runs`.
const PRIOR: u32 = 160;

async fn seed_prior_version(url: &str) {
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let backend = if url.starts_with("sqlite:") {
        "sqlite"
    } else {
        "postgresql"
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("migrations")
        .join(backend);
    let mut paths: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .get(..4)
                .and_then(|prefix| prefix.parse::<u32>().ok())
                .is_some_and(|version| version <= PRIOR)
        })
        .collect();
    paths.sort();
    assert_eq!(paths.len(), PRIOR as usize);
    let mut tx = pool.begin().await.unwrap();
    for path in paths {
        sqlx::raw_sql(&std::fs::read_to_string(path).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    // `lead` has one queued Task, created before the rename, and an operator was told of two
    // Tasks that needed attention.
    sqlx::raw_sql(
        "INSERT INTO supertag_v2_tags (tag_id,instructions,allowed_actions,revision)
         VALUES ('lead','x','[]',1);
         INSERT INTO supertag_v2_tasks (task_id,tag_id,session_id,prompt,instructions,allowed_actions,tag_revision,state,accepted_order,accepted_at_ms)
         VALUES ('queued','lead','thread','Start','x','[]',1,1,10,100);
         INSERT INTO supertag_v2_operator_notifications (notification_id,principal,destination_key,provider,project_id,item_keys,text,more,immediate,status,max_attempts,available_at_ms,delivered_at_ms,created_at_ms,created_order)
         VALUES ('n1','operator:alice','d1',1,'','[\"task_attention:t1\",\"task_interrupted:t2\"]','Attention',0,1,3,3,1,2,1,13);
         INSERT INTO supertag_v2_operator_notification_items (principal,destination_key,item_key,notification_id)
         VALUES ('operator:alice','d1','task_attention:t1','n1'),
                ('operator:alice','d1','task_interrupted:t2','n1');
         INSERT INTO supertag_v2_manifest_fields (kind,name,path,manager,value_digest)
         VALUES ('Team','crew','spec.wakeLimits.mutualPerTask','manifest','d');
         UPDATE supertag_v2_write_order SET revision=20 WHERE singleton=1;",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    pool.close().await;
}

async fn strings(pool: &AnyPool, sql: &str) -> Vec<String> {
    sqlx::query_scalar(sql).fetch_all(pool).await.unwrap()
}

async fn contract(url: String) {
    seed_prior_version(&url).await;
    let store = Store::open(&url).await.unwrap();
    assert_eq!(
        store.migrated(),
        Some((i64::from(PRIOR), supertag_control_plane::SCHEMA_VERSION))
    );
    let pool = AnyPool::connect(&url).await.unwrap();
    // The old tables and columns are gone, not copied.
    for old in [
        "SELECT 1 FROM supertag_v2_tasks",
        "SELECT 1 FROM supertag_v2_task_events",
        "SELECT task_id FROM supertag_v2_runs",
        "SELECT task_id FROM supertag_v2_watch_runs",
    ] {
        assert!(sqlx::query(old).fetch_all(&pool).await.is_err(), "{old}");
    }

    // The Task reads back as a Run.
    let run = store.get_run("queued").await.unwrap();
    assert_eq!(run.run_id, "queued");
    assert_eq!(run.tag_id, "lead");
    assert_eq!(run.state(), RunState::Queued);

    // Inbox keys that code matches by prefix carry the new name.
    assert_eq!(
        strings(
            &pool,
            "SELECT item_key FROM supertag_v2_operator_notification_items ORDER BY item_key"
        )
        .await,
        ["run_attention:t1", "run_interrupted:t2"]
    );
    assert_eq!(
        strings(
            &pool,
            "SELECT item_keys FROM supertag_v2_operator_notifications"
        )
        .await,
        ["[\"run_attention:t1\",\"run_interrupted:t2\"]"]
    );

    // A Team manifest field is recorded by its new path.
    assert_eq!(
        strings(&pool, "SELECT path FROM supertag_v2_manifest_fields").await,
        ["spec.wakeLimits.mutualPerRun"]
    );

    // A change to the Run still reaches its watch, through the recreated triggers.
    store.cancel_run("queued").await.unwrap();
    assert_eq!(
        strings(
            &pool,
            "SELECT DISTINCT resource_id FROM supertag_v2_watch_notices WHERE kind=2 AND resource_id='queued'"
        )
        .await,
        ["queued"]
    );
    pool.close().await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_runs_migration() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("state.db").display()
    ))
    .await;
}

async fn on_postgres<F: Future<Output = ()> + 'static>(run: impl FnOnce(String) -> F) {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_runs_migration_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(run(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL Runs migration contract failed");
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_runs_migration() {
    on_postgres(contract).await;
}
