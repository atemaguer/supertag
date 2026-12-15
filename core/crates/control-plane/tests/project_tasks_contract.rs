//! A Project's task list, on SQLite and PostgreSQL.
//!
//! - The Project's conversation and an operator create, edit, order and cancel Tasks. A Work
//!   Session of the Project only claims a Task and changes the state and note of one it holds.
//! - Two Work Sessions claiming one Task at once: exactly one wins. Moving it to open releases it.
//! - A Project holds at most 200 unfinished Tasks.
//! - A Task a Work Session moves to blocked runs as the conversation's next turn, with its note.
//! - Every turn of the Project's Sessions reads the list in compact form in its instructions.
//! - Turns outside a Project, and every turn of a closed Project, have no task tools.

mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:ada";
const NOW: i64 = 1_893_456_000_000;

/// Claims the next Run on `host` and starts it. The Run is as the claim handed it.
async fn next(store: &Store, host: &HostAuthority) -> (Run, AttemptAccess) {
    let claim = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("a Run waits");
    let run = claim.run.unwrap();
    let attempt = InspectAttemptRequest {
        run_id: run.run_id.clone(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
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
    (run, AttemptAccess::new(host, &attempt))
}

async fn finish(store: &Store, access: &AttemptAccess) {
    let lease = access.lease();
    store
        .finish_run(
            access.host(),
            &FinishRunRequest {
                run_id: lease.run_id.clone(),
                attempt_id: lease.attempt_id.clone(),
                lease_token: lease.lease_token.clone(),
                succeeded: true,
                result: "Done".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn access(store: &Store, attempt: &AttemptAccess) -> ProjectTaskAccess {
    store
        .attempt_capabilities(attempt)
        .await
        .unwrap()
        .project_tasks()
}

fn create(title: &str) -> CreateProjectTaskRequest {
    CreateProjectTaskRequest {
        title: title.into(),
        ..Default::default()
    }
}

async fn current(store: &Store, number: u32) -> ProjectTask {
    store
        .list_project_tasks(
            OP,
            &ListProjectTasksRequest {
                project_id: "site".into(),
                include_done: true,
            },
        )
        .await
        .unwrap()
        .tasks
        .into_iter()
        .find(|task| task.number == number)
        .unwrap()
}

fn refused<T: std::fmt::Debug>(result: Result<T, StoreError>, says: &str) {
    match result {
        Err(StoreError::FailedPrecondition(message)) => {
            assert!(message.contains(says), "{message}")
        }
        other => panic!("expected a refusal saying {says:?}: {other:?}"),
    }
}

async fn titles(store: &Store, project: &str) -> Vec<(u32, String)> {
    store
        .list_project_tasks(
            OP,
            &ListProjectTasksRequest {
                project_id: project.into(),
                include_done: false,
            },
        )
        .await
        .unwrap()
        .tasks
        .into_iter()
        .map(|task| (task.number, task.title))
        .collect()
}

async fn contract(url: String) {
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    let pool = sqlx::AnyPool::connect(&url).await.unwrap();
    let update = async |number| UpdateProjectTaskRequest {
        number,
        expected_revision: current(&store, number).await.revision,
        ..Default::default()
    };
    let claim_for = async |number| ClaimProjectTaskRequest {
        number,
        expected_revision: current(&store, number).await.revision,
    };
    let host = support::register_host(&store, "laptop").await;
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "lead".into(),
            instructions: "Lead the site".into(),
            allowed_actions: vec!["files:read".into()],
            ..Default::default()
        })
        .await
        .unwrap();

    // A turn outside any Project has no task tools and no list.
    store
        .submit_run(
            OP,
            &SubmitRunRequest {
                tag_id: "lead".into(),
                session_id: "chat".into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "How is the site?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let (chat, chat_attempt) = next(&store, &host).await;
    assert_eq!(chat.session_id, "chat");
    assert_eq!(
        access(&store, &chat_attempt).await,
        ProjectTaskAccess::Unspecified
    );
    refused(
        store
            .list_attempt_tasks(&chat_attempt, &ListProjectTasksRequest::default())
            .await,
        "Only a Project's conversation and its Work Sessions",
    );
    finish(&store, &chat_attempt).await;

    store
        .create_project(
            OP,
            &CreateProjectRequest {
                project_id: "site".into(),
                operation_id: "create-site".into(),
                owner_tag_id: "lead".into(),
                outcome: "Publish the site".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // The conversation writes the list. An empty list adds nothing to a turn.
    let (start, lead) = next(&store, &host).await;
    assert!(!start.instructions.contains("task list"));
    assert_eq!(access(&store, &lead).await, ProjectTaskAccess::Coordinate);
    let parser = store
        .create_attempt_task(&lead, &create("Write the parser"))
        .await
        .unwrap();
    assert_eq!((parser.number, parser.position), (1, 1));
    assert_eq!(parser.state(), ProjectTaskState::Open);
    // A retried create finds the Task it made.
    assert_eq!(
        store
            .create_attempt_task(&lead, &create("Write the parser"))
            .await
            .unwrap()
            .number,
        1
    );
    store
        .create_attempt_task(&lead, &create("Write the docs"))
        .await
        .unwrap();
    let first = store
        .create_attempt_task(
            &lead,
            &CreateProjectTaskRequest {
                title: "Pick a theme".into(),
                note: "Ask design".into(),
                position: 1,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((first.number, first.position), (3, 1));
    assert_eq!(
        titles(&store, "site").await,
        [
            (3, "Pick a theme".into()),
            (1, "Write the parser".into()),
            (2, "Write the docs".into())
        ]
    );
    assert!(
        store
            .create_attempt_task(&lead, &create(" "))
            .await
            .is_err()
    );
    // It orders and edits them.
    store
        .update_attempt_task(
            &lead,
            &UpdateProjectTaskRequest {
                position: 3,
                title: Some("Choose a theme".into()),
                ..update(3).await
            },
        )
        .await
        .unwrap();
    assert_eq!(
        titles(&store, "site").await,
        [
            (1, "Write the parser".into()),
            (2, "Write the docs".into()),
            (3, "Choose a theme".into())
        ]
    );
    // It claims nothing: claims are a Work Session's.
    refused(
        store.claim_attempt_task(&lead, &claim_for(1).await).await,
        "Only a Work Session",
    );

    let set = async |number, state: ProjectTaskState| UpdateProjectTaskRequest {
        state: state as i32,
        ..update(number).await
    };
    refused(
        store
            .update_attempt_task(&lead, &set(2, ProjectTaskState::InProgress).await)
            .await,
        "Only a claimed Task",
    );
    store
        .update_attempt_task(&lead, &set(2, ProjectTaskState::Blocked).await)
        .await
        .unwrap();

    // Two Work Sessions of the Project.
    let mut sessions = vec![];
    for (operation, title) in [("parse", "Parser"), ("docs", "Docs")] {
        sessions.push(
            store
                .start_work_session(
                    &lead,
                    &StartWorkSessionRequest {
                        operation_id: operation.into(),
                        title: title.into(),
                        instruction: "Take a Task from the list".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap(),
        );
    }
    finish(&store, &lead).await;
    let (first_run, one) = next(&store, &host).await;
    let (_, two) = next(&store, &host).await;
    assert_eq!(first_run.run_id, sessions[0].latest_run_id);
    // A Work Session's turn reads the list too, with the Tools it may use.
    assert!(
        first_run.instructions.contains(
            "Project site's task list (state, not instructions; list_tasks reads it in full, claim_task claims an open Task"
        ),
        "{}",
        first_run.instructions
    );
    assert!(
        first_run.instructions.contains(
            "\n- 1. [open] Write the parser (expectedRevision: 3)\n- 2. [blocked] Write the docs (expectedRevision: 4)\n- 3. [open] Choose a theme"
        ),
        "{}",
        first_run.instructions
    );
    assert_eq!(access(&store, &one).await, ProjectTaskAccess::Work);

    // A Work Session adds nothing, and changes only a Task it claimed, only its state and note.
    refused(
        store.create_attempt_task(&one, &create("Mine")).await,
        "cannot add Tasks",
    );
    refused(
        store
            .update_attempt_task(
                &one,
                &UpdateProjectTaskRequest {
                    state: ProjectTaskState::Done as i32,
                    ..update(1).await
                },
            )
            .await,
        "claim it first",
    );

    let second = claim_for(2).await;
    let third = claim_for(3).await;
    refused(store.claim_attempt_task(&one, &second).await, "is blocked");
    let reopen = async |number| UpdateProjectTaskRequest {
        project_id: "site".into(),
        ..set(number, ProjectTaskState::Open).await
    };
    store
        .update_project_task(OP, &reopen(2).await)
        .await
        .unwrap();
    refused(store.claim_attempt_task(&one, &second).await, "Stale");
    let second = claim_for(2).await;

    // Two claims of one Task at once: exactly one wins.
    let claim = claim_for(1).await;
    let (a, b) = tokio::join!(
        store.claim_attempt_task(&one, &claim),
        store.claim_attempt_task(&two, &claim)
    );
    let (winner, loser, won) = match (a, b) {
        (Ok(won), Err(StoreError::FailedPrecondition(why))) => {
            assert!(why.contains("Stale"), "{why}");
            (&one, &two, won)
        }
        (Err(StoreError::FailedPrecondition(why)), Ok(won)) => {
            assert!(why.contains("Stale"), "{why}");
            (&two, &one, won)
        }
        other => panic!("two claims of one Task did not end with exactly one: {other:?}"),
    };
    let task = won.task.unwrap();
    assert_eq!(task.state(), ProjectTaskState::InProgress);
    let holder = task.owner_session_id.clone();
    assert!(holder.starts_with("work/"), "{holder}");
    // Its holder claims it again without harm; the other cannot until it is released.
    let claim = claim_for(1).await;
    store.claim_attempt_task(winner, &claim).await.unwrap();
    refused(
        store.claim_attempt_task(loser, &claim).await,
        "is claimed by Session",
    );
    refused(
        store
            .update_attempt_task(
                winner,
                &UpdateProjectTaskRequest {
                    title: Some("Renamed".into()),
                    ..update(1).await
                },
            )
            .await,
        "only the state and note",
    );
    // Open releases the claim; the other Session then claims it.
    let stale_edit = set(1, ProjectTaskState::Done).await;
    let released = store
        .update_attempt_task(
            winner,
            &UpdateProjectTaskRequest {
                state: ProjectTaskState::Open as i32,
                note: Some("Draft saved".into()),
                ..update(1).await
            },
        )
        .await
        .unwrap();
    assert_eq!(released.task.unwrap().owner_session_id, "");
    refused(store.claim_attempt_task(loser, &claim).await, "Stale");
    let taken = store
        .claim_attempt_task(loser, &claim_for(1).await)
        .await
        .unwrap()
        .task
        .unwrap();
    assert_ne!(taken.owner_session_id, holder);
    assert_eq!(taken.note, "Draft saved");
    assert_eq!(
        taken.holder_session_ids,
        [holder.clone(), taken.owner_session_id.clone()]
    );
    refused(store.update_attempt_task(loser, &stale_edit).await, "Stale");
    refused(
        store
            .update_attempt_task(loser, &set(1, ProjectTaskState::Cancelled).await)
            .await,
        "only the state and note",
    );
    // The conversation's own changes wake nobody; a Work Session's move to blocked wakes it.
    let blocked = store
        .update_attempt_task(
            loser,
            &UpdateProjectTaskRequest {
                state: ProjectTaskState::Blocked as i32,
                note: Some("Needs the <deploy> token".into()),
                ..update(1).await
            },
        )
        .await
        .unwrap();
    assert_eq!(
        blocked.wake,
        "The Project's conversation takes this as its next turn."
    );
    refused(
        store.claim_attempt_task(loser, &second).await,
        "already holds Task 1",
    );
    // Moving it to blocked again changes nothing and wakes nobody.
    let again = store
        .update_attempt_task(
            loser,
            &UpdateProjectTaskRequest {
                state: ProjectTaskState::Blocked as i32,
                ..update(1).await
            },
        )
        .await
        .unwrap();
    assert_eq!(again.wake, "");
    // Blocked again after it moved on, it wakes the conversation again.
    for state in [ProjectTaskState::InProgress, ProjectTaskState::Blocked] {
        let moved = store
            .update_attempt_task(
                loser,
                &UpdateProjectTaskRequest {
                    state: state as i32,
                    ..update(1).await
                },
            )
            .await
            .unwrap();
        assert_eq!(
            moved.wake,
            if state == ProjectTaskState::Blocked {
                "The Project's conversation takes this as its next turn."
            } else {
                ""
            }
        );
    }
    let notices: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_project_notices WHERE notice_key LIKE 'task-blocked:1:%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(notices, 2);
    // Two claims by the same Session for different Tasks serialize too.
    let (a, b) = tokio::join!(
        store.claim_attempt_task(winner, &second),
        store.claim_attempt_task(winner, &third)
    );
    let number = match (a, b) {
        (Ok(_), other) => {
            refused(other, "already holds Task 2");
            2
        }
        (other, Ok(_)) => {
            refused(other, "already holds Task 3");
            3
        }
        other => panic!("expected one active claim: {other:?}"),
    };
    let done = set(number, ProjectTaskState::Done).await;
    store.update_attempt_task(winner, &done).await.unwrap();
    refused(store.update_attempt_task(winner, &done).await, "Stale");
    refused(
        store
            .update_attempt_task(winner, &set(number, ProjectTaskState::InProgress).await)
            .await,
        "is done",
    );
    store
        .update_project_task(OP, &reopen(number).await)
        .await
        .unwrap();

    // Closing does not release a claim until the running Attempt settles.
    store
        .claim_attempt_task(winner, &claim_for(2).await)
        .await
        .unwrap();
    let progress = store
        .update_attempt_task(
            winner,
            &UpdateProjectTaskRequest {
                note: Some("Draft sent for review".into()),
                ..update(2).await
            },
        )
        .await
        .unwrap()
        .task
        .unwrap();
    store
        .close_work_session(
            OP,
            &CloseWorkSessionRequest {
                work_session_id: holder.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store.sweep_work_sessions().await.unwrap();
    let list = ListProjectTasksRequest {
        project_id: "site".into(),
        ..Default::default()
    };
    assert_eq!(
        store.list_project_tasks(OP, &list).await.unwrap().tasks[1].owner_session_id,
        holder
    );

    finish(&store, &one).await;
    finish(&store, &two).await;
    store.sweep_work_sessions().await.unwrap();
    let recovered = &store.list_project_tasks(OP, &list).await.unwrap().tasks[1];
    assert_eq!(recovered.state(), ProjectTaskState::Open);
    assert!(recovered.owner_session_id.is_empty());
    assert_eq!(recovered.holder_session_ids.last(), Some(&holder));
    assert_eq!(recovered.note, progress.note);
    assert_eq!(recovered.revision, progress.revision + 1);

    // A queued parent report reads fresh instructions at claim time.
    let coalesced = store
        .update_project_task(
            OP,
            &UpdateProjectTaskRequest {
                project_id: "site".into(),
                ..set(3, ProjectTaskState::Blocked).await
            },
        )
        .await
        .unwrap();
    assert!(
        coalesced.wake.contains("queued Work Session report"),
        "{}",
        coalesced.wake
    );

    // The conversation's next turn is the notice, with the note, and reads the list in compact
    // form: who holds each Task, and a blocked Task's note.
    let project = store.get_project(OP, "site").await.unwrap();
    let (notice, notice_attempt) = next(&store, &host).await;
    assert_eq!(notice.session_id, project.session_id);
    assert!(
        notice
            .prompt
            .contains("Task 1 of this Project's list, \"Write the parser\", is blocked")
            && notice.prompt.contains("Needs the &lt;deploy&gt; token"),
        "{}",
        notice.prompt
    );
    assert!(
        notice.instructions.contains(&format!(
            "\n- 1. [blocked, {}] Write the parser (note: Needs the &lt;deploy&gt; token)",
            sessions
                .iter()
                .find(|session| session.work_session_id != holder)
                .unwrap()
                .work_session_id
        )),
        "{}",
        notice.instructions
    );
    assert!(
        notice
            .instructions
            .contains("create_task and update_task change it")
    );
    // A conversation's move to blocked wakes nobody.
    let own = store
        .update_attempt_task(
            &notice_attempt,
            &UpdateProjectTaskRequest {
                state: ProjectTaskState::Blocked as i32,
                ..update(2).await
            },
        )
        .await
        .unwrap();
    assert_eq!(own.wake, "");
    finish(&store, &notice_attempt).await;

    let blocked = &store.list_project_tasks(OP, &list).await.unwrap().tasks[0];
    store
        .close_work_session(
            OP,
            &CloseWorkSessionRequest {
                work_session_id: blocked.owner_session_id.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let action = |id: &str| ProjectActionRequest {
        project_id: "site".into(),
        operation_id: id.into(),
        ..Default::default()
    };
    store.pause_project(OP, &action("pause")).await.unwrap();
    store.sweep_work_sessions().await.unwrap();
    assert_eq!(
        &store.list_project_tasks(OP, &list).await.unwrap().tasks[0],
        blocked
    );
    store.resume_project(OP, &action("resume")).await.unwrap();
    store.sweep_work_sessions().await.unwrap();
    let released = &store.list_project_tasks(OP, &list).await.unwrap().tasks[0];
    assert_eq!(released.state(), ProjectTaskState::Blocked);
    assert_eq!(released.note, blocked.note);
    assert!(released.owner_session_id.is_empty());

    // The overview and read_project show the list; people read it there.
    let overview = store
        .project_overview(
            OP,
            &GetProjectOverviewRequest {
                project_id: "site".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        overview
            .tasks
            .iter()
            .map(|task| task.number)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );

    // At most 200 unfinished Tasks.
    for n in 4..=200 {
        store
            .create_project_task(
                OP,
                &CreateProjectTaskRequest {
                    project_id: "site".into(),
                    title: format!("Task {n}"),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    let extra = CreateProjectTaskRequest {
        project_id: "site".into(),
        title: "One too many".into(),
        ..Default::default()
    };
    refused(
        store.create_project_task(OP, &extra).await,
        "at most 200 Tasks",
    );
    store
        .update_project_task(
            OP,
            &UpdateProjectTaskRequest {
                project_id: "site".into(),
                state: ProjectTaskState::Done as i32,
                ..update(3).await
            },
        )
        .await
        .unwrap();
    let added = store.create_project_task(OP, &extra).await.unwrap();
    assert_eq!(added.number, 201);
    // A done Task does not come back while the list is full.
    refused(
        store
            .update_project_task(
                OP,
                &UpdateProjectTaskRequest {
                    project_id: "site".into(),
                    state: ProjectTaskState::Open as i32,
                    ..update(3).await
                },
            )
            .await,
        "at most 200 Tasks",
    );
    // An operator cancels one; its number is not used again.
    store
        .update_project_task(
            OP,
            &UpdateProjectTaskRequest {
                project_id: "site".into(),
                state: ProjectTaskState::Cancelled as i32,
                ..update(201).await
            },
        )
        .await
        .unwrap();
    let listed = store
        .list_project_tasks(
            OP,
            &ListProjectTasksRequest {
                project_id: "site".into(),
                include_done: true,
            },
        )
        .await
        .unwrap();
    assert_eq!((listed.tasks.len(), listed.done), (201, 1));
    assert_eq!(
        listed.tasks.last().unwrap().state(),
        ProjectTaskState::Cancelled
    );
    assert!(
        !titles(&store, "site")
            .await
            .iter()
            .any(|(number, _)| *number == 201)
    );
    refused(
        store.update_project_task(OP, &reopen(201).await).await,
        "is cancelled",
    );
    let positions: Vec<u32> = listed.tasks.iter().map(|task| task.position).collect();
    assert_eq!(positions, (1..=201).collect::<Vec<_>>());
    assert_eq!(
        store
            .create_project_task(
                OP,
                &CreateProjectTaskRequest {
                    project_id: "site".into(),
                    title: "Another".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .number,
        202
    );

    // Only an operator uses the Projects service's calls.
    assert!(matches!(
        store.create_project_task("client:bob", &extra).await,
        Err(StoreError::PermissionDenied)
    ));

    // A closed Project's list no longer changes, and its turns have no task tools.
    store
        .cancel_project(
            OP,
            &ProjectActionRequest {
                project_id: "site".into(),
                operation_id: "cancel-site".into(),
                reason: "done".into(),
            },
        )
        .await
        .unwrap();
    refused(
        store
            .update_project_task(
                OP,
                &UpdateProjectTaskRequest {
                    project_id: "site".into(),
                    state: ProjectTaskState::Done as i32,
                    ..update(1).await
                },
            )
            .await,
        "is closed",
    );
    pool.close().await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_project_tasks() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("project-tasks.db").display()
    );
    Box::pin(contract(url)).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_project_tasks() {
    let admin_url =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let database = format!("supertag_project_tasks_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { Box::pin(contract(url.to_string())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
