mod support;
use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;
const OP: &str = "operator:budget";
const NOW: i64 = 1_900_000_000_000;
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
async fn start_attempt(s: &Store, h: &HostAuthority, id: &str) -> InspectAttemptRequest {
    loop {
        let c = s
            .claim_run(h, &Uuid::new_v4().to_string())
            .await
            .unwrap()
            .unwrap();
        let run = c.run.unwrap();
        let a = InspectAttemptRequest {
            run_id: run.run_id.clone(),
            attempt_id: c.attempt_id,
            lease_token: c.lease_token,
        };
        s.start_run(
            h,
            &StartRunRequest {
                run_id: a.run_id.clone(),
                attempt_id: a.attempt_id.clone(),
                lease_token: a.lease_token.clone(),
            },
        )
        .await
        .unwrap();
        if run.run_id == id {
            return a;
        }
        assert!(
            run.prompt.contains("Provider-reported spend reached"),
            "unexpected claim: {run:?}; wanted {id}"
        );
        finish(s, h, &a).await;
    }
}
async fn finish(s: &Store, h: &HostAuthority, a: &InspectAttemptRequest) {
    s.finish_run(
        h,
        &FinishRunRequest {
            run_id: a.run_id.clone(),
            attempt_id: a.attempt_id.clone(),
            lease_token: a.lease_token.clone(),
            succeeded: true,
            result: "Done".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}
fn start(op: &str) -> StartWorkSessionRequest {
    StartWorkSessionRequest {
        operation_id: op.into(),
        title: "Budget fixture".into(),
        instruction: "Read fixture".into(),
        ..Default::default()
    }
}
async fn usage(
    s: &Store,
    h: &HostAuthority,
    a: &InspectAttemptRequest,
    sequence: u64,
    tokens: u64,
    cost: Option<u64>,
) {
    s.report_attempt_usage(
        &supertag_control_plane::AttemptAccess::new(h, a),
        &ReportAttemptUsageRequest {
            sequence,
            native_usage: Some(NativeTokenUsage {
                input_tokens: tokens / 2,
                cached_input_tokens: tokens / 8,
                output_tokens: tokens / 4,
                total_tokens: Some(tokens),
                ..Default::default()
            }),
            amount_minor: cost,
            currency: cost.map(|_| "USD".into()),
            estimated: false,
        },
    )
    .await
    .unwrap();
}
async fn run(s: &Store, id: &str) -> Run {
    s.get_run(id).await.unwrap()
}
async fn ordinary(url: &str) {
    let s = Store::open(url).await.unwrap().with_execution_clock(|| NOW);
    s.put_tag("lead", "Read fixture", vec!["files:read".into()])
        .await
        .unwrap();
    let h = support::register_host(&s, "budget").await;
    // Native-agent ceilings also bound SuperTag's parallel child tools.
    for maximum in [0, 1] {
        let p = s
            .submit_run(
                OP,
                &SubmitRunRequest {
                    output_policy: None,
                    tag_id: "lead".into(),
                    session_id: format!("agents-{maximum}"),
                    operation_id: format!("agents-{maximum}"),
                    prompt: "Bound child work".into(),
                    execution_limits: Some(ExecutionLimits {
                        max_native_agents: Some(maximum),
                        ..Default::default()
                    }),
                    input_artifacts: vec![],
                },
            )
            .await
            .unwrap();
        let a = start_attempt(&s, &h, &p.run_id).await;
        let request = start("one");
        let child = if maximum == 1 {
            let child = s
                .start_work_session(
                    &supertag_control_plane::AttemptAccess::new(&h, &a),
                    &request,
                )
                .await
                .unwrap();
            assert_eq!(
                s.start_work_session(
                    &supertag_control_plane::AttemptAccess::new(&h, &a),
                    &request
                )
                .await
                .unwrap(),
                child
            );
            Some(child)
        } else {
            None
        };
        assert!(matches!(
            s.start_work_session(
                &supertag_control_plane::AttemptAccess::new(&h, &a),
                &start("excess")
            )
            .await,
            Err(StoreError::FailedPrecondition(_))
        ));
        finish(&s, &h, &a).await;
        if let Some(child) = child {
            let a = start_attempt(&s, &h, &child.latest_run_id).await;
            finish(&s, &h, &a).await;
            let report = s
                .get_work_session(OP, &child.work_session_id)
                .await
                .unwrap()
                .report_run_id
                .unwrap();
            let a = start_attempt(&s, &h, &report).await;
            finish(&s, &h, &a).await;
        }
    }
    let req = SubmitRunRequest {
        output_policy: None,
        tag_id: "lead".into(),
        session_id: "parent".into(),
        operation_id: "root".into(),
        prompt: "Coordinate fixture".into(),
        execution_limits: Some(limits(10_000, 500)),
        input_artifacts: vec![],
    };
    let p = s.submit_run(OP, &req).await.unwrap();
    let a = start_attempt(&s, &h, &p.run_id).await;
    usage(&s, &h, &a, 1, 1000, Some(50)).await;
    usage(&s, &h, &a, 2, 2000, None).await;
    let first_req = start("first");
    let one = s
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &a),
            &first_req,
        )
        .await
        .unwrap();
    let two = s
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &a),
            &start("second"),
        )
        .await
        .unwrap();
    assert_eq!(
        run(&s, &one.latest_run_id).await.execution_limits,
        Some(limits(8000, 450))
    );
    assert_eq!(
        run(&s, &two.latest_run_id).await.execution_limits,
        Some(limits(8000, 450)),
        "running allocations reserve no budget"
    );
    usage(&s, &h, &a, 3, 2500, Some(100)).await;
    assert_eq!(
        s.start_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &a),
            &first_req
        )
        .await
        .unwrap(),
        one,
        "exact receipt is immutable after spend"
    );
    assert_eq!(
        s.submit_run(OP, &req).await.unwrap().execution_limits,
        Some(limits(10_000, 500))
    );
    let mut changed = req.clone();
    changed.execution_limits = Some(limits(9999, 500));
    assert!(matches!(
        s.submit_run(OP, &changed).await,
        Err(StoreError::Conflict(_))
    ));
    finish(&s, &h, &a).await;
    let c1 = start_attempt(&s, &h, &one.latest_run_id).await;
    usage(&s, &h, &c1, 1, 7000, Some(375)).await;
    finish(&s, &h, &c1).await;
    let c2 = start_attempt(&s, &h, &two.latest_run_id).await;
    finish(&s, &h, &c2).await;
    let report = s
        .get_work_session(OP, &one.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    assert_eq!(
        run(&s, &report).await.execution_limits,
        Some(limits(10_000, 500)),
        "conversation reports keep starter limits outside pool"
    );
    let r = start_attempt(&s, &h, &report).await;
    usage(&s, &h, &r, 1, 9000, Some(400)).await;
    finish(&s, &h, &r).await;
    let report2 = s
        .get_work_session(OP, &two.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    let r = start_attempt(&s, &h, &report2).await;
    finish(&s, &h, &r).await;
    let zero = s
        .submit_run(
            OP,
            &SubmitRunRequest {
                operation_id: "no-children".into(),
                execution_limits: Some(ExecutionLimits {
                    max_native_agents: Some(0),
                    ..Default::default()
                }),
                ..req.clone()
            },
        )
        .await
        .unwrap();
    let zero = start_attempt(&s, &h, &zero.run_id).await;
    assert!(matches!(
        s.continue_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &zero),
            &ContinueWorkSessionRequest {
                operation_id: "deny-continuation".into(),
                work_session_id: one.work_session_id.clone(),
                message: "Cannot continue".into()
            }
        )
        .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    finish(&s, &h, &zero).await;
    let next = s
        .submit_run(
            OP,
            &SubmitRunRequest {
                operation_id: "later".into(),
                execution_limits: Some(ExecutionLimits {
                    max_native_agents: Some(1),
                    ..limits(3000, 200)
                }),
                ..req
            },
        )
        .await
        .unwrap();
    let n = start_attempt(&s, &h, &next.run_id).await;
    usage(&s, &h, &n, 1, 500, Some(25)).await;
    let continued = s
        .continue_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &n),
            &ContinueWorkSessionRequest {
                operation_id: "answer".into(),
                work_session_id: one.work_session_id,
                message: "Continue with new allowance".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        run(&s, &continued.latest_run_id).await.execution_limits,
        Some(ExecutionLimits {
            max_native_agents: Some(1),
            ..limits(2500, 175)
        }),
        "manual continuation uses new parent pool"
    );
    assert!(
        matches!(
            s.start_work_session(
                &supertag_control_plane::AttemptAccess::new(&h, &n),
                &start("over-one")
            )
            .await,
            Err(StoreError::FailedPrecondition(_))
        ),
        "Start and Continue share the one-child bound"
    );
    finish(&s, &h, &n).await;
    let frozen = run(&s, &continued.latest_run_id).await;
    s.close().await;
    let reopened = Store::open(url).await.unwrap();
    assert_eq!(run(&reopened, &frozen.run_id).await, frozen);
    reopened.close().await;
}
async fn project(url: &str) {
    let s = Store::open(url).await.unwrap().with_execution_clock(|| NOW);
    s.put_tag("owner", "Coordinate", vec!["files:read".into()])
        .await
        .unwrap();
    let h = support::register_host(&s, "project-budget").await;
    // Finish the previous scenario's child and its report before claiming this Project.
    while let Some(c) = s.claim_run(&h, &Uuid::new_v4().to_string()).await.unwrap() {
        let a = InspectAttemptRequest {
            run_id: c.run.unwrap().run_id,
            attempt_id: c.attempt_id,
            lease_token: c.lease_token,
        };
        s.start_run(
            &h,
            &StartRunRequest {
                run_id: a.run_id.clone(),
                attempt_id: a.attempt_id.clone(),
                lease_token: a.lease_token.clone(),
            },
        )
        .await
        .unwrap();
        finish(&s, &h, &a).await;
    }
    let o = s
        .create_project(
            OP,
            &CreateProjectRequest {
                operation_id: "goal".into(),
                project_id: "pool".into(),
                owner_tag_id: "owner".into(),
                outcome: "Budgeted fixture".into(),
                ongoing: true,
                budget_limit_minor: Some(1000),
                budget_currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        run(&s, &o.starting_run_id)
            .await
            .execution_limits
            .as_ref()
            .unwrap()
            .max_reported_cost
            .as_ref()
            .unwrap()
            .amount_minor,
        1000
    );
    let a = start_attempt(&s, &h, &o.starting_run_id).await;
    let one = s
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &a),
            &start("first"),
        )
        .await
        .unwrap();
    finish(&s, &h, &a).await;
    let c = start_attempt(&s, &h, &one.latest_run_id).await;
    usage(&s, &h, &c, 1, 10, Some(600)).await;
    finish(&s, &h, &c).await;
    let report = s
        .get_work_session(OP, &one.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    assert_eq!(
        run(&s, &report)
            .await
            .execution_limits
            .unwrap()
            .max_reported_cost
            .unwrap()
            .amount_minor,
        400
    );
    let r = start_attempt(&s, &h, &report).await;
    let two = s
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &r),
            &start("second"),
        )
        .await
        .unwrap();
    assert_eq!(
        run(&s, &two.latest_run_id)
            .await
            .execution_limits
            .unwrap()
            .max_reported_cost
            .unwrap()
            .amount_minor,
        400
    );
    finish(&s, &h, &r).await;
    let c = start_attempt(&s, &h, &two.latest_run_id).await;
    usage(&s, &h, &c, 1, 10, Some(380)).await;
    finish(&s, &h, &c).await;
    let report = s
        .get_work_session(OP, &two.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    assert_eq!(
        run(&s, &report)
            .await
            .execution_limits
            .unwrap()
            .max_reported_cost
            .unwrap()
            .amount_minor,
        20
    );
    let r = start_attempt(&s, &h, &report).await;
    assert!(matches!(
        s.start_work_session(
            &supertag_control_plane::AttemptAccess::new(&h, &r),
            &start("too-small")
        )
        .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    usage(&s, &h, &r, 1, 10, Some(30)).await;
    finish(&s, &h, &r).await;
    assert!(matches!(
        s.submit_run(
            OP,
            &SubmitRunRequest {
                tag_id: "owner".into(),
                session_id: o.session_id.clone(),
                operation_id: "too-small".into(),
                prompt: "New work".into(),
                ..Default::default()
            }
        )
        .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    s.set_project_limits(
        OP,
        &SetProjectLimitsRequest {
            project_id: o.project_id.clone(),
            operation_id: "raise".into(),
            budget_limit_minor: Some(4000),
            budget_currency: Some("USD".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let next = s
        .submit_run(
            OP,
            &SubmitRunRequest {
                tag_id: "owner".into(),
                session_id: o.session_id,
                operation_id: "allowed".into(),
                prompt: "New work".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        next.execution_limits
            .unwrap()
            .max_reported_cost
            .unwrap()
            .amount_minor,
        2990
    );
    s.close().await;
}
/// A currency budget on a Tag whose harness cannot enforce a cost limit adds none to its turns,
/// so a Codex lane claims them; reported (estimated) spend still refuses turns once spent.
async fn unenforced_cost(url: &str) {
    let s = Store::open(url).await.unwrap().with_execution_clock(|| NOW);
    s.put_tag_spec(PutTagRequest {
        tag_id: "codex-owner".into(),
        instructions: "Budgeted fixture".into(),
        harness_kind: HarnessKind::Codex.into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let h = support::register_host(&s, "codex-budget").await;
    let o = s
        .create_project(
            OP,
            &CreateProjectRequest {
                operation_id: "codex-goal".into(),
                project_id: "codex-pool".into(),
                owner_tag_id: "codex-owner".into(),
                outcome: "Budgeted fixture".into(),
                ongoing: true,
                budget_limit_minor: Some(1000),
                budget_currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(run(&s, &o.starting_run_id).await.execution_limits, None);
    let claim = s
        .claim_run_for_host(&h, "codex-claim", &[], HarnessKind::Codex)
        .await
        .unwrap()
        .expect("a Codex lane claims a turn under a currency budget");
    let run_row = claim.run.unwrap();
    assert_eq!(run_row.run_id, o.starting_run_id);
    let a = InspectAttemptRequest {
        run_id: run_row.run_id,
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    s.start_run(
        &h,
        &StartRunRequest {
            run_id: a.run_id.clone(),
            attempt_id: a.attempt_id.clone(),
            lease_token: a.lease_token.clone(),
        },
    )
    .await
    .unwrap();
    s.report_attempt_usage(
        &supertag_control_plane::AttemptAccess::new(&h, &a),
        &ReportAttemptUsageRequest {
            sequence: 1,
            native_usage: None,
            amount_minor: Some(1200),
            currency: Some("USD".into()),
            estimated: true,
        },
    )
    .await
    .unwrap();
    finish(&s, &h, &a).await;
    assert!(matches!(
        s.submit_run(
            OP,
            &SubmitRunRequest {
                tag_id: "codex-owner".into(),
                session_id: o.session_id,
                operation_id: "after-spend".into(),
                prompt: "New work".into(),
                ..Default::default()
            }
        )
        .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    s.close().await;
}
async fn contract(url: &str) {
    Box::pin(ordinary(url)).await;
    Box::pin(project(url)).await;
    Box::pin(unenforced_cost(url)).await;
}
#[tokio::test]
async fn sqlite_budget_pools() {
    let d = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        d.path().join("budget.db").display()
    ))
    .await;
}
#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_budget_pools() {
    let a =
        std::fs::read_to_string(std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap())
            .unwrap();
    let name = format!("supertag_budget_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(a.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut u = url::Url::parse(a.trim()).unwrap();
    u.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(u.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
