//! Network scopes: `web:fetch` grants narrowed to origins and methods, with credentials bound to
//! them, are validated when a Permission Set is put, composed when a Task is accepted, keep a Task
//! off a harness or host that cannot enforce them, and the owning host records the Attempt's
//! network log.

mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
const OP: &str = "operator:alice";

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn fetch(hosts: &[&str], methods: &[&str], credential: &str) -> PolicyPermission {
    PolicyPermission {
        target: PolicyPermissionTarget::Runtime.into(),
        action: "web:fetch".into(),
        hosts: strings(hosts),
        methods: strings(methods),
        credential: credential.into(),
        ..Default::default()
    }
}

async fn put_set(
    store: &Store,
    id: &str,
    permissions: Vec<PolicyPermission>,
) -> Result<PermissionSet, String> {
    store
        .put_permission_set(
            OP,
            &PutPermissionSetRequest {
                operation_id: format!("{id}-{}", Uuid::new_v4()),
                permission_set: Some(PermissionSet {
                    set_id: id.into(),
                    name: id.into(),
                    permissions,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .map_err(|error| error.to_string())
}

async fn report(
    store: &Store,
    host: &HostAuthority,
    harness: HarnessKind,
    profile: HarnessExecutionProfile,
) {
    store
        .report_host(
            host,
            &ReportHostRequest {
                sequence: 1,
                capacity: 4,
                available_slots: 4,
                readiness: HostReadiness::Ready.into(),
                harness_kind: harness.into(),
                execution_profile: Some(profile),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn task(store: &Store, tag: &str, harness: HarnessKind) -> String {
    task_with(store, tag, harness, "fetcher").await
}

async fn task_with(store: &Store, tag: &str, harness: HarnessKind, role: &str) -> String {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: tag.into(),
            instructions: "Fetch packages".into(),
            allowed_actions: strings(&["files:read", "files:write", "commands:execute"]),
            harness_kind: harness.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: format!("assign-{tag}"),
                role: role.into(),
                tag_id: tag.into(),
            },
        )
        .await
        .unwrap();
    store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                tag_id: tag.into(),
                session_id: tag.into(),
                operation_id: tag.into(),
                prompt: "Fetch packages".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .task_id
}

async fn claim(
    store: &Store,
    host: &HostAuthority,
    harness: HarnessKind,
    profile: &HarnessExecutionProfile,
) -> Option<Assignment> {
    store
        .claim_task_with_profile(
            host,
            &Uuid::new_v4().to_string(),
            &[],
            harness,
            &[],
            Some(profile),
        )
        .await
        .unwrap()
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap().with_execution_clock(|| NOW);

    // Validation names what is wrong.
    for (permission, needle) in [
        (fetch(&["http://pypi.org"], &[], ""), "only https://"),
        (
            fetch(&["https://pypi.org/simple"], &[], ""),
            "without a path",
        ),
        (fetch(&["https://api.*.github.com"], &[], ""), "first label"),
        (
            PolicyPermission {
                paths: strings(&["/repos"]),
                ..fetch(&[], &["GET"], "")
            },
            "need hosts",
        ),
        (fetch(&[], &["CONNECT"], ""), "is not one of"),
        (fetch(&[], &[], "github"), "needs hosts"),
        (
            PolicyPermission {
                action: "files:write".into(),
                ..fetch(&["https://pypi.org"], &[], "")
            },
            "takes no hosts",
        ),
        (
            PolicyPermission {
                target: PolicyPermissionTarget::Surface.into(),
                ..fetch(&["https://pypi.org"], &[], "")
            },
            "only runtime web:fetch permissions",
        ),
    ] {
        let error = put_set(&store, "invalid", vec![permission])
            .await
            .unwrap_err();
        assert!(error.contains(needle), "{error} lacks {needle}");
    }

    // Stored canonical; two grants of web:fetch with different scopes stay distinct.
    let set = put_set(
        &store,
        "fetch",
        vec![
            fetch(
                &["HTTPS://PyPI.org/", "https://files.pythonhosted.org:443"],
                &["head", "GET"],
                "",
            ),
            fetch(&["https://api.github.com"], &["GET"], "github"),
        ],
    )
    .await
    .unwrap();
    assert_eq!(set.permissions.len(), 2);
    assert!(set.permissions.iter().any(|p| p.hosts
        == strings(&["https://files.pythonhosted.org", "https://pypi.org"])
        && p.methods == strings(&["GET", "HEAD"])));
    store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "fetcher-role".into(),
                role: Some(Role {
                    role_id: "fetcher".into(),
                    name: "fetcher".into(),
                    purpose: "Fetch packages".into(),
                    permission_set_ids: strings(&["fetch"]),
                    status: RoleStatus::Active.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // Claude Code cannot force its traffic through the egress proxy.
    let claude = support::register_host(&store, "claude").await;
    let unsandboxed = HarnessExecutionProfile {
        allow_unsandboxed_commands: true,
        network_credentials: strings(&["github"]),
        ..Default::default()
    };
    report(
        &store,
        &claude,
        HarnessKind::ClaudeCode,
        unsandboxed.clone(),
    )
    .await;
    let waiting = task(&store, "claude-tag", HarnessKind::ClaudeCode).await;
    assert!(
        claim(&store, &claude, HarnessKind::ClaudeCode, &unsandboxed)
            .await
            .is_none()
    );
    let diagnosis = store.diagnose_task_placement(&waiting).await.unwrap();
    assert_eq!(diagnosis.requirement, "network-scope");
    assert!(
        diagnosis
            .summary
            .contains("Claude Code's sandbox cannot authenticate to SuperTag's egress proxy"),
        "{}",
        diagnosis.summary
    );

    // A Codex host without the credential waits; one with it claims the Task.
    let bare = support::register_host(&store, "codex-bare").await;
    let without = HarnessExecutionProfile::default();
    report(&store, &bare, HarnessKind::Codex, without.clone()).await;
    let scoped = task(&store, "codex-tag", HarnessKind::Codex).await;
    let accepted = store.get_task(&scoped).await.unwrap();
    assert!(accepted.allowed_actions.contains(&"web:fetch".to_owned()));
    let network = accepted
        .policy_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.runtime_authority.as_ref())
        .and_then(|authority| authority.network.clone())
        .unwrap();
    assert!(!network.any_origin);
    assert_eq!(network.rules.len(), 2);
    assert!(
        claim(&store, &bare, HarnessKind::Codex, &without)
            .await
            .is_none()
    );
    let diagnosis = store.diagnose_task_placement(&scoped).await.unwrap();
    assert_eq!(diagnosis.requirement, "network-scope");
    assert!(
        diagnosis.summary.contains("no network credential github"),
        "{}",
        diagnosis.summary
    );
    let codex = support::register_host(&store, "codex").await;
    let with = HarnessExecutionProfile {
        network_credentials: strings(&["github"]),
        ..Default::default()
    };
    report(&store, &codex, HarnessKind::Codex, with.clone()).await;
    let assignment = claim(&store, &codex, HarnessKind::Codex, &with)
        .await
        .unwrap();
    assert_eq!(assignment.task.as_ref().unwrap().task_id, scoped);

    // Only the owning host records the Attempt's network log; a later report replaces it.
    let request = |allowed: u64| ReportNetworkLogRequest {
        log: Some(NetworkLog {
            requests: vec![NetworkRequestRecord {
                at_ms: NOW,
                method: "GET".into(),
                origin: "https://api.github.com".into(),
                path: "/repos".into(),
                allowed: true,
                status: 200,
                credential: "github".into(),
                ..Default::default()
            }],
            allowed,
            ..Default::default()
        }),
    };
    assert!(
        store
            .report_network_log(
                &supertag_control_plane::AttemptAccess::new(
                    &bare,
                    &InspectAttemptRequest {
                        task_id: scoped.clone(),
                        attempt_id: assignment.attempt_id.clone(),
                        lease_token: assignment.lease_token.clone(),
                    }
                ),
                &request(1)
            )
            .await
            .is_err()
    );
    let mut invalid = request(0);
    assert!(
        store
            .report_network_log(
                &supertag_control_plane::AttemptAccess::new(
                    &codex,
                    &InspectAttemptRequest {
                        task_id: scoped.clone(),
                        attempt_id: assignment.attempt_id.clone(),
                        lease_token: assignment.lease_token.clone(),
                    }
                ),
                &invalid
            )
            .await
            .is_err()
    );
    invalid.log.as_mut().unwrap().allowed = 1;
    invalid.log.as_mut().unwrap().requests[0].path = "/a\nb".into();
    assert!(
        store
            .report_network_log(
                &supertag_control_plane::AttemptAccess::new(
                    &codex,
                    &InspectAttemptRequest {
                        task_id: scoped.clone(),
                        attempt_id: assignment.attempt_id.clone(),
                        lease_token: assignment.lease_token.clone(),
                    }
                ),
                &invalid
            )
            .await
            .is_err()
    );
    store
        .report_network_log(
            &supertag_control_plane::AttemptAccess::new(
                &codex,
                &InspectAttemptRequest {
                    task_id: scoped.clone(),
                    attempt_id: assignment.attempt_id.clone(),
                    lease_token: assignment.lease_token.clone(),
                },
            ),
            &request(1),
        )
        .await
        .unwrap();
    store
        .report_network_log(
            &supertag_control_plane::AttemptAccess::new(
                &codex,
                &InspectAttemptRequest {
                    task_id: scoped.clone(),
                    attempt_id: assignment.attempt_id.clone(),
                    lease_token: assignment.lease_token.clone(),
                },
            ),
            &request(7),
        )
        .await
        .unwrap();
    let logs = store.get_task(&scoped).await.unwrap().network_logs;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].attempt_id, assignment.attempt_id);
    let log = logs[0].log.as_ref().unwrap();
    assert_eq!((log.allowed, log.requests.len()), (7, 1));
    assert_eq!(log.requests[0].credential, "github");
    // The Tag details view lists the Tag's logs, newest Task Attempt first; other Tags have none.
    let listed = store
        .list_network_logs(&ListNetworkLogsRequest {
            tag_id: "codex-tag".into(),
            limit: 0,
        })
        .await
        .unwrap();
    assert_eq!(listed.logs.len(), 1);
    assert_eq!(listed.logs[0].task_id, scoped);
    assert_eq!(listed.logs[0].log.as_ref().unwrap().allowed, 7);
    let other = store
        .list_network_logs(&ListNetworkLogsRequest {
            tag_id: "claude-tag".into(),
            limit: 5,
        })
        .await
        .unwrap();
    assert!(other.logs.is_empty());

    // A Tag's own web:fetch allows every origin; only the credential binding stays.
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "codex-open".into(),
            instructions: "Fetch".into(),
            allowed_actions: strings(&[
                "files:read",
                "files:write",
                "commands:execute",
                "web:fetch",
            ]),
            harness_kind: HarnessKind::Codex.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign-open".into(),
                role: "fetcher".into(),
                tag_id: "codex-open".into(),
            },
        )
        .await
        .unwrap();
    let open = store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                tag_id: "codex-open".into(),
                session_id: "open".into(),
                operation_id: "open".into(),
                prompt: "Fetch".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let network = open
        .policy_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.runtime_authority.as_ref())
        .and_then(|authority| authority.network.clone())
        .unwrap();
    assert!(network.any_origin);
    assert_eq!(network.rules.len(), 1);
    assert_eq!(network.rules[0].credential, "github");
    // Without credentials, Claude Code applies a scope where its own sandbox runs.
    put_set(
        &store,
        "pypi",
        vec![fetch(
            &["https://pypi.org", "https://*.pythonhosted.org"],
            &["GET"],
            "",
        )],
    )
    .await
    .unwrap();
    store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "pypi-role".into(),
                role: Some(Role {
                    role_id: "pypi".into(),
                    name: "pypi".into(),
                    purpose: "Install packages".into(),
                    permission_set_ids: strings(&["pypi"]),
                    status: RoleStatus::Active.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let packages = task_with(&store, "claude-pypi", HarnessKind::ClaudeCode, "pypi").await;
    assert!(
        claim(&store, &claude, HarnessKind::ClaudeCode, &unsandboxed)
            .await
            .is_none()
    );
    let diagnosis = store.diagnose_task_placement(&packages).await.unwrap();
    assert_eq!(diagnosis.requirement, "network-scope");
    assert!(
        diagnosis
            .summary
            .contains("cannot run Claude Code's sandbox"),
        "{}",
        diagnosis.summary
    );
    let sandboxed_claude = support::register_host(&store, "claude-sandboxed").await;
    let sandboxed = HarnessExecutionProfile {
        allow_unsandboxed_commands: true,
        network_sandbox: true,
        command_sandbox: false,
        unverified_workspace_provider: false,
        volumes: vec![],
        remote_egress_relay: false,
        capabilities: vec![],
        ..Default::default()
    };
    report(
        &store,
        &sandboxed_claude,
        HarnessKind::ClaudeCode,
        sandboxed.clone(),
    )
    .await;
    let claimed = claim(
        &store,
        &sandboxed_claude,
        HarnessKind::ClaudeCode,
        &sandboxed,
    )
    .await
    .unwrap();
    assert_eq!(claimed.task.unwrap().task_id, packages);

    // A Tag write that adds a scope its harness can never enforce is refused when it is written,
    // and a Tag reports what its harness cannot honor.
    let holding = |tag: &str, harness: HarnessKind| PutTagRequest {
        tag_id: tag.into(),
        instructions: "Fetch packages".into(),
        allowed_actions: strings(&["files:read"]),
        harness_kind: harness.into(),
        permission_sets: Some(PolicySetReferences {
            ids: strings(&["fetch"]),
        }),
        ..Default::default()
    };
    let refused = store
        .put_tag_spec(holding("creds-claude", HarnessKind::ClaudeCode))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("cannot carry network credentials (github)"),
        "{refused}"
    );
    let codex = store
        .put_tag_spec(holding("creds-codex", HarnessKind::Codex))
        .await
        .unwrap();
    let support = codex.harness_support.unwrap();
    assert_eq!(support.harness_kind(), HarnessKind::Codex);
    assert!(
        support
            .gaps
            .iter()
            .all(|gap| !gap.capability.starts_with("network-scope")),
        "{support:?}"
    );
    // Through a Role assigned later, the gap shows on read, and an unrelated write still works.
    task_with(&store, "creds-opencode", HarnessKind::Opencode, "fetcher").await;
    let tag = store.get_tag("creds-opencode").await.unwrap();
    let support = store.harness_support(&tag).await.unwrap().unwrap();
    let gap = support
        .gaps
        .iter()
        .find(|gap| gap.capability == "network-scope")
        .unwrap_or_else(|| panic!("{support:?}"));
    assert_eq!(
        (
            gap.class.as_str(),
            gap.effect.as_str(),
            gap.setting.as_str()
        ),
        ("security", "refused", "Permission Sets fetch")
    );
    assert!(
        support
            .gaps
            .iter()
            .any(|gap| gap.capability == "live-input")
    );
    store
        .put_tag_spec(PutTagRequest {
            instructions: "Fetch more packages".into(),
            ..holding("creds-opencode", HarnessKind::Opencode)
        })
        .await
        .map(|_| ())
        .unwrap_or_else(|error| {
            // Holding the set itself adds nothing the Role did not already add.
            panic!("{error}")
        });
    store.close().await;
}

#[tokio::test]
async fn sqlite_network_scope_contract() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("network.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_network_scope_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_network_scope_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL network scope contract failed");
}
