mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:ada";
const NOW: i64 = 1_893_456_000_000;

/// Claims the next Run on `host` and starts it. The Run is as the claim handed it.
async fn next(store: &Store, host: &HostAuthority) -> (Run, AttemptAccess) {
    let claim = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("a Run waits");
    let run = claim.run.unwrap();
    let attempt = InspectAttemptRequest {
        run_id: run.run_id.clone(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    (run, AttemptAccess::new(host, &attempt))
}

async fn contract(url: String) {
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    let host = support::register_host(&store, "worker").await;
    for id in ["sales", "finance", "ops", "outside"] {
        store
            .put_tag(id, "Fixture", vec!["mailbox:send".into()])
            .await
            .unwrap();
    }
    store
        .create_team(
            OP,
            &CreateTeamRequest {
                operation_id: "team".into(),
                team_id: "team".into(),
                name: "Team".into(),
                member_tag_ids: vec!["sales".into(), "finance".into(), "ops".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .create_project(
            OP,
            &CreateProjectRequest {
                operation_id: "create".into(),
                project_id: "research".into(),
                owner_tag_id: "sales".into(),
                outcome: "Find opportunities".into(),
                budget_limit_minor: Some(100),
                budget_currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let (_, a) = next(&store, &host).await;
    assert!(
        store
            .attempt_capabilities(&a)
            .await
            .unwrap()
            .may_delegate_project
    );
    let request = DelegateProjectRequest {
        operation_id: "first".into(),
        project_id: "research".into(),
        tag_id: "finance".into(),
        statement: "Review costs".into(),
        budget_minor: 60,
    };
    assert!(
        store
            .delegate_project(
                &a,
                &DelegateProjectRequest {
                    tag_id: "outside".into(),
                    ..request.clone()
                }
            )
            .await
            .is_err()
    );
    let d = store.delegate_project(&a, &request).await.unwrap();
    assert_eq!(d.state, "proposed");
    assert_eq!(d, store.delegate_project(&a, &request).await.unwrap());
    let approve = DecideDelegationRequest {
        delegation_id: d.delegation_id.clone(),
        operation_id: "approve".into(),
        approve: true,
        preauthorize_minor: 40,
        ..Default::default()
    };
    assert!(matches!(
        store.decide_delegation("client:test", &approve).await,
        Err(StoreError::PermissionDenied)
    ));
    let child = store.decide_delegation(OP, &approve).await.unwrap();
    assert_eq!(child.state, "accepted", "{child:?}");
    assert_eq!(store.decide_delegation(OP, &approve).await.unwrap(), child);
    let (_, b) = next(&store, &host).await;
    assert!(
        store
            .delegate_project(
                &b,
                &DelegateProjectRequest {
                    project_id: child.child_project_id.clone(),
                    tag_id: "sales".into(),
                    budget_minor: 10,
                    ..request.clone()
                }
            )
            .await
            .is_err()
    );
    let nested = store
        .delegate_project(
            &b,
            &DelegateProjectRequest {
                project_id: child.child_project_id.clone(),
                tag_id: "ops".into(),
                budget_minor: 25,
                ..request.clone()
            },
        )
        .await
        .unwrap();
    let approved = store
        .decide_delegation(
            OP,
            &DecideDelegationRequest {
                operation_id: "nested".into(),
                delegation_id: nested.delegation_id,
                approve: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(approved.state, "accepted");
    let (_, c) = next(&store, &host).await;
    for (sequence, cost) in [(1, 5), (2, 12)] {
        store
            .report_attempt_usage(
                &c,
                &ReportAttemptUsageRequest {
                    sequence,
                    amount_minor: Some(cost),
                    currency: Some("USD".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    store.sweep_projects().await.unwrap();
    assert_eq!(
        store
            .get_project(OP, "research")
            .await
            .unwrap()
            .reported_spend_minor,
        Some(12)
    );
    assert_eq!(
        store
            .get_project(OP, &child.child_project_id)
            .await
            .unwrap()
            .reported_spend_minor,
        Some(12)
    );
    let budget = store
        .project_overview(
            OP,
            &GetProjectOverviewRequest {
                project_id: "research".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .pool
        .unwrap();
    assert_eq!(budget.spent_minor, Some(12));
    assert_eq!(budget.available_minor, Some(40));
    let second = DelegateProjectRequest {
        operation_id: "second".into(),
        budget_minor: 40,
        ..request.clone()
    };
    let third = DelegateProjectRequest {
        operation_id: "third".into(),
        ..second.clone()
    };
    let (x, y) = tokio::join!(
        store.delegate_project(&a, &second),
        store.delegate_project(&a, &third)
    );
    let mut results = [x.unwrap(), y.unwrap()];
    results.sort_by_key(|r| r.state.clone());
    assert_eq!(results[0].state, "accepted");
    assert_eq!(results[1].state, "proposed");
    let fourth = store
        .delegate_project(
            &a,
            &DelegateProjectRequest {
                operation_id: "fourth".into(),
                ..second.clone()
            },
        )
        .await
        .unwrap();
    assert!(
        store
            .delegate_project(
                &a,
                &DelegateProjectRequest {
                    operation_id: "excess".into(),
                    ..second.clone()
                }
            )
            .await
            .is_err()
    );
    assert_eq!(
        store
            .decide_delegation(
                OP,
                &DecideDelegationRequest {
                    operation_id: "deny".into(),
                    delegation_id: fourth.delegation_id,
                    reason: "No further work".into(),
                    ..Default::default()
                }
            )
            .await
            .unwrap()
            .state,
        "denied"
    );
    let failure = store
        .decide_delegation(
            OP,
            &DecideDelegationRequest {
                operation_id: "over".into(),
                delegation_id: results[1].delegation_id.clone(),
                approve: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(failure.state, "failed");
    assert!(failure.reason.contains("budget"));
    store
        .cancel_project(
            OP,
            &ProjectActionRequest {
                operation_id: "cancel".into(),
                project_id: child.child_project_id,
                reason: "No data".into(),
            },
        )
        .await
        .unwrap();
    let current = store.get_project(OP, "research").await.unwrap();
    store
        .set_project_runtime_actions(
            OP,
            &SetProjectRuntimeActionsRequest {
                project_id: "research".into(),
                operation_id: "revoke".into(),
                expected_revision: current.revision,
                runtime_actions: Some(RuntimeActions::default()),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .delegate_project(
                &a,
                &DelegateProjectRequest {
                    operation_id: "revoked".into(),
                    ..request
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let reopened = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    reopened.sweep_projects().await.unwrap();
    let mut db = sqlx::AnyConnection::connect(&url).await.unwrap();
    let notices: i64=sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_notices WHERE project_id='research' AND notice_key LIKE 'delegation:%'").fetch_one(&mut db).await.unwrap();
    assert_eq!(
        notices, 3,
        "one denial, one failed handoff and one cancellation"
    );
    let all = reopened
        .list_delegations(OP, &ListDelegationsRequest::default())
        .await
        .unwrap()
        .delegations;
    assert!(
        all.iter()
            .any(|v| v.state == "cancelled" && v.reason == "No data")
    );
}
#[tokio::test]
async fn sqlite_delegation() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("delegation.db").display()
    );
    Box::pin(contract(url)).await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_delegation() {
    let admin_url =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let database = format!("supertag_delegation_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { Box::pin(contract(url.to_string())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
