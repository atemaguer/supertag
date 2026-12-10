//! One summary per Session: the one SuperTag builds from the record, `set_session_summary` in a
//! root turn and a Work Session's own turn, the line for turns after a written summary, the
//! summary a fresh start and a Work Session's report carry, and `report_objective`'s copy.
mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const ALICE: &str = "operator:alice";

async fn claim(store: &Store, host: &HostAuthority, id: &str) -> (InspectAttemptRequest, Task) {
    let assignment = store
        .claim_task(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("expected Task");
    let task = assignment.task.unwrap();
    assert_eq!(task.task_id, id);
    let attempt = InspectAttemptRequest {
        task_id: id.into(),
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
    (attempt, task)
}

async fn finish(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    result: &str,
    signal: ObjectiveSignal,
) {
    store
        .finish_task(
            host,
            &FinishTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded: true,
                result: result.into(),
                objective_signal: signal as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn say(store: &Store, text: &str) -> Task {
    store
        .send_message(
            ALICE,
            &SendMessageRequest {
                tag_id: "owner".into(),
                text: text.into(),
                operation_id: Uuid::new_v4().to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .task
        .unwrap()
}

async fn set(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    text: &str,
) -> Result<SetTagSessionSummaryResponse, StoreError> {
    store
        .set_session_summary(
            &AttemptAccess::new(host, attempt),
            &SetTagSessionSummaryRequest { text: text.into() },
        )
        .await
}

/// The summary `read_session`'s first page carries.
async fn summary(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    session: &str,
) -> SessionSummary {
    let page = store
        .read_tag_session(
            &AttemptAccess::new(host, attempt),
            &ReadTagSessionRequest {
                session_id: session.into(),
                limit: 1,
                before: None,
            },
        )
        .await
        .unwrap();
    if let Some(before) = page.next_before {
        // Later pages carry none.
        let older = store
            .read_tag_session(
                &AttemptAccess::new(host, attempt),
                &ReadTagSessionRequest {
                    session_id: session.into(),
                    limit: 1,
                    before: Some(before),
                },
            )
            .await
            .unwrap();
        assert!(older.summary.is_none());
    }
    page.summary.expect("the first page carries the summary")
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_tag("owner", "Help the team", vec!["files:read".into()])
        .await
        .unwrap();
    let host = support::register_host(&store, "summaries-host").await;

    // Before any turn finishes, SuperTag builds the summary from the record.
    let first = say(&store, "Draft release notes for v2").await;
    let session = first.session_id.clone();
    let (a1, _) = claim(&store, &host, &first.task_id).await;
    let caps = store
        .attempt_capabilities(&AttemptAccess::new(&host, &a1))
        .await
        .unwrap();
    assert!(caps.may_set_session_summary);
    assert!(!caps.delivery_note.contains("set_session_summary"));
    let built = summary(&store, &host, &a1, &session).await;
    assert_eq!(built.reason(), SessionSummaryReason::Unspecified);
    assert!(built.task_id.is_empty() && built.written_at_ms.is_none());
    assert!(
        built
            .text
            .contains("0 finished turns; a turn is in progress."),
        "{}",
        built.text
    );

    // A root turn writes its own Session's summary, within bounds.
    for refused in ["  ", &"x".repeat(4_001), "a\0b"] {
        assert!(matches!(
            set(&store, &host, &a1, refused).await,
            Err(StoreError::InvalidArgument(_))
        ));
    }
    let written = set(&store, &host, &a1, "  Goal: release notes for v2  ")
        .await
        .unwrap()
        .summary
        .unwrap();
    assert_eq!(written.text, "Goal: release notes for v2");
    assert_eq!(written.reason(), SessionSummaryReason::Tool);
    assert_eq!(written.task_id, a1.task_id);
    assert!(written.written_at_ms.is_some());
    finish(&store, &host, &a1, "Drafted", ObjectiveSignal::Progress).await;

    // The next turn starts fresh from it, and reads it unchanged: no turn finished since.
    let second = say(&store, "Add the search section").await;
    let (a2, _) = claim(&store, &host, &second.task_id).await;
    let history = store
        .get_attempt_history(&AttemptAccess::new(&host, &a2))
        .await
        .unwrap();
    assert_eq!(history.entries.len(), 1);
    assert_eq!(
        history.summary.as_ref().unwrap().text,
        "Goal: release notes for v2"
    );
    assert_eq!(
        summary(&store, &host, &a2, &session).await.text,
        "Goal: release notes for v2"
    );
    finish(
        &store,
        &host,
        &a2,
        "Search section added",
        ObjectiveSignal::Progress,
    )
    .await;

    // A turn that finished after it is one line after the written text.
    let third = say(&store, "Compare with v1").await;
    let (a3, _) = claim(&store, &host, &third.task_id).await;
    let since = summary(&store, &host, &a3, &session).await;
    assert_eq!(since.reason(), SessionSummaryReason::Tool);
    assert_eq!(
        since.text,
        "Goal: release notes for v2\n\nSince then: Add the search section -> Search section added"
    );

    // A Work Session's own turn is asked for a summary, and its report carries it ahead of
    // the result.
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &a3),
            &StartWorkSessionRequest {
                operation_id: "compare".into(),
                title: "Compare notes".into(),
                instruction: "Compare v1 and v2 notes".into(),
                harness: None,
            },
        )
        .await
        .unwrap();
    finish(
        &store,
        &host,
        &a3,
        "Started a comparison",
        ObjectiveSignal::Progress,
    )
    .await;
    let (child, _) = claim(&store, &host, &work.latest_task_id).await;
    let caps = store
        .attempt_capabilities(&AttemptAccess::new(&host, &child))
        .await
        .unwrap();
    assert!(caps.may_set_session_summary && caps.may_read_own_session);
    assert!(caps.delivery_note.contains("set_session_summary"));
    let built = summary(&store, &host, &child, &work.work_session_id).await;
    assert!(
        built.text.starts_with("Work Session: Compare notes\n"),
        "{}",
        built.text
    );
    let reported = set(&store, &host, &child, "Goal: compare <notes>")
        .await
        .unwrap()
        .summary
        .unwrap();
    assert_eq!(reported.reason(), SessionSummaryReason::Report);
    finish(&store, &host, &child, "Compared", ObjectiveSignal::Progress).await;
    let report = store
        .get_work_session(ALICE, &work.work_session_id)
        .await
        .unwrap()
        .report_task_id
        .unwrap();
    let (report, task) = claim(&store, &host, &report).await;
    let at = |marker: &str| task.prompt.find(marker).expect(marker);
    assert!(at("<work-session-summary>") < at("<work-session-result>"));
    assert!(
        task.prompt.contains("Goal: compare &lt;notes>"),
        "{}",
        task.prompt
    );
    assert!(
        task.prompt.contains("written by its turn:"),
        "{}",
        task.prompt
    );
    // The conversation's summary is its own; the report reads the Work Session's.
    assert_eq!(
        summary(&store, &host, &report, &work.work_session_id)
            .await
            .text,
        "Goal: compare <notes>"
    );
    finish(
        &store,
        &host,
        &report,
        "Reported",
        ObjectiveSignal::Progress,
    )
    .await;

    // report_objective's summary becomes its Session's.
    let objective = store
        .create_objective(
            "operator:carol",
            &CreateObjectiveRequest {
                operation_id: "docs".into(),
                objective_id: "docs".into(),
                owner_tag_id: "owner".into(),
                outcome: "Keep the docs current".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let (start, task) = claim(&store, &host, &objective.starting_task_id).await;
    let built = summary(&store, &host, &start, &task.session_id).await;
    assert!(
        built
            .text
            .starts_with("Objective docs [working]: Keep the docs current\n"),
        "{}",
        built.text
    );
    finish(
        &store,
        &host,
        &start,
        "Docs are current: the search page was rewritten.",
        ObjectiveSignal::ReadyForReview,
    )
    .await;
    let after = say(&store, "Anything new?").await;
    let (a4, _) = claim(&store, &host, &after.task_id).await;
    let copied = summary(&store, &host, &a4, &task.session_id).await;
    assert_eq!(copied.reason(), SessionSummaryReason::Objective);
    assert_eq!(
        copied.text,
        "Docs are current: the search page was rewritten."
    );
    assert_eq!(copied.task_id, start.task_id);
    finish(&store, &host, &a4, "Nothing new", ObjectiveSignal::Progress).await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_session_summaries_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("summaries.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_session_summaries_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap();
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_summaries_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
