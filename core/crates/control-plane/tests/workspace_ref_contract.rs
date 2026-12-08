//! A Tag whose local Workspace follows a branch: each new Session resolves it once, on the host
//! running its first Attempt, and every Task of the Session keeps the recorded commit.
mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:workspace-ref-test";
const REPOSITORY: &str = "project";
const FIRST: &str = "1111111111111111111111111111111111111111";
const MOVED: &str = "2222222222222222222222222222222222222222";

fn following(branch: &str) -> WorkspaceSpec {
    WorkspaceSpec {
        workspace_id: REPOSITORY.into(),
        base_ref: branch.into(),
        ..Default::default()
    }
}

async fn put(store: &Store, workspace: WorkspaceSpec) -> Result<Tag, StoreError> {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "engineer".into(),
            instructions: "Change the repository".into(),
            workspace: Some(workspace),
            ..Default::default()
        })
        .await
}

async fn submit(store: &Store, session_id: &str) -> Result<Task, StoreError> {
    store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: "engineer".into(),
                session_id: session_id.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Change the repository".into(),
                ..Default::default()
            },
        )
        .await
}

async fn start(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_task_with_workspaces(host, &Uuid::new_v4().to_string(), &[REPOSITORY.into()])
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no claim for {expected}"));
    assert_eq!(assignment.task.unwrap().task_id, expected);
    let attempt = InspectAttemptRequest {
        task_id: expected.into(),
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

fn resolve(attempt: &InspectAttemptRequest, commit: &str) -> ResolveWorkspaceRefRequest {
    ResolveWorkspaceRefRequest {
        attempt: Some(attempt.clone()),
        base_commit: commit.into(),
    }
}

fn base(task: &Task) -> &str {
    &task.workspace.as_ref().unwrap().base_commit
}

async fn exercise(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "primary").await;
    let other = support::register_host(&store, "secondary").await;

    // A Workspace pins a commit or follows a branch, never both, and only a branch name counts.
    let both = WorkspaceSpec {
        base_commit: FIRST.into(),
        ..following("main")
    };
    assert!(matches!(
        put(&store, both).await,
        Err(StoreError::InvalidArgument(message)) if message.contains("not both")
    ));
    for invalid in ["refs/heads/main", "-main", "a..b", FIRST] {
        assert!(
            matches!(
                put(&store, following(invalid)).await,
                Err(StoreError::InvalidArgument(_))
            ),
            "{invalid}"
        );
    }
    assert!(matches!(
        put(&store, following("")).await,
        Err(StoreError::InvalidArgument(message)) if message.contains("branch to follow")
    ));

    let tag = put(&store, following("main")).await.unwrap();
    assert_eq!(tag.workspace, Some(following("main")));
    assert_eq!(
        store.get_tag("engineer").await.unwrap().workspace,
        Some(following("main"))
    );

    // A second Tag that names only the Workspace, as a client's New Tag form does, follows
    // the branch the Workspace's other Tag follows.
    let helper = store
        .put_tag_spec(PutTagRequest {
            tag_id: "helper".into(),
            instructions: "Help".into(),
            workspace: Some(following("")),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(helper.workspace, Some(following("main")));

    // Admission records the branch and leaves the commit for the Session's first Attempt.
    let first = submit(&store, "alpha").await.unwrap();
    let queued = submit(&store, "alpha").await.unwrap();
    assert_eq!(first.workspace, Some(following("main")));
    assert_eq!(queued.workspace, Some(following("main")));

    let attempt = start(&store, &host, &first.task_id).await;
    assert!(matches!(
        store
            .resolve_workspace_ref(&host, &resolve(&attempt, "main"))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert!(matches!(
        store
            .resolve_workspace_ref(&other, &resolve(&attempt, FIRST))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let resolved = store
        .resolve_workspace_ref(&host, &resolve(&attempt, FIRST))
        .await
        .unwrap();
    assert_eq!(base(&resolved), FIRST);
    assert_eq!(resolved.workspace.as_ref().unwrap().base_ref, "main");
    // The host commits the first Attempt from this copy, so it carries the Tag's authorship.
    let spec = resolved.workspace.as_ref().unwrap();
    assert!(
        spec.author_email.ends_with("@noreply.supertag.invalid"),
        "{spec:?}"
    );
    assert_eq!(
        spec.co_author,
        "workspace-ref-test <workspace-ref-test@noreply.supertag.invalid>"
    );
    // The first resolution wins: a repeated report after the branch moved changes nothing.
    let repeated = store
        .resolve_workspace_ref(&host, &resolve(&attempt, MOVED))
        .await
        .unwrap();
    assert_eq!(base(&repeated), FIRST);
    // A queued Task of the Session takes the commit the first Attempt resolved.
    assert_eq!(base(&store.get_task(&queued.task_id).await.unwrap()), FIRST);
    // One admitted later, while the Session has delivered nothing, looks the branch up again: a
    // conversation that only directs work follows the branch rather than its first day's code.
    let later = submit(&store, "alpha").await.unwrap();
    assert_eq!(later.workspace, Some(following("main")));

    // Another Session resolves the branch anew.
    let fresh = submit(&store, "beta").await.unwrap();
    assert_eq!(fresh.workspace, Some(following("main")));

    // So does a Work Session the first Attempt starts: it follows the branch, not the commit its
    // parent's Session resolved before the branch moved.
    let work = store
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(&host, &attempt),
            &StartWorkSessionRequest {
                operation_id: Uuid::new_v4().to_string(),
                title: "Build the part".into(),
                instruction: "Change the repository".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let child = store.get_task(&work.latest_task_id).await.unwrap();
    assert_eq!(base(&child), "");
    assert_eq!(child.workspace.as_ref().unwrap().base_ref, "main");
    store.cancel_task(&child.task_id).await.unwrap();

    // A pinned Task has nothing to resolve.
    store.cancel_task(&first.task_id).await.unwrap();
    store.cancel_task(&queued.task_id).await.unwrap();
    store.cancel_task(&later.task_id).await.unwrap();
    store.cancel_task(&fresh.task_id).await.unwrap();
    let pinned = WorkspaceSpec {
        workspace_id: REPOSITORY.into(),
        base_commit: MOVED.into(),
        ..Default::default()
    };
    put(&store, pinned.clone()).await.unwrap();
    // Switching from a branch to a pinned commit needs a new Session.
    assert!(matches!(
        submit(&store, "alpha").await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let task = submit(&store, "gamma").await.unwrap();
    assert_eq!(task.workspace, Some(pinned));
    let attempt = start(&store, &other, &task.task_id).await;
    assert!(matches!(
        store
            .resolve_workspace_ref(&other, &resolve(&attempt, FIRST))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    store.close().await;
}

/// A Session whose only delivery changed nothing follows the branch to where it moved: its next
/// Task resolves the new commit and starts from it, with no continuation from the old commit's
/// empty delivery.
async fn empty_delivery_follows_the_branch(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "primary").await;
    put(&store, following("main")).await.unwrap();
    let empty = submit(&store, "gamma").await.unwrap();
    let attempt = start(&store, &host, &empty.task_id).await;
    store
        .resolve_workspace_ref(&host, &resolve(&attempt, FIRST))
        .await
        .unwrap();
    let blob = |bytes: &[u8]| BlobReference {
        sha256: format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes)),
        byte_length: bytes.len() as u64,
    };
    let reference = WorkspaceDeliveryReference {
        workspace_id: REPOSITORY.into(),
        delivery_id: format!(
            "{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(
                serde_json::to_vec(&(&attempt.task_id, &attempt.attempt_id)).unwrap()
            )
        ),
        base_commit: FIRST.into(),
        start_commit: FIRST.into(),
        head_commit: FIRST.into(),
        committed: false,
        changed_files: 0,
        patch: Some(blob(b"")),
        bundle: Some(blob(b"fixture bundle")),
    };
    let request = WorkspaceDeliveryRequest {
        attempt: Some(attempt.clone()),
        delivery: Some(reference.clone()),
    };
    store
        .reserve_workspace_delivery(&host, &request)
        .await
        .unwrap();
    store
        .commit_workspace_delivery(&host, &request)
        .await
        .unwrap();
    store
        .finish_task(
            &host,
            &FinishTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                result: "Nothing to change".into(),
                succeeded: true,
                workspace_delivery: Some(reference),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let next = submit(&store, "gamma").await.unwrap();
    assert_eq!(next.workspace, Some(following("main")));
    let attempt = start(&store, &host, &next.task_id).await;
    let resolved = store
        .resolve_workspace_ref(&host, &resolve(&attempt, MOVED))
        .await
        .unwrap();
    assert_eq!(base(&resolved), MOVED);
    assert_eq!(
        store
            .get_workspace_continuation(&host, &attempt)
            .await
            .unwrap(),
        None
    );
    store.close().await;
}

/// Finishes `attempt` with a delivery from `base` to `head`; `head == base` changes nothing.
async fn deliver(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    base: &str,
    head: &str,
) {
    let blob = |bytes: &[u8]| BlobReference {
        sha256: format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes)),
        byte_length: bytes.len() as u64,
    };
    let committed = head != base;
    let reference = WorkspaceDeliveryReference {
        workspace_id: REPOSITORY.into(),
        delivery_id: format!(
            "{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(
                serde_json::to_vec(&(&attempt.task_id, &attempt.attempt_id)).unwrap()
            )
        ),
        base_commit: base.into(),
        start_commit: base.into(),
        head_commit: head.into(),
        committed,
        changed_files: u64::from(committed),
        patch: Some(blob(if committed { b"patch" } else { b"" })),
        bundle: Some(blob(b"fixture bundle")),
    };
    let request = WorkspaceDeliveryRequest {
        attempt: Some(attempt.clone()),
        delivery: Some(reference.clone()),
    };
    store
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
                result: "Done".into(),
                succeeded: true,
                workspace_delivery: Some(reference),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// A Session that followed the branch to a later commit before its first commit continues from
/// that commit on the base it was made on, not on the commit the Session first resolved. Pinning
/// it to its first base left every later Task unable to continue ("approved continuation belongs
/// to another workspace"), as the dogfood's lead Session found.
async fn delivered_session_keeps_its_delivery_base(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "primary").await;
    put(&store, following("main")).await.unwrap();
    let first = submit(&store, "delta").await.unwrap();
    let attempt = start(&store, &host, &first.task_id).await;
    store
        .resolve_workspace_ref(&host, &resolve(&attempt, FIRST))
        .await
        .unwrap();
    deliver(&store, &host, &attempt, FIRST, FIRST).await;
    // Nothing delivered yet: the next Task follows the branch to where it moved, and commits there.
    let second = submit(&store, "delta").await.unwrap();
    let attempt = start(&store, &host, &second.task_id).await;
    store
        .resolve_workspace_ref(&host, &resolve(&attempt, MOVED))
        .await
        .unwrap();
    let commit = "3333333333333333333333333333333333333333";
    deliver(&store, &host, &attempt, MOVED, commit).await;
    // The third continues that commit, on its base.
    let third = submit(&store, "delta").await.unwrap();
    assert_eq!(base(&third), MOVED);
    let attempt = start(&store, &host, &third.task_id).await;
    let continuation = store
        .get_workspace_continuation(&host, &attempt)
        .await
        .unwrap()
        .expect("a continuation");
    assert_eq!(continuation.base_commit, MOVED);
    assert_eq!(continuation.head_commit, commit);
    store.close().await;
}

#[tokio::test]
async fn sqlite_workspace_ref_contract() {
    exercise("sqlite::memory:").await;
    empty_delivery_follows_the_branch("sqlite::memory:").await;
    delivered_session_keeps_its_delivery_base("sqlite::memory:").await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_workspace_ref_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_workspace_ref_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let local = tokio::task::LocalSet::new();
    let result = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                exercise(url.as_str()).await;
                delivered_session_keeps_its_delivery_base(url.as_str()).await;
            })
            .await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_empty_delivery_follows_the_branch() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!(
        "supertag_rust_workspace_ref_empty_{}",
        Uuid::new_v4().simple()
    );
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let local = tokio::task::LocalSet::new();
    let result = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                empty_delivery_follows_the_branch(url.as_str()).await
            })
            .await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
