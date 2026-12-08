//! Binding an enrolled Worker Host to more Tags, and unbinding it, without enrolling it again.
//! A host for every Tag runs a personal Tag only once an operator binds it to that Tag, and an
//! unbound Tag's new Tasks wait for another host.

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:admin";

fn digest(text: &str) -> Vec<u8> {
    Sha256::digest(text).to_vec()
}

fn bind(operation: &str, host: &str, tags: &[&str], work: &[&str]) -> BindHostTagsRequest {
    BindHostTagsRequest {
        operation_id: operation.into(),
        host_id: host.into(),
        tag_ids: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        work_session_tag_ids: work.iter().map(|tag| (*tag).to_owned()).collect(),
    }
}

fn unbind(operation: &str, host: &str, tags: &[&str]) -> UnbindHostTagsRequest {
    UnbindHostTagsRequest {
        operation_id: operation.into(),
        host_id: host.into(),
        tag_ids: tags.iter().map(|tag| (*tag).to_owned()).collect(),
    }
}

async fn authority(store: &Store, id: &str) -> HostAuthority {
    let record = store.register_host(id, "incarnation").await.unwrap();
    HostAuthority::new(format!("host:{id}"), record.generation).unwrap()
}

async fn submit(store: &Store, tag: &str, session: &str) -> String {
    store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                operation_id: format!("{tag}-{session}"),
                prompt: "Work".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .task_id
}

/// The Tag of the Task the host's Claude Code lane claims, if any: these Tags may not read files,
/// so a Codex lane leaves their Tasks.
async fn claimed(store: &Store, host: &HostAuthority) -> Option<String> {
    store
        .claim_task_for_host(
            host,
            &Uuid::new_v4().to_string(),
            &[],
            HarnessKind::ClaudeCode,
        )
        .await
        .unwrap()
        .map(|assignment| assignment.task.unwrap().tag_id)
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store.put_tag("release-bot", "Ship", vec![]).await.unwrap();
    store
        .put_role(
            OPERATOR,
            &PutRoleRequest {
                operation_id: "personal-role".into(),
                role: Some(Role {
                    role_id: "personal".into(),
                    name: "Personal".into(),
                    purpose: "Work for one person".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // Alice's invitation creates her personal Tag, `alice`.
    store
        .invite_user(
            OPERATOR,
            &InviteUserRequest {
                operation_id: "invite-alice".into(),
                name: "alice".into(),
                display_name: "Alice".into(),
                key_digest: digest("alice invite"),
                role: "personal".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(store.get_tag("alice").await.unwrap().owner, "alice");

    // A host for every Tag runs shared Tags, never a personal Tag it is not bound to.
    store
        .seed_host("pool", &digest("pool credential"))
        .await
        .unwrap();
    let pool = authority(&store, "pool").await;
    let before = store.get_host("pool").await.unwrap();
    assert!(before.all_tags);
    assert!(before.tag_ids.is_empty() && before.work_session_tag_ids.is_empty());
    submit(&store, "alice", "first").await;
    assert_eq!(claimed(&store, &pool).await, None);

    // Bound to alice by an operator, it runs her Tag, and its status lists the binding.
    let bound = store
        .bind_host_tags(OPERATOR, &bind("bind-alice", "pool", &["alice"], &[]))
        .await
        .unwrap();
    assert!(bound.all_tags);
    assert_eq!(bound.tag_ids, ["alice"]);
    assert_eq!(claimed(&store, &pool).await.as_deref(), Some("alice"));
    let listed = store
        .list_hosts(&ListHostsRequest::default())
        .await
        .unwrap();
    let listed = listed.hosts.iter().find(|host| host.host_id == "pool");
    assert_eq!(listed.unwrap().tag_ids, ["alice"]);

    // A retry with the same operation ID returns the first result; other input conflicts.
    assert_eq!(
        store
            .bind_host_tags(OPERATOR, &bind("bind-alice", "pool", &["alice"], &[]))
            .await
            .unwrap(),
        bound
    );
    assert!(matches!(
        store
            .bind_host_tags(OPERATOR, &bind("bind-alice", "pool", &[], &["alice"]))
            .await,
        Err(StoreError::Conflict(_))
    ));

    // Naming a bound Tag in the other list moves it there.
    let moved = store
        .bind_host_tags(OPERATOR, &bind("work-only", "pool", &[], &["alice"]))
        .await
        .unwrap();
    assert!(moved.tag_ids.is_empty());
    assert_eq!(moved.work_session_tag_ids, ["alice"]);
    submit(&store, "alice", "second").await;
    assert_eq!(claimed(&store, &pool).await, None, "ran a conversation");
    store
        .bind_host_tags(OPERATOR, &bind("full-again", "pool", &["alice"], &[]))
        .await
        .unwrap();
    assert_eq!(claimed(&store, &pool).await.as_deref(), Some("alice"));

    // Unbound, it claims no new Task of alice's; unbinding again changes nothing.
    let unbound = store
        .unbind_host_tags(OPERATOR, &unbind("unbind-alice", "pool", &["alice"]))
        .await
        .unwrap();
    assert!(unbound.tag_ids.is_empty() && unbound.work_session_tag_ids.is_empty());
    submit(&store, "alice", "third").await;
    assert_eq!(claimed(&store, &pool).await, None);
    store
        .unbind_host_tags(OPERATOR, &unbind("unbind-again", "pool", &["alice"]))
        .await
        .unwrap();

    // Each change is the operator's alone.
    assert!(matches!(
        store
            .bind_host_tags("user:alice", &bind("mine", "pool", &["alice"], &[]))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store
            .unbind_host_tags("user:alice", &unbind("mine", "pool", &["alice"]))
            .await,
        Err(StoreError::PermissionDenied)
    ));

    // Refusals: no Tags, a Tag in both lists, an unknown host or Tag.
    for (request, refused) in [
        (bind("none", "pool", &[], &[]), "1–256 Tag IDs"),
        (bind("both", "pool", &["alice"], &["alice"]), "not both"),
    ] {
        match store.bind_host_tags(OPERATOR, &request).await {
            Err(StoreError::InvalidArgument(message)) => {
                assert!(message.contains(refused), "{message}")
            }
            other => panic!("expected a refusal naming {refused:?}, got {other:?}"),
        }
    }
    assert!(matches!(
        store
            .unbind_host_tags(OPERATOR, &unbind("none", "pool", &[]))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert!(matches!(
        store
            .bind_host_tags(OPERATOR, &bind("ghost-host", "ghost", &["alice"], &[]))
            .await,
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store
            .unbind_host_tags(OPERATOR, &unbind("ghost-host", "ghost", &["alice"]))
            .await,
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store
            .bind_host_tags(OPERATOR, &bind("ghost-tag", "pool", &["ghost"], &[]))
            .await,
        Err(StoreError::NotFound(_))
    ));
    assert!(
        store.get_host("pool").await.unwrap().tag_ids.is_empty(),
        "a refused bind changed the host"
    );

    // A User's own Worker Host runs only that User's Tags.
    store
        .enroll(
            &digest("alice invite"),
            &EnrollRequest {
                role: PrincipalRole::Host.into(),
                name: "alice-box".into(),
                operation_id: "enroll-alice-box".into(),
                token_digest: digest("alice-box credential"),
            },
        )
        .await
        .unwrap();
    match store
        .bind_host_tags(
            OPERATOR,
            &bind("alice-shared", "alice-box", &["release-bot"], &[]),
        )
        .await
    {
        Err(StoreError::FailedPrecondition(message)) => {
            assert!(message.contains("belongs to User alice"), "{message}")
        }
        other => panic!("bound a User's host to a shared Tag: {other:?}"),
    }

    // A revoked host takes no change.
    store.revoke_host("pool").await.unwrap();
    for result in [
        store
            .bind_host_tags(OPERATOR, &bind("revoked", "pool", &["alice"], &[]))
            .await,
        store
            .unbind_host_tags(OPERATOR, &unbind("revoked", "pool", &["alice"]))
            .await,
    ] {
        assert!(
            matches!(&result, Err(StoreError::FailedPrecondition(message)) if message.contains("revoked")),
            "{result:?}"
        );
    }
    store.close().await;
}

#[tokio::test]
async fn sqlite_host_bindings_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("host-bindings.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_host_bindings_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap();
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_host_bindings_{}", Uuid::new_v4().simple());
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
