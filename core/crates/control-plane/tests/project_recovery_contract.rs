//! Recovery creates the successor of a Project an operator already cancelled for it, on SQLite and
//! PostgreSQL. It never cancels the source, a refusal leaves nothing behind, and a repeated
//! request returns the same successor.

mod support;

use supertag_control_plane::{Store, StoreError};
use supertag_protocol::v2::*;

const OP: &str = "operator:ada";
const NOW: i64 = 1_893_456_000_000;
const DEADLINE: i64 = NOW + 60 * 60 * 1000;
const BASE: &str = "1111111111111111111111111111111111111111";
const PINNED: &str = "2222222222222222222222222222222222222222";

fn workspace(id: &str, base: &str) -> WorkspaceSpec {
    WorkspaceSpec {
        workspace_id: id.into(),
        base_commit: base.into(),
        ..Default::default()
    }
}

fn create(id: &str) -> CreateProjectRequest {
    CreateProjectRequest {
        operation_id: format!("create-{id}"),
        project_id: id.into(),
        owner_tag_id: "lead".into(),
        outcome: "Ship the redesign".into(),
        deadline_ms: Some(DEADLINE),
        ..Default::default()
    }
}

fn successor(id: &str) -> CreateProjectRequest {
    CreateProjectRequest {
        operation_id: format!("recover-{id}"),
        workspace: Some(workspace("repo", PINNED)),
        ..create(id)
    }
}

fn recover(source: &str, successor: CreateProjectRequest) -> RecoverProjectRequest {
    RecoverProjectRequest {
        source_project_id: source.into(),
        successor: Some(successor),
    }
}

async fn tag(store: &Store, id: &str, actions: &[&str]) {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: id.into(),
            instructions: "Integrate".into(),
            allowed_actions: actions.iter().map(|action| action.to_string()).collect(),
            workspace: Some(workspace("repo", BASE)),
            ..Default::default()
        })
        .await
        .unwrap();
}

async fn cancel(store: &Store, id: &str, reason: &str) {
    store
        .cancel_project(
            OP,
            &ProjectActionRequest {
                project_id: id.into(),
                operation_id: format!("cancel-{id}"),
                reason: reason.into(),
            },
        )
        .await
        .unwrap();
}

/// The request is refused, and leaves no Project `next`.
async fn refused(store: &Store, request: RecoverProjectRequest, says: &str) {
    match store.recover_project(OP, &request).await {
        Err(StoreError::FailedPrecondition(message) | StoreError::InvalidArgument(message)) => {
            assert!(message.contains(says), "{message} does not say {says}")
        }
        other => panic!("expected a refusal saying {says}, got {other:?}"),
    }
    assert!(matches!(
        store.get_project(OP, "next").await,
        Err(StoreError::NotFound(_))
    ));
}

async fn contract(url: String) {
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    let host = support::register_host(&store, "laptop").await;
    store
        .report_host(
            &host,
            &ReportHostRequest {
                sequence: 1,
                capacity: 4,
                available_slots: 4,
                readiness: HostReadiness::Ready as i32,
                harness_kind: HarnessKind::Codex as i32,
                workspace_ids: vec!["docs".into(), "repo".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    tag(&store, "lead", &["files:read"]).await;
    tag(&store, "other", &["files:read"]).await;
    for id in ["first", "second", "unrelated"] {
        store.create_project(OP, &create(id)).await.unwrap();
    }

    // Recovery is not permission to cancel: an open source stays open.
    refused(&store, recover("first", successor("next")), "not cancelled").await;
    assert_eq!(
        store.get_project(OP, "first").await.unwrap().status(),
        ProjectStatus::Working
    );
    cancel(&store, "first", "Recovering to next").await;
    cancel(&store, "second", "Recovering to next").await;
    // The reason must match exactly.
    cancel(&store, "unrelated", "Recovering to next.").await;
    refused(
        &store,
        recover("unrelated", successor("next")),
        "was not cancelled with the reason",
    )
    .await;

    // Every other term the successor must keep.
    let changed = |change: fn(&mut CreateProjectRequest)| {
        let mut request = successor("next");
        change(&mut request);
        recover("first", request)
    };
    for (request, says) in [
        (
            changed(|next| next.owner_tag_id = "other".into()),
            "owner Tag",
        ),
        (
            changed(|next| next.deadline_ms = Some(DEADLINE + 1)),
            "deadline",
        ),
        (changed(|next| next.deadline_ms = None), "deadline"),
        (changed(|next| next.workspace = None), "base commit"),
        (
            changed(|next| {
                next.workspace = Some(WorkspaceSpec {
                    workspace_id: "repo".into(),
                    base_ref: "main".into(),
                    ..Default::default()
                })
            }),
            "base commit",
        ),
        (
            changed(|next| next.workspace = Some(workspace("docs", PINNED))),
            "source Project's Workspace",
        ),
        (
            changed(|next| {
                next.workspace
                    .as_mut()
                    .unwrap()
                    .references
                    .push(WorkspaceReference {
                        workspace_id: "docs".into(),
                        ..Default::default()
                    })
            }),
            "no reference the source lacked",
        ),
        (
            changed(|next| next.operation_id = String::new()),
            "operation ID",
        ),
        (recover("next", successor("next")), "itself"),
        (
            RecoverProjectRequest {
                source_project_id: "first".into(),
                successor: None,
            },
            "successor",
        ),
    ] {
        refused(&store, request, says).await;
    }
    assert!(matches!(
        store
            .recover_project("client:bob", &recover("first", successor("next")))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store
            .recover_project(OP, &recover("absent", successor("next")))
            .await,
        Err(StoreError::NotFound(_))
    ));

    // The owner's grants grew since. Neither an omitted nor an explicit selection takes them.
    tag(&store, "lead", &["files:read", "files:write"]).await;
    refused(&store, recover("first", successor("next")), "files:write").await;
    let select = |actions: &[&str]| CreateProjectRequest {
        runtime_actions: Some(RuntimeActions {
            actions: actions.iter().map(|action| action.to_string()).collect(),
        }),
        ..successor("next")
    };
    refused(
        &store,
        recover("first", select(&["files:read", "files:write"])),
        "files:write",
    )
    .await;

    // The accepted request starts ordinary work, and leaves the source as it was.
    let source = store.get_project(OP, "first").await.unwrap();
    let request = recover("first", select(&["files:read"]));
    let (one, two) = tokio::join!(
        store.recover_project(OP, &request),
        store.recover_project(OP, &request)
    );
    let next = one.unwrap();
    assert_eq!(two.unwrap(), next, "a repeated request finds the successor");
    assert_eq!(next.project_id, "next");
    assert_eq!(next.status(), ProjectStatus::Working);
    assert_eq!(next.deadline_ms, Some(DEADLINE));
    assert_eq!(next.created_by, OP);
    assert_eq!(
        next.runtime_actions.as_ref().unwrap().actions,
        ["files:read"]
    );
    let run = store.get_run(&next.starting_run_id).await.unwrap();
    assert_eq!(run.state(), RunState::Queued);
    assert_eq!(run.workspace.unwrap().base_commit, PINNED);
    assert_eq!(store.get_project(OP, "first").await.unwrap(), source);

    // The operation covers the whole request, its source included, and is not a creation's.
    let mut other_outcome = request.clone();
    other_outcome.successor.as_mut().unwrap().outcome = "Something else".into();
    for mismatch in [other_outcome, recover("second", select(&["files:read"]))] {
        assert!(matches!(
            store.recover_project(OP, &mismatch).await,
            Err(StoreError::Conflict(_))
        ));
    }
    assert!(matches!(
        store
            .create_project(OP, request.successor.as_ref().unwrap())
            .await,
        Err(StoreError::Conflict(_))
    ));
    // Nor can another operation make the same successor again.
    let mut again = request.clone();
    again.successor.as_mut().unwrap().operation_id = "another".into();
    assert!(matches!(
        store.recover_project(OP, &again).await,
        Err(StoreError::Conflict(_))
    ));

    // A replay still answers once the successor has changed.
    cancel(&store, "next", "").await;
    let replayed = store.recover_project(OP, &request).await.unwrap();
    assert_eq!(replayed.starting_run_id, next.starting_run_id);
    assert_eq!(replayed.status(), ProjectStatus::Cancelled);
    store.close().await;
}

/// Runs `test` on its own thread with an 8 MiB stack, as the store's largest futures need.
fn on_large_stack<F: std::future::Future<Output = ()>>(test: impl FnOnce() -> F + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(test());
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

#[test]
fn sqlite_project_recovery() {
    on_large_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        contract(format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("recovery.db").display()
        ))
        .await;
    });
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_project_recovery() {
    on_large_stack(|| support::with_postgres(contract));
}
