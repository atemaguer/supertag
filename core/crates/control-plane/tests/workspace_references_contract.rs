//! Workspace references, on SQLite and PostgreSQL.
//!
//! - A Tag's Workspace names other Workspaces it reads: each once, never its own, a local one
//!   by branch and a remote one by its catalog entry.
//! - A Session pins each remote reference before its Tasks run, and children keep the pin.
//! - A source that cannot be read fails the Session's queued Tasks that read it.
//! - Only a host that checks references out, maps every local one and reads every remote one
//!   claims the Task; the Task names each reference's pinned commit.
//! - A remote Workspace a Tag references cannot be deleted.

mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{GIT_DELIVERY_PRINCIPAL, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:ada";
const BASE: &str = "1111111111111111111111111111111111111111";
const PROTOS: &str = "2222222222222222222222222222222222222222";

fn reference(id: &str, path: &str) -> WorkspaceReference {
    WorkspaceReference {
        workspace_id: id.into(),
        path: path.into(),
        ..Default::default()
    }
}

fn tag(references: Vec<WorkspaceReference>) -> PutTagRequest {
    PutTagRequest {
        tag_id: "web-dev".into(),
        instructions: "Change the web app".into(),
        allowed_actions: vec!["files:write".into()],
        workspace: Some(WorkspaceSpec {
            workspace_id: "web".into(),
            base_commit: BASE.into(),
            references,
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn setup(store: &Store) {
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
}

async fn submit(store: &Store, session: &str) -> Task {
    store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                tag_id: "web-dev".into(),
                session_id: session.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Use the new endpoint".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn pending(store: &Store) -> Vec<WorkspaceSourcePin> {
    store
        .list_pending_workspace_sources(
            GIT_DELIVERY_PRINCIPAL,
            &ListPendingWorkspaceSourcesRequest::default(),
        )
        .await
        .unwrap()
        .pins
}

async fn pin(store: &Store, pin: &WorkspaceSourcePin, error: &str) {
    store
        .pin_workspace_source(
            GIT_DELIVERY_PRINCIPAL,
            &PinWorkspaceSourceRequest {
                pin_id: pin.pin_id.clone(),
                selector_digest: pin.selector_digest.clone(),
                resolved_ref: "main".into(),
                commit: if error.is_empty() { PROTOS } else { "" }.into(),
                error: error.into(),
            },
        )
        .await
        .unwrap();
}

async fn claim(
    store: &Store,
    host: &HostAuthority,
    local: &[&str],
    remote: &[&str],
    references: bool,
) -> Option<Assignment> {
    let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    store
        .claim_task_waiting(
            host,
            &ClaimTaskRequest {
                operation_id: Uuid::new_v4().to_string(),
                workspace_ids: ids(local),
                gateway_workspace_ids: ids(remote),
                workspace_references: references,
                ..Default::default()
            },
            std::time::Duration::ZERO,
        )
        .await
        .unwrap()
}

async fn refused(store: &Store, references: Vec<WorkspaceReference>, says: &str) {
    match store.put_tag_spec(tag(references)).await {
        Err(StoreError::InvalidArgument(message)) => {
            assert!(message.contains(says), "{message} does not say {says}")
        }
        other => panic!("expected a refusal saying {says}, got {other:?}"),
    }
}

async fn contract(url: String) {
    let store = Store::open(&url).await.unwrap();
    setup(&store).await;

    // What a Tag's Workspace may reference.
    refused(&store, vec![reference("web", "")], "another Workspace").await;
    refused(
        &store,
        vec![reference("api", ""), reference("api", "other")],
        "referenced twice",
    )
    .await;
    refused(
        &store,
        vec![reference("api", "shared"), reference("protos", "shared")],
        "use the path shared",
    )
    .await;
    refused(
        &store,
        vec![reference("api", "../up")],
        "one directory name",
    )
    .await;
    refused(
        &store,
        (0..9)
            .map(|index| reference(&format!("w{index}"), ""))
            .collect(),
        "at most 8",
    )
    .await;
    refused(
        &store,
        vec![WorkspaceReference {
            base_ref: "main".into(),
            ..reference("protos", "")
        }],
        "selects its branch itself",
    )
    .await;
    refused(
        &store,
        vec![WorkspaceReference {
            base_commit: BASE.into(),
            ..reference("api", "")
        }],
        "pins its commit per Session",
    )
    .await;

    let api = WorkspaceReference {
        base_ref: "main".into(),
        ..reference("api", "server")
    };
    let saved = store
        .put_tag_spec(tag(vec![api.clone(), reference("protos", "")]))
        .await
        .unwrap();
    let references = &saved.workspace.as_ref().unwrap().references;
    assert_eq!(references, &vec![api.clone(), reference("protos", "")]);
    assert_eq!(
        store
            .get_tag("web-dev")
            .await
            .unwrap()
            .workspace
            .unwrap()
            .references,
        vec![api.clone(), reference("protos", "")]
    );

    // The remote reference is pinned per Session before the Task runs.
    let host = support::register_host(&store, "laptop").await;
    let first = submit(&store, "one").await;
    let pins = pending(&store).await;
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].selector.as_ref().unwrap().workspace_id, "protos");
    assert!(
        claim(&store, &host, &["api", "web"], &["protos"], true)
            .await
            .is_none(),
        "an unpinned reference is not claimable"
    );
    pin(&store, &pins[0], "").await;

    // Only a host that checks references out, maps the local one and reads the remote one runs it.
    assert!(
        claim(&store, &host, &["api", "web"], &["protos"], false)
            .await
            .is_none()
    );
    assert!(
        claim(&store, &host, &["web"], &["protos"], true)
            .await
            .is_none()
    );
    assert!(
        claim(&store, &host, &["api", "web"], &[], true)
            .await
            .is_none()
    );
    let assignment = claim(&store, &host, &["api", "web"], &["protos"], true)
        .await
        .unwrap();
    let task = assignment.task.unwrap();
    assert_eq!(task.task_id, first.task_id);
    let spec = task.workspace.unwrap();
    assert_eq!(spec.references[0], api);
    let protos = &spec.references[1];
    assert_eq!(protos.base_commit, PROTOS);
    assert_eq!(protos.remote.as_ref().unwrap().commit, PROTOS);
    assert_eq!(protos.remote.as_ref().unwrap().resolved_ref, "main");

    // The running Attempt reads the pinned commit of its remote reference, and no other.
    let attempt = InspectAttemptRequest {
        task_id: first.task_id.clone(),
        attempt_id: assignment.attempt_id.clone(),
        lease_token: assignment.lease_token.clone(),
    };
    store
        .start_task(
            &host,
            &StartTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let source = |reference: &str| DownloadWorkspaceSourceRequest {
        attempt: Some(attempt.clone()),
        merge: false,
        reference: reference.into(),
    };
    let read = store
        .get_workspace_source(&host, &source("protos"))
        .await
        .unwrap();
    assert_eq!(read.commit, PROTOS);
    assert_eq!(read.workspace.unwrap().workspace_id, "protos");
    for other in ["api", "elsewhere"] {
        assert!(matches!(
            store.get_workspace_source(&host, &source(other)).await,
            Err(StoreError::NotFound(_))
        ));
    }

    // A later Task of the Session keeps the pin; a new Session pins again.
    let second = submit(&store, "one").await;
    assert!(pending(&store).await.is_empty());
    let queued = store.get_task(&second.task_id).await.unwrap();
    assert_eq!(queued.workspace.unwrap().references[1].base_commit, PROTOS);

    // A reference that cannot be read fails the Session's queued Tasks.
    let unreadable = submit(&store, "two").await;
    let pins = pending(&store).await;
    assert_eq!(pins.len(), 1);
    pin(&store, &pins[0], "repository not found").await;
    let failed = store.get_task(&unreadable.task_id).await.unwrap();
    assert_eq!(failed.state(), TaskState::Failed);
    let reason = failed.result.unwrap_or_default();
    assert!(reason.contains("protos could not be read"), "{reason}");

    // A referenced remote Workspace stays until no Tag references it.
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
            assert!(message.contains("referenced by Tag web-dev"), "{message}")
        }
        other => panic!("a referenced Workspace was deletable: {other:?}"),
    }
    store.put_tag_spec(tag(vec![api])).await.unwrap();
    store.delete_workspace(OP, &delete).await.unwrap();
}

fn sqlite(directory: &tempfile::TempDir, name: &str) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join(name).display()
    )
}

#[tokio::test]
async fn sqlite_workspace_references() {
    let directory = tempfile::tempdir().unwrap();
    Box::pin(contract(sqlite(&directory, "references.db"))).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_workspace_references() {
    let admin_url =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let database = format!("supertag_references_{}", Uuid::new_v4().simple());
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
