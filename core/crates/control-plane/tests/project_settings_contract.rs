//! A Project's own instructions and Workspace, on SQLite and PostgreSQL.
//!
//! - Instructions are optional, at most 16,000 characters, and an operator may change them on
//!   an open Project. Every turn of the Project's conversation reads them as they are when it
//!   is handed to a Worker Host; a Work Session reads them in its first turn only.
//! - A Project with no Workspace works in its owner Tag's.
//! - A Project that names a Workspace runs its conversation and its Work Sessions there: only a
//!   host that serves it claims them. The Tag's other Sessions keep the Tag's Workspace.
//! - Only an operator names a Workspace, and only one a Worker Host bound to the owner serves.
//! - A remote Workspace an open Project uses cannot be deleted.

mod support;

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:ada";
const NOW: i64 = 1_893_456_000_000;
const SITE: &str = "1111111111111111111111111111111111111111";
const DOCS: &str = "2222222222222222222222222222222222222222";

fn create(id: &str, instructions: &str, workspace: Option<WorkspaceSpec>) -> CreateProjectRequest {
    CreateProjectRequest {
        project_id: id.into(),
        operation_id: format!("create-{id}"),
        owner_tag_id: "lead".into(),
        outcome: "Publish the handbook".into(),
        instructions: instructions.into(),
        workspace,
        ..Default::default()
    }
}

fn docs() -> WorkspaceSpec {
    WorkspaceSpec {
        workspace_id: "docs".into(),
        base_commit: DOCS.into(),
        references: vec![WorkspaceReference {
            workspace_id: "api".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

async fn report_workspaces(store: &Store, host: &HostAuthority, sequence: u64, ids: &[&str]) {
    store
        .report_host(
            host,
            &ReportHostRequest {
                sequence,
                capacity: 4,
                available_slots: 4,
                readiness: HostReadiness::Ready as i32,
                reason: HostReadinessReason::Unspecified as i32,
                harness_kind: HarnessKind::Codex as i32,
                workspace_ids: ids.iter().map(|id| id.to_string()).collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// Claims the next Task a host that maps `local` may run, and starts it.
async fn run(
    store: &Store,
    host: &HostAuthority,
    local: &[&str],
) -> Option<(Task, InspectAttemptRequest)> {
    let assignment = store
        .claim_task_waiting(
            host,
            &ClaimTaskRequest {
                operation_id: Uuid::new_v4().to_string(),
                workspace_ids: local.iter().map(|id| id.to_string()).collect(),
                workspace_references: true,
                ..Default::default()
            },
            std::time::Duration::ZERO,
        )
        .await
        .unwrap()?;
    let task = assignment.task.unwrap();
    let attempt = InspectAttemptRequest {
        task_id: task.task_id.clone(),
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
    Some((task, attempt))
}

/// Finishes a turn that changed nothing, delivering to the Workspace the Task was handed.
async fn finish(store: &Store, host: &HostAuthority, task: &Task, attempt: &InspectAttemptRequest) {
    let spec = task.workspace.as_ref().unwrap();
    let blob = |bytes: &[u8]| BlobReference {
        sha256: format!("{:x}", Sha256::digest(bytes)),
        byte_length: bytes.len() as u64,
    };
    let request = WorkspaceDeliveryRequest {
        attempt: Some(attempt.clone()),
        delivery: Some(WorkspaceDeliveryReference {
            workspace_id: spec.workspace_id.clone(),
            delivery_id: format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&(&attempt.task_id, &attempt.attempt_id)).unwrap()
                )
            ),
            base_commit: spec.base_commit.clone(),
            start_commit: spec.base_commit.clone(),
            head_commit: spec.base_commit.clone(),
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

fn set(project: &str, operation: &str, instructions: &str) -> SetProjectInstructionsRequest {
    SetProjectInstructionsRequest {
        project_id: project.into(),
        operation_id: operation.into(),
        expected_revision: None,
        instructions: instructions.into(),
    }
}

async fn contract(url: String) {
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    let host = support::register_host(&store, "laptop").await;
    report_workspaces(&store, &host, 1, &["site"]).await;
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

    // What a Project's instructions and Workspace may be.
    let refused = |request: CreateProjectRequest, says: &'static str| {
        let store = store.clone();
        async move {
            match store.create_project(OP, &request).await {
                Err(StoreError::InvalidArgument(message)) => {
                    assert!(message.contains(says), "{message} does not say {says}")
                }
                other => panic!("expected a refusal saying {says}, got {other:?}"),
            }
        }
    };
    refused(create("long", &"x".repeat(16_001), None), "16,000").await;
    refused(
        create(
            "servers",
            "",
            Some(WorkspaceSpec {
                mcp_servers: vec!["sentry".into()],
                ..docs()
            }),
        ),
        "a Project's Workspace names",
    )
    .await;
    refused(
        create(
            "both",
            "",
            Some(WorkspaceSpec {
                base_ref: "main".into(),
                ..docs()
            }),
        ),
        "not both",
    )
    .await;
    refused(
        create(
            "own",
            "",
            Some(WorkspaceSpec {
                references: vec![WorkspaceReference {
                    workspace_id: "docs".into(),
                    ..Default::default()
                }],
                ..docs()
            }),
        ),
        "another Workspace",
    )
    .await;
    // Naming a Workspace widens what the Tag's Tasks touch: a client cannot.
    assert!(matches!(
        store
            .create_project("client:bob-laptop", &create("theirs", "", Some(docs())))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    // No Worker Host bound to the owner serves `docs` and `api` yet.
    match store
        .create_project(OP, &create("handbook", "", Some(docs())))
        .await
    {
        Err(StoreError::FailedPrecondition(message)) => assert!(
            message.contains("no Worker Host bound to Tag lead serves Workspace docs with api"),
            "{message}"
        ),
        other => panic!("an unserved Workspace was accepted: {other:?}"),
    }
    report_workspaces(&store, &host, 2, &["docs", "site"]).await;
    assert!(matches!(
        store
            .create_project(OP, &create("handbook", "", Some(docs())))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // A Project with no Workspace works in its owner Tag's, and its turns read its instructions.
    let plain = store
        .create_project(OP, &create("plain", "  Use British spelling.\n", None))
        .await
        .unwrap();
    assert_eq!(plain.instructions, "Use British spelling.");
    assert_eq!(plain.workspace, None);
    let stored = store.get_task(&plain.starting_task_id).await.unwrap();
    assert_eq!(stored.instructions, "Lead the documentation work");
    let (starting, starting_attempt) = run(&store, &host, &["site"]).await.unwrap();
    assert_eq!(starting.task_id, plain.starting_task_id);
    assert_eq!(starting.workspace.as_ref().unwrap().workspace_id, "site");
    assert!(
        starting
            .instructions
            .starts_with("Lead the documentation work"),
        "{}",
        starting.instructions
    );
    assert!(
        starting
            .instructions
            .contains("Project instructions for Project plain")
            && starting.instructions.ends_with("Use British spelling."),
        "{}",
        starting.instructions
    );
    assert!(!starting.prompt.contains("British"), "{}", starting.prompt);

    // A Work Session started beneath the Project reads them in its first turn.
    let session = store
        .start_work_session(
            &AttemptAccess::new(&host, &starting_attempt),
            &StartWorkSessionRequest {
                operation_id: "draft".into(),
                title: "Draft the index".into(),
                instruction: "Write the index page".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &starting, &starting_attempt).await;
    let (first, first_attempt) = run(&store, &host, &["site"]).await.unwrap();
    assert_eq!(first.task_id, session.latest_task_id);
    assert_eq!(first.workspace.as_ref().unwrap().workspace_id, "site");
    assert!(
        first.prompt.starts_with("Work Session: Draft the index")
            && first
                .prompt
                .contains("Project instructions for Project plain")
            && first.prompt.ends_with("Use British spelling."),
        "{}",
        first.prompt
    );
    assert_eq!(first.instructions, "Lead the documentation work");
    // The stored prompt is the Work Session's own.
    let stored = store.get_task(&first.task_id).await.unwrap();
    assert!(!stored.prompt.contains("British"), "{}", stored.prompt);

    // Only an operator changes them, at the revision they read, once per operation.
    assert!(matches!(
        store
            .set_project_instructions("client:bob-laptop", &set("plain", "c", "Mine"))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store
            .set_project_instructions(
                OP,
                &SetProjectInstructionsRequest {
                    expected_revision: Some(plain.revision + 7),
                    ..set("plain", "stale", "Use American spelling.")
                }
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store
            .set_project_instructions(OP, &set("plain", "long", &"x".repeat(16_001)))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    let before = store.get_project(OP, "plain").await.unwrap();
    let changed = store
        .set_project_instructions(
            OP,
            &SetProjectInstructionsRequest {
                expected_revision: Some(before.revision),
                ..set("plain", "american", "Use American spelling.")
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.instructions, "Use American spelling.");
    assert_eq!(changed.revision, before.revision + 1);
    assert_eq!(changed.outcome, plain.outcome);
    let replayed = store
        .set_project_instructions(
            OP,
            &SetProjectInstructionsRequest {
                expected_revision: Some(before.revision),
                ..set("plain", "american", "Use American spelling.")
            },
        )
        .await
        .unwrap();
    assert_eq!(replayed.revision, changed.revision);
    assert!(matches!(
        store
            .set_project_instructions(OP, &set("plain", "american", "Something else"))
            .await,
        Err(StoreError::Conflict(_))
    ));

    // The change reaches the conversation's next turn: the Work Session's report.
    finish(&store, &host, &first, &first_attempt).await;
    let report_id = store
        .get_work_session(OP, &session.work_session_id)
        .await
        .unwrap()
        .report_task_id
        .unwrap();
    let (report, report_attempt) = run(&store, &host, &["site"]).await.unwrap();
    assert_eq!(report.task_id, report_id);
    assert!(
        report.instructions.ends_with("Use American spelling.")
            && !report.instructions.contains("British"),
        "{}",
        report.instructions
    );
    // It is not sent again to the running Work Session.
    let continued = store
        .continue_work_session(
            &AttemptAccess::new(&host, &report_attempt),
            &ContinueWorkSessionRequest {
                operation_id: "more".into(),
                work_session_id: session.work_session_id.clone(),
                message: "Add the glossary".into(),
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &report, &report_attempt).await;
    let (second, second_attempt) = run(&store, &host, &["site"]).await.unwrap();
    assert_eq!(second.task_id, continued.latest_task_id);
    assert!(
        !second.prompt.contains("Project instructions")
            && !second.instructions.contains("Project instructions"),
        "{}",
        second.prompt
    );
    finish(&store, &host, &second, &second_attempt).await;

    // Removing them leaves the Tag's instructions alone; a closed Project keeps what it had.
    let cleared = store
        .set_project_instructions(OP, &set("plain", "clear", ""))
        .await
        .unwrap();
    assert_eq!(cleared.instructions, "");
    store
        .cancel_project(
            OP,
            &ProjectActionRequest {
                project_id: "plain".into(),
                operation_id: "cancel-plain".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .set_project_instructions(OP, &set("plain", "late", "Too late"))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // A Project that names a Workspace works there, with what it references.
    report_workspaces(&store, &host, 3, &["api", "docs", "site"]).await;
    let handbook = store
        .create_project(OP, &create("handbook", "Cite the API", Some(docs())))
        .await
        .unwrap();
    assert_eq!(handbook.workspace, Some(docs()));
    assert_eq!(
        store.get_project(OP, "handbook").await.unwrap().workspace,
        Some(docs())
    );
    let listed = store
        .list_projects(OP, &ListProjectsRequest::default())
        .await
        .unwrap();
    assert!(
        listed
            .projects
            .iter()
            .any(|project| project.project_id == "handbook"
                && project.workspace == Some(docs())
                && project.instructions == "Cite the API")
    );
    let queued = store.get_task(&handbook.starting_task_id).await.unwrap();
    let spec = queued.workspace.unwrap();
    assert_eq!(spec.workspace_id, "docs");
    assert_eq!(spec.base_commit, DOCS);
    assert_eq!(spec.references[0].workspace_id, "api");
    // Placement follows it: a host that serves only the Tag's Workspace does not claim the turn,
    // nor does one that lacks what the Project references.
    assert!(run(&store, &host, &["site"]).await.is_none());
    assert!(run(&store, &host, &["docs", "site"]).await.is_none());
    let diagnosis = store
        .diagnose_task_placement(&handbook.starting_task_id)
        .await
        .unwrap();
    assert!(
        diagnosis
            .required_labels
            .contains(&"workspace:docs".to_owned())
            && !diagnosis
                .required_labels
                .contains(&"workspace:site".to_owned()),
        "{:?}",
        diagnosis.required_labels
    );
    let (turn, turn_attempt) = run(&store, &host, &["api", "docs"]).await.unwrap();
    assert_eq!(turn.task_id, handbook.starting_task_id);
    assert_eq!(turn.workspace.as_ref().unwrap().workspace_id, "docs");
    assert_eq!(turn.workspace.as_ref().unwrap().base_commit, DOCS);
    assert!(turn.instructions.ends_with("Cite the API"));
    // Permissions still come from the Tag.
    assert_eq!(turn.allowed_actions, vec!["files:write".to_owned()]);

    // Its Work Sessions work there too, and deliver to its branch.
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &turn_attempt),
            &StartWorkSessionRequest {
                operation_id: "chapter".into(),
                title: "Write chapter one".into(),
                instruction: "Write the first chapter".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &turn, &turn_attempt).await;
    assert!(run(&store, &host, &["site"]).await.is_none());
    let (chapter, chapter_attempt) = run(&store, &host, &["api", "docs"]).await.unwrap();
    assert_eq!(chapter.task_id, work.latest_task_id);
    let spec = chapter.workspace.as_ref().unwrap();
    assert_eq!(spec.workspace_id, "docs");
    assert_eq!(spec.references[0].workspace_id, "api");
    assert!(
        chapter.prompt.ends_with("Cite the API"),
        "{}",
        chapter.prompt
    );
    finish(&store, &host, &chapter, &chapter_attempt).await;

    // Another Session of the Tag keeps the Tag's Workspace.
    let chat = store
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
    assert_eq!(chat.workspace.unwrap().workspace_id, "site");
    assert!(!chat.instructions.contains("Project instructions"));

    // A change to the Tag's Workspace does not move the Project.
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "lead".into(),
            instructions: "Lead the documentation work".into(),
            allowed_actions: vec!["files:write".into()],
            workspace: Some(WorkspaceSpec {
                workspace_id: "api".into(),
                base_commit: SITE.into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    let review = store
        .get_work_session(OP, &work.work_session_id)
        .await
        .unwrap()
        .report_task_id
        .unwrap();
    assert_eq!(
        store
            .get_task(&review)
            .await
            .unwrap()
            .workspace
            .unwrap()
            .workspace_id,
        "docs"
    );

    remote_workspace_in_use(&store, &host).await;
}

/// A remote Workspace an open Project works in or reads stays until the Project closes.
async fn remote_workspace_in_use(store: &Store, host: &HostAuthority) {
    store
        .put_workspace_credential(
            OP,
            &PutWorkspaceCredentialRequest {
                operation_id: Uuid::new_v4().to_string(),
                credential: Some(WorkspaceCredential {
                    name: "protos".into(),
                    kind: WorkspaceCredentialKind::SshKey as i32,
                    identifier: "SHA256:fixture".into(),
                    revision: 0,
                }),
                expected_revision: None,
            },
        )
        .await
        .unwrap();
    store
        .put_workspace(
            OP,
            &PutWorkspaceRequest {
                operation_id: Uuid::new_v4().to_string(),
                workspace: Some(Workspace {
                    workspace_id: "protos".into(),
                    remote: "ssh://git@git.acme.internal/protos.git".into(),
                    r#ref: "main".into(),
                    credentials: Some(WorkspaceCredentialNames {
                        read: "protos".into(),
                        push: String::new(),
                    }),
                    ..Default::default()
                }),
                expected_revision: None,
            },
        )
        .await
        .unwrap();
    report_workspaces(store, host, 4, &["api", "docs", "protos", "site"]).await;
    let reading = WorkspaceSpec {
        references: vec![WorkspaceReference {
            workspace_id: "protos".into(),
            ..Default::default()
        }],
        ..docs()
    };
    store
        .create_project(OP, &create("schema", "", Some(reading)))
        .await
        .unwrap();
    let revision = store
        .get_workspace(
            OP,
            &GetWorkspaceRequest {
                workspace_id: "protos".into(),
            },
        )
        .await
        .unwrap()
        .revision;
    let delete = DeleteWorkspaceRequest {
        operation_id: Uuid::new_v4().to_string(),
        workspace_id: "protos".into(),
        expected_revision: revision,
        dry_run: true,
    };
    match store.delete_workspace(OP, &delete).await {
        Err(StoreError::FailedPrecondition(message)) => {
            assert!(message.contains("used by Project schema"), "{message}")
        }
        other => panic!("a Workspace a Project reads was deletable: {other:?}"),
    }
    store
        .cancel_project(
            OP,
            &ProjectActionRequest {
                project_id: "schema".into(),
                operation_id: "cancel-schema".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    store.delete_workspace(OP, &delete).await.unwrap();
}

fn sqlite(directory: &tempfile::TempDir, name: &str) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join(name).display()
    )
}

#[tokio::test]
async fn sqlite_project_settings() {
    let directory = tempfile::tempdir().unwrap();
    Box::pin(contract(sqlite(&directory, "project-settings.db"))).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_project_settings() {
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
            tokio::task::spawn_local(async move { Box::pin(contract(url.to_string())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
