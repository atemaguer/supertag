//! Upgrading a database gives the Projects it holds no instructions and no Workspace of their
//! own, so they keep working in their owner Tag's, and lets an operator set instructions on them.
use std::future::Future;

use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::Store;
use supertag_protocol::v2::SetProjectInstructionsRequest;
use uuid::Uuid;

/// The schema version just before `0155_project_settings`.
const PRIOR: u32 = 154;
const OPERATOR: &str = "operator:alice";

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
    // `lead` owns the Project `goal`, created before Projects had settings of their own.
    sqlx::raw_sql(
        "INSERT INTO supertag_v2_tags (tag_id,instructions,allowed_actions,revision)
         VALUES ('lead','x','[]',1);
         INSERT INTO supertag_v2_tasks (task_id,tag_id,session_id,prompt,instructions,allowed_actions,tag_revision,state,accepted_order,accepted_at_ms)
         VALUES ('start','lead','goal-session','Start','x','[]',1,3,10,100);
         INSERT INTO supertag_v2_projects (project_id,owner_tag_id,session_id,outcome,ongoing,status,revision,limit_state,created_at_ms,updated_at_ms,starting_task_id)
         VALUES ('goal','lead','goal-session','Ship the importer',0,1,3,'{}',1,1,'start');
         INSERT INTO supertag_v2_project_sessions (tag_id,session_id,project_id)
         VALUES ('lead','goal-session','goal');
         INSERT INTO supertag_v2_project_tasks (task_id,project_id,kind)
         VALUES ('start','goal','work');
         UPDATE supertag_v2_write_order SET revision=20 WHERE singleton=1;",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    pool.close().await;
}

async fn contract(url: String) {
    seed_prior_version(&url).await;
    let store = Store::open(&url).await.unwrap();
    assert_eq!(
        store.migrated(),
        Some((i64::from(PRIOR), supertag_control_plane::SCHEMA_VERSION))
    );
    let project = store.get_project(OPERATOR, "goal").await.unwrap();
    assert_eq!(project.outcome, "Ship the importer");
    assert_eq!(project.instructions, "");
    assert_eq!(project.workspace, None);
    assert_eq!(project.revision, 3);

    let changed = store
        .set_project_instructions(
            OPERATOR,
            &SetProjectInstructionsRequest {
                project_id: "goal".into(),
                operation_id: "instruct".into(),
                expected_revision: Some(3),
                instructions: "Keep the old importer working".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.instructions, "Keep the old importer working");
    assert_eq!(changed.revision, 4);
    assert_eq!(changed.workspace, None);

    // Opening it again migrates nothing and reads the same Project.
    store.close().await;
    drop(store);
    let store = Store::open(&url).await.unwrap();
    assert_eq!(store.migrated(), None);
    assert_eq!(store.get_project(OPERATOR, "goal").await.unwrap(), changed);
    store.close().await;
}

fn sqlite(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("settings.db").display()
    )
}

#[tokio::test]
async fn sqlite_projects_gain_settings() {
    let directory = tempfile::tempdir().unwrap();
    Box::pin(contract(sqlite(&directory))).await;
}

async fn with_postgres<F, Fut>(run: F)
where
    F: FnOnce(String) -> Fut + 'static,
    Fut: Future<Output = ()> + 'static,
{
    let admin_url =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let database = format!("supertag_project_settings_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { Box::pin(run(url.to_string())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_projects_gain_settings() {
    with_postgres(contract).await;
}
