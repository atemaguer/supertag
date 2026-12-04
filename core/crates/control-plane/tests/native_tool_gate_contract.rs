mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:alice";
const NOW: i64 = 1_893_456_000_000;
const STATUS: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const BUILD: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn gate(operation: &str, digest: &str) -> GateAttemptToolRequest {
    GateAttemptToolRequest {
        operation_id: operation.into(),
        action: "commands:execute".into(),
        tool: "Bash".into(),
        arguments_sha256: digest.into(),
        subject: "git status".into(),
    }
}

fn decision(id: &str, operation: &str, scope: ApprovalScope) -> DecideApprovalRequest {
    DecideApprovalRequest {
        approval_id: id.into(),
        operation_id: operation.into(),
        approve: true,
        scope: scope as i32,
        valid_until_ms: None,
        reason: "Reviewed".into(),
    }
}

async fn contract(url: String) {
    // Approval-gated native actions are on only where the operator turned them on.
    // SAFETY: this test binary sets it before any Control Plane reads it, and nothing unsets it.
    unsafe { std::env::set_var("SUPERTAG_NATIVE_TOOL_APPROVALS", "on") };
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    store
        .put_tag("owner", "Fixture identity", vec!["files:read".into()])
        .await
        .unwrap();
    let permissions = store
        .put_permission_set(
            OP,
            &PutPermissionSetRequest {
                operation_id: "permissions".into(),
                permission_set: Some(PermissionSet {
                    set_id: "engineering".into(),
                    name: "Engineering".into(),
                    approvers: vec![OP.into()],
                    permissions: vec![PolicyPermission {
                        target: PolicyPermissionTarget::Runtime as i32,
                        action: "commands:execute".into(),
                        approval_required: true,
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let engineering_revision = permissions.revision;
    let role = store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "role".into(),
                role: Some(Role {
                    role_id: "engineer".into(),
                    name: "Engineer".into(),
                    purpose: "Build".into(),
                    instructions: "Check the evidence".into(),
                    permission_set_ids: vec![permissions.set_id.clone()],
                    status: RoleStatus::Active as i32,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                role: role.role_id,
                tag_id: "owner".into(),
            },
        )
        .await
        .unwrap();
    let objective = store
        .create_objective(
            OP,
            &CreateObjectiveRequest {
                operation_id: "objective".into(),
                objective_id: "build".into(),
                owner_tag_id: "owner".into(),
                outcome: "Build the fixture".into(),
                ongoing: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let task = store.get_task(&objective.starting_task_id).await.unwrap();
    assert!(task.allowed_actions.contains(&"commands:execute".into()));

    // Only a harness that checks each call may run a gated native action.
    let profile = HarnessExecutionProfile {
        allow_unsandboxed_commands: true,
        ..Default::default()
    };
    let codex = support::register_host(&store, "codex").await;
    assert!(
        store
            .claim_task_with_profile(
                &codex,
                "codex",
                &[],
                HarnessKind::Codex,
                &[],
                Some(&profile)
            )
            .await
            .unwrap()
            .is_none()
    );
    let host = support::register_host(&store, "claude").await;
    let claimed = store
        .claim_task_with_profile(
            &host,
            "claude",
            &[],
            HarnessKind::ClaudeCode,
            &[],
            Some(&profile),
        )
        .await
        .unwrap()
        .expect("Claude Code checks each call");
    let attempt = InspectAttemptRequest {
        task_id: task.task_id.clone(),
        attempt_id: claimed.attempt_id,
        lease_token: claimed.lease_token,
    };
    store
        .start_task(
            &host,
            &StartTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let access = AttemptAccess::new(&host, &attempt);

    let pending = store
        .gate_tool(&access, &gate("first", STATUS))
        .await
        .unwrap();
    assert!(!pending.granted);
    let first = pending.approval.unwrap();
    assert_eq!(first.state(), ApprovalState::Pending);
    assert_eq!(first.action, "commands:execute");
    assert_eq!(first.resource, "Bash");
    assert!(first.summary.contains("git status"), "{}", first.summary);

    // Once: allows one later call with the same arguments.
    store
        .decide_approval(
            OP,
            &decision(&first.approval_id, "once", ApprovalScope::Once),
        )
        .await
        .unwrap();
    let once = store
        .gate_tool(&access, &gate("retry", STATUS))
        .await
        .unwrap();
    assert!(once.granted);
    let again = store
        .gate_tool(&access, &gate("again", STATUS))
        .await
        .unwrap();
    assert!(!again.granted, "a once approval is used up");
    let second = again.approval.unwrap();
    assert_eq!(second.state(), ApprovalState::Pending);
    assert_ne!(second.approval_id, first.approval_id);

    // Objective: allows the tool's later calls of this action in the Objective.
    store
        .decide_approval(
            OP,
            &decision(&second.approval_id, "objective", ApprovalScope::Objective),
        )
        .await
        .unwrap();
    assert!(
        store
            .gate_tool(&access, &gate("build", BUILD))
            .await
            .unwrap()
            .granted
    );
    assert!(
        store
            .gate_tool(&access, &gate("status", STATUS))
            .await
            .unwrap()
            .granted
    );

    let mut invalid = gate("invalid", "not-a-digest");
    assert!(store.gate_tool(&access, &invalid).await.is_err());
    invalid.arguments_sha256 = STATUS.into();
    invalid.action = "mcp:slack/post".into();
    assert!(store.gate_tool(&access, &invalid).await.is_err());

    // A renewal names the accepted actions a mid-Task Permission Set change removed.
    let renewed = store.renew_attempt(&host, &attempt).await.unwrap();
    assert!(renewed.task.unwrap().revoked_actions.is_empty());
    store
        .put_permission_set(
            OP,
            &PutPermissionSetRequest {
                operation_id: "narrow".into(),
                expected_revision: Some(engineering_revision),
                permission_set: Some(PermissionSet {
                    set_id: "engineering".into(),
                    name: "Engineering".into(),
                    approvers: vec![OP.into()],
                    permissions: vec![PolicyPermission {
                        target: PolicyPermissionTarget::Runtime as i32,
                        action: "web:fetch".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let renewed = store
        .renew_attempt(&host, &attempt)
        .await
        .unwrap()
        .task
        .unwrap();
    assert_eq!(renewed.revoked_actions, vec!["commands:execute".to_owned()]);
    // An addition never widens the running Task.
    assert!(!renewed.allowed_actions.contains(&"web:fetch".into()));
    store.close().await;
}

#[tokio::test]
async fn sqlite_native_tool_gate() {
    let directory = tempfile::tempdir().unwrap();
    Box::pin(contract(format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("gate.db").display()
    )))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
async fn postgres_native_tool_gate() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_native_gate_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.to_string()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.expect("PostgreSQL native tool gate contract failed");
}
