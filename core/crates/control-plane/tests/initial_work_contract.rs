//! An operator's plan starts a Project's initial Work Session as the first owner Run starts: once,
//! for exactly the Project it names, through the ordinary checks, and never at the owner's cost.
mod support;

use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Connection;
use supertag_control_plane::{AttemptCall, HostAuthority, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OP: &str = "operator:alice";
const NOW: i64 = 1_893_456_000_000;
const BASE: &str = "1111111111111111111111111111111111111111";
const OUTCOME: &str = "Ship the redesign";

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

struct Plans {
    _root: tempfile::TempDir,
    directory: PathBuf,
}

impl Plans {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let directory = std::fs::canonicalize(root.path()).unwrap().join("plans");
        std::fs::create_dir(&directory).unwrap();
        mode(&directory, 0o700);
        Self {
            _root: root,
            directory,
        }
    }

    fn file(&self, project: &str) -> PathBuf {
        self.directory.join(format!("{}.json", sha256(project)))
    }

    fn write(&self, project: &str, plan: &Value) {
        let file = self.file(project);
        std::fs::write(&file, plan.to_string()).unwrap();
        mode(&file, 0o600);
    }
}

fn plan(project: &str) -> Value {
    json!({
        "version": 1, "project": project, "tag": "lead", "host": "codex-host",
        "workspace": "repo", "base": BASE, "outcome_sha256": sha256(OUTCOME),
        "harness": "claude-code", "instruction": "Build the first part",
    })
}

async fn host(store: &Store, id: &str, harness: HarnessKind) -> HostAuthority {
    let host = support::register_host(store, id).await;
    store
        .report_host(
            &host,
            &ReportHostRequest {
                sequence: 1,
                capacity: 4,
                available_slots: 4,
                readiness: HostReadiness::Ready as i32,
                harness_kind: harness as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    host
}

async fn lead(store: &Store) {
    store
        .put_tag_configured(
            "lead",
            "Integrate",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                ..Default::default()
            }),
            HarnessKind::Codex,
        )
        .await
        .unwrap();
}

async fn project(store: &Store, id: &str) -> Project {
    store
        .create_project(
            OP,
            &CreateProjectRequest {
                operation_id: id.into(),
                project_id: id.into(),
                owner_tag_id: "lead".into(),
                outcome: OUTCOME.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn claim(store: &Store, host: &HostAuthority, harness: HarnessKind) -> StartRunRequest {
    let assignment = store
        .claim_run_for_host(host, &Uuid::new_v4().to_string(), &["repo".into()], harness)
        .await
        .unwrap()
        .expect("a queued Run");
    StartRunRequest {
        run_id: assignment.run.unwrap().run_id,
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    }
}

async fn beneath(store: &Store, session: &str) -> Vec<WorkSession> {
    store
        .list_work_sessions(
            OP,
            &ListWorkSessionsRequest {
                parent_tag_id: "lead".into(),
                parent_session_id: session.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .work_sessions
}

async fn contract(url: String) {
    let plain = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW);
    let codex = host(&plain, "codex-host", HarnessKind::Codex).await;
    let claude = host(&plain, "claude-host", HarnessKind::ClaudeCode).await;
    lead(&plain).await;
    let plans = Plans::new();
    let store = plain.clone().with_initial_work_dir(&plans.directory);

    let launch = project(&store, "launch").await;
    let owner = claim(&store, &codex, HarnessKind::Codex).await;
    assert_eq!(owner.run_id, launch.starting_run_id);

    // Without a plan, or without the directory configured, the owner just starts.
    store.start_run(&codex, &owner).await.unwrap();
    plans.write("launch", &plan("launch"));
    plain.start_run(&codex, &owner).await.unwrap();
    assert!(beneath(&store, &launch.session_id).await.is_empty());

    // A plan that differs in anything starts nothing, and the owner starts all the same.
    for (key, value) in [
        ("version", json!(2)),
        ("project", json!("other")),
        ("tag", json!("other")),
        ("host", json!("claude-host")),
        ("workspace", json!("other")),
        ("base", json!("2".repeat(40))),
        ("outcome_sha256", json!(sha256("Another outcome"))),
        ("harness", json!("codex")),
        ("instruction", json!("")),
        ("instruction", json!("x".repeat(8_001))),
        ("extra", json!(true)),
    ] {
        let mut changed = plan("launch");
        changed[key] = value;
        plans.write("launch", &changed);
        let started = store.start_run(&codex, &owner).await.unwrap();
        assert!(!started.attempt_credential.is_empty());
        assert!(
            beneath(&store, &launch.session_id).await.is_empty(),
            "{key}"
        );
    }

    // So does one whose file or directory others could have written.
    plans.write("launch", &plan("launch"));
    let file = plans.file("launch");
    mode(&file, 0o644);
    store.start_run(&codex, &owner).await.unwrap();
    mode(&file, 0o600);
    mode(&plans.directory, 0o755);
    store.start_run(&codex, &owner).await.unwrap();
    mode(&plans.directory, 0o700);
    let moved = plans.directory.join("moved.json");
    std::fs::rename(&file, &moved).unwrap();
    symlink(&moved, &file).unwrap();
    store.start_run(&codex, &owner).await.unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(beneath(&store, &launch.session_id).await.is_empty());

    // Neither does one for a Project that no create request made: a chat thread's records no
    // creator, and a delegated one names the delegation.
    plans.write("launch", &plan("launch"));
    for creator in ["", "operator:delegation"] {
        created_by(&url, creator).await;
        store.start_run(&codex, &owner).await.unwrap();
        assert!(beneath(&store, &launch.session_id).await.is_empty());
    }
    created_by(&url, OP).await;

    // The exact plan starts one Work Session on Claude Code, beneath the owner's Run.
    let started = store.start_run(&codex, &owner).await.unwrap();
    let work = beneath(&store, &launch.session_id).await;
    assert_eq!(work.len(), 1, "{work:?}");
    assert_eq!(work[0].starter_run_id, owner.run_id);
    let child = store.get_run(&work[0].latest_run_id).await.unwrap();
    assert_eq!(child.harness_kind(), HarnessKind::ClaudeCode);
    assert_eq!(child.tag_id, "lead");
    assert_eq!(child.workspace.as_ref().unwrap().base_commit, BASE);
    assert!(child.prompt.contains("Build the first part"));

    // The owner's turn is its own, on its own harness, with a credential that works.
    let run = started.run.unwrap();
    assert_eq!(run.run_id, owner.run_id);
    assert_eq!(run.state(), RunState::Running);
    assert_eq!(run.harness_kind(), HarnessKind::Codex);
    assert!(!run.prompt.contains("Build the first part"));
    let credential = Sha256::digest(started.attempt_credential.as_bytes());
    let access = store
        .resolve_attempt_credential(&credential, AttemptCall::Data)
        .await
        .unwrap()
        .expect("a live credential");
    assert_eq!(access.run_id(), owner.run_id);

    // A repeated start finds it again, and a changed plan starts no second one.
    store.start_run(&codex, &owner).await.unwrap();
    let mut changed = plan("launch");
    changed["instruction"] = json!("Build something else");
    plans.write("launch", &changed);
    store.start_run(&codex, &owner).await.unwrap();
    let again = beneath(&store, &launch.session_id).await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].work_session_id, work[0].work_session_id);

    // The Work Session's own start starts nothing.
    let attempt = claim(&store, &claude, HarnessKind::ClaudeCode).await;
    assert_eq!(attempt.run_id, child.run_id);
    store.start_run(&claude, &attempt).await.unwrap();
    assert!(beneath(&store, &child.session_id).await.is_empty());
    assert_eq!(beneath(&store, &launch.session_id).await.len(), 1);

    // A plan written after the first turn is too late: no later turn takes it.
    let late = project(&store, "late").await;
    let first = claim(&store, &codex, HarnessKind::Codex).await;
    assert_eq!(first.run_id, late.starting_run_id);
    store.start_run(&codex, &first).await.unwrap();
    store
        .finish_run(
            &codex,
            &FinishRunRequest {
                run_id: first.run_id.clone(),
                attempt_id: first.attempt_id.clone(),
                lease_token: first.lease_token.clone(),
                succeeded: false,
                result: "The first turn failed.".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    plans.write("late", &plan("late"));
    store
        .submit_run(
            OP,
            &SubmitRunRequest {
                tag_id: "lead".into(),
                session_id: late.session_id.clone(),
                operation_id: "late-message".into(),
                prompt: "Try again".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let next = claim(&store, &codex, HarnessKind::Codex).await;
    let started = store.start_run(&codex, &next).await.unwrap().run.unwrap();
    assert_eq!(started.session_id, late.session_id);
    assert_ne!(started.run_id, late.starting_run_id);
    assert!(beneath(&store, &late.session_id).await.is_empty());
    store.close().await;
}

/// The ordinary start's own checks refuse the work, and the owner still starts.
async fn refused_contract(url: String) {
    let plans = Plans::new();
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW)
        .with_initial_work_dir(&plans.directory);
    let codex = host(&store, "codex-host", HarnessKind::Codex).await;
    lead(&store).await;
    let launch = project(&store, "launch").await;
    plans.write("launch", &plan("launch"));
    let owner = claim(&store, &codex, HarnessKind::Codex).await;
    let run = store.start_run(&codex, &owner).await.unwrap().run.unwrap();
    assert_eq!(run.state(), RunState::Running);
    assert!(
        beneath(&store, &launch.session_id).await.is_empty(),
        "no bound Worker Host runs Claude Code"
    );

    // Once one does, a repeated start takes the plan.
    host(&store, "claude-host", HarnessKind::ClaudeCode).await;
    store.start_run(&codex, &owner).await.unwrap();
    assert_eq!(beneath(&store, &launch.session_id).await.len(), 1);
    store.close().await;
}

const DEADLINE_SET: &str = "An operator set the Project deadline to ";

/// The Session's Run prompts in order, and how many deadline-set notices got a Run of their own.
async fn owner_turns(url: &str, project: &Project) -> (Vec<String>, i64) {
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let prompts = sqlx::query_scalar(
        "SELECT prompt FROM supertag_v2_runs WHERE session_id=$1 ORDER BY accepted_order",
    )
    .bind(&project.session_id)
    .fetch_all(&mut database)
    .await
    .unwrap();
    let notices = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_project_notices WHERE project_id=$1 AND notice_key LIKE 'deadline-set-%'",
    )
    .bind(&project.project_id)
    .fetch_one(&mut database)
    .await
    .unwrap();
    database.close().await.unwrap();
    (prompts, notices)
}

fn due(id: &str, outcome: &str, deadline_ms: i64) -> CreateProjectRequest {
    CreateProjectRequest {
        operation_id: id.into(),
        project_id: id.into(),
        owner_tag_id: "lead".into(),
        outcome: outcome.into(),
        deadline_ms: Some(deadline_ms),
        ..Default::default()
    }
}

/// Commits the delivery a successful finish of `attempt` names.
async fn deliver(
    store: &Store,
    host: &HostAuthority,
    attempt: &StartRunRequest,
) -> WorkspaceDeliveryReference {
    let blob = BlobReference {
        sha256: "a".repeat(64),
        byte_length: 10,
    };
    let reference = WorkspaceDeliveryReference {
        workspace_id: "repo".into(),
        delivery_id: format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(&attempt.run_id, &attempt.attempt_id)).unwrap())
        ),
        base_commit: BASE.into(),
        start_commit: BASE.into(),
        head_commit: "2".repeat(40),
        committed: true,
        changed_files: 1,
        patch: Some(blob.clone()),
        bundle: Some(blob),
    };
    let request = WorkspaceDeliveryRequest {
        attempt: Some(InspectAttemptRequest {
            run_id: attempt.run_id.clone(),
            attempt_id: attempt.attempt_id.clone(),
            lease_token: attempt.lease_token.clone(),
        }),
        delivery: Some(reference.clone()),
    };
    store
        .reserve_workspace_delivery(host, &request)
        .await
        .unwrap();
    store
        .commit_workspace_delivery(host, &request)
        .await
        .unwrap();
    reference
}

/// With a plan directory, the opening turn carries the deadline-set notice, so no owner turn
/// queues behind the one that started the work. Every other deadline notice keeps its own turn.
async fn deadline_contract(url: String) {
    const HOUR: i64 = 60 * 60 * 1000;
    let clock = Arc::new(AtomicI64::new(NOW));
    let time = clock.clone();
    let plain = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(move || time.load(Ordering::SeqCst));
    let codex = host(&plain, "codex-host", HarnessKind::Codex).await;
    host(&plain, "claude-host", HarnessKind::ClaudeCode).await;
    lead(&plain).await;
    let plans = Plans::new();
    let store = plain.clone().with_initial_work_dir(&plans.directory);
    plans.write("launch", &plan("launch"));

    let request = due("launch", OUTCOME, NOW + 2 * HOUR);
    let launch = store.create_project(OP, &request).await.unwrap();
    assert_eq!(launch.outcome, OUTCOME);
    assert_eq!(
        store.create_project(OP, &request).await.unwrap(),
        launch,
        "a repeated request finds the same Project"
    );
    let owner = claim(&store, &codex, HarnessKind::Codex).await;
    assert_eq!(owner.run_id, launch.starting_run_id);
    let started = store.start_run(&codex, &owner).await.unwrap().run.unwrap();
    assert_eq!(started.prompt.matches(DEADLINE_SET).count(), 1);
    assert_eq!(beneath(&store, &launch.session_id).await.len(), 1);

    // The proof is durable: neither sweeps nor a Store without the directory queue it again.
    store.start_run(&codex, &owner).await.unwrap();
    store.sweep_projects().await.unwrap();
    plain.sweep_projects().await.unwrap();
    let (prompts, notices) = owner_turns(&url, &launch).await;
    assert_eq!((prompts.len(), notices), (1, 0), "{prompts:?}");

    // The opening stays a turn a person asked for, which cannot finish quietly.
    let finished = store
        .finish_run(
            &codex,
            &FinishRunRequest {
                run_id: owner.run_id.clone(),
                attempt_id: owner.attempt_id.clone(),
                lease_token: owner.lease_token.clone(),
                succeeded: true,
                result: "The work started.".into(),
                project_signal: ProjectSignal::Progress as i32,
                quiet: true,
                workspace_delivery: Some(deliver(&store, &codex, &owner).await),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(finished.state(), RunState::Succeeded);
    assert!(!finished.quiet);
    assert_eq!(owner_turns(&url, &launch).await.0.len(), 1);

    // A changed deadline is a new notice, even when it returns to the first one.
    for (step, deadline) in [(1, NOW + 3 * HOUR), (2, NOW + 2 * HOUR)] {
        clock.store(NOW + step * 1000, Ordering::SeqCst);
        store
            .set_project_limits(
                OP,
                &SetProjectLimitsRequest {
                    project_id: "launch".into(),
                    operation_id: format!("deadline-{step}"),
                    deadline_ms: Some(deadline),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        store.sweep_projects().await.unwrap();
        let (prompts, notices) = owner_turns(&url, &launch).await;
        assert_eq!((prompts.len() as i64, notices), (step + 1, step));
        assert!(prompts.last().unwrap().starts_with(DEADLINE_SET));
    }

    // Without the directory the notice has its own turn, whatever the outcome says.
    let now = clock.load(Ordering::SeqCst);
    let ordinary = due("ordinary", OUTCOME, now + 2 * HOUR);
    let ordinary = plain.create_project(OP, &ordinary).await.unwrap();
    store.sweep_projects().await.unwrap();
    let (prompts, notices) = owner_turns(&url, &ordinary).await;
    assert_eq!((prompts.len(), notices), (2, 1), "{prompts:?}");
    assert!(!prompts[0].contains(DEADLINE_SET));
    let imitation = due(
        "imitation",
        &format!("{OUTCOME}\n\n{}", prompts[1]),
        now + 2 * HOUR,
    );
    let imitation = plain.create_project(OP, &imitation).await.unwrap();
    store.sweep_projects().await.unwrap();
    assert_eq!(owner_turns(&url, &imitation).await.1, 1);

    // So it does with the directory for a delegated Project, and for a deadline already passed,
    // whose opening turn cannot run.
    let delegated = due("delegated", OUTCOME, now + 2 * HOUR);
    let passed = due("passed", OUTCOME, now - 1);
    for (principal, request) in [("operator:delegation", delegated), (OP, passed)] {
        let project = store.create_project(principal, &request).await.unwrap();
        store.sweep_projects().await.unwrap();
        let (prompts, notices) = owner_turns(&url, &project).await;
        assert!(!prompts[0].contains(DEADLINE_SET), "{principal}");
        assert_eq!(notices, 1, "{principal}");
    }
    store.close().await;
}

/// An opening cancelled before it started told the owner nothing, so its deadline-set notice gets
/// one turn of its own. One that started already carried the notice.
async fn cancelled_opening_contract(url: String) {
    const HOUR: i64 = 60 * 60 * 1000;
    let plans = Plans::new();
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(|| NOW)
        .with_initial_work_dir(&plans.directory);
    let codex = host(&store, "codex-host", HarnessKind::Codex).await;
    lead(&store).await;

    // The started one goes first: it queues no notice for the next claim to take.
    for (id, claimed, started) in [
        ("started", true, true),
        ("claimed", true, false),
        ("queued", false, false),
    ] {
        let request = due(id, OUTCOME, NOW + 2 * HOUR);
        let project = store.create_project(OP, &request).await.unwrap();
        let mut attempt = None;
        if claimed {
            let claim = claim(&store, &codex, HarnessKind::Codex).await;
            assert_eq!(claim.run_id, project.starting_run_id, "{id}");
            if started {
                store.start_run(&codex, &claim).await.unwrap();
            }
            attempt = Some(claim);
        }

        // A live opening carries the notice, whether or not it has started.
        store.sweep_projects().await.unwrap();
        let (prompts, notices) = owner_turns(&url, &project).await;
        assert_eq!((prompts.len(), notices), (1, 0), "{id}: {prompts:?}");
        assert_eq!(prompts[0].matches(DEADLINE_SET).count(), 1, "{id}");

        let run = store.cancel_run(&project.starting_run_id).await.unwrap();
        assert_eq!(run.state(), RunState::Cancelled, "{id}");
        if let Some(attempt) = &attempt {
            assert!(store.start_run(&codex, attempt).await.is_err(), "{id}");
        }
        let expected = i64::from(!started);
        for _ in 0..3 {
            store.sweep_projects().await.unwrap();
            let (prompts, notices) = owner_turns(&url, &project).await;
            assert_eq!(
                (prompts.len() as i64, notices),
                (1 + expected, expected),
                "{id}: {prompts:?}"
            );
            if !started {
                assert!(prompts[1].starts_with(DEADLINE_SET), "{id}");
            }
        }
    }
    store.close().await;
}

async fn created_by(url: &str, creator: &str) {
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    sqlx::query("UPDATE supertag_v2_projects SET created_by=$1 WHERE project_id='launch'")
        .bind(creator)
        .execute(&mut database)
        .await
        .unwrap();
    database.close().await.unwrap();
}

/// Runs `test` on its own thread with an 8 MiB stack, as the store's largest futures need.
fn on_large_stack<F: std::future::Future<Output = ()>>(test: impl FnOnce() -> F + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(test());
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

fn sqlite_url(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("initial.db").display()
    )
}

#[test]
fn sqlite_initial_work() {
    on_large_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        contract(sqlite_url(&directory)).await;
    });
}

#[test]
fn sqlite_refused_initial_work() {
    on_large_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        refused_contract(sqlite_url(&directory)).await;
    });
}

#[test]
fn sqlite_initial_work_deadline() {
    on_large_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        deadline_contract(sqlite_url(&directory)).await;
    });
}

#[test]
fn sqlite_cancelled_opening_deadline() {
    on_large_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        cancelled_opening_contract(sqlite_url(&directory)).await;
    });
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_cancelled_opening_deadline() {
    on_large_stack(|| support::with_postgres(cancelled_opening_contract));
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_initial_work_deadline() {
    on_large_stack(|| support::with_postgres(deadline_contract));
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_initial_work() {
    on_large_stack(|| support::with_postgres(contract));
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_refused_initial_work() {
    on_large_stack(|| support::with_postgres(refused_contract));
}
