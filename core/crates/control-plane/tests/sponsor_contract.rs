//! A Tag's Sponsor is the User accountable for it. An operator names one for a shared Tag; a
//! personal Tag's owner is its Sponsor. The Sponsor sees and decides the Tag's approval requests
//! beside the operators and receives the questions it asks; another User does neither, and no
//! Tag decides. Removing a User moves or ends their sponsorships. The directory shows each
//! caller what they may see. On SQLite and PostgreSQL, from a database one version behind.
mod support;

use sha2::{Digest, Sha256};
use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

/// The schema version just before `0135_tag_sponsors`.
const PRIOR: u32 = 134;
const OPERATOR: &str = "operator:local";

/// A database at the prior version that already holds a User, their personal Tag, and a shared
/// Tag.
async fn seed_prior_version(url: &str) {
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("migrations")
        .join(if url.starts_with("sqlite:") {
            "sqlite"
        } else {
            "postgresql"
        });
    let mut paths: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .get(..4)
                .and_then(|prefix| prefix.parse::<u32>().ok())
                .is_some_and(|version| version <= PRIOR)
        })
        .collect();
    paths.sort();
    assert_eq!(paths.len(), PRIOR as usize);
    let mut tx = pool.begin().await.unwrap();
    for path in paths {
        sqlx::raw_sql(&std::fs::read_to_string(path).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO supertag_v2_users (name,display_name,created_at_ms,created_by)
         VALUES ('zed','Zed',1,'operator:local');
         INSERT INTO supertag_v2_tags (tag_id,instructions,allowed_actions,revision,owner_user)
         VALUES ('zed','x','[]',1,'zed'),('legacy','x','[]',1,NULL);",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    pool.close().await;
}

async fn invite(store: &Store, name: &str) {
    store
        .invite_user(
            OPERATOR,
            &InviteUserRequest {
                operation_id: format!("invite-{name}"),
                name: name.into(),
                display_name: format!("{name} person"),
                key_digest: Sha256::digest(format!("key {name}")).to_vec(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// Writes the shared Tag `tag_id`, which may post to its Workstream once an operator named
/// `local` approves, with `sponsor` as given: `None` keeps it, empty removes it.
async fn put(store: &Store, tag_id: &str, sponsor: Option<&str>) -> Result<Tag, StoreError> {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: tag_id.into(),
            instructions: "Coordinate".into(),
            allowed_actions: vec!["workstream:post".into()],
            approval_rules: vec![ApprovalRule {
                action: "workstream:post".into(),
                operator_ids: vec!["local".into()],
            }],
            sponsor: sponsor.map(str::to_owned),
            ..Default::default()
        })
        .await
}

/// Queues a Task of `tag` and starts it: in its inbox Session when `inbox`, else in a Session
/// of its own.
async fn run(
    store: &Store,
    url: &str,
    host: &HostAuthority,
    tag: &str,
    operation: &str,
    inbox: bool,
) -> InspectAttemptRequest {
    let task = store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: tag.into(),
                session_id: operation.into(),
                operation_id: operation.into(),
                prompt: "A message from another Tag".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    if inbox {
        let mut db = sqlx::AnyConnection::connect(url).await.unwrap();
        sqlx::query("UPDATE supertag_v2_tasks SET session_id=$1 WHERE task_id=$2")
            .bind(format!("inbox:{tag}"))
            .bind(&task.task_id)
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();
    }
    let claimed = store
        .claim_task(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("expected Task");
    assert_eq!(claimed.task.unwrap().task_id, task.task_id);
    let attempt = InspectAttemptRequest {
        task_id: task.task_id,
        attempt_id: claimed.attempt_id,
        lease_token: claimed.lease_token,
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

async fn finish(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) {
    store
        .finish_task(
            host,
            &FinishTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded: true,
                result: "Waiting".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// Runs a Task of `tag` that asks to post to its Workstream, and returns the pending approval.
async fn request(
    store: &Store,
    url: &str,
    host: &HostAuthority,
    tag: &str,
    operation: &str,
) -> Approval {
    let attempt = run(store, url, host, tag, operation, false).await;
    store
        .post_attempt_workstream(
            &AttemptAccess::new(host, &attempt),
            &PostAttemptWorkstreamRequest {
                operation_id: format!("post-{operation}"),
                body: "An update".into(),
                to_tag_ids: vec![],
            },
        )
        .await
        .unwrap()
        .approval
        .expect("the post waits for approval")
}

fn decide(id: &str, operation: &str) -> DecideApprovalRequest {
    DecideApprovalRequest {
        approval_id: id.into(),
        operation_id: operation.into(),
        approve: true,
        scope: ApprovalScope::Once as i32,
        valid_until_ms: None,
        reason: "Reviewed".into(),
    }
}

async fn listed(store: &Store, principal: &str) -> Vec<String> {
    store
        .list_approvals(principal, &ListApprovalsRequest::default())
        .await
        .unwrap()
        .approvals
        .into_iter()
        .map(|approval| approval.approval_id)
        .collect()
}

async fn inbox(store: &Store, principal: &str) -> Vec<InboxItem> {
    store
        .list_inbox_items(principal, &ListInboxItemsRequest::default())
        .await
        .unwrap()
        .items
}

async fn contract(url: &str) {
    seed_prior_version(url).await;
    let store = Store::open(url).await.unwrap();
    // The migration: a Tag that existed has no Sponsor, and a personal Tag keeps its owner.
    assert_eq!(
        store.migrated(),
        Some((i64::from(PRIOR), supertag_control_plane::SCHEMA_VERSION))
    );
    let legacy = store.get_tag("legacy").await.unwrap();
    assert_eq!((legacy.owner.as_str(), legacy.sponsor.as_str()), ("", ""));
    let personal = store.get_tag("zed").await.unwrap();
    assert_eq!(
        (personal.owner.as_str(), personal.sponsor.as_str()),
        ("zed", "")
    );

    for user in ["alice", "bob", "casey", "dana"] {
        invite(&store, user).await;
    }

    // Naming a Sponsor: a User who exists, on a Tag that is not personal, by an operator.
    assert_eq!(
        put(&store, "builder", Some("alice")).await.unwrap().sponsor,
        "alice"
    );
    assert_eq!(store.get_tag("builder").await.unwrap().sponsor, "alice");
    assert_eq!(put(&store, "builder", None).await.unwrap().sponsor, "alice");
    assert_eq!(put(&store, "builder", Some("")).await.unwrap().sponsor, "");
    assert_eq!(store.get_tag("builder").await.unwrap().sponsor, "");
    assert!(matches!(
        put(&store, "builder", Some("nobody")).await,
        Err(StoreError::NotFound(message)) if message.contains("User nobody")
    ));
    let own = |sponsor: Option<&str>| PutTagRequest {
        tag_id: "alice".into(),
        instructions: "Mine".into(),
        sponsor: sponsor.map(str::to_owned),
        ..Default::default()
    };
    assert!(matches!(
        store.put_tag_spec(own(Some("bob"))).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("personal Tag")
    ));
    // Its owner stays its Sponsor, and clearing a Sponsor it never had changes nothing.
    let written = store.put_tag_spec(own(Some(""))).await.unwrap();
    assert_eq!(
        (written.owner.as_str(), written.sponsor.as_str()),
        ("alice", "")
    );
    // A User configures their own Tag but names no Sponsor, on it or on a shared Tag.
    assert!(matches!(
        store.put_tag_as("user:alice", own(Some("bob"))).await,
        Err(StoreError::PermissionDenied)
    ));
    store.put_tag_as("user:alice", own(None)).await.unwrap();
    assert!(matches!(
        store
            .put_tag_as(
                "user:alice",
                PutTagRequest {
                    tag_id: "builder".into(),
                    sponsor: Some("alice".into()),
                    ..Default::default()
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    assert_eq!(store.get_tag("builder").await.unwrap().sponsor, "");

    // A User talks to the Tags they sponsor, though no invitation listed them, and to no other
    // shared Tag.
    let tags_of = |user: &'static str| {
        let store = &store;
        async move {
            store
                .list_tags(&format!("user:{user}"), &ListTagsRequest::default())
                .await
                .unwrap()
                .tags
                .into_iter()
                .map(|tag| tag.tag_id)
                .collect::<Vec<_>>()
        }
    };
    assert!(!tags_of("alice").await.contains(&"builder".to_owned()));
    put(&store, "builder", Some("alice")).await.unwrap();
    assert!(tags_of("alice").await.contains(&"builder".to_owned()));
    assert!(!tags_of("bob").await.contains(&"builder".to_owned()));
    put(&store, "plain", None).await.unwrap();
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: "team".into(),
                team_id: "platform".into(),
                name: "Platform".into(),
                member_tag_ids: vec!["builder".into(), "plain".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let host = support::register_host(&store, "shared-box").await;

    // Approvals. The Sponsor sees and decides the Tag's request, though the rule names only an
    // operator. Another User neither sees nor decides it, and a Tag is no approver at all.
    let first = request(&store, url, &host, "builder", "first").await;
    assert_eq!(
        listed(&store, "user:alice").await,
        std::slice::from_ref(&first.approval_id)
    );
    assert!(listed(&store, "user:bob").await.is_empty());
    assert!(matches!(
        store.get_approval("user:bob", &first.approval_id).await,
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store
            .decide_approval("user:bob", &decide(&first.approval_id, "bob"))
            .await,
        Err(StoreError::NotFound(_))
    ));
    for tag in ["tag:builder", "tag:alice", "builder"] {
        assert!(
            store
                .decide_approval(tag, &decide(&first.approval_id, "tag"))
                .await
                .is_err(),
            "{tag}"
        );
    }
    // It is in the Sponsor's Inbox as theirs to decide, and in no other User's.
    let waiting = |items: Vec<InboxItem>| {
        items
            .into_iter()
            .find(|item| item.kind() == InboxItemKind::Approval)
            .map(|item| (item.approval.unwrap().approval_id, item.operator_eligible))
    };
    assert_eq!(
        waiting(inbox(&store, "user:alice").await),
        Some((first.approval_id.clone(), true))
    );
    assert_eq!(waiting(inbox(&store, "user:bob").await), None);
    assert_eq!(
        waiting(inbox(&store, OPERATOR).await),
        Some((first.approval_id.clone(), true))
    );
    let approved = store
        .decide_approval("user:alice", &decide(&first.approval_id, "alice-1"))
        .await
        .unwrap();
    assert_eq!(approved.state(), ApprovalState::Approved);
    assert_eq!(approved.decided_by.as_deref(), Some("user:alice"));

    // An operator still decides a sponsored Tag's request.
    let second = request(&store, url, &host, "builder", "second").await;
    let by_operator = store
        .decide_approval(OPERATOR, &decide(&second.approval_id, "operator-1"))
        .await
        .unwrap();
    assert_eq!(by_operator.state(), ApprovalState::Approved);

    // A Tag with no Sponsor is as before: operators only.
    let unsponsored = request(&store, url, &host, "plain", "plain-1").await;
    assert!(
        !listed(&store, "user:alice")
            .await
            .contains(&unsponsored.approval_id)
    );
    assert!(matches!(
        store
            .decide_approval("user:alice", &decide(&unsponsored.approval_id, "alice-2"))
            .await,
        Err(StoreError::NotFound(_))
    ));
    store
        .decide_approval(OPERATOR, &decide(&unsponsored.approval_id, "operator-2"))
        .await
        .unwrap();

    // Authority follows the Sponsor as it is now: once bob sponsors the Tag, alice is out, and
    // bob sees the Tag's requests, decided ones included.
    let third = request(&store, url, &host, "builder", "third").await;
    put(&store, "builder", Some("bob")).await.unwrap();
    assert!(listed(&store, "user:alice").await.is_empty());
    assert!(matches!(
        store
            .decide_approval("user:alice", &decide(&third.approval_id, "alice-3"))
            .await,
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(
        listed(&store, "user:bob").await,
        [&first, &second, &third].map(|approval| approval.approval_id.clone())
    );
    store
        .decide_approval("user:bob", &decide(&third.approval_id, "bob-1"))
        .await
        .unwrap();

    // Questions. A sponsored Tag's inbox Session may ask, and the question goes to its Sponsor.
    let asking = run(&store, url, &host, "builder", "ask-1", true).await;
    let access = AttemptAccess::new(&host, &asking);
    assert!(
        store
            .attempt_capabilities(&access)
            .await
            .unwrap()
            .may_ask_objective_question
    );
    let question = store
        .ask_question(
            &access,
            &AskQuestionRequest {
                operation_id: "ask".into(),
                text: "Which release?".into(),
            },
        )
        .await
        .unwrap();
    assert!(question.objective_id.is_empty());
    finish(&store, &host, &asking).await;
    let asked = |items: Vec<InboxItem>| {
        items
            .into_iter()
            .find(|item| item.task_id == asking.task_id)
            .and_then(|item| item.question)
            .map(|question| question.recipient_user)
    };
    assert_eq!(
        asked(inbox(&store, "user:bob").await).as_deref(),
        Some("bob")
    );
    assert_eq!(asked(inbox(&store, "user:alice").await), None);
    assert_eq!(asked(inbox(&store, OPERATOR).await).as_deref(), Some("bob"));
    assert!(matches!(
        store.get_question("user:alice", &asking.task_id).await,
        Err(StoreError::NotFound(_))
    ));
    // The waiting question follows the Tag to a new Sponsor, and back.
    put(&store, "builder", Some("alice")).await.unwrap();
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    assert_eq!(asked(inbox(&store, "user:bob").await), None);
    put(&store, "builder", Some("bob")).await.unwrap();
    assert_eq!(
        asked(inbox(&store, "user:bob").await).as_deref(),
        Some("bob")
    );
    // A Tag with no Sponsor has no one to ask outside an Objective.
    let silent = run(&store, url, &host, "plain", "ask-2", true).await;
    let access = AttemptAccess::new(&host, &silent);
    assert!(
        !store
            .attempt_capabilities(&access)
            .await
            .unwrap()
            .may_ask_objective_question
    );
    assert!(matches!(
        store
            .ask_question(
                &access,
                &AskQuestionRequest {
                    operation_id: "ask".into(),
                    text: "Anyone?".into(),
                },
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    finish(&store, &host, &silent).await;

    // The directory, for an operator: every User who was not removed, every active Tag with its
    // Roles and the person accountable for it, and every Team.
    store
        .put_role(
            OPERATOR,
            &PutRoleRequest {
                operation_id: "role".into(),
                role: Some(Role {
                    role_id: "engineer".into(),
                    name: "Engineer".into(),
                    purpose: "Build".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .assign_role(
            OPERATOR,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                role: "engineer".into(),
                tag_id: "builder".into(),
            },
        )
        .await
        .unwrap();
    let all = store.organization(OPERATOR).await.unwrap();
    assert!(!all.truncated);
    assert_eq!(
        all.users
            .iter()
            .map(|user| user.name.as_str())
            .collect::<Vec<_>>(),
        ["alice", "bob", "casey", "dana", "zed"]
    );
    assert_eq!(all.users[0].display_name, "alice person");
    let accountable = |organization: &Organization| -> Vec<(String, String, String)> {
        organization
            .tags
            .iter()
            .map(|tag| (tag.tag_id.clone(), tag.owner.clone(), tag.sponsor.clone()))
            .collect()
    };
    let row = |tag: &str, owner: &str, sponsor: &str| {
        (tag.to_owned(), owner.to_owned(), sponsor.to_owned())
    };
    assert_eq!(
        accountable(&all),
        [
            row("alice", "alice", "alice"),
            row("bob", "bob", "bob"),
            row("builder", "", "bob"),
            row("casey", "casey", "casey"),
            row("dana", "dana", "dana"),
            row("legacy", "", ""),
            row("plain", "", ""),
            row("zed", "zed", "zed"),
        ]
    );
    let builder = all.tags.iter().find(|tag| tag.tag_id == "builder").unwrap();
    assert_eq!(builder.role_ids, ["engineer"]);
    assert_eq!(all.teams.len(), 1);
    assert_eq!(
        (all.teams[0].team_id.as_str(), all.teams[0].name.as_str()),
        ("platform", "Platform")
    );
    assert_eq!(all.teams[0].member_tag_ids, ["builder", "plain"]);
    // For a User: themself, their own Tag and the Tags they sponsor, and no Roles. A Team with a
    // member they may not talk to stays hidden, as ListTeams hides it.
    let bobs = store.organization("user:bob").await.unwrap();
    assert_eq!(
        bobs.users
            .iter()
            .map(|user| user.name.as_str())
            .collect::<Vec<_>>(),
        ["bob"]
    );
    assert_eq!(
        accountable(&bobs),
        [row("bob", "bob", "bob"), row("builder", "", "bob")]
    );
    assert!(bobs.tags.iter().all(|tag| tag.role_ids.is_empty()));
    assert!(bobs.teams.is_empty());
    let alices = store.organization("user:alice").await.unwrap();
    assert_eq!(accountable(&alices), [row("alice", "alice", "alice")]);
    assert!(store.organization("host:shared-box").await.is_err());

    // Removing a User with a successor moves their sponsorships and the questions their Tags
    // still wait on, as it moves their personal Tag.
    let removed = store
        .remove_user(
            OPERATOR,
            &RemoveUserRequest {
                name: "bob".into(),
                transfer_to: "casey".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(removed.transferred_tag_ids, ["bob"]);
    assert_eq!(removed.sponsored_tag_ids, ["builder"]);
    assert_eq!(store.get_tag("builder").await.unwrap().sponsor, "casey");
    assert_eq!(
        asked(inbox(&store, "user:casey").await).as_deref(),
        Some("casey")
    );
    let answer = store
        .answer_question(
            "user:casey",
            &AnswerQuestionRequest {
                task_id: asking.task_id.clone(),
                operation_id: "answer".into(),
                text: "The next one".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(answer.session_id, "inbox:builder");
    // A removed User sponsors nothing new.
    assert!(matches!(
        put(&store, "plain", Some("bob")).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("removed")
    ));

    // Without a successor, sponsorship does not block the removal: the Tag has no Sponsor
    // again, and its requests are the operators' alone.
    put(&store, "plain", Some("dana")).await.unwrap();
    store.retire_tag("dana", false).await.unwrap();
    let removed = store
        .remove_user(
            OPERATOR,
            &RemoveUserRequest {
                name: "dana".into(),
                transfer_to: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(removed.transferred_tag_ids.is_empty());
    assert_eq!(removed.sponsored_tag_ids, ["plain"]);
    assert_eq!(store.get_tag("plain").await.unwrap().sponsor, "");
    let after = store.organization(OPERATOR).await.unwrap();
    assert_eq!(
        after
            .users
            .iter()
            .map(|user| user.name.as_str())
            .collect::<Vec<_>>(),
        ["alice", "casey", "zed"]
    );
    assert!(after.tags.iter().all(|tag| tag.tag_id != "dana"));
    store.close().await;
}

#[tokio::test]
async fn sqlite_sponsor_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("sponsor.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_sponsor_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_sponsor_{}", Uuid::new_v4().simple());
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
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
