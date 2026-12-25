//! An operator's plan starts a Project's initial Work Session as the first owner Run starts: once,
//! for exactly the Project it names, through the ordinary checks, and never at the owner's cost.
mod support;

use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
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
        .claim_run_for_host(
            host,
            &Uuid::new_v4().to_string(),
            &["repo".into()],
            harness,
        )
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
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_initial_work() {
    on_large_stack(|| support::with_postgres(contract));
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_refused_initial_work() {
    on_large_stack(|| support::with_postgres(refused_contract));
}
