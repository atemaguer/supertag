//! Halting a Team stops the work of its Tags and of the Tags in the Teams under it, and pauses
//! their open Objectives; resuming undoes both.

mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const NOW: i64 = 1_893_456_000_000;

fn submit(id: &str, tag: &str) -> SubmitTaskRequest {
    SubmitTaskRequest {
        operation_id: format!("submit-{id}"),
        tag_id: tag.into(),
        session_id: id.into(),
        prompt: "Check the rollout".into(),
        ..Default::default()
    }
}

fn objective(id: &str, tag: &str) -> CreateObjectiveRequest {
    CreateObjectiveRequest {
        operation_id: format!("objective-{id}"),
        objective_id: id.into(),
        owner_tag_id: tag.into(),
        outcome: "Verify a safe rollout".into(),
        ..Default::default()
    }
}

async fn set_halted(store: &Store, operation: &str, halted: bool) -> Team {
    set_team_halted(store, "release", operation, halted).await
}

async fn set_team_halted(store: &Store, name: &str, operation: &str, halted: bool) -> Team {
    let team = store.get_team(OPERATOR, name).await.unwrap();
    store
        .update_team(
            OPERATOR,
            &UpdateTeamRequest {
                operation_id: operation.into(),
                team: name.into(),
                expected_revision: team.revision,
                halted: Some(halted),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

/// Claims every Task the host may take now, returning their IDs.
async fn claim_all(store: &Store, host: &HostAuthority) -> Vec<String> {
    let mut claimed = vec![];
    while let Some(claim) = store
        .claim_task(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
    {
        claimed.push(claim.task.unwrap().task_id);
    }
    claimed.sort();
    claimed
}

async fn paused(store: &Store, id: &str) -> bool {
    store
        .get_objective(OPERATOR, id)
        .await
        .unwrap()
        .paused_at_ms
        .is_some()
}

async fn halt_and_resume(store: &Store) {
    for id in ["lead", "reviewer", "outsider"] {
        store.put_tag(id, "Review changes", vec![]).await.unwrap();
    }
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: "create-release".into(),
                team_id: "release".into(),
                name: "Release".into(),
                member_tag_ids: vec!["lead".into(), "reviewer".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let host = support::register_host(store, "worker").await;

    // A running Attempt of a member Tag.
    let running = store
        .submit_task(OPERATOR, &submit("running", "lead"))
        .await
        .unwrap();
    let claim = store
        .claim_task(&host, "claim-running")
        .await
        .unwrap()
        .unwrap();
    store
        .start_task(
            &host,
            &StartTaskRequest {
                task_id: running.task_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    // An open Objective, and one an operator paused on its own.
    let open = store
        .create_objective(OPERATOR, &objective("open", "lead"))
        .await
        .unwrap();
    let held = store
        .create_objective(OPERATOR, &objective("held", "reviewer"))
        .await
        .unwrap();
    store
        .pause_objective(
            OPERATOR,
            &ObjectiveActionRequest {
                objective_id: held.objective_id.clone(),
                operation_id: "pause-held".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    let queued = store
        .submit_task(OPERATOR, &submit("queued", "reviewer"))
        .await
        .unwrap();

    let halted = set_halted(store, "halt", true).await;
    assert_eq!(halted.halted_at_ms, Some(NOW));
    assert_eq!(
        store
            .get_team(OPERATOR, "release")
            .await
            .unwrap()
            .halted_at_ms,
        Some(NOW)
    );
    // Halting again changes nothing.
    assert_eq!(set_halted(store, "halt-again", true).await, halted);

    // The running Attempt is cancelled so its Worker Host stops it.
    assert_eq!(
        store.get_task(&running.task_id).await.unwrap().state(),
        TaskState::Cancelled
    );
    assert!(paused(store, &open.objective_id).await);
    assert!(paused(store, &held.objective_id).await);

    // Its Tags start nothing, and say why; a Tag outside the Team still runs.
    let outside = store
        .submit_task(OPERATOR, &submit("outside", "outsider"))
        .await
        .unwrap();
    assert_eq!(claim_all(store, &host).await, [outside.task_id]);
    let diagnosis = store
        .diagnose_task_placement(&queued.task_id)
        .await
        .unwrap();
    assert_eq!(diagnosis.requirement, "team-halted");
    assert!(diagnosis.summary.contains("Team Release is halted"));

    // Once the host confirms the cancelled Attempt stopped, its Task is queued, not cancelled.
    store
        .finish_task(
            &host,
            &FinishTaskRequest {
                task_id: running.task_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
                succeeded: false,
                result: "Stopped".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let requeued = store.get_task(&running.task_id).await.unwrap();
    assert_eq!(requeued.state(), TaskState::Queued);
    assert_eq!(requeued.attempt_id, None);
    assert!(claim_all(store, &host).await.is_empty());

    let resumed = set_halted(store, "resume", false).await;
    assert_eq!(resumed.halted_at_ms, None);
    assert_eq!(set_halted(store, "resume-again", false).await, resumed);
    assert!(!paused(store, &open.objective_id).await);
    // The Objective the operator paused separately stays paused.
    assert!(paused(store, &held.objective_id).await);
    assert_ne!(
        store
            .diagnose_task_placement(&queued.task_id)
            .await
            .unwrap()
            .requirement,
        "team-halted"
    );
    // The requeued Task and the queued one run again.
    let claimed = claim_all(store, &host).await;
    assert!(claimed.contains(&running.task_id), "{claimed:?}");
    assert!(claimed.contains(&queued.task_id), "{claimed:?}");
    assert!(!claimed.contains(&held.starting_task_id), "{claimed:?}");
}

/// The halted Teams the operator Inbox shows, as (Team ID, halted at).
async fn inbox_halts(store: &Store, principal: &str) -> Vec<(String, i64)> {
    let page = store
        .list_inbox_items(
            principal,
            &ListInboxItemsRequest {
                kind: InboxItemKind::TeamHalt as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    page.items
        .into_iter()
        .map(|item| {
            let team = item.team_halt.unwrap();
            assert_eq!(item.key, format!("team_halt:{}", team.team_id));
            assert_eq!(item.actionable_since_ms, team.halted_at_ms);
            assert!(
                item.reason
                    .contains(&format!("supertag team resume {}", team.team_id))
            );
            (team.team_id, team.halted_at_ms)
        })
        .collect()
}

async fn team(store: &Store, id: &str, parent: &str, members: &[&str]) {
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: format!("create-{id}"),
                team_id: id.into(),
                name: id.into(),
                parent: parent.into(),
                member_tag_ids: members.iter().map(|tag| (*tag).into()).collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn change(store: &Store, operation: &str, team: &str, mut input: UpdateTeamRequest) -> Team {
    input.operation_id = operation.into();
    input.team = team.into();
    input.expected_revision = store.get_team(OPERATOR, team).await.unwrap().revision;
    store.update_team(OPERATOR, &input).await.unwrap()
}

async fn halt(store: &Store, operation: &str, team: &str, halted: bool) -> Team {
    change(
        store,
        operation,
        team,
        UpdateTeamRequest {
            halted: Some(halted),
            ..Default::default()
        },
    )
    .await
}

async fn reparent(store: &Store, operation: &str, team: &str, parent: &str) {
    change(
        store,
        operation,
        team,
        UpdateTeamRequest {
            parent: Some(parent.into()),
            ..Default::default()
        },
    )
    .await;
}

async fn set_members(store: &Store, operation: &str, team: &str, members: &[&str]) {
    change(
        store,
        operation,
        team,
        UpdateTeamRequest {
            members: Some(TeamMembers {
                tag_ids: members.iter().map(|tag| (*tag).into()).collect(),
            }),
            ..Default::default()
        },
    )
    .await;
}

/// The halted Team that stops the Tag's queued Task, as placement explains it; `None` when no
/// halt stops it.
async fn stopped_by(store: &Store, task_id: &str) -> Option<String> {
    let diagnosis = store.diagnose_task_placement(task_id).await.unwrap();
    (diagnosis.requirement == "team-halted").then(|| {
        diagnosis
            .summary
            .strip_prefix("Waiting: Team ")
            .and_then(|rest| rest.split_once(" is halted"))
            .expect("the explanation names the halted Team")
            .0
            .to_owned()
    })
}

/// Claims every Task the host may take now, returning the Tags that started work.
async fn starting(store: &Store, host: &HostAuthority) -> Vec<String> {
    let mut tags = vec![];
    for task in claim_all(store, host).await {
        tags.push(store.get_task(&task).await.unwrap().tag_id);
    }
    tags.sort();
    tags.dedup();
    tags
}

/// A Team's halt as the organization shows it: when it was halted, and the Team above that
/// stops it.
async fn shown(store: &Store, id: &str) -> (Option<i64>, String) {
    let organization = store.organization(OPERATOR).await.unwrap();
    let team = organization
        .teams
        .iter()
        .find(|team| team.team_id == id)
        .unwrap();
    (team.halted_at_ms, team.stopped_by.clone())
}

async fn delete(store: &Store, team: &str) {
    store
        .delete_team(
            OPERATOR,
            &DeleteTeamRequest {
                operation_id: format!("delete-{team}"),
                team: team.into(),
                dry_run: false,
            },
        )
        .await
        .unwrap();
}

/// A halt flows down the Team tree: company > engineering > platform, with a Tag at each of the
/// two lower levels, one Team beside the tree, and one Tag in no Team.
async fn halt_reaches_the_teams_below(store: &Store) {
    for id in ["builder", "planner", "roamer", "free"] {
        store.put_tag(id, "Review changes", vec![]).await.unwrap();
    }
    team(store, "company", "", &[]).await;
    team(store, "engineering", "company", &["planner"]).await;
    team(store, "platform", "engineering", &["builder"]).await;
    team(store, "sales", "", &["roamer"]).await;
    let host = support::register_host(store, "tree-worker").await;

    // A running Attempt two levels under the Team that is halted.
    let running = store
        .submit_task(OPERATOR, &submit("tree-running", "builder"))
        .await
        .unwrap();
    let claim = store
        .claim_task(&host, "claim-tree-running")
        .await
        .unwrap()
        .unwrap();
    store
        .start_task(
            &host,
            &StartTaskRequest {
                task_id: running.task_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let mut tasks = std::collections::BTreeMap::new();
    for tag in ["builder", "planner", "roamer"] {
        let open = store
            .create_objective(OPERATOR, &objective(&format!("{tag}-open"), tag))
            .await
            .unwrap();
        tasks.insert(tag, open.starting_task_id);
    }
    let own = store
        .create_objective(OPERATOR, &objective("builder-held", "builder"))
        .await
        .unwrap();
    store
        .pause_objective(
            OPERATOR,
            &ObjectiveActionRequest {
                objective_id: own.objective_id.clone(),
                operation_id: "pause-builder-held".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();

    // Halting the top Team, which has no Tags of its own, stops every Tag under it.
    let company = halt(store, "halt-company", "company", true).await;
    assert_eq!(company.halted_at_ms, Some(NOW));
    // One fact, stored once: the Teams under it are not themselves halted.
    for under in ["engineering", "platform"] {
        assert_eq!(
            store.get_team(OPERATOR, under).await.unwrap().halted_at_ms,
            None
        );
    }
    assert_eq!(
        store.get_task(&running.task_id).await.unwrap().state(),
        TaskState::Cancelled
    );
    assert!(paused(store, "builder-open").await);
    assert!(paused(store, "planner-open").await);
    assert!(!paused(store, "roamer-open").await);
    for tag in ["builder", "planner"] {
        assert_eq!(
            stopped_by(store, &tasks[tag]).await.as_deref(),
            Some("company")
        );
    }
    assert_eq!(stopped_by(store, &tasks["roamer"]).await, None);
    // The organization shows the halt, and which Team stops each Team under it.
    assert_eq!(shown(store, "company").await, (Some(NOW), String::new()));
    assert_eq!(shown(store, "engineering").await, (None, "company".into()));
    assert_eq!(shown(store, "platform").await, (None, "company".into()));
    assert_eq!(shown(store, "sales").await, (None, String::new()));
    // Only the Tag outside the halted tree starts work.
    assert_eq!(starting(store, &host).await, ["roamer"]);
    store
        .finish_task(
            &host,
            &FinishTaskRequest {
                task_id: running.task_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
                succeeded: false,
                result: "Stopped".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_task(&running.task_id).await.unwrap().state(),
        TaskState::Queued
    );
    assert!(claim_all(store, &host).await.is_empty());

    // A Team halted under a halted Team, resumed first: the halt above still stops its Tags.
    halt(store, "halt-platform", "platform", true).await;
    assert_eq!(
        shown(store, "platform").await,
        (Some(NOW), "company".into())
    );
    halt(store, "resume-platform", "platform", false).await;
    assert!(paused(store, "builder-open").await);
    assert_eq!(
        stopped_by(store, &tasks["builder"]).await.as_deref(),
        Some("company")
    );
    assert!(claim_all(store, &host).await.is_empty());
    // Resumed in the other order: the Team above resumes while the Team under it is still
    // halted. Its own Tags run again, and the Tags of the halted Team wait for that Team.
    halt(store, "halt-platform-2", "platform", true).await;
    halt(store, "resume-company", "company", false).await;
    assert!(!paused(store, "planner-open").await);
    assert!(paused(store, "builder-open").await);
    assert_eq!(stopped_by(store, &tasks["planner"]).await, None);
    assert_eq!(
        stopped_by(store, &tasks["builder"]).await.as_deref(),
        Some("platform")
    );
    assert_eq!(starting(store, &host).await, ["planner"]);
    halt(store, "resume-platform-2", "platform", false).await;
    assert!(!paused(store, "builder-open").await);
    // The Objective the operator paused separately stays paused through every resume.
    assert!(paused(store, "builder-held").await);
    let claimed = claim_all(store, &host).await;
    assert!(claimed.contains(&running.task_id), "{claimed:?}");
    assert!(claimed.contains(&tasks["builder"]), "{claimed:?}");

    // Moving a Team under a halted Team stops its Tags at once; moving it out frees them.
    let mut queued = std::collections::BTreeMap::new();
    for tag in ["builder", "planner", "roamer", "free"] {
        let task = store
            .submit_task(OPERATOR, &submit(&format!("later-{tag}"), tag))
            .await
            .unwrap();
        queued.insert(tag, task.task_id);
    }
    halt(store, "halt-company-2", "company", true).await;
    assert_eq!(stopped_by(store, &queued["roamer"]).await, None);
    reparent(store, "sales-under", "sales", "company").await;
    assert_eq!(
        stopped_by(store, &queued["roamer"]).await.as_deref(),
        Some("company")
    );
    // The halt paused the Objectives of the Tags under it then; a Tag that arrives later keeps
    // its Objectives open and starts no Task Attempt.
    assert!(!paused(store, "roamer-open").await);
    assert!(paused(store, "planner-open").await);
    reparent(store, "sales-out", "sales", "").await;
    assert_eq!(stopped_by(store, &queued["roamer"]).await, None);
    reparent(store, "platform-out", "platform", "").await;
    assert_eq!(stopped_by(store, &queued["builder"]).await, None);
    // The Objective the halt paused stays paused until that halt is resumed.
    assert!(paused(store, "builder-open").await);

    // Adding a Tag to a Team under a halted Team stops it; removing it frees it.
    assert_eq!(stopped_by(store, &queued["free"]).await, None);
    set_members(store, "add-free", "engineering", &["free", "planner"]).await;
    assert_eq!(
        stopped_by(store, &queued["free"]).await.as_deref(),
        Some("company")
    );
    assert_eq!(starting(store, &host).await, ["builder", "roamer"]);
    set_members(store, "remove-free", "engineering", &["planner"]).await;
    assert_eq!(stopped_by(store, &queued["free"]).await, None);
    assert_eq!(starting(store, &host).await, ["free"]);

    // Deleting a Team under a halted Team frees its Tags; the halted Team's resume still
    // unpauses the Objectives its halt paused, and deleting a halted Team resumes it first.
    assert_eq!(
        stopped_by(store, &queued["planner"]).await.as_deref(),
        Some("company")
    );
    delete(store, "engineering").await;
    assert_eq!(stopped_by(store, &queued["planner"]).await, None);
    assert!(paused(store, "planner-open").await);
    delete(store, "company").await;
    assert!(!paused(store, "planner-open").await);
    assert!(!paused(store, "builder-open").await);
    assert!(paused(store, "builder-held").await);
    assert!(claim_all(store, &host).await.contains(&queued["planner"]));
}

/// The halted Teams the operator Inbox lists, as `(key, reason)`.
async fn halt_items(store: &Store, principal: &str) -> Vec<(String, String)> {
    store
        .list_inbox_items(
            principal,
            &ListInboxItemsRequest {
                kind: InboxItemKind::TeamHalt as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|item| (item.key, item.reason))
        .collect()
}

/// A Tag in two Teams starts no Task Attempt while either is halted, and runs again only once
/// neither is. The Inbox lists each halted Team, not the Teams under it, until it is resumed.
async fn a_tag_in_two_teams_waits_for_both(store: &Store) {
    store
        .put_tag("shared", "Review changes", vec![])
        .await
        .unwrap();
    team(store, "docs", "", &["shared"]).await;
    team(store, "support", "", &["shared"]).await;
    team(store, "support-tier", "support", &[]).await;
    let host = support::register_host(store, "shared-worker").await;
    let task = store
        .submit_task(OPERATOR, &submit("shared-task", "shared"))
        .await
        .unwrap()
        .task_id;
    assert!(halt_items(store, OPERATOR).await.is_empty());

    halt(store, "halt-docs", "docs", true).await;
    halt(store, "halt-support", "support", true).await;
    assert!(claim_all(store, &host).await.is_empty());
    let resume = |name: &str| {
        (
            format!("team_halt:{name}"),
            format!(
                "Team {name} is halted: its Tags and the Tags of every Team under it start no Task Attempt. Resume it with `supertag team resume {name}`."
            ),
        )
    };
    // The Team under a halted Team is stopped, but only the halted Team is listed.
    assert_eq!(
        halt_items(store, OPERATOR).await,
        [resume("docs"), resume("support")]
    );
    // Team halts are operator work: a User and an Objective's view do not list them.
    assert!(halt_items(store, "user:bob").await.is_empty());
    let objective_view = store
        .list_inbox_items(
            OPERATOR,
            &ListInboxItemsRequest {
                objective_id: "planner-open".into(),
                kind: InboxItemKind::TeamHalt as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(objective_view.items.is_empty());

    // Either halt alone keeps the Tag from starting work.
    halt(store, "resume-docs", "docs", false).await;
    assert_eq!(halt_items(store, OPERATOR).await, [resume("support")]);
    assert_eq!(stopped_by(store, &task).await.as_deref(), Some("support"));
    assert!(claim_all(store, &host).await.is_empty());
    halt(store, "halt-docs-2", "docs", true).await;
    halt(store, "resume-support", "support", false).await;
    assert_eq!(halt_items(store, OPERATOR).await, [resume("docs")]);
    assert_eq!(stopped_by(store, &task).await.as_deref(), Some("docs"));
    assert!(claim_all(store, &host).await.is_empty());

    // With neither halted, it runs, and the Inbox lists no halt.
    halt(store, "resume-docs-2", "docs", false).await;
    assert!(halt_items(store, OPERATOR).await.is_empty());
    assert_eq!(stopped_by(store, &task).await, None);
    assert_eq!(claim_all(store, &host).await, [task]);
}

/// A Team that does not exist is named in the answer, wherever a caller names one.
async fn a_missing_team_is_named(store: &Store) {
    let missing = store.get_team(OPERATOR, "nowhere").await.unwrap_err();
    assert_eq!(missing.to_string(), "Team nowhere was not found");
    let halting = store
        .update_team(
            OPERATOR,
            &UpdateTeamRequest {
                operation_id: "halt-nowhere".into(),
                team: "nowhere".into(),
                expected_revision: 1,
                halted: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(halting.to_string(), "Team nowhere was not found");
    let home = store
        .put_tag_spec(PutTagRequest {
            tag_id: "free".into(),
            instructions: "Review changes".into(),
            home_team: Some("nowhere".into()),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(home.to_string(), "Team nowhere was not found");
}

/// A Tag in two Teams stays blocked while either is halted, including an Objective created after
/// the halt, and the operator Inbox shows each halted Team until it is resumed.
async fn two_teams(store: &Store) {
    for id in ["dual", "single"] {
        store.put_tag(id, "Review changes", vec![]).await.unwrap();
    }
    team(store, "alpha", "", &["dual"]).await;
    team(store, "beta", "", &["dual", "single"]).await;
    let host = support::register_host(store, "worker-two").await;
    let early = store
        .create_objective(OPERATOR, &objective("early", "dual"))
        .await
        .unwrap();
    assert!(inbox_halts(store, OPERATOR).await.is_empty());

    set_team_halted(store, "alpha", "halt-alpha", true).await;
    set_team_halted(store, "beta", "halt-beta", true).await;
    assert_eq!(
        inbox_halts(store, OPERATOR).await,
        [("alpha".to_owned(), NOW), ("beta".to_owned(), NOW)]
    );
    // A User does not see an operator's Team halt.
    assert!(inbox_halts(store, "user:bob").await.is_empty());
    assert!(paused(store, &early.objective_id).await);

    // An Objective created during the halt starts nothing.
    let late = store
        .create_objective(OPERATOR, &objective("late", "dual"))
        .await
        .unwrap();
    assert!(claim_all(store, &host).await.is_empty());

    // Resuming one Team leaves the Tag blocked by the other.
    set_team_halted(store, "alpha", "resume-alpha", false).await;
    assert_eq!(
        inbox_halts(store, OPERATOR).await,
        [("beta".to_owned(), NOW)]
    );
    assert!(paused(store, &early.objective_id).await);
    assert!(claim_all(store, &host).await.is_empty());
    assert_eq!(
        store
            .diagnose_task_placement(&late.starting_task_id)
            .await
            .unwrap()
            .requirement,
        "team-halted"
    );

    set_team_halted(store, "beta", "resume-beta", false).await;
    assert!(inbox_halts(store, OPERATOR).await.is_empty());
    assert!(!paused(store, &early.objective_id).await);
    let claimed = claim_all(store, &host).await;
    assert!(claimed.contains(&late.starting_task_id), "{claimed:?}");
    assert!(claimed.contains(&early.starting_task_id), "{claimed:?}");
}

async fn contract(url: String) {
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    halt_and_resume(&store).await;
    two_teams(&store).await;
    halt_reaches_the_teams_below(&store).await;
    a_tag_in_two_teams_waits_for_both(&store).await;
    a_missing_team_is_named(&store).await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_team_halt_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("halt.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_team_halt_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_halt_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL Team halt contract failed");
}
