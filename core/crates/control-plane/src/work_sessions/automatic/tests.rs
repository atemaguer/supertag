use super::*;
use crate::HostAuthority;
use sqlx::{Connection, Executor};
const NOW: i64 = 1_900_000_000_000;
const OP: &str = "operator:budget";
fn limits(tokens: u64, cost: u64) -> ExecutionLimits {
    ExecutionLimits {
        max_reported_tokens: Some(tokens),
        max_reported_cost: Some(ReportedCostLimit {
            currency: "USD".into(),
            amount_minor: cost,
        }),
        max_native_agents: Some(2),
    }
}
async fn run(s: &Store, h: &HostAuthority, id: &str) -> InspectAttemptRequest {
    let claim = s
        .claim_run(h, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.run.unwrap().run_id, id);
    let a = InspectAttemptRequest {
        run_id: id.into(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    s.start_run(
        h,
        &StartRunRequest {
            run_id: id.into(),
            attempt_id: a.attempt_id.clone(),
            lease_token: a.lease_token.clone(),
        },
    )
    .await
    .unwrap();
    a
}
async fn finish(s: &Store, h: &HostAuthority, a: &InspectAttemptRequest, wait: Vec<String>) {
    s.finish_run(
        h,
        &FinishRunRequest {
            run_id: a.run_id.clone(),
            attempt_id: a.attempt_id.clone(),
            lease_token: a.lease_token.clone(),
            succeeded: true,
            result: "Waiting for approval".into(),
            waiting_approval_ids: wait,
            ..Default::default()
        },
    )
    .await
    .unwrap();
}
async fn contract(url: &str) {
    let mut s = Store::open(url).await.unwrap().with_execution_clock(|| NOW);
    s.seed_host("budget-auto", &Sha256::digest(b"automatic budget fixture"))
        .await
        .unwrap();
    let reg = s.register_host("budget-auto", "one").await.unwrap();
    let h = HostAuthority::new("host:budget-auto", reg.generation).unwrap();
    for scenario in ["allowed", "denied", "budget", "permissions"] {
        s.put_tag_spec(PutTagRequest {
            tag_id: "lead".into(),
            instructions: "Coordinate".into(),
            allowed_actions: vec!["mailbox:send".into()],
            approval_rules: vec![ApprovalRule {
                action: "mailbox:send".into(),
                operator_ids: vec!["budget".into()],
            }],
            ..Default::default()
        })
        .await
        .unwrap();
        let parent = s
            .submit_run(
                OP,
                &SubmitRunRequest {
                    output_policy: None,
                    tag_id: "lead".into(),
                    session_id: scenario.into(),
                    operation_id: scenario.into(),
                    prompt: "Coordinate".into(),
                    execution_limits: Some(limits(10_000, 500)),
                    input_artifacts: vec![],
                },
            )
            .await
            .unwrap();
        let pa = run(&s, &h, &parent.run_id).await;
        s.report_attempt_usage(
            &crate::AttemptAccess::new(&h, &pa.clone()),
            &ReportAttemptUsageRequest {
                sequence: 1,
                native_usage: Some(NativeTokenUsage {
                    input_tokens: 1500,
                    output_tokens: 500,
                    total_tokens: Some(2000),
                    ..Default::default()
                }),
                amount_minor: Some(100),
                currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let work = s
            .start_work_session(
                &crate::AttemptAccess::new(&h, &pa.clone()),
                &StartWorkSessionRequest {
                    operation_id: "child".into(),
                    title: "Review".into(),
                    instruction: "Review fixture".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        finish(&s, &h, &pa, vec![]).await;
        let ca = run(&s, &h, &work.latest_run_id).await;
        let spent = if scenario == "budget" { 7501 } else { 3000 };
        s.report_attempt_usage(
            &crate::AttemptAccess::new(&h, &ca.clone()),
            &ReportAttemptUsageRequest {
                sequence: 1,
                native_usage: Some(NativeTokenUsage {
                    input_tokens: spent,
                    output_tokens: 0,
                    total_tokens: Some(spent),
                    ..Default::default()
                }),
                amount_minor: Some(150),
                currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // Exercise the real internal effect gate. Native child effects remain
        // separately scoped; this contract does not introduce a public grant RPC.
        let (mut tx, order) = s.write().await.unwrap();
        let approval = crate::approvals::gate_in(
            &mut tx,
            &h,
            &RequestApprovalRequest {
                attempt: Some(ca.clone()),
                operation_id: "effect".into(),
                action: "mailbox:send".into(),
                resource: "tag:reviewer".into(),
                arguments_json: "{\"text\":\"fixture\"}".into(),
                summary: "Send reviewed fixture".into(),
            },
            NOW,
            order,
        )
        .await
        .unwrap()
        .approval
        .unwrap();
        tx.commit().await.unwrap();
        assert!(matches!(
            s.queue_input(OP, &QueueInputRequest {
                run_id: ca.run_id.clone(),
                operation_id: format!("chat:{scenario}"),
                text: "Approved in chat".into(),
            }).await,
            Err(StoreError::FailedPrecondition(reason)) if reason.contains("approval decision")
        ));
        finish(&s, &h, &ca, vec![approval.approval_id.clone()]).await;
        if scenario == "permissions" {
            s.put_tag("lead", "Revoked", vec![]).await.unwrap();
        }
        s.close().await;
        s = Store::open(url).await.unwrap().with_execution_clock(|| NOW);
        let previous_report = s
            .get_work_session(OP, &work.work_session_id)
            .await
            .unwrap()
            .report_run_id
            .unwrap();
        if scenario == "allowed" {
            let r = run(&s, &h, &previous_report).await;
            finish(&s, &h, &r, vec![]).await;
            let follow = s
                .submit_run(
                    OP,
                    &SubmitRunRequest {
                        tag_id: "lead".into(),
                        session_id: scenario.into(),
                        operation_id: "parent-message".into(),
                        prompt: "Approved in chat".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            let a = run(&s, &h, &follow.run_id).await;
            assert!(matches!(
                s.continue_work_session(
                    &crate::AttemptAccess::new(&h, &a),
                    &ContinueWorkSessionRequest {
                        work_session_id: work.work_session_id.clone(),
                        operation_id: "manual".into(),
                        message: "Approved in chat".into(),
                    }
                ).await,
                Err(StoreError::FailedPrecondition(reason)) if reason.contains("approval decision")
            ));
            finish(&s, &h, &a, vec![]).await;
            let unchanged = s.get_work_session(OP, &work.work_session_id).await.unwrap();
            assert_eq!(unchanged.latest_run_id, ca.run_id);
            assert!(unchanged.interventions.is_empty());
        }
        let request = DecideApprovalRequest {
            approval_id: approval.approval_id.clone(),
            operation_id: format!("decide:{scenario}"),
            approve: scenario != "denied",
            scope: if scenario == "denied" {
                ApprovalScope::Unspecified.into()
            } else {
                ApprovalScope::Once.into()
            },
            reason: "Checked".into(),
            ..Default::default()
        };
        let (one, two) = tokio::join!(
            s.decide_approval(OP, &request),
            s.decide_approval(OP, &request)
        );
        one.unwrap();
        two.unwrap();
        s.sweep_approvals().await.unwrap();
        let latest = s.get_work_session(OP, &work.work_session_id).await.unwrap();
        if scenario != "allowed" {
            let r = run(&s, &h, &previous_report).await;
            finish(&s, &h, &r, vec![]).await;
        }
        if matches!(scenario, "allowed" | "denied") {
            assert_ne!(latest.latest_run_id, ca.run_id);
            let next = s.get_run(&latest.latest_run_id).await.unwrap();
            if scenario == "denied" {
                assert!(next.prompt.contains(&format!(
                    "{}: {}",
                    approval.approval_id,
                    ApprovalState::Denied.as_str_name()
                )));
            }
            assert_eq!(next.execution_limits, Some(limits(5000, 250)));
            assert_eq!(next.allowed_actions, parent.allowed_actions);
            assert_eq!(next.approval_rules, parent.approval_rules);
            let mut tx = s.pool.begin().await.unwrap();
            let starter: String = sqlx::query_scalar(
                "SELECT starter_run_id FROM supertag_v2_work_session_runs WHERE run_id=$1",
            )
            .bind(&next.run_id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
            assert_eq!(starter, parent.run_id);
            assert_eq!(
                run_scope_in(&mut tx, &next.run_id)
                    .await
                    .unwrap()
                    .unwrap()
                    .run_id,
                next.run_id
            );
            tx.commit().await.unwrap();
            let a = run(&s, &h, &next.run_id).await;
            finish(&s, &h, &a, vec![]).await;
            let report = s
                .get_work_session(OP, &work.work_session_id)
                .await
                .unwrap()
                .report_run_id
                .unwrap();
            let a = run(&s, &h, &report).await;
            finish(&s, &h, &a, vec![]).await;
        } else {
            assert_eq!(latest.latest_run_id, ca.run_id);
            let mut tx = s.pool.begin().await.unwrap();
            let stop=sqlx::query("SELECT reason,notice_run_id FROM supertag_v2_approval_continuation_stops WHERE run_id=$1").bind(&ca.run_id).fetch_one(&mut *tx).await.unwrap();
            assert_eq!(stop.get::<String, _>("reason"), scenario);
            let notice: String = stop.get("notice_run_id");
            assert!(
                !crate::approvals::run_waits_in(&mut tx, &ca.run_id)
                    .await
                    .unwrap()
            );
            tx.commit().await.unwrap();
            s.close().await;
            s = Store::open(url).await.unwrap().with_execution_clock(|| NOW);
            s.sweep_approvals().await.unwrap();
            s.decide_approval(OP, &request).await.unwrap();
            let a = run(&s, &h, &notice).await;
            finish(&s, &h, &a, vec![]).await;
        }
        assert!(
            s.claim_run(&h, &Uuid::new_v4().to_string())
                .await
                .unwrap()
                .is_none()
        );
    }
    s.close().await;
}
#[tokio::test]
async fn sqlite_approval_uses_original_pool_and_stops_once() {
    let d = tempfile::tempdir().unwrap();
    Box::pin(contract(&format!(
        "sqlite://{}?mode=rwc",
        d.path().join("auto.db").display()
    )))
    .await;
}
#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_approval_uses_original_pool_and_stops_once() {
    let a =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let name = format!("supertag_budget_auto_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(a.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut u = url::Url::parse(a.trim()).unwrap();
    u.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { Box::pin(contract(u.as_str())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
