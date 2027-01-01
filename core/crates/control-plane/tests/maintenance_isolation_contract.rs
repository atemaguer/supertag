//! One resource that cannot be settled never stops the others: each maintenance controller runs
//! whatever the others did, and each resource it settles is settled on its own.
mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use sqlx::Row;
use supertag_control_plane::{ControlPlane, Store};
use supertag_protocol::v2::*;

const OPERATOR: &str = "operator:alice";
const NOW: i64 = 1_900_000_000_000;
const HOUR: i64 = 60 * 60 * 1000;

fn role(harness: &str, revision: Option<u64>, operation: &str) -> PutRoleRequest {
    PutRoleRequest {
        operation_id: operation.into(),
        expected_revision: revision,
        role: Some(Role {
            role_id: "quad-runtime".into(),
            name: "Quad runtime".into(),
            purpose: "Private coordination".into(),
            instructions: "Coordinate quietly.".into(),
            execution: Some(PolicyExecutionSettings {
                harness: Some(harness.into()),
                ..Default::default()
            }),
            ..Default::default()
        }),
    }
}

/// The stale resource: Tag `quad`'s Project began on Codex, and its Role now names Claude Code. A
/// Session keeps its harness, so the Project's next turn, the notice of its approaching deadline,
/// is refused each time.
async fn stale_quad_project(store: &Store) {
    store.put_tag("quad", "Quad", vec![]).await.unwrap();
    store
        .put_role(OPERATOR, &role("codex", None, "role"))
        .await
        .unwrap();
    store
        .assign_role(
            OPERATOR,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                role: "quad-runtime".into(),
                tag_id: "quad".into(),
            },
        )
        .await
        .unwrap();
    store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "project".into(),
                project_id: "a-stale".into(),
                owner_tag_id: "quad".into(),
                outcome: "Coordinate privately".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .set_project_limits(
            OPERATOR,
            &SetProjectLimitsRequest {
                project_id: "a-stale".into(),
                operation_id: "deadline".into(),
                deadline_ms: Some(NOW + 2 * HOUR),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let current = store.get_role(OPERATOR, "quad-runtime").await.unwrap();
    store
        .put_role(
            OPERATOR,
            &role("claude-code", Some(current.revision), "role-moved"),
        )
        .await
        .unwrap();
}

/// `chief` sends `reviewer` a message from a running turn.
async fn chief_sends(store: &Store) -> String {
    store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: "chief".into(),
                session_id: "delegation".into(),
                operation_id: "chief-run".into(),
                prompt: "Delegate".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let host = support::register_host(store, "rsi").await;
    // The stale Project's own turn may be first in the queue; it is no part of this.
    let attempt = loop {
        let assignment = store
            .claim_run(&host, &uuid::Uuid::new_v4().to_string())
            .await
            .unwrap()
            .expect("the chief's Run");
        let run = assignment.run.unwrap();
        if run.tag_id == "chief" {
            break InspectAttemptRequest {
                run_id: run.run_id,
                attempt_id: assignment.attempt_id,
                lease_token: assignment.lease_token,
            };
        }
    };
    store
        .start_run(
            &host,
            &StartRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(&host, &attempt),
            &SendAttemptTagMessageRequest {
                operation_id: "review".into(),
                recipient_tag_id: "reviewer".into(),
                text: "Please review the change.".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .message
        .unwrap()
        .message_id
}

struct Deployment {
    plane: ControlPlane,
    store: Store,
    clock: Arc<AtomicI64>,
    pool: sqlx::AnyPool,
}

/// A Control Plane with RSI's `chief` and `reviewer`, and the stale Project owed a notice it
/// cannot take.
async fn deployment(url: &str) -> Deployment {
    let clock = Arc::new(AtomicI64::new(NOW));
    let read = clock.clone();
    let plane = ControlPlane::open(url, "internal".into(), OPERATOR.into())
        .await
        .unwrap()
        .with_execution_clock(move || read.load(Ordering::SeqCst));
    let read = clock.clone();
    let store = Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || read.load(Ordering::SeqCst));
    for tag in ["chief", "reviewer"] {
        store
            .put_tag(tag, tag, vec!["files:read".into()])
            .await
            .unwrap();
    }
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: "team".into(),
                team_id: "rsi".into(),
                name: "RSI".into(),
                member_tag_ids: vec!["chief".into(), "reviewer".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    stale_quad_project(&store).await;
    // The chief's claim starts a background sweep. Make the one-hour notice due only
    // when the tests advance the clock for mail delivery. Otherwise setup can record
    // the first failure and turn the explicit sweep into a retry.
    clock.store(NOW + HOUR - 1_000, Ordering::SeqCst);
    sqlx::any::install_default_drivers();
    Deployment {
        plane,
        store,
        clock,
        pool: sqlx::AnyPool::connect(url).await.unwrap(),
    }
}

/// The standing failures: controller, resource, error, count, and whether it was reported.
async fn failures(pool: &sqlx::AnyPool) -> Vec<(String, String, String, i64, bool)> {
    sqlx::query(
        "SELECT controller,resource_id,error,failures,
                CASE WHEN reported_at_ms IS NULL THEN 0 ELSE 1 END AS reported
         FROM supertag_v2_maintenance_failures ORDER BY controller,resource_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .iter()
    .map(|row| {
        (
            row.get("controller"),
            row.get("resource_id"),
            row.get("error"),
            row.get("failures"),
            row.get::<i32, _>("reported") == 1,
        )
    })
    .collect()
}

async fn queued_for(store: &Store, tag: &str) -> usize {
    store
        .list_runs(OPERATOR, &ListRunsRequest::default())
        .await
        .unwrap()
        .runs
        .iter()
        .filter(|run| run.tag_id == tag && run.state() == RunState::Queued)
        .count()
}

/// The incident: Quad's Project could not take its deadline notice because its Session began on
/// another harness, and every maintenance pass ended there, so RSI's mail was never delivered.
async fn mail_passes_a_stale_session(url: String) {
    let Deployment {
        plane,
        store,
        clock,
        pool,
    } = deployment(&url).await;
    chief_sends(&store).await;
    clock.fetch_add(3_000, Ordering::SeqCst);
    // The refusal is a resource's, not the pass's.
    plane.sweep().await.unwrap();
    assert_eq!(queued_for(&store, "reviewer").await, 1);

    // It stays visible, with its reason, until it settles.
    let standing = failures(&pool).await;
    assert_eq!(standing.len(), 1, "{standing:?}");
    let (controller, resource, error, count, reported) = &standing[0];
    assert_eq!(controller, "project-notices");
    assert!(resource.starts_with("a-stale/"), "{resource}");
    assert!(
        error.contains("this Session runs on codex, and a Session keeps its harness"),
        "{error}"
    );
    assert_eq!((*count, *reported), (1, true));
    let metrics = store.metrics().await.unwrap().maintenance.unwrap();
    assert_eq!(metrics.failing, 1);
    assert!(metrics.oldest_failing_since_ms.is_some());

    // It waits before it is tried again, and is written once however often it fails.
    plane.sweep().await.unwrap();
    assert_eq!(failures(&pool).await[0].3, 1);
    clock.fetch_add(1_000, Ordering::SeqCst);
    plane.sweep().await.unwrap();
    assert_eq!(failures(&pool).await[0].3, 2);

    // Restoring the Tag's Role settles it: the notice is queued and the failure is gone.
    let current = store.get_role(OPERATOR, "quad-runtime").await.unwrap();
    store
        .put_role(
            OPERATOR,
            &role("codex", Some(current.revision), "role-restored"),
        )
        .await
        .unwrap();
    let before = queued_for(&store, "quad").await;
    clock.fetch_add(30_000, Ordering::SeqCst);
    plane.sweep().await.unwrap();
    assert_eq!(queued_for(&store, "quad").await, before + 1);
    assert!(failures(&pool).await.is_empty());
    assert_eq!(
        store.metrics().await.unwrap().maintenance.unwrap().failing,
        0
    );
    pool.close().await;
}

/// The sweeps that follow a claim are held to the same: an idle host's poll neither fails nor
/// stops at the stale Project.
async fn claims_pass_a_stale_session(url: String) {
    let Deployment { store, clock, .. } = deployment(&url).await;
    chief_sends(&store).await;
    clock.fetch_add(3_000, Ordering::SeqCst);
    let host = support::register_host(&store, "reviewers").await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let claimed = store
            .claim_run(&host, &uuid::Uuid::new_v4().to_string())
            .await
            .unwrap();
        if claimed.is_some_and(|claimed| claimed.run.unwrap().tag_id == "reviewer") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "mail never arrived");
        // The sweeps after a claim run at most every 250 ms.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// A controller that fails as a whole is named, and the controllers after it still run.
async fn controllers_fail_apart(url: String) {
    let Deployment {
        plane,
        store,
        clock,
        pool,
    } = deployment(&url).await;
    chief_sends(&store).await;
    clock.fetch_add(3_000, Ordering::SeqCst);
    // The first controllers of the pass find their table gone.
    sqlx::raw_sql("ALTER TABLE supertag_v2_standing_projects RENAME TO misplaced")
        .execute(&pool)
        .await
        .unwrap();
    let error = plane.sweep().await.unwrap_err().to_string();
    assert!(error.contains("standing-projects"), "{error}");
    assert!(!error.contains("mailbox"), "{error}");
    assert_eq!(queued_for(&store, "reviewer").await, 1);
    assert_eq!(failures(&pool).await.len(), 1);
    pool.close().await;
}

support::contracts! {
    unrelated_stale_session_does_not_hold_back_mail => super::mail_passes_a_stale_session,
    claim_sweeps_pass_a_stale_session => super::claims_pass_a_stale_session,
    a_failed_controller_leaves_the_others_to_run => super::controllers_fail_apart,
}
