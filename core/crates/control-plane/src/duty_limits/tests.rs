use super::*;
use crate::Store;
use sqlx::{Connection, Executor};
use uuid::Uuid;
const OP: &str = "operator:alice";

async fn save(store: &Store, revision: Option<u64>, duty: RoleResponsibility) -> u64 {
    store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: Uuid::new_v4().to_string(),
                expected_revision: revision,
                role: Some(Role {
                    role_id: "support".into(),
                    name: "Support".into(),
                    purpose: "Respond".into(),
                    status: RoleStatus::Active as i32,
                    responsibilities: vec![duty],
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap()
        .revision
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_tag("agent", "Base", vec!["mailbox:send".into()])
        .await
        .unwrap();
    let mut d = RoleResponsibility {
        id: "triage".into(),
        text: "Triage cases".into(),
        standing: true,
        task_limit: Some(3),
        runtime_actions: Some(DutyRuntimeActions {
            actions: vec!["files:read".into()],
        }),
        budget_currency: Some("USD".into()),
        budget_limit_minor: Some(20),
        ..Default::default()
    };
    let rev = save(&store, None, d.clone()).await;
    // A harness without USD enforcement must never leave an unrestricted
    // queued Task behind, even when the caller commits the failed dispatch.
    store
        .put_tag_configured("other", "Base", vec![], None, HarnessKind::Codex)
        .await
        .unwrap();
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign-other".into(),
                role: "support".into(),
                tag_id: "other".into(),
            },
        )
        .await
        .unwrap();
    let (mut tx, _) = store.write().await.unwrap();
    assert!(
        crate::duty_events::queue_in(
            &mut tx,
            "support",
            "triage",
            "trigger/unavailable",
            "Case",
            9
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM supertag_v2_runs")
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
        0
    );
    tx.commit().await.unwrap();
    // A second holder with the earlier ID takes over the same duty.
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                role: "support".into(),
                tag_id: "agent".into(),
            },
        )
        .await
        .unwrap();
    let (mut tx, _) = store.write().await.unwrap();
    let run =
        crate::duty_events::queue_in(&mut tx, "support", "triage", "trigger/case", "Case", 10)
            .await
            .unwrap()
            .unwrap();
    assert!(run.allowed_actions.is_empty());
    assert!(
        crate::session_inputs::own_in(&mut tx, &run.run_id)
            .await
            .unwrap()
            .unwrap()
            .audience
            .is_empty()
    );
    let order = crate::store::next_order(&mut tx).await.unwrap();
    let child =
        crate::store::insert_run_from_snapshot(&mut tx, order, &run, "work/test", "Read case")
            .await
            .unwrap();
    assert!(child.allowed_actions.is_empty());
    assert_eq!(
        by_run_in(&mut tx, &child.run_id).await.unwrap(),
        Some(("support".into(), "triage".into()))
    );
    sqlx::query("INSERT INTO supertag_v2_attempt_usage(attempt_id,run_id,amount_minor,currency) VALUES('synthetic',$1,16,'USD')").bind(&child.run_id).execute(&mut *tx).await.unwrap();
    assert_eq!(
        capacity_in(&mut tx, "support", "triage").await.unwrap().1,
        4
    );
    assert!(
        covers_delegations_in(&mut tx, "support", "triage")
            .await
            .unwrap()
    );
    assert_eq!(
        remaining_in(&mut tx, "support", "triage", 16)
            .await
            .unwrap(),
        Some(0)
    );
    assert_eq!(
        remaining_in(&mut tx, "support", "triage", 15)
            .await
            .unwrap(),
        None
    );
    // The cost arrived after admission. The previous claim is now too large.
    assert!(!can_start_in(&mut tx, &run).await.unwrap());
    assert!(
        claim_in(&mut tx, &run.run_id, HarnessKind::ClaudeCode, 11)
            .await
            .unwrap()
    );
    let capped = crate::store::run_in(&mut tx, &run.run_id).await.unwrap();
    assert!(can_start_in(&mut tx, &capped).await.unwrap());
    let last =
        crate::duty_events::queue_in(&mut tx, "support", "triage", "trigger/last", "Last", 11)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        last.execution_limits
            .unwrap()
            .max_reported_cost
            .unwrap()
            .amount_minor,
        4
    );
    assert!(check_work_in(&mut tx, &run).await.is_err());
    assert!(
        !available_in(&mut tx, "support", "triage", "agent", 12)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    d.paused = true;
    d.task_limit = Some(10);
    let rev = save(&store, Some(rev), d.clone()).await;
    for id in [&run.run_id, &child.run_id, &last.run_id] {
        assert_eq!(
            store.get_run(id).await.unwrap().state(),
            RunState::Cancelled
        );
    }
    d.paused = false;
    d.budget_limit_minor = None;
    d.budget_currency = None;
    save(&store, Some(rev), d).await;
    drop(store);
    let reopened = Store::open(url).await.unwrap();
    let (mut tx, _) = reopened.write().await.unwrap();
    assert!(
        !covers_delegations_in(&mut tx, "support", "triage")
            .await
            .unwrap()
    );
    assert!(
        !available_in(&mut tx, "support", "triage", "agent", 13)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
}
#[tokio::test]
async fn sqlite_duty_limits() {
    let d = tempfile::tempdir().unwrap();
    Box::pin(contract(&format!(
        "sqlite://{}?mode=rwc",
        d.path().join("duty-limits.db").display()
    )))
    .await;
}
#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_duty_limits() {
    let text =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let mut admin = sqlx::PgConnection::connect(text.trim()).await.unwrap();
    let db = format!("supertag_duty_limits_{}", Uuid::new_v4().simple());
    admin
        .execute(format!("CREATE DATABASE {db}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(text.trim()).unwrap();
    url.set_path(&db);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { Box::pin(contract(url.as_str())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {db} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
