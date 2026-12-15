//! A scheduled check and signed CRM events reach a single holder without a Project.
mod support;
use sqlx::{Connection, Executor};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:alice";
const NOW: i64 = 1_900_000_000_000;

async fn report_exception(store: &Store, host: &HostAuthority, run: &Run) -> AnswerQuestionRequest {
    let assignment = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("expected duty Run");
    assert_eq!(assignment.run.unwrap().run_id, run.run_id);
    let attempt = InspectAttemptRequest {
        run_id: run.run_id.clone(),
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: run.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let access = AttemptAccess::new(host, &attempt);
    assert!(
        store
            .attempt_capabilities(&access)
            .await
            .unwrap()
            .may_ask_project_question
    );
    let text = "Lead 51 has no owner. Who should handle it?";
    store
        .ask_question(
            &access,
            &AskQuestionRequest {
                operation_id: "escalate".into(),
                text: text.into(),
            },
        )
        .await
        .unwrap();
    store
        .finish_run(
            host,
            &FinishRunRequest {
                run_id: run.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded: true,
                result: "Lead 51 is overdue".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let query = ListInboxItemsRequest {
        kind: InboxItemKind::Question.into(),
        ..Default::default()
    };
    let items = store.list_inbox_items(OP, &query).await.unwrap().items;
    let item = items.iter().find(|item| item.run_id == run.run_id).unwrap();
    assert_eq!(item.question.as_ref().unwrap().text, text);
    assert!(item.project_id.is_empty());
    assert_eq!(
        store.get_run(&run.run_id).await.unwrap().result.as_deref(),
        Some("Lead 51 is overdue")
    );
    let answer = AnswerQuestionRequest {
        operation_id: format!("answer-{}", run.run_id),
        run_id: run.run_id.clone(),
        text: "Send it to Sales.".into(),
    };
    assert!(
        store
            .list_inbox_items("user:alice", &query)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(store.get_question("user:alice", &run.run_id).await.is_err());
    assert!(store.answer_question("user:alice", &answer).await.is_err());
    answer
}

async fn contract(url: String) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let now = clock.clone();
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst))
        .with_time_zone("UTC")
        .unwrap();
    store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "sales-role".into(),
                role: Some(Role {
                    role_id: "sales".into(),
                    name: "Sales".into(),
                    purpose: "Respond to leads".into(),
                    instructions: "Check the CRM".into(),
                    success: "No unanswered leads".into(),
                    responsibilities: vec![RoleResponsibility {
                        id: "follow-up".into(),
                        text: "Flag overdue leads".into(),
                        standing: true,
                        task_limit: Some(3),
                        ..Default::default()
                    }],
                    status: RoleStatus::Active as i32,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut assignments = vec![];
    for tag in ["zulu", "alpha"] {
        store.put_tag(tag, "Base", vec![]).await.unwrap();
        assignments.push(
            store
                .assign_role(
                    OP,
                    &AssignRoleRequest {
                        operation_id: format!("assign-{tag}"),
                        role: "sales".into(),
                        tag_id: tag.into(),
                    },
                )
                .await
                .unwrap(),
        );
    }
    let schedule = store
        .put_schedule(
            OP,
            &PutScheduleRequest {
                schedule_id: "lead-check".into(),
                role_id: Some("sales".into()),
                responsibility_id: Some("follow-up".into()),
                every: "0 * * * *".into(),
                note: "Check for overdue leads".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(schedule.project_id.is_none());
    for id in ["crm", "crm-retry"] {
        store
            .put_trigger(
                OP,
                &PutTriggerRequest {
                    trigger_id: id.into(),
                    role_id: Some("sales".into()),
                    responsibility_id: Some("follow-up".into()),
                    secret: "/etc/supertag/crm.secret".into(),
                    dedupe: Some("$.id".into()),
                    prompt: "Flag overdue lead {{event}}".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    let event = |id: &str, body: &str| DeliverTriggerEventRequest {
        trigger_id: id.into(),
        body: body.as_bytes().to_vec(),
        signature_valid: true,
    };
    let gateway = "gateway:edge";
    let first = r#"{"id":"crm-51","lead":51}"#;
    let accepted = store
        .deliver_trigger_event(gateway, &event("crm", first))
        .await
        .unwrap();
    assert_eq!(accepted.outcome(), TriggerDeliveryOutcome::Accepted);
    let run = store
        .get_run(accepted.run_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(run.tag_id, "alpha");
    assert!(run.prompt.contains("crm-51"));
    let host = support::register_host(&store, "duty-host").await;
    let revoked = report_exception(&store, &host, &run).await;
    let alpha = assignments.pop().unwrap();
    store
        .deactivate_role_assignment(
            OP,
            &DeactivateRoleAssignmentRequest {
                operation_id: "remove-alpha".into(),
                assignment_id: alpha.assignment_id,
                expected_revision: alpha.revision,
            },
        )
        .await
        .unwrap();
    // Another holder may take a new event, never the first holder's private question.
    assert!(store.answer_question(OP, &revoked).await.is_err());
    let duplicate = store
        .deliver_trigger_event(gateway, &event("crm-retry", first))
        .await
        .unwrap();
    assert_eq!(duplicate.outcome(), TriggerDeliveryOutcome::Duplicate);
    assert!(duplicate.run_id.is_none());
    store.delete_trigger(OP, "crm").await.unwrap();
    assert_eq!(
        store
            .deliver_trigger_event(gateway, &event("crm-retry", first))
            .await
            .unwrap()
            .outcome(),
        TriggerDeliveryOutcome::Duplicate
    );
    let missing = store
        .deliver_trigger_event(gateway, &event("crm-retry", "{}"))
        .await
        .unwrap();
    assert_eq!(missing.outcome(), TriggerDeliveryOutcome::Refused);

    clock.store(schedule.next_due_at_ms.unwrap(), Ordering::SeqCst);
    assert_eq!(store.sweep_schedules().await.unwrap(), 1);
    assert_eq!(store.sweep_schedules().await.unwrap(), 0);
    let fired = store.get_schedule(OP, &schedule.schedule_id).await.unwrap();
    let check = store
        .get_run(fired.last_run_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(check.tag_id, "zulu");
    assert!(check.prompt.contains("Check for overdue leads"));
    assert_ne!(check.session_id, run.session_id);
    let answer = report_exception(&store, &host, &check).await;
    let next = store.answer_question(OP, &answer).await.unwrap();
    assert_eq!(
        store.answer_question(OP, &answer).await.unwrap().run_id,
        next.run_id
    );
    assert_eq!(next.tag_id, check.tag_id);
    assert_eq!(next.session_id, check.session_id);
    // The answer spent the third and last turn. A further answer cannot
    // bypass the limit, and refusal leaves the question on record.
    let limited = report_exception(&store, &host, &next).await;
    assert!(store.answer_question(OP, &limited).await.is_err());
    assert!(
        store
            .get_question(OP, &next.run_id)
            .await
            .unwrap()
            .answer_run_id
            .is_none()
    );
    assert!(
        store
            .backfill_schedule(
                OP,
                &BackfillScheduleRequest {
                    schedule_id: schedule.schedule_id,
                    from_ms: NOW
                }
            )
            .await
            .unwrap()
            .run_ids
            .is_empty()
    );
    assert!(
        store
            .list_projects(
                OP,
                &ListProjectsRequest {
                    limit: 100,
                    ..Default::default()
                }
            )
            .await
            .unwrap()
            .projects
            .is_empty()
    );
}
#[tokio::test]
async fn sqlite_duty_events() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("standing.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_duty_events() {
    let file = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("URL file");
    let admin_url = std::fs::read_to_string(file).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let db = format!("supertag_duty_events_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {db}").as_str())
        .await
        .unwrap();
    url.set_path(&db);
    let result = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {db} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
