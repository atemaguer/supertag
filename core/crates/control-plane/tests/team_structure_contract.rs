//! A Team is the organization's unit. It may sit under one other Team, in a tree at most three
//! levels deep, name a lead (a User, or one of its member Tags), and list Users as members
//! beside Tags. A Tag in several Teams names one as its home, and posts to that Team's
//! Workstream. A Tag with no owner and no named Sponsor answers to the nearest User who leads
//! its home Team or a Team above it; a Tag that leads is passed over and decides nothing. The
//! Sponsor changes at once with the lead and the tree, and waiting questions follow. On SQLite
//! and PostgreSQL, from a database one version behind.
mod support;

use sha2::{Digest, Sha256};
use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

/// The schema version just before `0138_team_structure`.
const PRIOR: u32 = 137;
const OPERATOR: &str = "operator:local";

/// A database at the prior version that already holds a User, their personal Tag, and a Team
/// of one shared Tag.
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
         VALUES ('zed','x','[]',1,'zed'),('legacy','x','[]',1,NULL);
         INSERT INTO supertag_v2_teams (team_id,name,revision,created_at_ms,updated_at_ms)
         VALUES ('old','Old',1,1,1);
         INSERT INTO supertag_v2_team_members (team_id,tag_id) VALUES ('old','legacy');",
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

/// Writes a shared Tag that posts to its Workstream with no approval, naming its home Team as
/// given: `None` keeps it, empty removes the name.
async fn poster(store: &Store, tag_id: &str, home_team: Option<&str>) -> Result<Tag, StoreError> {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: tag_id.into(),
            instructions: "Report".into(),
            allowed_actions: vec!["workstream:post".into()],
            home_team: home_team.map(str::to_owned),
            ..Default::default()
        })
        .await
}

fn team(id: &str, name: &str, members: &[&str]) -> CreateTeamRequest {
    CreateTeamRequest {
        operation_id: format!("create-{id}"),
        team_id: id.into(),
        name: name.into(),
        member_tag_ids: members.iter().map(|id| (*id).into()).collect(),
        ..Default::default()
    }
}

/// Changes a Team at its current revision.
async fn update(
    store: &Store,
    operation: &str,
    team: &str,
    change: impl FnOnce(&mut UpdateTeamRequest),
) -> Result<Team, StoreError> {
    let mut input = UpdateTeamRequest {
        operation_id: operation.into(),
        team: team.into(),
        expected_revision: store.get_team(OPERATOR, team).await?.revision,
        ..Default::default()
    };
    change(&mut input);
    store.update_team(OPERATOR, &input).await
}

async fn lead(store: &Store, operation: &str, team: &str, lead: &str) -> Result<Team, StoreError> {
    update(store, operation, team, |input| {
        input.lead = Some(lead.into());
    })
    .await
}

async fn parent(
    store: &Store,
    operation: &str,
    team: &str,
    parent: &str,
) -> Result<Team, StoreError> {
    update(store, operation, team, |input| {
        input.parent = Some(parent.into());
    })
    .await
}

async fn members(
    store: &Store,
    operation: &str,
    team: &str,
    members: &[&str],
) -> Result<Team, StoreError> {
    update(store, operation, team, |input| {
        input.members = Some(TeamMembers {
            tag_ids: members.iter().map(|id| (*id).into()).collect(),
        });
    })
    .await
}

async fn delete(store: &Store, team: &str, dry_run: bool) -> Result<Team, StoreError> {
    store
        .delete_team(
            OPERATOR,
            &DeleteTeamRequest {
                operation_id: format!("delete-{team}-{dry_run}"),
                team: team.into(),
                dry_run,
            },
        )
        .await
}

/// Runs a Task of `tag` that posts to its Workstream, and returns the Team the post went to.
async fn post(
    store: &Store,
    url: &str,
    host: &HostAuthority,
    tag: &str,
    operation: &str,
) -> Result<String, StoreError> {
    let attempt = run(store, url, host, tag, operation, false).await;
    let posted = store
        .post_attempt_workstream(
            &AttemptAccess::new(host, &attempt),
            &PostAttemptWorkstreamRequest {
                operation_id: format!("post-{operation}"),
                body: "An update".into(),
                to_tag_ids: vec![],
            },
        )
        .await;
    finish(store, host, &attempt).await;
    Ok(posted?.post.expect("the post is made").team_id)
}

/// Who answers for `tag` in the directory, by which rule, and through which Team.
fn accountable(organization: &Organization, tag: &str) -> (String, SponsorSource, String) {
    let tag = organization
        .tags
        .iter()
        .find(|entry| entry.tag_id == tag)
        .expect("the Tag is in the directory");
    (
        tag.sponsor.clone(),
        tag.sponsor_source(),
        tag.sponsor_team.clone(),
    )
}

fn by(sponsor: &str, source: SponsorSource, team: &str) -> (String, SponsorSource, String) {
    (sponsor.to_owned(), source, team.to_owned())
}

async fn contract(url: &str) {
    seed_prior_version(url).await;
    let store = Store::open(url).await.unwrap();
    // The migration: a Team that existed is at the top with no lead and no member Users, and
    // its Tag, in one Team, has that Team as its home.
    assert_eq!(
        store.migrated(),
        Some((i64::from(PRIOR), supertag_control_plane::SCHEMA_VERSION))
    );
    let old = store.get_team(OPERATOR, "old").await.unwrap();
    assert_eq!(
        (old.parent.as_str(), old.lead.as_str(), old.revision),
        ("", "", 1)
    );
    assert!(old.member_users.is_empty());
    assert_eq!(old.member_tag_ids, ["legacy"]);
    assert_eq!(store.get_tag("legacy").await.unwrap().home_team, "old");
    assert_eq!(store.get_tag("zed").await.unwrap().home_team, "");

    for user in ["alice", "bob", "casey", "dana"] {
        invite(&store, user).await;
    }
    for tag in ["builder", "planner"] {
        put(&store, tag, None).await.unwrap();
    }
    for tag in ["scout", "plain"] {
        poster(&store, tag, None).await.unwrap();
    }

    // A Team of people only, led by a User; a Team under it, named as its parent by name and
    // led by one of its member Tags; and a third level under that.
    let eng = store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                lead: "user:alice".into(),
                member_users: vec!["bob".into(), "alice".into(), "bob".into()],
                ..team("eng", "Engineering", &[])
            },
        )
        .await
        .unwrap();
    assert!(eng.member_tag_ids.is_empty());
    assert_eq!(eng.member_users, ["alice", "bob"]);
    assert_eq!((eng.lead.as_str(), eng.parent.as_str()), ("user:alice", ""));
    let platform = store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                parent: "Engineering".into(),
                lead: "tag:planner".into(),
                ..team("platform", "Platform", &["builder", "planner"])
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (platform.lead.as_str(), platform.parent.as_str()),
        ("tag:planner", "eng")
    );
    assert_eq!(
        store.get_team(OPERATOR, "platform").await.unwrap(),
        platform
    );
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                parent: "platform".into(),
                ..team("infra", "Infra", &["scout"])
            },
        )
        .await
        .unwrap();
    // The listing holds the Team with no member Tags, and each Team's lead and place.
    let listed_teams = store
        .list_teams(OPERATOR, &ListTeamsRequest::default())
        .await
        .unwrap()
        .teams;
    assert_eq!(
        listed_teams
            .iter()
            .map(|team| (
                team.team_id.as_str(),
                team.parent.as_str(),
                team.lead.as_str(),
                team.member_users.len(),
                team.member_tag_ids.len()
            ))
            .collect::<Vec<_>>(),
        [
            ("eng", "", "user:alice", 2, 0),
            ("infra", "platform", "", 0, 1),
            ("old", "", "", 0, 1),
            ("platform", "eng", "tag:planner", 0, 2),
        ]
    );

    // The tree is three levels deep at most, whether a Team is created or moved.
    assert!(matches!(
        store
            .create_team(
                OPERATOR,
                &CreateTeamRequest {
                    parent: "infra".into(),
                    ..team("deep", "Deep", &[])
                },
            )
            .await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("three levels")
    ));
    assert!(matches!(
        store
            .create_team(
                OPERATOR,
                &CreateTeamRequest {
                    parent: "nowhere".into(),
                    ..team("lost", "Lost", &[])
                },
            )
            .await,
        Err(StoreError::NotFound(message)) if message.contains("parent Team nowhere")
    ));
    store
        .create_team(OPERATOR, &team("apps", "Apps", &["plain"]))
        .await
        .unwrap();
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                parent: "apps".into(),
                ..team("web", "Web", &[])
            },
        )
        .await
        .unwrap();
    for (operation, under) in [("apps-1", "platform"), ("apps-2", "infra")] {
        assert!(
            matches!(
                parent(&store, operation, "apps", under).await,
                Err(StoreError::FailedPrecondition(message)) if message.contains("three levels")
            ),
            "{under}"
        );
    }
    let moved = parent(&store, "apps-3", "apps", "Engineering")
        .await
        .unwrap();
    assert_eq!((moved.parent.as_str(), moved.revision), ("eng", 2));
    // No Team sits under itself, or under a Team below it.
    assert!(matches!(
        parent(&store, "eng-1", "eng", "eng").await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("its own parent")
    ));
    for (operation, under) in [("eng-2", "platform"), ("eng-3", "infra"), ("eng-4", "web")] {
        assert!(
            matches!(
                parent(&store, operation, "eng", under).await,
                Err(StoreError::FailedPrecondition(message)) if message.contains("is under Team eng")
            ),
            "{under}"
        );
    }
    // A Team with Teams under it is not deleted, in a dry run or for real.
    for dry_run in [true, false] {
        assert!(matches!(
            delete(&store, "eng", dry_run).await,
            Err(StoreError::FailedPrecondition(message))
                if message.contains("apps, platform") && message.contains("under it")
        ));
    }
    assert!(delete(&store, "apps", false).await.is_err());
    delete(&store, "web", false).await.unwrap();
    let top = parent(&store, "apps-4", "apps", "").await.unwrap();
    assert_eq!(top.parent, "");

    // A lead is a User who exists, or one of the Team's member Tags, and nothing else.
    let led = |lead: &str| CreateTeamRequest {
        lead: lead.into(),
        ..team("led", "Led", &["plain"])
    };
    assert!(matches!(
        store.create_team(OPERATOR, &led("tag:scout")).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("one of its members")
    ));
    assert!(matches!(
        store.create_team(OPERATOR, &led("user:nobody")).await,
        Err(StoreError::NotFound(message)) if message.contains("User nobody")
    ));
    for refused in ["alice", "operator:local", "team:eng"] {
        assert!(
            matches!(
                store.create_team(OPERATOR, &led(refused)).await,
                Err(StoreError::InvalidArgument(_))
            ),
            "{refused}"
        );
    }
    assert!(matches!(
        store
            .create_team(
                OPERATOR,
                &CreateTeamRequest {
                    member_users: vec!["nobody".into()],
                    ..team("led", "Led", &["plain"])
                },
            )
            .await,
        Err(StoreError::NotFound(message)) if message.contains("User nobody")
    ));
    // A Tag that leads stays a member, unless the same change names another lead.
    assert!(matches!(
        members(&store, "platform-1", "platform", &["builder"]).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("Tag planner leads")
    ));
    assert!(matches!(
        lead(&store, "platform-2", "platform", "tag:scout").await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let host = support::register_host(&store, "shared-box").await;

    // The home Team. A Tag in one Team has it as its home and posts to its Workstream.
    assert_eq!(store.get_tag("scout").await.unwrap().home_team, "infra");
    assert_eq!(
        post(&store, url, &host, "scout", "scout-1").await.unwrap(),
        "infra"
    );
    // In several Teams with none named it has no home, and posts nowhere, as before.
    members(&store, "apps-5", "apps", &["plain", "scout"])
        .await
        .unwrap();
    assert_eq!(store.get_tag("scout").await.unwrap().home_team, "");
    assert!(matches!(
        post(&store, url, &host, "scout", "scout-2").await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("home Team")
    ));
    // Naming one of its Teams, by ID or name, makes that its home, and it posts there.
    assert_eq!(
        poster(&store, "scout", Some("Apps"))
            .await
            .unwrap()
            .home_team,
        "apps"
    );
    assert_eq!(
        post(&store, url, &host, "scout", "scout-3").await.unwrap(),
        "apps"
    );
    assert_eq!(
        poster(&store, "scout", Some("infra"))
            .await
            .unwrap()
            .home_team,
        "infra"
    );
    assert_eq!(
        poster(&store, "scout", None).await.unwrap().home_team,
        "infra"
    );
    assert_eq!(
        post(&store, url, &host, "scout", "scout-4").await.unwrap(),
        "infra"
    );
    // Only a Team it is a member of, and only an operator names it.
    assert!(matches!(
        poster(&store, "scout", Some("platform")).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("not a member")
    ));
    assert!(matches!(
        poster(&store, "scout", Some("nowhere")).await,
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(store.get_tag("scout").await.unwrap().home_team, "infra");
    assert!(matches!(
        store
            .put_tag_as(
                "user:alice",
                PutTagRequest {
                    tag_id: "alice".into(),
                    instructions: "Mine".into(),
                    home_team: Some("eng".into()),
                    ..Default::default()
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    // Removing the name leaves none; leaving the named Team leaves the one that remains.
    assert_eq!(
        poster(&store, "scout", Some("")).await.unwrap().home_team,
        ""
    );
    poster(&store, "scout", Some("apps")).await.unwrap();
    members(&store, "apps-6", "apps", &["plain"]).await.unwrap();
    assert_eq!(store.get_tag("scout").await.unwrap().home_team, "infra");
    // A Tag that stays keeps the home it named when the Team's other members change.
    members(&store, "apps-7", "apps", &["plain", "scout"])
        .await
        .unwrap();
    poster(&store, "scout", Some("infra")).await.unwrap();
    members(&store, "infra-1", "infra", &["scout", "plain"])
        .await
        .unwrap();
    assert_eq!(store.get_tag("scout").await.unwrap().home_team, "infra");
    assert_eq!(store.get_tag("plain").await.unwrap().home_team, "");
    members(&store, "infra-2", "infra", &["scout"])
        .await
        .unwrap();
    members(&store, "apps-8", "apps", &["plain"]).await.unwrap();

    // The Sponsor through Teams. Platform is led by a Tag, which is passed over, so its Tags
    // answer to the User who leads the Team above: two levels up for Infra's.
    let all = store.organization(OPERATOR).await.unwrap();
    for tag in ["builder", "planner", "scout"] {
        assert_eq!(
            accountable(&all, tag),
            by("alice", SponsorSource::TeamLead, "eng"),
            "{tag}"
        );
    }
    assert_eq!(
        accountable(&all, "plain"),
        by("", SponsorSource::Unspecified, "")
    );
    assert_eq!(
        accountable(&all, "legacy"),
        by("", SponsorSource::Unspecified, "")
    );
    assert_eq!(
        accountable(&all, "zed"),
        by("zed", SponsorSource::Owner, "")
    );
    let homes: Vec<(&str, &str)> = all
        .tags
        .iter()
        .filter(|tag| tag.owner.is_empty())
        .map(|tag| (tag.tag_id.as_str(), tag.home_team.as_str()))
        .collect();
    assert_eq!(
        homes,
        [
            ("builder", "platform"),
            ("legacy", "old"),
            ("plain", "apps"),
            ("planner", "platform"),
            ("scout", "infra"),
        ]
    );
    // The directory's Teams: each with its parent, its lead, and its member Users.
    assert_eq!(
        all.teams
            .iter()
            .map(|team| (
                team.name.as_str(),
                team.parent.as_str(),
                team.lead.as_str(),
                team.member_users.join(","),
                team.member_tag_ids.join(",")
            ))
            .collect::<Vec<_>>(),
        [
            ("Apps", "", "", String::new(), "plain".to_owned()),
            (
                "Engineering",
                "",
                "user:alice",
                "alice,bob".to_owned(),
                String::new()
            ),
            ("Infra", "platform", "", String::new(), "scout".to_owned()),
            ("Old", "", "", String::new(), "legacy".to_owned()),
            (
                "Platform",
                "eng",
                "tag:planner",
                String::new(),
                "builder,planner".to_owned()
            ),
        ]
    );
    // A User sees the Tags they answer for through a Team, and a Team with no member Tags
    // that names them as its lead or a member; another User sees neither.
    let alices = store.organization("user:alice").await.unwrap();
    assert_eq!(
        alices
            .tags
            .iter()
            .map(|tag| tag.tag_id.as_str())
            .collect::<Vec<_>>(),
        ["alice", "builder", "planner", "scout"]
    );
    let visible = |organization: &Organization| -> Vec<String> {
        organization
            .teams
            .iter()
            .map(|team| team.team_id.clone())
            .collect()
    };
    assert_eq!(visible(&alices), ["eng"]);
    assert_eq!(
        visible(&store.organization("user:bob").await.unwrap()),
        ["eng"]
    );
    let danas = store.organization("user:dana").await.unwrap();
    assert!(visible(&danas).is_empty());
    assert_eq!(danas.tags.len(), 1);

    // A User who leads the home Team is the nearest person: one level for Platform's Tags, two
    // for Infra's. The change takes effect at once.
    lead(&store, "platform-3", "platform", "user:bob")
        .await
        .unwrap();
    let all = store.organization(OPERATOR).await.unwrap();
    for tag in ["builder", "planner", "scout"] {
        assert_eq!(
            accountable(&all, tag),
            by("bob", SponsorSource::TeamLead, "platform"),
            "{tag}"
        );
    }
    // A Sponsor named on the Tag comes first, and removing it returns the Tag to its Team's.
    put(&store, "builder", Some("casey")).await.unwrap();
    assert_eq!(
        accountable(&store.organization(OPERATOR).await.unwrap(), "builder"),
        by("casey", SponsorSource::Named, "")
    );
    put(&store, "builder", Some("")).await.unwrap();
    assert_eq!(
        accountable(&store.organization(OPERATOR).await.unwrap(), "builder"),
        by("bob", SponsorSource::TeamLead, "platform")
    );

    // Approvals. The User who leads the Tag's home Team sees and decides its request; the User
    // who leads the Team above does not, and neither does any Tag.
    let first = request(&store, url, &host, "builder", "first").await;
    assert_eq!(
        listed(&store, "user:bob").await,
        std::slice::from_ref(&first.approval_id)
    );
    assert!(listed(&store, "user:alice").await.is_empty());
    assert!(matches!(
        store
            .decide_approval("user:alice", &decide(&first.approval_id, "alice-1"))
            .await,
        Err(StoreError::NotFound(_))
    ));
    let waiting = |items: Vec<InboxItem>| {
        items
            .into_iter()
            .find(|item| item.kind() == InboxItemKind::Approval)
            .map(|item| (item.approval.unwrap().approval_id, item.operator_eligible))
    };
    assert_eq!(
        waiting(inbox(&store, "user:bob").await),
        Some((first.approval_id.clone(), true))
    );
    assert_eq!(waiting(inbox(&store, "user:alice").await), None);
    let approved = store
        .decide_approval("user:bob", &decide(&first.approval_id, "bob-1"))
        .await
        .unwrap();
    assert_eq!(approved.decided_by.as_deref(), Some("user:bob"));

    // Once a Tag leads the Team again, authority passes over it to the User above, at once:
    // for the request already waiting too. The Tag that leads decides nothing.
    let second = request(&store, url, &host, "builder", "second").await;
    lead(&store, "platform-4", "platform", "tag:planner")
        .await
        .unwrap();
    assert!(listed(&store, "user:bob").await.is_empty());
    assert!(matches!(
        store
            .decide_approval("user:bob", &decide(&second.approval_id, "bob-2"))
            .await,
        Err(StoreError::NotFound(_))
    ));
    for tag in ["tag:planner", "planner"] {
        assert!(
            store
                .decide_approval(tag, &decide(&second.approval_id, "planner-1"))
                .await
                .is_err(),
            "{tag}"
        );
    }
    assert_eq!(
        listed(&store, "user:alice").await,
        [&first, &second].map(|approval| approval.approval_id.clone())
    );
    assert_eq!(
        waiting(inbox(&store, "user:alice").await),
        Some((second.approval_id.clone(), true))
    );
    let approved = store
        .decide_approval("user:alice", &decide(&second.approval_id, "alice-2"))
        .await
        .unwrap();
    assert_eq!(approved.decided_by.as_deref(), Some("user:alice"));
    // An operator still decides.
    let third = request(&store, url, &host, "builder", "third").await;
    store
        .decide_approval(OPERATOR, &decide(&third.approval_id, "operator-1"))
        .await
        .unwrap();
    // A Tag whose Teams name no person is the operators' alone.
    assert_eq!(listed(&store, "user:alice").await.len(), 3);
    put(&store, "plain", None).await.unwrap();
    let unsponsored = request(&store, url, &host, "plain", "plain-1").await;
    for user in ["user:alice", "user:bob"] {
        assert!(
            !listed(&store, user)
                .await
                .contains(&unsponsored.approval_id)
        );
    }
    store
        .decide_approval(OPERATOR, &decide(&unsponsored.approval_id, "operator-2"))
        .await
        .unwrap();

    // Questions. The Tag's inbox Session asks the person its Teams give it.
    let asking = run(&store, url, &host, "builder", "ask-1", true).await;
    let access = AttemptAccess::new(&host, &asking);
    assert!(
        store
            .attempt_capabilities(&access)
            .await
            .unwrap()
            .may_ask_objective_question
    );
    store
        .ask_question(
            &access,
            &AskQuestionRequest {
                operation_id: "ask".into(),
                text: "Which release?".into(),
            },
        )
        .await
        .unwrap();
    finish(&store, &host, &asking).await;
    let asked = |items: Vec<InboxItem>| {
        items
            .into_iter()
            .find(|item| item.task_id == asking.task_id)
            .and_then(|item| item.question)
            .map(|question| question.recipient_user)
    };
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    assert_eq!(asked(inbox(&store, "user:bob").await), None);
    // The waiting question follows a new lead of the home Team...
    lead(&store, "platform-5", "platform", "user:bob")
        .await
        .unwrap();
    assert_eq!(
        asked(inbox(&store, "user:bob").await).as_deref(),
        Some("bob")
    );
    assert_eq!(asked(inbox(&store, "user:alice").await), None);
    // ...a lead removed, which leaves the User above...
    lead(&store, "platform-6", "platform", "").await.unwrap();
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    // ...a move in the tree, here under a Team that another User leads, and back...
    lead(&store, "apps-9", "apps", "user:dana").await.unwrap();
    parent(&store, "platform-7", "platform", "apps")
        .await
        .unwrap();
    assert_eq!(
        asked(inbox(&store, "user:dana").await).as_deref(),
        Some("dana")
    );
    parent(&store, "platform-8", "platform", "eng")
        .await
        .unwrap();
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    // ...and a change of the Tag's home Team.
    members(&store, "apps-10", "apps", &["plain", "builder"])
        .await
        .unwrap();
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    put_home(&store, "builder", "apps").await;
    assert_eq!(
        asked(inbox(&store, "user:dana").await).as_deref(),
        Some("dana")
    );
    put_home(&store, "builder", "platform").await;
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    members(&store, "apps-11", "apps", &["plain"])
        .await
        .unwrap();
    lead(&store, "apps-12", "apps", "").await.unwrap();

    // Removing a User with a successor hands over the Teams they led, and the waiting
    // questions with them; they are a member of no Team afterwards.
    lead(&store, "platform-9", "platform", "user:bob")
        .await
        .unwrap();
    let before = store.get_team(OPERATOR, "platform").await.unwrap().revision;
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
    // The Teams whose lead changed are reported, as the Tags and Objectives are.
    assert_eq!(removed.led_team_ids, ["platform"]);
    let platform = store.get_team(OPERATOR, "platform").await.unwrap();
    assert_eq!(platform.lead, "user:casey");
    assert_eq!(platform.revision, before + 1);
    assert_eq!(
        store.get_team(OPERATOR, "eng").await.unwrap().member_users,
        ["alice"]
    );
    assert_eq!(
        asked(inbox(&store, "user:casey").await).as_deref(),
        Some("casey")
    );
    // Without a successor the Team has no lead, and its Tags answer to the next person up.
    for tag in ["bob", "casey"] {
        store.retire_tag(tag, false).await.unwrap();
    }
    let removed = store
        .remove_user(
            OPERATOR,
            &RemoveUserRequest {
                name: "casey".into(),
                transfer_to: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(removed.led_team_ids, ["platform"]);
    assert_eq!(store.get_team(OPERATOR, "platform").await.unwrap().lead, "");
    assert_eq!(
        accountable(&store.organization(OPERATOR).await.unwrap(), "builder"),
        by("alice", SponsorSource::TeamLead, "eng")
    );
    assert_eq!(
        asked(inbox(&store, "user:alice").await).as_deref(),
        Some("alice")
    );
    let answer = store
        .answer_question(
            "user:alice",
            &AnswerQuestionRequest {
                task_id: asking.task_id.clone(),
                operation_id: "answer".into(),
                text: "The next one".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(answer.session_id, "inbox:builder");
    // A removed User leads no Team and joins none.
    assert!(matches!(
        lead(&store, "platform-10", "platform", "user:bob").await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("removed")
    ));
    assert!(matches!(
        update(&store, "eng-5", "eng", |input| {
            input.member_users = Some(TeamUsers {
                names: vec!["alice".into(), "casey".into()],
            });
        })
        .await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("removed")
    ));

    // With its last Team gone a Tag has no home; the Teams above are deleted from the bottom.
    delete(&store, "infra", false).await.unwrap();
    assert_eq!(store.get_tag("scout").await.unwrap().home_team, "");
    assert_eq!(
        accountable(&store.organization(OPERATOR).await.unwrap(), "scout"),
        by("", SponsorSource::Unspecified, "")
    );
    delete(&store, "platform", false).await.unwrap();
    delete(&store, "eng", false).await.unwrap();
    assert_eq!(
        visible(&store.organization(OPERATOR).await.unwrap()),
        ["apps", "old"]
    );
    store.close().await;
}

/// Names the home Team of a Tag written with `put`.
async fn put_home(store: &Store, tag_id: &str, home_team: &str) {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: tag_id.into(),
            instructions: "Coordinate".into(),
            allowed_actions: vec!["workstream:post".into()],
            approval_rules: vec![ApprovalRule {
                action: "workstream:post".into(),
                operator_ids: vec!["local".into()],
            }],
            home_team: Some(home_team.into()),
            ..Default::default()
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn sqlite_team_structure_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("team-structure.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_team_structure_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_team_structure_{}", Uuid::new_v4().simple());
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
