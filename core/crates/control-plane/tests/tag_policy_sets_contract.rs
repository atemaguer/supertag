//! A Tag holds Permission Sets and Context Sets itself, outside any Role, and they apply to all
//! its work as a Role's would: in the accepted policy, in placement, and in revocation.
mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:tag-sets";

fn references(ids: &[&str]) -> Option<PolicySetReferences> {
    Some(PolicySetReferences {
        ids: ids.iter().map(|id| (*id).into()).collect(),
    })
}

fn tag(permission_sets: Option<PolicySetReferences>) -> PutTagRequest {
    PutTagRequest {
        tag_id: "helper".into(),
        instructions: "Keep the lists tidy.".into(),
        workspace: Some(WorkspaceSpec {
            workspace_id: "repo".into(),
            base_commit: "a".repeat(40),
            ..Default::default()
        }),
        permission_sets,
        ..Default::default()
    }
}

async fn submit(store: &Store, session: &str) -> Task {
    store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: "helper".into(),
                session_id: session.into(),
                operation_id: format!("submit-{session}"),
                prompt: "Tidy today's list.".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn permission_set(store: &Store, id: &str, name: &str, permissions: Vec<PolicyPermission>) {
    store
        .put_permission_set(
            OPERATOR,
            &PutPermissionSetRequest {
                operation_id: format!("put-{id}"),
                permission_set: Some(PermissionSet {
                    set_id: id.into(),
                    name: name.into(),
                    permissions,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

fn catalog_profile() -> HarnessExecutionProfile {
    HarnessExecutionProfile {
        mcp_servers: vec![McpServerCapability {
            name: "ticktick".into(),
            mapped_tools: vec!["list_tasks".into()],
            provider_binding: Some("a".repeat(64)),
            resource_bindings: vec![McpResourceBinding {
                tool: "list_tasks".into(),
                rules: vec![McpResourceRule {
                    components: vec![McpResourceComponent {
                        arguments: vec!["project".into()],
                    }],
                    ..Default::default()
                }],
            }],
        }],
        ..Default::default()
    }
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    assert!(
        store
            .server_info()
            .await
            .unwrap()
            .capabilities
            .contains(&"tag-policy-sets".to_string())
    );
    permission_set(
        &store,
        "ticktick-tools",
        "TickTick",
        vec![PolicyPermission {
            target: PolicyPermissionTarget::Mcp.into(),
            action: "ticktick/*".into(),
            ..Default::default()
        }],
    )
    .await;
    permission_set(
        &store,
        "scheduling",
        "Scheduling",
        vec![PolicyPermission {
            target: PolicyPermissionTarget::Runtime.into(),
            action: "schedule:create".into(),
            ..Default::default()
        }],
    )
    .await;
    let skills = store
        .put_context_set(
            OPERATOR,
            &PutContextSetRequest {
                operation_id: "put-skills".into(),
                context_set: Some(ContextSet {
                    set_id: "list-skills".into(),
                    name: "List Skills".into(),
                    items: vec![PolicyContextItem {
                        item_key: "tidy".into(),
                        r#type: "supertag/skill".into(),
                        version: 1,
                        config_json: r#"{"reference":"tidy-lists"}"#.into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // Sets are named by ID or name, and the Tag stores their IDs, sorted.
    let mut request = tag(references(&["TickTick", "scheduling"]));
    request.context_sets = references(&["List Skills"]);
    let written = store.put_tag_spec(request).await.unwrap();
    assert_eq!(written.permission_set_ids, ["scheduling", "ticktick-tools"]);
    assert_eq!(written.context_set_ids, ["list-skills"]);
    // A write that omits them keeps them.
    let kept = store.put_tag_spec(tag(None)).await.unwrap();
    assert_eq!(kept.permission_set_ids, written.permission_set_ids);
    assert_eq!(kept.context_set_ids, written.context_set_ids);
    assert_eq!(
        store.get_tag("helper").await.unwrap().permission_set_ids,
        written.permission_set_ids
    );
    // A Set that does not exist is refused.
    assert!(matches!(
        store
            .put_tag_spec(tag(references(&["missing"])))
            .await
            .unwrap_err(),
        StoreError::NotFound(_)
    ));

    // The accepted policy holds the Tag's own Sets, as it holds a Role's.
    let accepted = submit(&store, "mcp").await;
    let snapshot = accepted.policy_snapshot.clone().unwrap();
    let mut sets: Vec<&str> = snapshot
        .permission_sets
        .iter()
        .map(|set| set.set_id.as_str())
        .collect();
    sets.sort_unstable();
    assert_eq!(sets, ["scheduling", "ticktick-tools"]);
    assert_eq!(
        snapshot.tag_permission_set_ids,
        ["scheduling", "ticktick-tools"]
    );
    assert!(snapshot.roles.is_empty());
    assert_eq!(snapshot.context_sets, vec![skills.clone()]);
    assert!(accepted.allowed_actions.contains(&"schedule:create".into()));

    // The MCP grant decides placement: only a host that offers the server claims the Task.
    let host = support::register_host(&store, "laptop").await;
    assert!(
        store
            .claim_task_with_profile(
                &host,
                "without-server",
                &["repo".into()],
                HarnessKind::ClaudeCode,
                &[],
                None,
            )
            .await
            .unwrap()
            .is_none(),
        "a host without the granted MCP server cannot run the Task"
    );
    let claimed = store
        .claim_task_with_profile(
            &host,
            "with-server",
            &["repo".into()],
            HarnessKind::ClaudeCode,
            &[],
            Some(&catalog_profile()),
        )
        .await
        .unwrap()
        .expect("a host with the granted MCP server runs the Task");
    assert_eq!(claimed.task.as_ref().unwrap().task_id, accepted.task_id);
    let attempt = InspectAttemptRequest {
        task_id: accepted.task_id.clone(),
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

    // A Set the Tag holds cannot be deleted.
    let scheduling = store
        .get_permission_set(OPERATOR, "scheduling")
        .await
        .unwrap();
    let delete = DeletePolicyResourceRequest {
        operation_id: "delete-scheduling".into(),
        reference: "scheduling".into(),
        expected_revision: scheduling.revision,
        dry_run: false,
    };
    match store.delete_permission_set(OPERATOR, &delete).await {
        Err(StoreError::FailedPrecondition(reason)) => {
            assert_eq!(reason, "policy Set is still held by Tag helper");
        }
        other => panic!("deleted a held Permission Set: {other:?}"),
    }
    let context_delete = DeletePolicyResourceRequest {
        operation_id: "delete-skills".into(),
        reference: skills.set_id.clone(),
        expected_revision: skills.revision,
        dry_run: true,
    };
    assert!(matches!(
        store.delete_context_set(OPERATOR, &context_delete).await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // Removing a Set from the Tag revokes what it granted from the running Task.
    let renewed = store.renew_attempt(&host, &attempt).await.unwrap();
    assert!(renewed.task.unwrap().revoked_actions.is_empty());
    let removed = store
        .put_tag_spec(tag(references(&["ticktick-tools"])))
        .await
        .unwrap();
    assert_eq!(removed.permission_set_ids, ["ticktick-tools"]);
    let renewed = store
        .renew_attempt(&host, &attempt)
        .await
        .unwrap()
        .task
        .unwrap();
    assert_eq!(renewed.revoked_actions, ["schedule:create"]);

    // A later Task no longer has the removed Set, and the Set can now be deleted.
    let later = submit(&store, "later").await;
    assert!(!later.allowed_actions.contains(&"schedule:create".into()));
    assert_eq!(
        later.policy_snapshot.unwrap().tag_permission_set_ids,
        ["ticktick-tools"]
    );
    store
        .delete_permission_set(OPERATOR, &delete)
        .await
        .expect("a Set no Tag holds is deleted");

    // An empty list removes them all.
    let mut request = tag(references(&[]));
    request.context_sets = references(&[]);
    let cleared = store.put_tag_spec(request).await.unwrap();
    assert!(cleared.permission_set_ids.is_empty());
    assert!(cleared.context_set_ids.is_empty());
    store
        .delete_context_set(
            OPERATOR,
            &DeletePolicyResourceRequest {
                dry_run: false,
                ..context_delete
            },
        )
        .await
        .expect("a Context Set no Tag holds is deleted");
    store.close().await;
}

#[tokio::test]
async fn sqlite_tag_policy_sets() {
    let directory = tempfile::tempdir().unwrap();
    Box::pin(contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tag-sets.db").display()
    )))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_tag_policy_sets() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_tag_sets_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { Box::pin(contract(url.as_str())).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL Tag policy Sets contract failed");
}
