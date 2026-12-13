//! Shared pools, recovery and metering on the real claim and usage paths.
mod support;

use sqlx::{Connection, Executor};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:limits";
const DAY: i64 = 86_400_000;

fn rule(resource: &str, limit: u64, unit: &str, period: &str, reserve: u64) -> ResourceLimit {
    ResourceLimit {
        resource: resource.into(),
        limit,
        unit: unit.into(),
        period: period.into(),
        reserve,
    }
}

fn put(id: &str, resources: Vec<ResourceLimit>, organization: bool) -> PutResourceSetRequest {
    PutResourceSetRequest {
        operation_id: Uuid::new_v4().to_string(),
        resource_set: Some(ResourceSet {
            set_id: id.into(),
            resources,
            organization,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn refs(ids: &[&str]) -> Option<PolicySetReferences> {
    Some(PolicySetReferences {
        ids: ids.iter().map(|id| id.to_string()).collect(),
    })
}

fn tag(id: &str, resource_sets: Option<PolicySetReferences>) -> PutTagRequest {
    PutTagRequest {
        tag_id: id.into(),
        resource_sets,
        instructions: "Review a patch".into(),
        ..Default::default()
    }
}

async fn queue(store: &Store, tag_id: &str, session: &str) -> Task {
    store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                tag_id: tag_id.into(),
                session_id: session.into(),
                operation_id: session.into(),
                prompt: "Review".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn report(store: &Store, id: &str) -> ResourceUsage {
    store
        .get_resource_usage(
            OP,
            &GetResourceUsageRequest {
                set_id: id.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn claim(store: &Store, host: &HostAuthority) -> Option<Assignment> {
    store
        .claim_task(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
}

async fn start(store: &Store, host: &HostAuthority, claim: &Assignment) -> AttemptAccess {
    let task_id = claim.task.as_ref().unwrap().task_id.clone();
    store
        .start_task(
            host,
            &StartTaskRequest {
                task_id: task_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    AttemptAccess::new(
        host,
        &InspectAttemptRequest {
            task_id,
            attempt_id: claim.attempt_id.clone(),
            lease_token: claim.lease_token.clone(),
        },
    )
}

async fn finish(store: &Store, host: &HostAuthority, claim: &Assignment) {
    store
        .finish_task(
            host,
            &FinishTaskRequest {
                task_id: claim.task.as_ref().unwrap().task_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
                succeeded: true,
                result: "Reviewed".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn catalog(store: &Store) {
    let info = store.server_info().await.unwrap();
    assert!(info.capabilities.iter().any(|cap| cap == "resource-sets"));
    let request = put(
        "workers",
        vec![rule("execution.concurrent", 1, "count", "", 0)],
        false,
    );
    assert!(matches!(
        store.put_resource_set("user:alice", &request).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        store
            .get_resource_usage("host:worker", &GetResourceUsageRequest::default())
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let pool = store.put_resource_set(OP, &request).await.unwrap();
    assert_eq!(pool, store.put_resource_set(OP, &request).await.unwrap());
    assert_eq!(pool.revision, 1);
    let mut conflict = request.clone();
    conflict.resource_set.as_mut().unwrap().organization = true;
    assert!(matches!(
        store.put_resource_set(OP, &conflict).await,
        Err(StoreError::Conflict(_))
    ));
    conflict.operation_id = "no-revision".into();
    assert!(matches!(
        store.put_resource_set(OP, &conflict).await,
        Err(StoreError::Conflict(_))
    ));
    assert!(
        store
            .put_tag_spec(tag("bad", refs(&["absent"])))
            .await
            .is_err()
    );
    store
        .put_tag_spec(tag("alpha", refs(&["workers", "workers"])))
        .await
        .unwrap();
    assert_eq!(
        store
            .put_tag_spec(tag("alpha", None))
            .await
            .unwrap()
            .resource_set_ids,
        ["workers"]
    );
    store.put_tag_spec(tag("beta", None)).await.unwrap();
    let delete = DeletePolicyResourceRequest {
        operation_id: "delete".into(),
        reference: "workers".into(),
        expected_revision: 1,
        ..Default::default()
    };
    assert!(matches!(
        store.delete_resource_set(OP, &delete).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let mut role = store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "create-role".into(),
                role: Some(Role {
                    role_id: "reviewer".into(),
                    purpose: "Review".into(),
                    resource_sets: Some(ResourceSetReferences {
                        ids: vec!["workers".into()],
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // Older clients cannot silently strip a binding when editing an unrelated field.
    role.resource_sets = None;
    let changed = store
        .put_role(
            OP,
            &PutRoleRequest {
                operation_id: "edit-role".into(),
                expected_revision: Some(role.revision),
                role: Some(role),
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.resource_sets.unwrap().ids, ["workers"]);
    store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "assign".into(),
                tag_id: "alpha".into(),
                role: "reviewer".into(),
            },
        )
        .await
        .unwrap();
    for (id, parent, members, sets) in [
        ("research", "", vec!["beta".into()], vec![]),
        ("engineering", "", vec![], vec!["workers".into()]),
        ("backend", "engineering", vec![], vec![]),
        (
            "review",
            "backend",
            vec!["beta".into(), "alpha".into()],
            vec![],
        ),
    ] {
        store
            .create_team(
                OP,
                &CreateTeamRequest {
                    operation_id: format!("team-{id}"),
                    team_id: id.into(),
                    name: id.into(),
                    parent: parent.into(),
                    member_tag_ids: members,
                    resource_set_ids: sets,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    // A home Team with no limit does not displace constraints from other memberships.
    let mut beta = tag("beta", None);
    beta.home_team = Some("research".into());
    assert_eq!(
        store.put_tag_spec(beta).await.unwrap().home_team,
        "research"
    );
}

async fn occupancy(
    store: &Store,
    peer: &Store,
    clock: &AtomicI64,
    a: &HostAuthority,
    b: &HostAuthority,
) {
    queue(store, "alpha", "one").await;
    let waiting = queue(store, "beta", "two").await;
    // Separate connections race for the last slot. The direct, Role and ancestor paths
    // consume one unit together. A human-initiated Task has no exemption.
    let (left, right, view) = tokio::join!(
        store.claim_task(a, "left"),
        peer.claim_task(b, "right"),
        report(peer, "workers")
    );
    assert_eq!(
        view.balances[0].held,
        view.entries.iter().map(|e| e.held).sum::<u64>()
    );
    let (winner, operation, first) = match (left.unwrap(), right.unwrap()) {
        (Some(c), None) => (a, "left", c),
        (None, Some(c)) => (b, "right", c),
        _ => panic!("exactly one claimant must win"),
    };
    assert_eq!(
        store
            .claim_task(winner, operation)
            .await
            .unwrap()
            .unwrap()
            .attempt_id,
        first.attempt_id
    );
    let usage = report(peer, "workers").await;
    assert_eq!(usage.entries.len(), 2);
    assert_eq!(usage.entries[0].task_id, waiting.task_id);
    assert!(usage.entries[0].attempt_id.is_empty());
    assert_eq!(usage.entries[0].blocked_by.as_ref().unwrap().held, 1);
    assert_eq!(usage.entries[1].attempt_id, first.attempt_id);
    assert_eq!(usage.balances[0].held, 1);
    assert_eq!(
        store
            .diagnose_task_placement(&waiting.task_id)
            .await
            .unwrap()
            .requirement,
        "resource-set"
    );
    // Work outside the hierarchy can still pass.
    store.put_tag_spec(tag("free", None)).await.unwrap();
    queue(store, "free", "free-run").await;
    let free = claim(peer, b).await.unwrap();
    assert_eq!(free.task.as_ref().unwrap().tag_id, "free");
    start(peer, b, &free).await;
    finish(peer, b, &free).await;
    // The unstarted lease expires. A replacement holds its own reservation.
    clock.fetch_add(31_000, Ordering::SeqCst);
    let replacement = claim(store, a).await.unwrap();
    assert_ne!(first.attempt_id, replacement.attempt_id);
    let history = report(store, "workers").await;
    assert_eq!(history.entries.len(), 3);
    assert_eq!(history.entries[2].held, 0);
    start(store, a, &replacement).await;
    clock.fetch_add(600_000, Ordering::SeqCst);
    store.sweep_expired_attempts().await.unwrap();
    assert!(claim(peer, b).await.is_none());
    assert_eq!(report(store, "workers").await.balances[0].held, 1);
    store
        .resolve_attempt(
            OP,
            &ResolveAttemptRequest {
                operation_id: "resolve".into(),
                task_id: replacement.task.unwrap().task_id,
                attempt_id: replacement.attempt_id,
                decision: AttemptDecision::Failed.into(),
                confirmed_stopped: true,
                evidence: "Host confirmed shutdown".into(),
            },
        )
        .await
        .unwrap();
    let last = claim(peer, b).await.unwrap();
    assert_eq!(last.task.as_ref().unwrap().task_id, waiting.task_id);
    start(peer, b, &last).await;
    store.cancel_task(&waiting.task_id).await.unwrap();
    assert_eq!(report(store, "workers").await.balances[0].held, 1);
    finish(peer, b, &last).await;
    let usage = report(store, "workers").await;
    assert_eq!(usage.balances[0].held, 0);
    assert_eq!(usage.entries.len(), 4);
    assert_eq!(
        usage
            .entries
            .iter()
            .filter(|e| e.blocked_by.is_some())
            .count(),
        1
    );
}

// A Role alone can attach a pool. Removing an assignment affects the next claim and
// leaves the old claim in the pool, even if the holder no longer has the Role.
async fn role_changes(store: &Store, a: &HostAuthority, b: &HostAuthority) {
    store.put_tag_spec(tag("guest", None)).await.unwrap();
    let assignment = store
        .assign_role(
            OP,
            &AssignRoleRequest {
                operation_id: "guest-assignment".into(),
                tag_id: "guest".into(),
                role: "reviewer".into(),
            },
        )
        .await
        .unwrap();
    queue(store, "guest", "review-one").await;
    let first = claim(store, a).await.unwrap();
    start(store, a, &first).await;
    let second = queue(store, "guest", "review-two").await;
    assert!(claim(store, b).await.is_none());
    store
        .deactivate_role_assignment(
            OP,
            &DeactivateRoleAssignmentRequest {
                operation_id: "retire-guest-assignment".into(),
                assignment_id: assignment.assignment_id,
                expected_revision: assignment.revision,
            },
        )
        .await
        .unwrap();
    let next = claim(store, b).await.unwrap();
    assert_eq!(next.task.as_ref().unwrap().task_id, second.task_id);
    let usage = report(store, "workers").await;
    assert_eq!(usage.balances[0].held, 1);
    assert_eq!(usage.entries[1].attempt_id, first.attempt_id);
    assert!(
        !usage
            .entries
            .iter()
            .any(|e| e.attempt_id == next.attempt_id)
    );
    start(store, b, &next).await;
    finish(store, b, &next).await;
    finish(store, a, &first).await;
    assert_eq!(report(store, "workers").await.balances[0].held, 0);
}

// A denied allocation must leave every other pool untouched. A removed pool retains its
// receipts, even if the same ID later becomes active again.
async fn multiple_pools(store: &Store, host: &HostAuthority) {
    let starts = rule("execution.starts", 1, "count", "", 0);
    let cap = put("starts", vec![starts.clone()], false);
    store.put_resource_set(OP, &cap).await.unwrap();
    store
        .put_resource_set(
            OP,
            &put(
                "slots",
                vec![rule("execution.concurrent", 1, "count", "", 0)],
                false,
            ),
        )
        .await
        .unwrap();
    store
        .put_tag_spec(tag("metered", refs(&["slots", "starts"])))
        .await
        .unwrap();
    queue(store, "metered", "metered-first").await;
    queue(store, "metered", "metered-second").await;
    let first = claim(store, host).await.unwrap();
    start(store, host, &first).await;
    finish(store, host, &first).await;
    assert!(claim(store, host).await.is_none());
    let slots = report(store, "slots").await;
    assert_eq!(slots.entries.len(), 1);
    assert_eq!(slots.balances[0].held, 0);
    assert_eq!(report(store, "starts").await.balances[0].used, 1);

    store
        .put_tag_spec(tag("metered", refs(&["slots"])))
        .await
        .unwrap();
    let mut delete = DeletePolicyResourceRequest {
        operation_id: "remove-starts".into(),
        reference: "starts".into(),
        expected_revision: 1,
        dry_run: true,
    };
    store.delete_resource_set(OP, &delete).await.unwrap();
    assert_eq!(
        store.get_resource_set(OP, "starts").await.unwrap().revision,
        1
    );
    delete.dry_run = false;
    store.delete_resource_set(OP, &delete).await.unwrap();
    let previous = report(store, "starts").await;
    assert!(previous.balances.is_empty());
    assert_eq!(previous.entries[1].attempt_id, first.attempt_id);
    assert_eq!(previous.entries[0].blocked_by.as_ref().unwrap().used, 1);
    let mut restore = put("starts", vec![starts], false);
    let restored = store.put_resource_set(OP, &restore).await.unwrap();
    assert_eq!(restored.revision, 2);
    store
        .put_tag_spec(tag("metered", refs(&["slots", "starts"])))
        .await
        .unwrap();
    assert!(claim(store, host).await.is_none());
    restore.operation_id = "increase".into();
    restore.expected_revision = Some(2);
    restore.resource_set.as_mut().unwrap().resources[0].limit = 2;
    store.put_resource_set(OP, &restore).await.unwrap();
    let next = claim(store, host).await.unwrap();
    start(store, host, &next).await;
    finish(store, host, &next).await;
    assert_eq!(report(store, "starts").await.balances[0].used, 2);
}

async fn metering(store: &Store, clock: &AtomicI64, host: &HostAuthority) {
    let limits = vec![
        rule("tokens.total", 100, "tokens", "daily", 60),
        rule("tokens.input", 100, "tokens", "daily", 20),
        rule("tokens.output", 100, "tokens", "daily", 10),
        rule("inference.spend", 100, "USD", "daily", 40),
        rule("inference.spend", 100, "EUR", "daily", 40),
        rule("execution.starts", 2, "count", "hourly", 0),
    ];
    queue(store, "free", "first").await;
    queue(store, "free", "second").await;
    let queued = queue(store, "free", "third").await;
    // Previously queued work checks the new organization-wide pool at claim.
    store
        .put_resource_set(OP, &put("global", limits.clone(), true))
        .await
        .unwrap();
    let first = claim(store, host).await.unwrap();
    let access = start(store, host, &first).await;
    assert!(claim(store, host).await.is_none());
    let mut usage = ReportAttemptUsageRequest {
        sequence: 1,
        native_usage: Some(NativeTokenUsage {
            input_tokens: 10,
            output_tokens: 5,
            ..Default::default()
        }),
        amount_minor: Some(18),
        currency: Some("USD".into()),
        estimated: true,
    };
    store.report_attempt_usage(&access, &usage).await.unwrap();
    store.report_attempt_usage(&access, &usage).await.unwrap();
    let balance = |r: &ResourceUsage, meter: &str, unit: &str| {
        let b = r
            .balances
            .iter()
            .find(|b| {
                let rule = b.rule.as_ref().unwrap();
                rule.resource == meter && rule.unit == unit
            })
            .unwrap();
        (b.used, b.held)
    };
    let live = report(store, "global").await;
    assert_eq!(
        live.entries
            .iter()
            .filter(|e| e.blocked_by.is_none())
            .count(),
        6
    );
    assert_eq!(
        live.entries
            .iter()
            .filter(|e| e.blocked_by.is_some())
            .count(),
        2
    );
    assert_eq!(balance(&live, "tokens.total", "tokens"), (15, 45));
    assert_eq!(balance(&live, "inference.spend", "USD"), (18, 22));
    assert_eq!(balance(&live, "inference.spend", "EUR"), (0, 40));
    usage.amount_minor = Some(19);
    assert!(matches!(
        store.report_attempt_usage(&access, &usage).await,
        Err(StoreError::Conflict(_))
    ));
    usage.sequence = 2;
    usage.estimated = false;
    usage.native_usage.as_mut().unwrap().total_tokens = Some(30);
    store.report_attempt_usage(&access, &usage).await.unwrap();
    finish(store, host, &first).await;
    let settled = report(store, "global").await;
    assert_eq!(balance(&settled, "tokens.total", "tokens"), (30, 0));
    assert_eq!(balance(&settled, "tokens.input", "tokens"), (10, 0));
    assert_eq!(balance(&settled, "tokens.output", "tokens"), (5, 0));
    assert_eq!(balance(&settled, "inference.spend", "USD"), (19, 0));
    assert_eq!(balance(&settled, "inference.spend", "EUR"), (40, 0));
    assert!(
        settled
            .entries
            .iter()
            .any(|e| e.estimated && e.observed.is_none())
    );
    let second = claim(store, host).await.unwrap();
    let access = start(store, host, &second).await;
    store
        .report_attempt_usage(
            &access,
            &ReportAttemptUsageRequest {
                sequence: 1,
                amount_minor: Some(90),
                currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(store, host, &second).await;
    let final_usage = report(store, "global").await;
    assert_eq!(balance(&final_usage, "inference.spend", "USD"), (109, 0));
    assert_eq!(balance(&final_usage, "tokens.total", "tokens"), (90, 0));
    assert_eq!(balance(&final_usage, "execution.starts", "count"), (2, 0));
    assert!(claim(store, host).await.is_none());
    clock.fetch_add(3_600_000, Ordering::SeqCst);
    assert_eq!(
        balance(&report(store, "global").await, "execution.starts", "count"),
        (0, 0)
    );
    assert!(claim(store, host).await.is_none());
    let diagnosis = store
        .diagnose_task_placement(&queued.task_id)
        .await
        .unwrap();
    assert_eq!(diagnosis.requirement, "resource-set");
    assert!(
        diagnosis
            .summary
            .contains("inference.spend, EUR minor units")
    );
    assert!(diagnosis.summary.contains("20 available, 40 needed"));
    // Revisions share usage, including when a limit is raised.
    let mut edit = put("global", limits, true);
    edit.expected_revision = Some(1);
    edit.resource_set.as_mut().unwrap().resources[0].limit = 150;
    store.put_resource_set(OP, &edit).await.unwrap();
    assert!(claim(store, host).await.is_none());
    clock.fetch_add(DAY, Ordering::SeqCst);
    let third = claim(store, host).await.unwrap();
    let mut page = GetResourceUsageRequest {
        set_id: "global".into(),
        limit: 6,
        ..Default::default()
    };
    let latest = store.get_resource_usage(OP, &page).await.unwrap();
    assert_eq!(latest.entries.len(), 6);
    assert!(
        latest
            .entries
            .iter()
            .all(|e| e.revision == 2 && e.attempt_id == third.attempt_id)
    );
    assert_eq!(balance(&latest, "inference.spend", "USD"), (0, 40));
    page.cursor = latest.next_cursor;
    let mut previous = vec![];
    while !page.cursor.is_empty() {
        let older = store.get_resource_usage(OP, &page).await.unwrap();
        previous.extend(older.entries);
        page.cursor = older.next_cursor;
    }
    assert!(
        previous
            .iter()
            .any(|e| e.revision == 2 && e.blocked_by.is_some())
    );
    let granted = previous
        .iter()
        .filter(|e| e.blocked_by.is_none())
        .collect::<Vec<_>>();
    assert_eq!(granted.len(), 12);
    assert!(
        granted[..6]
            .iter()
            .all(|e| e.revision == 1 && e.attempt_id == second.attempt_id)
    );
    assert!(
        granted[6..]
            .iter()
            .all(|e| e.revision == 1 && e.attempt_id == first.attempt_id)
    );

    // Losing an unstarted lease returns the estimate but still consumes one start.
    clock.fetch_add(31_000, Ordering::SeqCst);
    store.sweep_expired_attempts().await.unwrap();
    let expired = report(store, "global").await;
    assert_eq!(balance(&expired, "tokens.total", "tokens"), (0, 0));
    assert_eq!(balance(&expired, "execution.starts", "count"), (1, 0));
    let retry = claim(store, host).await.unwrap();
    let access = start(store, host, &retry).await;
    store
        .report_attempt_usage(
            &access,
            &ReportAttemptUsageRequest {
                sequence: 1,
                amount_minor: Some(5),
                currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    clock.fetch_add(600_000, Ordering::SeqCst);
    store.sweep_expired_attempts().await.unwrap();
    assert_eq!(
        balance(&report(store, "global").await, "inference.spend", "USD"),
        (5, 35)
    );
    store
        .resolve_attempt(
            OP,
            &ResolveAttemptRequest {
                operation_id: "resolve-metered".into(),
                task_id: retry.task.unwrap().task_id,
                attempt_id: retry.attempt_id.clone(),
                decision: AttemptDecision::Failed.into(),
                confirmed_stopped: true,
                evidence: "Lost host stopped".into(),
            },
        )
        .await
        .unwrap();
    let interrupted = report(store, "global").await;
    assert_eq!(balance(&interrupted, "inference.spend", "USD"), (40, 0));
    assert!(
        interrupted
            .entries
            .iter()
            .any(|e| e.attempt_id == retry.attempt_id
                && e.observed == Some(5)
                && e.used == 40
                && e.estimated)
    );
}

async fn contract(url: String) {
    let clock = Arc::new(AtomicI64::new(20_000 * DAY));
    let open = |store: Store| {
        let time = clock.clone();
        store.with_execution_clock(move || time.load(Ordering::SeqCst))
    };
    let store = open(Store::open(&url).await.unwrap());
    let peer = open(Store::open(&url).await.unwrap());
    let a = support::register_host(&store, "east").await;
    let b = support::register_host(&peer, "west").await;
    catalog(&store).await;
    occupancy(&store, &peer, &clock, &a, &b).await;
    role_changes(&store, &a, &b).await;
    peer.close().await;
    multiple_pools(&store, &a).await;
    store.close().await;
    let store = open(Store::open(&url).await.unwrap());
    assert_eq!(report(&store, "starts").await.balances[0].used, 2);
    metering(&store, &clock, &a).await;
    store.close().await;
}

#[tokio::test]
async fn sqlite_resource_sets_contract() {
    let directory = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("resource-sets.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
async fn postgres_resource_sets_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_resource_sets_{}", Uuid::new_v4().simple());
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
    result.expect("PostgreSQL resource set contract failed");
}
