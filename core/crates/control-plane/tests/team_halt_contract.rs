//! Halting a Team stops its Tags' work and pauses its open Objectives; resuming undoes both.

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
                    .contains(&format!("supertag team resume {}", team.name))
            );
            (team.team_id, team.halted_at_ms)
        })
        .collect()
}

async fn create_team(store: &Store, id: &str, members: &[&str]) {
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: format!("create-{id}"),
                team_id: id.into(),
                name: id.into(),
                member_tag_ids: members.iter().map(|tag| (*tag).into()).collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// A Tag in two Teams stays blocked while either is halted, including an Objective created after
/// the halt, and the operator Inbox shows each halted Team until it is resumed.
async fn two_teams(store: &Store) {
    for id in ["shared", "solo"] {
        store.put_tag(id, "Review changes", vec![]).await.unwrap();
    }
    create_team(store, "alpha", &["shared"]).await;
    create_team(store, "beta", &["shared", "solo"]).await;
    let host = support::register_host(store, "worker-two").await;
    let early = store
        .create_objective(OPERATOR, &objective("early", "shared"))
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
        .create_objective(OPERATOR, &objective("late", "shared"))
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
