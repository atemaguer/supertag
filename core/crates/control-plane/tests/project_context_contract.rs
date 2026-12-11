//! Which turns are granted a Project's context, and which Worker Host holds it, on SQLite and
//! PostgreSQL.
//!
//! - A turn outside any Project is granted none.
//! - Every turn of a Project's conversation may change the context. The first host handed one
//!   holds it from then on.
//! - Every turn of a Work Session beneath the Project reads it, its later turns too.
//! - A turn handed to another host than the holder is told which host holds it.
//! - The Task a Worklet starts, reads again, or gets with its lease renewal carries the grant
//!   and the Project's instructions, as the claimed Task does: the last is the one its Worker runs.
//! - The Workspace a Project names is refused in the Project's name.

mod support;

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:ada";
const NOW: i64 = 1_893_456_000_000;
const SITE: &str = "1111111111111111111111111111111111111111";

async fn report(store: &Store, host: &HostAuthority) {
    store
        .report_host(
            host,
            &ReportHostRequest {
                sequence: 1,
                capacity: 4,
                available_slots: 4,
                readiness: HostReadiness::Ready as i32,
                reason: HostReadinessReason::Unspecified as i32,
                harness_kind: HarnessKind::Codex as i32,
                workspace_ids: vec!["site".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// Claims the next Task on `host` and starts it. The Task is as the claim handed it.
async fn run(store: &Store, host: &HostAuthority) -> (Task, InspectAttemptRequest) {
    let assignment = store
        .claim_task_waiting(
            host,
            &ClaimTaskRequest {
                operation_id: Uuid::new_v4().to_string(),
                workspace_ids: vec!["site".into()],
                ..Default::default()
            },
            std::time::Duration::ZERO,
        )
        .await
        .unwrap()
        .expect("a Task waits");
    let task = assignment.task.unwrap();
    let attempt = InspectAttemptRequest {
        task_id: task.task_id.clone(),
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    // The Task the Worklet starts, which it hands its Worker, carries the same grant.
    let started = store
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
    assert_eq!(started.task.unwrap().project_context, task.project_context);
    // So does the Task a Worklet reads again for an Attempt it resumes.
    let inspected = store
        .inspect_attempt(
            host,
            &attempt.task_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await
        .unwrap();
    assert_eq!(inspected.project_context, task.project_context);
    // The Worklet hands its Worker the Task its lease renewal returns.
    let renewed = store
        .renew_attempt(host, &attempt)
        .await
        .unwrap()
        .task
        .unwrap();
    assert_eq!(renewed.project_context, task.project_context);
    // It carries the Project's instructions as the claimed Task does.
    assert_eq!(renewed.instructions, task.instructions);
    assert_eq!(renewed.prompt, task.prompt);
    (task, attempt)
}

async fn finish(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) {
    let blob = |bytes: &[u8]| BlobReference {
        sha256: format!("{:x}", Sha256::digest(bytes)),
        byte_length: bytes.len() as u64,
    };
    let request = WorkspaceDeliveryRequest {
        attempt: Some(attempt.clone()),
        delivery: Some(WorkspaceDeliveryReference {
            workspace_id: "site".into(),
            delivery_id: format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&(&attempt.task_id, &attempt.attempt_id)).unwrap()
                )
            ),
            base_commit: SITE.into(),
            start_commit: SITE.into(),
            head_commit: SITE.into(),
            committed: false,
            changed_files: 0,
            patch: Some(blob(b"")),
            bundle: Some(blob(b"fixture bundle")),
        }),
    };
    let reference = store
        .reserve_workspace_delivery(host, &request)
        .await
        .unwrap();
    store
        .commit_workspace_delivery(host, &request)
        .await
        .unwrap();
    store
        .finish_task(
            host,
            &FinishTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded: true,
                result: "Fixture result".into(),
                workspace_delivery: Some(reference),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

fn grant(writable: bool, held_on: &str) -> Option<ProjectContextGrant> {
    Some(ProjectContextGrant {
        project_id: "handbook".into(),
        writable,
        held_on_host_id: held_on.into(),
    })
}

async fn contract(url: String) {
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    let laptop = support::register_host(&store, "laptop").await;
    let desk = support::register_host(&store, "desk").await;
    report(&store, &laptop).await;
    report(&store, &desk).await;
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "lead".into(),
            instructions: "Lead the documentation work".into(),
            allowed_actions: vec!["files:write".into()],
            workspace: Some(WorkspaceSpec {
                workspace_id: "site".into(),
                base_commit: SITE.into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap();

    // A turn outside any Project is granted none.
    store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                tag_id: "lead".into(),
                session_id: "chat".into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "How is the site?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let (chat, chat_attempt) = run(&store, &laptop).await;
    assert_eq!(chat.session_id, "chat");
    assert_eq!(chat.project_context, None);
    finish(&store, &laptop, &chat_attempt).await;

    // No host holds a new Project's context. The stored Task carries no grant.
    let project = store
        .create_project(
            OP,
            &CreateProjectRequest {
                project_id: "handbook".into(),
                operation_id: "create-handbook".into(),
                owner_tag_id: "lead".into(),
                outcome: "Publish the handbook".into(),
                instructions: "Use British spelling.".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(project.context_host_id, "");
    assert_eq!(
        store
            .get_task(&project.starting_task_id)
            .await
            .unwrap()
            .project_context,
        None
    );

    // The first host handed a turn of the conversation holds the context from then on.
    let (starting, starting_attempt) = run(&store, &laptop).await;
    assert_eq!(starting.task_id, project.starting_task_id);
    assert_eq!(starting.project_context, grant(true, ""));
    assert!(
        starting.instructions.ends_with("Use British spelling."),
        "{}",
        starting.instructions
    );
    let held = store.get_project(OP, "handbook").await.unwrap();
    assert_eq!(held.context_host_id, "laptop");
    assert_eq!(held.revision, project.revision);
    assert!(
        store
            .list_projects(OP, &ListProjectsRequest::default())
            .await
            .unwrap()
            .projects
            .iter()
            .any(|listed| listed.project_id == "handbook" && listed.context_host_id == "laptop")
    );

    // A Work Session beneath the Project reads it, on the holder and on another host.
    let session = store
        .start_work_session(
            &AttemptAccess::new(&laptop, &starting_attempt),
            &StartWorkSessionRequest {
                operation_id: "draft".into(),
                title: "Draft the index".into(),
                instruction: "Write the index page".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(&store, &laptop, &starting_attempt).await;
    let (first, first_attempt) = run(&store, &laptop).await;
    assert_eq!(first.task_id, session.latest_task_id);
    assert_eq!(first.project_context, grant(false, ""));
    assert!(
        first.prompt.ends_with("Use British spelling."),
        "{}",
        first.prompt
    );
    finish(&store, &laptop, &first_attempt).await;

    // The conversation's next turn, the Work Session's report, runs on another host: it is
    // told which host holds the context, and the holder stays.
    let (report_turn, report_attempt) = run(&store, &desk).await;
    assert_eq!(
        Some(report_turn.task_id.clone()),
        store
            .get_work_session(OP, &session.work_session_id)
            .await
            .unwrap()
            .report_task_id
    );
    assert_eq!(report_turn.project_context, grant(true, "laptop"));
    assert_eq!(
        store
            .get_project(OP, "handbook")
            .await
            .unwrap()
            .context_host_id,
        "laptop"
    );

    // A later turn of the Work Session reads it too, and is told the same there.
    let continued = store
        .continue_work_session(
            &AttemptAccess::new(&desk, &report_attempt),
            &ContinueWorkSessionRequest {
                operation_id: "more".into(),
                work_session_id: session.work_session_id.clone(),
                message: "Add the glossary".into(),
            },
        )
        .await
        .unwrap();
    finish(&store, &desk, &report_attempt).await;
    let (second, second_attempt) = run(&store, &desk).await;
    assert_eq!(second.task_id, continued.latest_task_id);
    assert_eq!(second.project_context, grant(false, "laptop"));
    finish(&store, &desk, &second_attempt).await;

    // A Workspace a Project names is refused in the Project's name, not the Tag's.
    match store
        .create_project(
            OP,
            &CreateProjectRequest {
                project_id: "own".into(),
                operation_id: "create-own".into(),
                owner_tag_id: "lead".into(),
                outcome: "Read itself".into(),
                workspace: Some(WorkspaceSpec {
                    workspace_id: "site".into(),
                    base_commit: SITE.into(),
                    references: vec![WorkspaceReference {
                        workspace_id: "site".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
    {
        Err(StoreError::InvalidArgument(message)) => assert_eq!(
            message,
            "a Workspace reference names another Workspace than the Project's own"
        ),
        other => panic!("a Project's Workspace that references itself was accepted: {other:?}"),
    }
    match store
        .put_tag_spec(PutTagRequest {
            tag_id: "lead".into(),
            instructions: "Lead the documentation work".into(),
            allowed_actions: vec!["files:write".into()],
            workspace: Some(WorkspaceSpec {
                workspace_id: "site".into(),
                base_commit: SITE.into(),
                references: vec![WorkspaceReference {
                    workspace_id: "site".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
    {
        Err(StoreError::InvalidArgument(message)) => assert_eq!(
            message,
            "a Workspace reference names another Workspace than the Tag's own"
        ),
        other => panic!("a Tag's Workspace that references itself was accepted: {other:?}"),
    }
}

#[tokio::test]
async fn sqlite_project_context() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("project-context.db").display()
    );
    Box::pin(contract(url)).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_project_context() {
    let admin_url =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let database = format!("supertag_project_context_{}", Uuid::new_v4().simple());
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
