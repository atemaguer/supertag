//! Upgrading a database that holds Objectives reads them back as Projects. The tables, columns,
//! views and triggers take the new name, the stored keys that code matches by prefix are
//! rewritten, and a change to the Project still reaches its watch.
use std::future::Future;

use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::Store;
use supertag_protocol::v2::{ProjectActionRequest, ProjectStatus};
use uuid::Uuid;

/// The schema version just before `0154_projects`.
const PRIOR: u32 = 153;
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
    // `lead` owns the Objective `goal`, created before the rename. Its Session holds one bound
    // notice turn and its starting turn, its completion of revision 1 was reported once, and an
    // operator was notified of its budget and deadline. Team `crew` limits wakes per Objective.
    let newline = if backend == "sqlite" {
        "char(10)"
    } else {
        "chr(10)"
    };
    sqlx::raw_sql(&format!(
        "INSERT INTO supertag_v2_tags (tag_id,instructions,allowed_actions,revision)
         VALUES ('lead','x','[]',1);
         INSERT INTO supertag_v2_teams (team_id,name,revision,created_at_ms,updated_at_ms,wake_objective_hourly_limit)
         VALUES ('crew','crew',1,1,1,7);
         INSERT INTO supertag_v2_team_members (team_id,tag_id) VALUES ('crew','lead');
         INSERT INTO supertag_v2_tasks (task_id,tag_id,session_id,prompt,instructions,allowed_actions,tag_revision,state,accepted_order,accepted_at_ms)
         VALUES ('start','lead','goal-session','Start','x','[]',1,3,10,100),
                ('notice','lead','goal-session','Budget','x','[]',1,3,11,110),
                ('report','lead','surface-status:goal','Report','x','[]',1,3,12,120);
         INSERT INTO supertag_v2_objectives (objective_id,owner_tag_id,session_id,outcome,ongoing,status,revision,limit_state,created_at_ms,updated_at_ms,starting_task_id)
         VALUES ('goal','lead','goal-session','Ship the importer',0,1,1,'{{}}',1,1,'start');
         INSERT INTO supertag_v2_objective_sessions (tag_id,session_id,objective_id)
         VALUES ('lead','goal-session','goal');
         INSERT INTO supertag_v2_objective_tasks (task_id,objective_id,kind)
         VALUES ('start','goal','work'),('notice','goal','notice');
         INSERT INTO supertag_v2_objective_notices (objective_id,notice_key,task_id,home)
         VALUES ('goal','report:objective-completed:1@thread','report','thread');
         INSERT INTO supertag_v2_session_inputs (input_id,tag_id,session_id,position,kind,source_key,requester,audience,admitted_task_id,task_id,bound_at_ms,created_at_ms)
         VALUES ('home','lead','goal-session',10,1,'objective-home' || {newline} || 'goal','client:bob','','start','start',100,100),
                ('budget','lead','goal-session',11,8,'objective' || {newline} || 'goal' || {newline} || 'budget','objective:goal','','notice','notice',110,110);
         INSERT INTO supertag_v2_operator_notifications (notification_id,principal,destination_key,provider,objective_id,item_keys,text,more,immediate,status,max_attempts,available_at_ms,delivered_at_ms,created_at_ms,created_order)
         VALUES ('n1','operator:alice','d1',1,'goal','[\"objective_budget:goal:budget-exhausted-100\",\"objective_limit:goal:deadline-passed-5\"]','Budget',0,1,3,3,1,2,1,13);
         INSERT INTO supertag_v2_operator_notification_items (principal,destination_key,item_key,notification_id)
         VALUES ('operator:alice','d1','objective_budget:goal:budget-exhausted-100','n1'),
                ('operator:alice','d1','objective_limit:goal:deadline-passed-5','n1');
         INSERT INTO supertag_v2_manifest_fields (kind,name,path,manager,value_digest)
         VALUES ('Team','crew','spec.wakeLimits.perObjectivePerHour','manifest','d'),
                ('Team','crew','spec.wakeLimits.perTagPerHour','manifest','d');
         UPDATE supertag_v2_write_order SET revision=20 WHERE singleton=1;"
    ))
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
        "SELECT 1 FROM supertag_v2_objectives",
        "SELECT 1 FROM supertag_v2_objective_tasks",
        "SELECT objective_id FROM supertag_v2_projects",
        "SELECT objective_id FROM supertag_v2_watch_tasks",
        "SELECT finish_objective_signal FROM supertag_v2_tasks",
    ] {
        assert!(sqlx::query(old).fetch_all(&pool).await.is_err(), "{old}");
    }

    // The Objective reads back as a Project, with its Session and Tasks.
    let project = store.get_project(OPERATOR, "goal").await.unwrap();
    assert_eq!(project.project_id, "goal");
    assert_eq!(project.owner_tag_id, "lead");
    assert_eq!(project.session_id, "goal-session");
    assert_eq!(project.outcome, "Ship the importer");
    assert_eq!(project.status(), ProjectStatus::Working);
    assert_eq!(
        strings(
            &pool,
            "SELECT task_id FROM supertag_v2_project_tasks WHERE project_id='goal' ORDER BY task_id"
        )
        .await,
        ["notice", "start"]
    );
    let team = store.get_team(OPERATOR, "crew").await.unwrap();
    assert_eq!(team.wake_limits.unwrap().per_project_per_hour, Some(7));

    // Stored keys that code matches by prefix carry the new name.
    assert_eq!(
        strings(
            &pool,
            "SELECT source_key || '|' || requester FROM supertag_v2_session_inputs ORDER BY position"
        )
        .await,
        ["project-home\ngoal|client:bob", "project\ngoal\nbudget|project:goal"]
    );
    assert_eq!(
        strings(&pool, "SELECT notice_key FROM supertag_v2_project_notices").await,
        ["report:project-completed:1@thread"]
    );
    assert_eq!(
        strings(
            &pool,
            "SELECT item_key FROM supertag_v2_operator_notification_items ORDER BY item_key"
        )
        .await,
        [
            "project_budget:goal:budget-exhausted-100",
            "project_limit:goal:deadline-passed-5"
        ]
    );
    assert_eq!(
        strings(
            &pool,
            "SELECT item_keys FROM supertag_v2_operator_notifications"
        )
        .await,
        ["[\"project_budget:goal:budget-exhausted-100\",\"project_limit:goal:deadline-passed-5\"]"]
    );
    assert_eq!(
        strings(
            &pool,
            "SELECT path FROM supertag_v2_manifest_fields ORDER BY path"
        )
        .await,
        [
            "spec.wakeLimits.perProjectPerHour",
            "spec.wakeLimits.perTagPerHour"
        ]
    );

    // A change to the Project still reaches its watch, through the recreated triggers.
    store
        .pause_project(
            OPERATOR,
            &ProjectActionRequest {
                operation_id: "pause".into(),
                project_id: "goal".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        strings(
            &pool,
            "SELECT DISTINCT project_id FROM supertag_v2_watch_notices WHERE kind=4 AND resource_id='goal'"
        )
        .await,
        ["goal"]
    );
    pool.close().await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_projects_migration() {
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
    let name = format!(
        "supertag_rust_projects_migration_{}",
        Uuid::new_v4().simple()
    );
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
    outcome.expect("PostgreSQL Projects migration contract failed");
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_projects_migration() {
    on_postgres(contract).await;
}
