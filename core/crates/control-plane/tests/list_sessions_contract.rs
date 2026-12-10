//! `list_sessions` says what each of the Tag's other Sessions is, where it stands, what this turn
//! may do with it, and what it produced, and filters by kind, state, and where it started. The
//! visibility rule is `read_session`'s: another person's conversation and its Work Sessions never
//! appear.
mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const ALICE: &str = "operator:alice";
const BOB: &str = "operator:bob";

async fn claim(store: &Store, host: &HostAuthority, id: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_task(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("expected Task");
    assert_eq!(assignment.task.unwrap().task_id, id);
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
    attempt
}

async fn finish(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    result: &str,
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
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn say(store: &Store, principal: &str, text: &str) -> Task {
    store
        .send_message(
            principal,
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

async fn submit(store: &Store, session: &str, prompt: &str) -> Task {
    store
        .submit_task(
            ALICE,
            &SubmitTaskRequest {
                tag_id: "owner".into(),
                session_id: session.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: prompt.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn list(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    kinds: &[TagSessionKind],
    states: &[TagSessionState],
    started_here: bool,
) -> Result<Vec<TagSessionSummary>, StoreError> {
    Ok(store
        .list_tag_sessions(
            &AttemptAccess::new(host, attempt),
            &ListTagSessionsRequest {
                kinds: kinds.iter().map(|kind| *kind as i32).collect(),
                states: states.iter().map(|state| *state as i32).collect(),
                started_here,
                ..Default::default()
            },
        )
        .await?
        .sessions)
}

fn ids(sessions: &[TagSessionSummary]) -> Vec<&str> {
    sessions
        .iter()
        .map(|session| session.session_id.as_str())
        .collect()
}

fn find<'a>(sessions: &'a [TagSessionSummary], id: &str) -> &'a TagSessionSummary {
    sessions
        .iter()
        .find(|session| session.session_id == id)
        .unwrap_or_else(|| panic!("{id} is not listed: {:?}", ids(sessions)))
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_tag("owner", "Help the team", vec!["files:read".into()])
        .await
        .unwrap();
    let host = support::register_host(&store, "list-sessions-host").await;

    // Alice's ad hoc Session, Bob's conversation, and an operator's Objective.
    let adhoc = submit(&store, "alice-adhoc", "Check the search index").await;
    let attempt = claim(&store, &host, &adhoc.task_id).await;
    finish(&store, &host, &attempt, "Search index healthy").await;
    let b1 = say(&store, BOB, "Plan the Q3 hiring").await;
    let attempt = claim(&store, &host, &b1.task_id).await;
    finish(&store, &host, &attempt, "Hiring plan drafted").await;
    let docs = store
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
    let attempt = claim(&store, &host, &docs.starting_task_id).await;
    finish(&store, &host, &attempt, "Docs audit done").await;
    store
        .pause_objective(
            ALICE,
            &ObjectiveActionRequest {
                objective_id: "docs".into(),
                operation_id: "pause-docs".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();

    // Alice's conversation starts a Work Session, whose turn asks it a question.
    let a1 = say(&store, ALICE, "Compare the v1 and v2 notes").await;
    let alice = a1.session_id.clone();
    let a1 = claim(&store, &host, &a1.task_id).await;
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &a1),
            &StartWorkSessionRequest {
                operation_id: "compare".into(),
                title: "Compare notes".into(),
                instruction: "Compare v1 and v2 notes".into(),
                harness: None,
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &a1, "Started a comparison").await;
    let child = claim(&store, &host, &work.latest_task_id).await;
    store
        .ask_work_session_question(
            &AttemptAccess::new(&host, &child),
            &AskWorkSessionQuestionRequest {
                operation_id: "which".into(),
                text: "Compare against v1.2 or v1.3?".into(),
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &child, "Need a version").await;
    let report = store
        .get_work_session(ALICE, &work.work_session_id)
        .await
        .unwrap()
        .report_task_id
        .unwrap();
    let report = claim(&store, &host, &report).await;
    finish(&store, &host, &report, "Asked Alice which version").await;

    // Alice's next turn lists the Tag's other Sessions it may see.
    let a2 = say(&store, ALICE, "Use v1.3").await;
    let harness = a2.harness_kind;
    let a2 = claim(&store, &host, &a2.task_id).await;
    let all = list(&store, &host, &a2, &[], &[], false).await.unwrap();
    assert_eq!(
        ids(&all),
        [
            work.work_session_id.as_str(),
            docs.session_id.as_str(),
            "alice-adhoc"
        ],
        "most recent first; never this Session or Bob's"
    );
    let listed = find(&all, &work.work_session_id);
    assert_eq!(listed.kind(), TagSessionKind::Work);
    assert_eq!(listed.title, "Compare notes");
    assert_eq!(listed.parent_session_id, alice);
    assert_eq!(listed.state(), TagSessionState::Waiting);
    assert_eq!(listed.waiting_on(), TagSessionWaitingOn::Tag);
    assert_eq!(listed.waiting_for, "Compare against v1.2 or v1.3?");
    assert!(listed.may_continue && listed.may_close);
    assert_eq!(listed.harness, harness);
    assert!(listed.deliveries.is_empty());
    let summary = listed.summary.as_ref().unwrap();
    assert!(
        summary.text.starts_with("Work Session: Compare notes\n")
            && summary.text.chars().count() <= 600,
        "{}",
        summary.text
    );
    let objective = find(&all, &docs.session_id);
    assert_eq!(objective.kind(), TagSessionKind::Objective);
    assert_eq!(objective.objective_id, "docs");
    assert_eq!(objective.title, "Keep the docs current");
    assert_eq!(objective.state(), TagSessionState::Open);
    assert!(!objective.may_continue && !objective.may_close);
    let adhoc_entry = find(&all, "alice-adhoc");
    assert_eq!(adhoc_entry.kind(), TagSessionKind::Conversation);
    assert_eq!(adhoc_entry.title, "Check the search index");
    assert_eq!(adhoc_entry.first_request, "Check the search index");

    // Filters.
    assert_eq!(
        ids(
            &list(&store, &host, &a2, &[TagSessionKind::Work], &[], false)
                .await
                .unwrap()
        ),
        [work.work_session_id.as_str()]
    );
    assert_eq!(
        ids(&list(
            &store,
            &host,
            &a2,
            &[TagSessionKind::Objective, TagSessionKind::Conversation],
            &[TagSessionState::Open],
            false
        )
        .await
        .unwrap()),
        [docs.session_id.as_str(), "alice-adhoc"]
    );
    assert_eq!(
        ids(&list(&store, &host, &a2, &[], &[], true).await.unwrap()),
        [work.work_session_id.as_str()],
        "only what this conversation started"
    );
    assert!(
        list(&store, &host, &a2, &[TagSessionKind::Thread], &[], false)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        store
            .list_tag_sessions(
                &AttemptAccess::new(&host, &a2),
                &ListTagSessionsRequest {
                    kinds: vec![0],
                    ..Default::default()
                },
            )
            .await,
        Err(StoreError::InvalidArgument(_))
    ));

    // read_session's Session says the same, without the summary it returns in its own field.
    let read = store
        .read_tag_session(
            &AttemptAccess::new(&host, &a2),
            &ReadTagSessionRequest {
                session_id: work.work_session_id.clone(),
                limit: 1,
                before: None,
            },
        )
        .await
        .unwrap();
    let session = read.session.unwrap();
    assert_eq!(session.kind(), TagSessionKind::Work);
    assert!(session.may_continue && session.summary.is_none());
    assert!(read.summary.is_some());

    // What mayContinue says, continue_session does; the Work Session then runs.
    store
        .continue_work_session(
            &AttemptAccess::new(&host, &a2),
            &ContinueWorkSessionRequest {
                operation_id: "answer".into(),
                work_session_id: work.work_session_id.clone(),
                message: "Use v1.3".into(),
            },
        )
        .await
        .unwrap();
    let running = list(&store, &host, &a2, &[], &[TagSessionState::Running], false)
        .await
        .unwrap();
    assert_eq!(ids(&running), [work.work_session_id.as_str()]);
    assert!(!running[0].may_continue && running[0].may_close);

    // Closed, it says why, and may be neither continued nor closed again.
    store
        .close_attempt_work_session(
            &AttemptAccess::new(&host, &a2),
            &CloseAttemptWorkSessionRequest {
                work_session_id: work.work_session_id.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let closed = list(&store, &host, &a2, &[], &[TagSessionState::Closed], false)
        .await
        .unwrap();
    assert_eq!(ids(&closed), [work.work_session_id.as_str()]);
    assert_eq!(closed[0].closed_reason, "closed to land");
    assert!(!closed[0].may_continue && !closed[0].may_close);
    finish(&store, &host, &a2, "Done").await;

    // Bob sees neither Alice's ad hoc Session nor her Work Session.
    let b2 = say(&store, BOB, "Anything new?").await;
    let b2 = claim(&store, &host, &b2.task_id).await;
    assert_eq!(
        ids(&list(&store, &host, &b2, &[], &[], false).await.unwrap()),
        [docs.session_id.as_str()]
    );
    finish(&store, &host, &b2, "Nothing").await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_list_sessions_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("list.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_list_sessions_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap();
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_list_sessions_{}", Uuid::new_v4().simple());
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
