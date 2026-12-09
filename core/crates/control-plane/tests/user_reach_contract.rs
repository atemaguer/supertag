//! What a User reaches, on SQLite and PostgreSQL: the shared Tags an operator lists, or every
//! shared Tag with `all_tags`, changed later with `SetUserTags`; and the Tasks a User's device
//! starts, which are the User's own and only in the User's own Sessions.

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:admin";

fn invite(name: &str, tags: &[&str], all_tags: bool) -> InviteUserRequest {
    InviteUserRequest {
        operation_id: format!("invite-{name}"),
        name: name.into(),
        display_name: name.to_uppercase(),
        key_digest: Sha256::digest(format!("key {name}")).to_vec(),
        allowed_tag_ids: tags.iter().map(|tag| (*tag).into()).collect(),
        all_tags,
        ..Default::default()
    }
}

fn set_tags(name: &str, tags: &[&str], all_tags: bool) -> SetUserTagsRequest {
    SetUserTagsRequest {
        name: name.into(),
        allowed_tag_ids: tags.iter().map(|tag| (*tag).into()).collect(),
        all_tags,
    }
}

fn submit(tag: &str, session: &str, operation: &str) -> SubmitTaskRequest {
    SubmitTaskRequest {
        tag_id: tag.into(),
        session_id: session.into(),
        operation_id: operation.into(),
        prompt: format!("{operation} in {session}"),
        ..Default::default()
    }
}

async fn reach(store: &Store, user: &str) -> Vec<String> {
    let mut tags: Vec<String> = store
        .list_tags(&format!("user:{user}"), &ListTagsRequest::default())
        .await
        .unwrap()
        .tags
        .into_iter()
        .map(|tag| tag.tag_id)
        .collect();
    tags.sort();
    tags
}

async fn exercise(url: &str) {
    let store = Store::open(url).await.unwrap();
    for tag in ["design", "release-bot"] {
        store.put_tag(tag, "Work", vec![]).await.unwrap();
    }

    // A User lists Tags or reaches every shared Tag, never both.
    assert!(matches!(
        store
            .invite_user(OPERATOR, &invite("root", &["design"], true))
            .await,
        Err(StoreError::InvalidArgument(message)) if message.contains("not both")
    ));
    let root = store
        .invite_user(OPERATOR, &invite("root", &[], true))
        .await
        .unwrap()
        .user
        .unwrap();
    assert!(root.all_tags);
    assert!(root.allowed_tag_ids.is_empty());
    store
        .invite_user(OPERATOR, &invite("alice", &["design"], false))
        .await
        .unwrap();
    store
        .invite_user(OPERATOR, &invite("bob", &[], false))
        .await
        .unwrap();
    // An existing User's Tags change with SetUserTags, never with another invitation.
    assert!(matches!(
        store
            .invite_user(
                OPERATOR,
                &InviteUserRequest {
                    display_name: String::new(),
                    operation_id: "again".into(),
                    ..invite("alice", &[], true)
                }
            )
            .await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("set-tags")
    ));

    // Every shared Tag, Tags created later too, and their own; never another person's own Tag.
    assert_eq!(
        reach(&store, "root").await,
        ["design", "release-bot", "root"]
    );
    store.put_tag("later", "Work", vec![]).await.unwrap();
    assert_eq!(
        reach(&store, "root").await,
        ["design", "later", "release-bot", "root"]
    );
    assert_eq!(reach(&store, "alice").await, ["alice", "design"]);

    // Only an operator changes a User's Tags, to shared Tags that exist.
    assert!(matches!(
        store
            .set_user_tags("user:alice", &set_tags("alice", &[], true))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store
            .set_user_tags(OPERATOR, &set_tags("alice", &["bob"], false))
            .await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("personal Tag")
    ));
    assert!(matches!(
        store
            .set_user_tags(OPERATOR, &set_tags("alice", &["design"], true))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert!(matches!(
        store
            .set_user_tags(OPERATOR, &set_tags("nobody", &[], true))
            .await,
        Err(StoreError::NotFound(_))
    ));
    let alice = store
        .set_user_tags(OPERATOR, &set_tags("alice", &[], true))
        .await
        .unwrap();
    assert!(alice.all_tags);
    assert_eq!(
        reach(&store, "alice").await,
        ["alice", "design", "later", "release-bot"]
    );
    let alice = store
        .set_user_tags(
            OPERATOR,
            &set_tags("alice", &["release-bot", "release-bot"], false),
        )
        .await
        .unwrap();
    assert!(!alice.all_tags);
    assert_eq!(alice.allowed_tag_ids, ["release-bot"]);
    assert_eq!(
        store
            .get_user(
                OPERATOR,
                &GetUserRequest {
                    name: "alice".into()
                }
            )
            .await
            .unwrap(),
        alice
    );
    assert_eq!(reach(&store, "alice").await, ["alice", "release-bot"]);
    // Her invite key lists them too, so a device joining later checks the new Tags.
    assert_eq!(
        store
            .get_auth_key(OPERATOR, "alice-invite-1")
            .await
            .unwrap()
            .allowed_tag_ids,
        ["release-bot"]
    );

    // A User's device starts a Task in a new Session: the Task is the User's, and no one else's.
    let task = store
        .submit_task(
            "user:alice",
            &submit("release-bot", "user/alice/playground-1", "p1"),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .read_task("user:alice", &task.task_id)
            .await
            .unwrap()
            .task_id,
        task.task_id
    );
    assert!(store.read_task(OPERATOR, &task.task_id).await.is_ok());
    assert!(matches!(
        store.read_task("user:root", &task.task_id).await,
        Err(StoreError::NotFound(_))
    ));
    let listed = store
        .list_tasks(
            "user:alice",
            &ListTasksRequest {
                tag_id: "release-bot".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        listed
            .tasks
            .iter()
            .map(|task| task.task_id.as_str())
            .collect::<Vec<_>>(),
        [task.task_id.as_str()]
    );
    // A retry returns the same Task.
    assert_eq!(
        store
            .submit_task(
                "user:alice",
                &submit("release-bot", "user/alice/playground-1", "p1")
            )
            .await
            .unwrap()
            .task_id,
        task.task_id
    );
    // She continues her own Session.
    let next = store
        .submit_task(
            "user:alice",
            &submit("release-bot", "user/alice/playground-1", "p2"),
        )
        .await
        .unwrap();
    assert!(store.read_task("user:alice", &next.task_id).await.is_ok());

    // Never a Session outside her namespace, user/alice/, nor one someone else started in it.
    store
        .submit_task(OPERATOR, &submit("release-bot", "ops", "o1"))
        .await
        .unwrap();
    store
        .submit_task(
            OPERATOR,
            &submit("release-bot", "user/alice/operators", "o3"),
        )
        .await
        .unwrap();
    for (user, session) in [
        ("user:alice", "ops"),
        ("user:alice", "scheduled-later"),
        ("user:alice", "user/alice/operators"),
        ("user:alice", "user/alice/"),
        ("user:alice", "user/alice"),
        ("user:alice", "user/alicea/x"),
        ("user:alice", "user/root/x"),
        ("user:root", "user/alice/playground-1"),
        ("user:alice", "work/x"),
        ("user:alice", "trigger/x"),
    ] {
        assert!(
            matches!(
                store
                    .submit_task(user, &submit("release-bot", session, &format!("{user}-{session}")))
                    .await,
                Err(StoreError::FailedPrecondition(message)) if message.contains("not yours")
            ),
            "{user} in {session}"
        );
    }
    // The checks every submission has refuse the conversation, inbox, and memory Sessions.
    for session in ["conversation/x", "inbox:release-bot", "memory:release-bot"] {
        assert!(
            store
                .submit_task("user:alice", &submit("release-bot", session, session))
                .await
                .is_err(),
            "{session}"
        );
    }
    // An operator's Task in her Session stays the operators'.
    let operators = store
        .submit_task(
            OPERATOR,
            &submit("release-bot", "user/alice/playground-1", "o2"),
        )
        .await
        .unwrap();
    assert!(matches!(
        store.read_task("user:alice", &operators.task_id).await,
        Err(StoreError::NotFound(_))
    ));
    store.close().await;
}

#[tokio::test]
async fn sqlite_user_reach_contract() {
    exercise("sqlite::memory:").await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_user_reach_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_user_reach_{}", Uuid::new_v4().simple());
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
            tokio::task::spawn_local(async move { exercise(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
