//! A full Tag defers Project owners until space returns.
mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:alice";
const NOW: i64 = 1_893_456_000_000;

async fn submit(store: &Store, tag: &str, session: &str) -> Run {
    store
        .submit_run(
            OP,
            &SubmitRunRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Plan the work".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn run(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(assignment.run.as_ref().unwrap().run_id, expected);
    start_claimed(store, host, assignment).await
}

async fn start_claimed(
    store: &Store,
    host: &HostAuthority,
    assignment: Assignment,
) -> InspectAttemptRequest {
    let run = assignment.run.unwrap();
    let attempt = InspectAttemptRequest {
        run_id: run.run_id,
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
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

fn start(operation: &str, title: &str) -> StartWorkSessionRequest {
    StartWorkSessionRequest {
        operation_id: operation.into(),
        title: title.into(),
        instruction: "Do this part".into(),
        ..Default::default()
    }
}

async fn put(store: &Store, tag: &str, max: Option<u32>) -> Result<Tag, StoreError> {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: tag.into(),
            instructions: "Plan and delegate".into(),
            allowed_actions: vec!["files:read".into()],
            max_work_sessions: max,
            ..Default::default()
        })
        .await
}

async fn finish(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) {
    settle(store, host, attempt, Some(ProjectSignal::Progress)).await;
}

/// Claims, starts and finishes every queued Run, the turns and their reports.
async fn drain(store: &Store, host: &HostAuthority) {
    while let Some(assignment) = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
    {
        let attempt = start_claimed(store, host, assignment).await;
        finish(store, host, &attempt).await;
    }
}

async fn turns(store: &Store, session: &str) -> Vec<Run> {
    store
        .list_runs(
            OP,
            &ListRunsRequest {
                tag_id: "lead".into(),
                session_id: session.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .runs
}

async fn refused(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) {
    let request = start("part", "Delegate this part");
    for _ in 0..2 {
        assert!(matches!(
            store
                .start_work_session(&AttemptAccess::new(host, attempt), &request)
                .await,
            Err(StoreError::FailedPrecondition(_))
        ));
    }
}

async fn settle(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    signal: Option<ProjectSignal>,
) {
    let request = FinishRunRequest {
        run_id: attempt.run_id.clone(),
        attempt_id: attempt.attempt_id.clone(),
        lease_token: attempt.lease_token.clone(),
        succeeded: signal.is_some(),
        result: "Waiting for capacity".into(),
        project_signal: signal.unwrap_or(ProjectSignal::Progress) as i32,
        ..Default::default()
    };
    store.finish_run(host, &request).await.unwrap();
    store.finish_run(host, &request).await.unwrap();
}

async fn owner(
    store: &Store,
    host: &HostAuthority,
    id: &str,
    pressure: bool,
    signal: Option<ProjectSignal>,
) -> Project {
    let project = store
        .create_project(
            OP,
            &CreateProjectRequest {
                project_id: id.into(),
                operation_id: format!("create-{id}"),
                owner_tag_id: "lead".into(),
                outcome: "Ship it".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let attempt = run(store, host, &project.starting_run_id).await;
    if pressure {
        refused(store, host, &attempt).await;
    }
    settle(store, host, &attempt, signal).await;
    store.sweep_projects().await.unwrap();
    assert_eq!(turns(store, &project.session_id).await.len(), 1, "{id}");
    project
}

fn action(id: &str, operation: &str) -> ProjectActionRequest {
    ProjectActionRequest {
        project_id: id.into(),
        operation_id: format!("{operation}-{id}"),
        reason: String::new(),
    }
}

async fn open(url: &str) -> Store {
    Store::open(url).await.unwrap().with_execution_clock(|| NOW)
}

async fn wake(store: &Store, project: &Project) -> String {
    let runs = turns(store, &project.session_id).await;
    assert_eq!(runs.len(), 2, "{}", project.project_id);
    assert_eq!(runs[0].state(), RunState::Queued);
    assert_eq!(runs[1].run_id, project.starting_run_id);
    runs[0].run_id.clone()
}

async fn contract(url: String) {
    let store = open(&url).await;
    let host = support::register_host(&store, "worker").await;
    put(&store, "lead", Some(1)).await.unwrap();
    let holder = submit(&store, "lead", "holder").await;
    let attempt = run(&store, &host, &holder.run_id).await;
    let existing = store
        .start_work_session(
            &AttemptAccess::new(&host, &attempt),
            &start("existing", "Existing work"),
        )
        .await
        .unwrap();
    finish(&store, &host, &attempt).await;
    drain(&store, &host).await;
    assert_eq!(store.get_tag("lead").await.unwrap().open_work_sessions, 1);

    let ordinary = submit(&store, "lead", "ordinary").await;
    let attempt = run(&store, &host, &ordinary.run_id).await;
    refused(&store, &host, &attempt).await;
    finish(&store, &host, &attempt).await;

    let blocked = Some(ProjectSignal::Blocked);
    let unrelated = owner(&store, &host, "unrelated", false, blocked).await;
    let superseded = owner(&store, &host, "superseded", true, blocked).await;
    let fresh = submit(&store, "lead", &superseded.session_id).await;
    let attempt = run(&store, &host, &fresh.run_id).await;
    settle(&store, &host, &attempt, blocked).await;
    let paused = owner(&store, &host, "paused", true, blocked).await;
    store
        .pause_project(OP, &action("paused", "pause"))
        .await
        .unwrap();
    let cancelled = owner(&store, &host, "cancelled", true, blocked).await;
    store
        .cancel_project(OP, &action("cancelled", "cancel"))
        .await
        .unwrap();
    let review = owner(
        &store,
        &host,
        "review",
        true,
        Some(ProjectSignal::ReadyForReview),
    )
    .await;

    // Same clock, reverse lexical order. Progress and failure must both
    // suppress the ordinary immediate retry while the Tag is full.
    let first = owner(&store, &host, "zulu", true, blocked).await;
    let next = owner(&store, &host, "bravo", true, Some(ProjectSignal::Progress)).await;
    let last = owner(&store, &host, "alpha", true, None).await;
    store.close().await;

    let store = open(&url).await;
    store.sweep_projects().await.unwrap();
    assert_eq!(turns(&store, &first.session_id).await.len(), 1);
    store
        .close_work_session(
            OP,
            &CloseWorkSessionRequest {
                work_session_id: existing.work_session_id,
                delivery_pulled: false,
                discard: false,
            },
        )
        .await
        .unwrap();
    store.sweep_projects().await.unwrap();
    let wake_id = wake(&store, &first).await;
    assert_eq!(
        store.get_project(OP, "zulu").await.unwrap().status(),
        ProjectStatus::Working
    );
    store.close().await;

    let store = open(&url).await;
    store.sweep_projects().await.unwrap();
    assert_eq!(wake(&store, &first).await, wake_id);
    let attempt = run(&store, &host, &wake_id).await;
    store.sweep_projects().await.unwrap();
    for project in [&paused, &cancelled, &review, &unrelated, &next, &last] {
        assert_eq!(turns(&store, &project.session_id).await.len(), 1);
    }
    assert_eq!(turns(&store, "ordinary").await.len(), 1);
    assert_eq!(turns(&store, &superseded.session_id).await.len(), 2);
    assert_eq!(
        store.get_project(OP, "superseded").await.unwrap().status(),
        ProjectStatus::Blocked
    );

    // A different Run reporting the same text has no capacity refusal.
    settle(&store, &host, &attempt, blocked).await;
    store.sweep_projects().await.unwrap();
    let attempt = run(&store, &host, &wake(&store, &next).await).await;
    assert_eq!(turns(&store, &last.session_id).await.len(), 1);
    settle(&store, &host, &attempt, blocked).await;
    store.sweep_projects().await.unwrap();
    let attempt = run(&store, &host, &wake(&store, &last).await).await;
    let access = AttemptAccess::new(&host, &attempt);
    let request = start("part", "Delegate this part");
    let child = store.start_work_session(&access, &request).await.unwrap();
    let replay = store.start_work_session(&access, &request).await.unwrap();
    assert_eq!(child.work_session_id, replay.work_session_id);
    assert_eq!(child.project_id.as_deref(), Some("alpha"));
    assert_eq!(store.get_tag("lead").await.unwrap().open_work_sessions, 1);
    finish(&store, &host, &attempt).await;
    store
        .resume_project(OP, &action("paused", "resume"))
        .await
        .unwrap();
    store.sweep_projects().await.unwrap();
    assert_eq!(turns(&store, &paused.session_id).await.len(), 1);
    assert_eq!(turns(&store, &first.session_id).await.len(), 2);
    assert_eq!(turns(&store, &last.session_id).await.len(), 2);
    store
        .close_work_session(
            OP,
            &CloseWorkSessionRequest {
                work_session_id: child.work_session_id,
                delivery_pulled: false,
                discard: false,
            },
        )
        .await
        .unwrap();
    store.sweep_projects().await.unwrap();
    wake(&store, &paused).await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_capacity_recovery() {
    let directory = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("capacity.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
async fn postgres_capacity_recovery() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    let name = format!("supertag_capacity_{}", Uuid::new_v4().simple());
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.expect("PostgreSQL capacity recovery contract failed");
}
