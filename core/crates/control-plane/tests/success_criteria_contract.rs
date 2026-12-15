use sqlx::{Connection, Executor};
use supertag_control_plane::{Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:alice";
const PROJECT: &str = "project:launch";
const DUTY: &str = "duty:operations:response";

fn reading(subject: &str, time: i64, value: Option<f64>) -> CriterionObservation {
    CriterionObservation {
        subject: subject.into(),
        source: "host".into(),
        revision: 1,
        observed_at_ms: time,
        event_id: format!("event-{time}"),
        value,
    }
}

async fn contract(url: String) {
    let store = Store::open(&url).await.unwrap();
    store.put_tag("lead", "Base", vec![]).await.unwrap();
    store
        .create_project(
            OP,
            &CreateProjectRequest {
                operation_id: "launch".into(),
                project_id: "launch".into(),
                owner_tag_id: "lead".into(),
                outcome: "Grow conversions".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let goal = SuccessCriterion {
        subject: PROJECT.into(),
        source: "host".into(),
        measure: "conversions".into(),
        revision: 0,
        baseline: 2.,
        target: 10.,
        at_most: false,
        max_age_ms: 100,
        consecutive: 1,
        wake_limit: 1,
    };
    assert!(matches!(
        store
            .set_success_criterion(goal.clone(), 1, "client:bob")
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let result = store
        .set_success_criterion(goal.clone(), 1, OP)
        .await
        .unwrap();
    assert_eq!(result.status, "unknown");
    assert!(
        store
            .set_success_criterion(goal.clone(), 2, OP)
            .await
            .is_err()
    );
    let below = reading(PROJECT, 3, Some(9.));
    let outcome = store
        .record_observation(below.clone(), 3, OP)
        .await
        .unwrap();
    assert_eq!(outcome.status, "missed");
    assert_eq!(outcome.wakes, 0);
    let hit = reading(PROJECT, 4, Some(10.));
    assert!(store.record_observation(hit.clone(), 3, OP).await.is_err());
    let assessment = store.record_observation(hit.clone(), 4, OP).await.unwrap();
    assert_eq!(assessment.status, "met");
    assert_eq!(assessment.wakes, 1);
    assert_eq!(assessment.observations, [hit.clone(), below]);
    assert_eq!(
        store.get_project(OP, "launch").await.unwrap().status(),
        ProjectStatus::Working
    );
    drop(store);
    let store = Store::open(&url).await.unwrap();
    assert_eq!(
        store.record_observation(hit.clone(), 5, OP).await.unwrap(),
        assessment
    );
    assert!(
        store
            .record_observation(reading(PROJECT, 4, None), 5, OP)
            .await
            .is_err()
    );
    assert!(
        store
            .record_observation(reading(PROJECT, 2, None), 5, OP)
            .await
            .is_err()
    );
    assert_eq!(store.outcome(PROJECT, 105).await.unwrap().status, "unknown");
    let changed = store
        .set_success_criterion(
            SuccessCriterion {
                revision: 1,
                target: 20.,
                ..goal.clone()
            },
            106,
            OP,
        )
        .await
        .unwrap();
    assert!(changed.observations.is_empty());
    assert_eq!(changed.status, "unknown");
    assert!(store.record_observation(hit, 107, OP).await.is_err());

    store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "role".into(),
                expected_revision: None,
                role: Some(Role {
                    role_id: "operations".into(),
                    name: "Operations".into(),
                    purpose: "Respond to incidents".into(),
                    instructions: "Investigate delays.".into(),
                    success: "Keep response times low.".into(),
                    responsibilities: vec![RoleResponsibility {
                        id: "response".into(),
                        text: "Answer alerts".into(),
                        standing: true,
                        task_limit: Some(10),
                        ..Default::default()
                    }],
                    status: RoleStatus::Active as i32,
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                role: "operations".into(),
                tag_id: "lead".into(),
            },
        )
        .await
        .unwrap();
    store
        .set_success_criterion(
            SuccessCriterion {
                subject: DUTY.into(),
                measure: "response seconds".into(),
                at_most: true,
                consecutive: 2,
                ..goal
            },
            1,
            OP,
        )
        .await
        .unwrap();
    // Stale and explicitly missing values each interrupt a breach streak.
    for (time, value, status, wakes) in [
        (2, Some(10.), "met", 0),
        (3, Some(11.), "missed", 0),
        (105, Some(11.), "missed", 0),
        (106, None, "unknown", 0),
        (107, Some(11.), "missed", 0),
        (108, Some(11.), "missed", 1),
        (109, Some(11.), "missed", 1),
        (110, Some(9.), "met", 1),
        (111, Some(12.), "missed", 1),
        (112, Some(13.), "missed", 1),
    ] {
        let result = store
            .record_observation(reading(DUTY, time, value), time, OP)
            .await
            .unwrap();
        assert_eq!(
            (result.status.as_str(), result.wakes),
            (status, wakes),
            "time {time}"
        );
    }
    for time in 113..166 {
        store
            .record_observation(reading(DUTY, time, Some(8.)), time, OP)
            .await
            .unwrap();
    }
    let result = store
        .record_observation(reading(DUTY, 108, Some(11.)), 166, OP)
        .await
        .unwrap();
    assert_eq!(result.observations.len(), 50);
    assert_eq!(result.observations[0].observed_at_ms, 165);
    assert_eq!(result.wakes, 1);
}
#[tokio::test]
async fn sqlite_criteria_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("state.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_criteria_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_criteria_{}", Uuid::new_v4().simple());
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
    outcome.expect("PostgreSQL criteria contract failed");
}
