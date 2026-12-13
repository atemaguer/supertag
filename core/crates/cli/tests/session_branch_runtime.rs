//! Delivered Workspace commits reach a local Workspace's repository as one branch per Session,
//! written by the Worker Host that maps it as each Task delivers.
#[path = "support/children.rs"]
mod children;
use children::reaped;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;
#[path = "support/database_password.rs"]
mod database_password;
#[path = "support/holding_host.rs"]
mod holding_host;

use std::{
    fs,
    io::{BufRead as _, BufReader as StdBufReader},
    net::SocketAddr,
    path::Path,
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const WAIT: Duration = Duration::from_secs(30);

database_tests! {
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_workspace_with_mascc_attaches_each_checkout_and_records_the_landing;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    the_host_writes_each_session_delivery_to_its_branch_and_leaves_moved_branches;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    local_supervisor_advances_one_session_branch_for_each_task;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_merge_follow_up_advances_its_session_branch_and_lands;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_failed_check_returns_the_merge_to_its_session_until_it_passes;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_check_that_keeps_failing_waits_for_a_person;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_pushed_merge_first_catches_up_with_what_others_pushed;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_discarded_work_session_never_lands;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_merge_whose_follow_up_fails_is_tried_again_then_waits;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_pushed_merge_branch_follows_its_remote_with_nothing_to_merge;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_closed_session_whose_change_was_missed_lands_by_reconciling;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_session_closed_before_the_upgrade_lands_after_it;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    a_session_its_change_merged_is_not_merged_again_by_reconciling;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    one_supervisor_lands_for_the_local_and_a_remote_control_plane;
}

struct Credentials {
    gateway: String,
    operator: String,
    host: String,
}

impl Credentials {
    fn new() -> Self {
        Self {
            gateway: supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            operator: Uuid::new_v4().to_string(),
            host: supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = reaped(Command::new(BINARY));
        command
            .args(args)
            .env_clear()
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &self.gateway)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &self.gateway)
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator)
            .env("SUPERTAG_HOST_TOKEN", &self.host)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &self.host)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    fn operator(&self, args: &[&str], public: &str) -> Command {
        let mut command = self.command(args);
        command.args(["--gateway", public]);
        command
    }

    /// A Worker Host on another machine: it has its own checkout of the repository.
    fn worker(&self, public: &str, state: &Path, checkout: &Path) -> Command {
        let mut command = self.holder(public, state, checkout);
        command.arg("--once");
        command
    }

    /// A Worker Host that keeps running, holding the deliveries of every host in the test: they
    /// share one artifact directory, as the processes of one Worker Host identity.
    fn holder(&self, public: &str, state: &Path, checkout: &Path) -> Command {
        let mut command = self.command(&[
            "worklet",
            "--control-plane",
            public,
            "--adapter",
            ADAPTER,
            "--adapter-arg=--workspace-fixture",
        ]);
        command
            .arg("--state-directory")
            .arg(state)
            .arg("--artifact-directory")
            .arg(holding_host::artifact_directory(
                state.parent().expect("state parent"),
            ))
            .args(["--workspace-id", "project", "--workspace-source"])
            .arg(checkout);
        command
    }
}

async fn the_host_writes_each_session_delivery_to_its_branch_and_leaves_moved_branches(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    // The Worker Host's own repository, which it maps as the Workspace's source.
    let checkout = root.join("host-checkout");
    fs::create_dir(&checkout)?;
    git(&checkout, &["init", "--quiet", "--initial-branch=main"]).await?;
    fs::write(checkout.join("workspace.txt"), "base\n")?;
    git(&checkout, &["add", "workspace.txt"]).await?;
    git(&checkout, &["commit", "--quiet", "-m", "Base"]).await?;
    let base = git(&checkout, &["rev-parse", "HEAD"]).await?;
    fs::write(checkout.join("workspace.txt"), "operator edit\n")?;

    let credentials = Credentials::new();
    let mut plane = credentials.command(&["control-plane"]);
    plane.env("SUPERTAG_DATABASE_URL", &database);
    let (mut plane, public) = service(plane).await?;
    for tag in ["builder", "reviewer"] {
        json(credentials.operator(
            &[
                "tag",
                "put",
                tag,
                "--instructions",
                "Improve the repository",
                "--allow",
                "file:write",
                "--workspace",
                "project",
                "--workspace-base",
                &base,
            ],
            &public,
        ))
        .await?;
    }
    let branch = supertag_protocol::session_branch("builder", "feature");
    let mut hosts = 0;
    let mut run = async |tag: &str, prompt: &str, extra: &[&str]| -> Result<Value> {
        let task = json(credentials.operator(
            &[
                "task",
                "submit",
                "--tag",
                tag,
                "--session",
                "feature",
                prompt,
            ],
            &public,
        ))
        .await?;
        let task_id = field(&task, "task_id")?.to_owned();
        hosts += 1;
        let mut worker =
            credentials.worker(&public, &root.join(format!("host-{hosts}")), &checkout);
        worker.args(extra);
        success(worker).await?;
        let task = json(credentials.operator(&["get", "task", &task_id], &public)).await?;
        ensure!(task["state"] == "TASK_STATE_SUCCEEDED", "{task}");
        Ok(task)
    };

    // The first Task of the Session creates its branch, the second advances it.
    let first = run("builder", "first", &[]).await?;
    let first_head = field(&first["workspace_delivery"], "head_commit")?.to_owned();
    assert_eq!(
        branch_head(&checkout, &branch).await?,
        Some(first_head.clone())
    );
    let second = run("builder", "second", &[]).await?;
    let second_head = field(&second["workspace_delivery"], "head_commit")?.to_owned();
    assert_eq!(
        branch_head(&checkout, &branch).await?,
        Some(second_head.clone())
    );
    assert_eq!(
        git(&checkout, &["rev-parse", &format!("{second_head}^")]).await?,
        first_head
    );
    assert_eq!(
        git(&checkout, &["show", &format!("{branch}:workspace.txt")]).await?,
        "base\nfirst\nsecond"
    );

    // A person moves the branch: the next delivery no longer continues it, so it stays put, and
    // the Task still succeeds.
    let tree = git(&checkout, &["rev-parse", &format!("{base}^{{tree}}")]).await?;
    let person = git(
        &checkout,
        &["commit-tree", &tree, "-p", &second_head, "-m", "Person"],
    )
    .await?;
    git(
        &checkout,
        &["update-ref", &format!("refs/heads/{branch}"), &person],
    )
    .await?;
    run("builder", "third", &[]).await?;
    assert_eq!(branch_head(&checkout, &branch).await?, Some(person.clone()));

    // Another Tag's Session with the same ID has its own branch.
    let other = run("reviewer", "other", &[]).await?;
    let other_branch = supertag_protocol::session_branch("reviewer", "feature");
    assert_ne!(other_branch, branch);
    assert_eq!(
        branch_head(&checkout, &other_branch).await?.as_deref(),
        Some(field(&other["workspace_delivery"], "head_commit")?)
    );
    // A patch-only Workspace gets no branch.
    let patched = run("reviewer", "patched", &["--workspace-patch", "project"]).await?;
    assert_ne!(
        branch_head(&checkout, &other_branch).await?.as_deref(),
        Some(field(&patched["workspace_delivery"], "head_commit")?)
    );

    // The host's checkout, current branch, and uncommitted edit never changed.
    assert_eq!(git(&checkout, &["rev-parse", "HEAD"]).await?, base);
    assert_eq!(git(&checkout, &["branch", "--show-current"]).await?, "main");
    assert_eq!(
        fs::read_to_string(checkout.join("workspace.txt"))?,
        "operator edit\n"
    );
    plane.kill().await?;
    Ok(())
}

async fn local_supervisor_advances_one_session_branch_for_each_task(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let source = root.join("source");
    fs::create_dir(&source)?;
    git(&source, &["init", "--quiet", "--initial-branch=main"]).await?;
    fs::write(source.join("workspace.txt"), "base\n")?;
    git(&source, &["add", "workspace.txt"]).await?;
    git(&source, &["commit", "--quiet", "-m", "Base"]).await?;
    let base = git(&source, &["rev-parse", "HEAD"]).await?;
    fs::write(source.join("notes.txt"), "uncommitted\n")?;
    let supervisor = Supervisor::start(
        root,
        &database,
        &["--workspace-fixture"],
        serde_json::json!("./source"),
    )?;
    let result = async {
        let cli = |args: &[&str]| supervisor.cli(args);
        let logs = || supervisor.logs();
        json(cli(&[
            "tag",
            "put",
            "builder",
            "--instructions",
            "Improve the repository",
            "--allow",
            "file:write",
            "--workspace",
            "project",
            "--workspace-base",
            &base,
        ]))
        .await?;
        let branch = supertag_protocol::session_branch("builder", "feature");
        let mut heads = Vec::new();
        for prompt in ["first", "second"] {
            let task = json(cli(&[
                "task",
                "submit",
                "--tag",
                "builder",
                "--session",
                "feature",
                prompt,
            ]))
            .await?;
            let task_id = field(&task, "task_id")?.to_owned();
            let head = timeout(WAIT, async {
                loop {
                    let task = json(cli(&["get", "task", &task_id])).await?;
                    ensure!(task["state"] != "TASK_STATE_FAILED", "{task}");
                    if task["state"] == "TASK_STATE_SUCCEEDED" {
                        return Ok::<_, anyhow::Error>(
                            field(&task["workspace_delivery"], "head_commit")?.to_owned(),
                        );
                    }
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .context("Task did not finish")??;
            timeout(WAIT, async {
                while branch_head(&source, &branch).await? != Some(head.clone()) {
                    sleep(Duration::from_millis(50)).await;
                }
                Ok::<_, anyhow::Error>(())
            })
            .await
            .with_context(|| format!("supervisor did not import the delivery: {}", logs()))??;
            heads.push(head);
        }
        assert_eq!(
            git(&source, &["rev-parse", &format!("{}^", heads[1])]).await?,
            heads[0]
        );
        assert_eq!(
            git(
                &source,
                &[
                    "for-each-ref",
                    "--format=%(refname:short)",
                    "refs/heads/supertag"
                ]
            )
            .await?,
            branch
        );
        // The operator's checkout never changed.
        assert_eq!(git(&source, &["rev-parse", "HEAD"]).await?, base);
        assert_eq!(git(&source, &["branch", "--show-current"]).await?, "main");
        assert_eq!(fs::read_to_string(source.join("workspace.txt"))?, "base\n");
        assert_eq!(
            fs::read_to_string(source.join("notes.txt"))?,
            "uncommitted\n"
        );
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A Session whose work conflicts with the branch it merges into gets a merge follow-up Task.
/// Its delivery is a merge commit, which carries the target's new commits beside the Session's
/// own: the host writes it to the Session's branch like any other delivery, and the supervisor
/// then merges the Session into the target.
async fn a_merge_follow_up_advances_its_session_branch_and_lands(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let source = root.join("source");
    fs::create_dir(&source)?;
    git(&source, &["init", "--quiet", "--initial-branch=main"]).await?;
    fs::write(source.join("workspace.txt"), "base\n")?;
    git(&source, &["add", "workspace.txt"]).await?;
    git(&source, &["commit", "--quiet", "-m", "Base"]).await?;
    let base = git(&source, &["rev-parse", "HEAD"]).await?;
    let supervisor = Supervisor::start(
        root,
        &database,
        &["--journey"],
        serde_json::json!({"path": "./source", "land": {"merge": "agents"}}),
    )?;
    let result = async {
        let cli = |args: &[&str]| supervisor.cli(args);
        let logs = || supervisor.logs();
        json(cli(&[
            "tag",
            "put",
            "builder",
            "--instructions",
            "Improve the repository",
            "--allow",
            "file:write",
            "--workspace",
            "project",
            "--workspace-base",
            &base,
        ]))
        .await?;
        let succeeded = async |task_id: &str| -> Result<Value> {
            timeout(WAIT, async {
                loop {
                    let task = json(cli(&["get", "task", task_id])).await?;
                    ensure!(task["state"] != "TASK_STATE_FAILED", "{task}");
                    if task["state"] == "TASK_STATE_SUCCEEDED" {
                        return Ok(task);
                    }
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .with_context(|| format!("Task {task_id} did not finish: {}", logs()))?
        };
        // A Work Session's turn changes the file; its delivery creates the Session's branch.
        let parent = json(cli(&[
            "task",
            "submit",
            "--tag",
            "builder",
            "--session",
            "conversation",
            "start: Glossary | edit: session",
        ]))
        .await?;
        succeeded(field(&parent, "task_id")?).await?;
        let work = timeout(WAIT, async {
            loop {
                let listed = json(cli(&[
                    "get",
                    "sessions",
                    "--parent-tag",
                    "builder",
                    "--parent-session",
                    "conversation",
                ]))
                .await?;
                if let Some(work) = listed["work_sessions"].get(0) {
                    return Ok::<_, anyhow::Error>(work.clone());
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .context("the Work Session did not start")??;
        let session = field(&work, "work_session_id")?.to_owned();
        let first_task = field(&work, "latest_task_id")?.to_owned();
        let first = succeeded(&first_task).await?;
        let first_head = field(&first["workspace_delivery"], "head_commit")?.to_owned();
        let branch = supertag_protocol::session_branch("builder", &session);
        let branch_reaches = async |head: &str, what: &str| -> Result<()> {
            timeout(WAIT, async {
                while branch_head(&source, &branch).await?.as_deref() != Some(head) {
                    sleep(Duration::from_millis(50)).await;
                }
                Ok::<_, anyhow::Error>(())
            })
            .await
            .with_context(|| format!("{what}: {}", logs()))?
        };
        branch_reaches(
            &first_head,
            "the first delivery did not reach the Session branch",
        )
        .await?;

        // The person's own branch moves ahead with a change to the same line.
        git(&source, &["checkout", "--quiet", "-b", "agents"]).await?;
        fs::write(source.join("workspace.txt"), "base\nperson\n")?;
        git(&source, &["commit", "--quiet", "-am", "Person"]).await?;
        let person = git(&source, &["rev-parse", "HEAD"]).await?;
        git(&source, &["checkout", "--quiet", "main"]).await?;

        // The Session's work is reported done: the merge conflicts, so it gets a follow-up Task
        // that merges the target into its work.
        success(cli(&["session", "close", &session])).await?;
        let follow_up = timeout(WAIT, async {
            loop {
                let work = json(cli(&["get", "session", &session])).await?;
                let latest = field(&work, "latest_task_id")?;
                if latest != first_task {
                    return Ok::<_, anyhow::Error>(latest.to_owned());
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .with_context(|| format!("the Session got no merge follow-up: {}", logs()))??;
        let merged = succeeded(&follow_up).await?;
        assert_eq!(merged["workspace"]["merge_commit"], person.as_str());
        let delivery = &merged["workspace_delivery"];
        assert_eq!(delivery["start_commit"], first_head.as_str());
        let merged_head = field(delivery, "head_commit")?.to_owned();
        // The delivered commit merges the person's commit into the Session's work.
        branch_reaches(
            &merged_head,
            "the merge follow-up's delivery did not reach the Session branch",
        )
        .await?;
        assert_eq!(
            git(&source, &["rev-list", "--parents", "-n", "1", &merged_head]).await?,
            format!("{merged_head} {first_head} {person}")
        );

        // With the conflict resolved, the Session merges into the person's branch.
        timeout(WAIT, async {
            while git(&source, &["rev-parse", "agents"]).await? == person {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the resolved Session was not merged: {}", logs()))??;
        assert_eq!(
            git(&source, &["rev-list", "--parents", "-n", "1", "agents"])
                .await?
                .split(' ')
                .skip(1)
                .collect::<Vec<_>>(),
            [person.as_str(), merged_head.as_str()]
        );
        let text = git(&source, &["show", "agents:workspace.txt"]).await?;
        ensure!(
            text.contains("person") && text.contains("session") && !text.contains("<<<<<<<"),
            "{text}"
        );
        // The person's checkout never changed.
        assert_eq!(git(&source, &["branch", "--show-current"]).await?, "main");
        assert_eq!(fs::read_to_string(source.join("workspace.txt"))?, "base\n");
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A Work Session whose `edit` goes into `workspace.txt`, closed so that it merges into `agents`
/// under `check`. Returns the supervisor, the Session, its first Task, and the base commit.
async fn checked_session(
    root: &Path,
    database: &str,
    check: &str,
    edit: &str,
) -> Result<(Supervisor, String, String, String)> {
    checked_session_with(
        root,
        database,
        serde_json::json!({"merge": "agents"}),
        check,
        edit,
        async |_: &Path| Ok(()),
        async |_: &Path| Ok(()),
    )
    .await
}

/// [`checked_session`] with its own `land`, `prepare` run on the new repository before the
/// supervisor starts, and `before_close` run on it just before the Session closes.
async fn checked_session_with(
    root: &Path,
    database: &str,
    land: Value,
    check: &str,
    edit: &str,
    prepare: impl AsyncFnOnce(&Path) -> Result<()>,
    before_close: impl AsyncFnOnce(&Path) -> Result<()>,
) -> Result<(Supervisor, String, String, String)> {
    checked_session_closed(
        root,
        database,
        land,
        check,
        edit,
        prepare,
        before_close,
        false,
        &[],
        None,
    )
    .await
}

/// [`checked_session_with`], closing the Session with `--discard` when `discard` is set, with
/// `environment` set for the supervisor, and with the Workspace naming `mascc`.
#[allow(clippy::too_many_arguments)]
async fn checked_session_closed(
    root: &Path,
    database: &str,
    land: Value,
    check: &str,
    edit: &str,
    prepare: impl AsyncFnOnce(&Path) -> Result<()>,
    before_close: impl AsyncFnOnce(&Path) -> Result<()>,
    discard: bool,
    environment: &[(&str, &str)],
    mascc: Option<&Path>,
) -> Result<(Supervisor, String, String, String)> {
    let source = root.join("source");
    fs::create_dir(&source)?;
    git(&source, &["init", "--quiet", "--initial-branch=main"]).await?;
    fs::write(source.join("workspace.txt"), "base\n")?;
    git(&source, &["add", "workspace.txt"]).await?;
    git(&source, &["commit", "--quiet", "-m", "Base"]).await?;
    git(&source, &["branch", "agents"]).await?;
    let base = git(&source, &["rev-parse", "HEAD"]).await?;
    prepare(&source).await?;
    let mut workspace = serde_json::json!({
        "path": "./source",
        "land": land,
        "check": {"command": check, "timeout-seconds": 60},
    });
    if let Some(mascc) = mascc {
        workspace["mascc"] = mascc.to_str().context("mascc path")?.into();
    }
    let supervisor = Supervisor::start_with(
        root,
        database,
        &["--journey"],
        workspace,
        environment,
        Value::Null,
    )?;
    let started = async {
        let cli = |args: &[&str]| supervisor.cli(args);
        json(cli(&[
            "tag",
            "put",
            "builder",
            "--instructions",
            "Improve the repository",
            "--allow",
            "file:write",
            "--workspace",
            "project",
            "--workspace-base",
            &base,
        ]))
        .await?;
        json(cli(&[
            "task",
            "submit",
            "--tag",
            "builder",
            "--session",
            "conversation",
            &format!("start: Glossary | edit: {edit}"),
        ]))
        .await?;
        let work = timeout(WAIT, async {
            loop {
                let listed = json(cli(&[
                    "get",
                    "sessions",
                    "--parent-tag",
                    "builder",
                    "--parent-session",
                    "conversation",
                ]))
                .await?;
                if let Some(work) = listed["work_sessions"].get(0)
                    && work["latest_task_state"] == "TASK_STATE_SUCCEEDED"
                {
                    return Ok::<_, anyhow::Error>(work.clone());
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .with_context(|| format!("the Work Session did not finish: {}", supervisor.logs()))??;
        let session = field(&work, "work_session_id")?.to_owned();
        let first = field(&work, "latest_task_id")?.to_owned();
        let branch = supertag_protocol::session_branch("builder", &session);
        timeout(WAIT, async {
            while branch_head(&source, &branch).await?.is_none() {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the delivery reached no branch: {}", supervisor.logs()))??;
        before_close(&source).await?;
        // The Session's work is reported done, so it merges under the check, unless discarded.
        let mut close = vec!["session", "close", session.as_str()];
        if discard {
            close.push("--discard");
        }
        success(cli(&close)).await?;
        Ok::<_, anyhow::Error>((session, first))
    }
    .await;
    match started {
        Ok((session, first)) => Ok((supervisor, session, first, base)),
        Err(error) => {
            supervisor.stop().await;
            Err(error)
        }
    }
}

/// A Session whose merge fails the Workspace's check gets a follow-up Task with the check's
/// output, and `agents` stays where it was. Once the follow-up's work passes, the exact merge that
/// passed lands.
async fn a_failed_check_returns_the_merge_to_its_session_until_it_passes(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let check =
        "/usr/bin/grep -q fixed workspace.txt || { echo 'workspace.txt is not fixed'; exit 1; }";
    let (supervisor, session, first, base) =
        checked_session(root, &database, check, "session").await?;
    let source = root.join("source");
    let result = async {
        let cli = |args: &[&str]| supervisor.cli(args);
        let follow_up = timeout(WAIT, async {
            loop {
                let work = json(cli(&["get", "session", &session])).await?;
                let latest = field(&work, "latest_task_id")?;
                if latest != first {
                    return Ok::<_, anyhow::Error>(latest.to_owned());
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .with_context(|| format!("the Session got no check follow-up: {}", supervisor.logs()))??;
        let task = timeout(WAIT, async {
            loop {
                let task = json(cli(&["get", "task", &follow_up])).await?;
                if task["state"] == "TASK_STATE_SUCCEEDED" {
                    return Ok::<_, anyhow::Error>(task);
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .with_context(|| format!("the follow-up did not finish: {}", supervisor.logs()))??;
        // The fixture answers a check follow-up with the last line of the failure it was given.
        assert_eq!(
            task["result"],
            "Fixed what the check reported: workspace.txt is not fixed"
        );
        // The follow-up merges the target into the Session's checkout, as after a conflict.
        assert_eq!(task["workspace"]["merge_commit"], base.as_str());
        // Its fix passes, and the Session lands.
        timeout(WAIT, async {
            while git(&source, &["rev-parse", "agents"]).await? == base {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the fixed Session was not merged: {}", supervisor.logs()))??;
        let text = git(&source, &["show", "agents:workspace.txt"]).await?;
        ensure!(text.contains("session") && text.contains("fixed"), "{text}");
        // Every check's checkout is gone.
        ensure!(
            git(&source, &["worktree", "list"]).await?.lines().count() == 1,
            "a check left its work tree behind"
        );
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A local Workspace that names a mascc executable attaches every Task checkout to it, tells the
/// check what it judges, and tells mascc of the landing. A mascc that fails changes nothing.
async fn a_workspace_with_mascc_attaches_each_checkout_and_records_the_landing(
    database: String,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    // A stand-in mascc: it logs its arguments, directory, and environment, fails the first
    // attach, and answers the others with a workspace id.
    let mascc = root.join("mascc");
    let calls = root.join("mascc.log");
    fs::write(
        &mascc,
        format!(
            r#"#!/bin/sh
printf 'cwd=%s|PATH=%s|HOST=%s|%s\n' "$PWD" "${{PATH+set}}" "${{SUPERTAG_HOST_TOKEN+set}}" "$*" >> '{calls}'
case "$1" in
  workspace)
    if [ ! -e '{failed}' ]; then : > '{failed}'; exit 1; fi
    printf '{{\n  "id": "ws-00000000000000aa"\n}}\n' ;;
  findings)
    if [ -e '{feed}' ]; then cat '{feed}'; else printf '{{"works": [], "cursor": "c0"}}'; fi ;;
esac
"#,
            calls = calls.display(),
            failed = root.join("mascc.failed").display(),
            feed = root.join("mascc.feed").display(),
        ),
    )?;
    fs::set_permissions(&mascc, fs::Permissions::from_mode(0o755))?;
    let checked = root.join("check.log");
    // `supertag.yaml` interpolates `$`, so the check's own variables are written `$$`.
    let check = format!(
        r#"printf '%s|%s|%s|%s|%s|%s\n' "$$SUPERTAG_SESSION_ID" "$$SUPERTAG_TARGET_BRANCH" "$$SUPERTAG_SESSION_COMMIT" "$$SUPERTAG_CANDIDATE_COMMIT" "$$SUPERTAG_TAG_ID" "$$SUPERTAG_SESSION_KEY" >> '{}'; /usr/bin/grep -q fixed workspace.txt || {{ echo 'workspace.txt is not fixed'; exit 1; }}"#,
        checked.display()
    );
    // The first Task's attach fails, and the Task runs all the same.
    let (supervisor, session, _, base) = checked_session_closed(
        root,
        &database,
        serde_json::json!({"merge": "agents"}),
        &check,
        "session",
        async |_: &Path| Ok(()),
        async |_: &Path| Ok(()),
        false,
        // The supervisor reads mascc's warnings every second here, not once a minute.
        &[
            ("PATH", "/usr/bin:/bin"),
            ("SUPERTAG_TEST_MASCC_FEED_SECONDS", "1"),
        ],
        Some(&mascc),
    )
    .await?;
    let source = root.join("source");
    let result = async {
        timeout(WAIT, async {
            while git(&source, &["rev-parse", "agents"]).await? == base
                || !fs::read_to_string(&calls)?.contains("land --record")
            {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the Session was not merged: {}", supervisor.logs()))??;
        let landed = git(&source, &["rev-parse", "agents"]).await?;
        let branch = supertag_protocol::session_branch("builder", &session);
        let delivered = git(&source, &["rev-parse", &branch]).await?;
        let log = fs::read_to_string(&calls)?;
        // Its arguments come last: a title may hold any character.
        let calls: Vec<Vec<&str>> = log
            .lines()
            .map(|line| line.splitn(4, '|').collect())
            .collect();
        // Every call runs in the mapped repository with PATH and without the host's credential.
        let repository = source.canonicalize()?.display().to_string();
        let directory = format!("cwd={repository}");
        for call in &calls {
            ensure!(
                call.len() == 4 && call[..3] == [directory.as_str(), "PATH=set", "HOST="],
                "{log}"
            );
        }
        let attached: Vec<Vec<&str>> = calls
            .iter()
            .filter(|call| call[3].starts_with("workspace attach "))
            .map(|call| call[3].split(' ').collect())
            .collect();
        // Each names the checkout, the mapped repository, a base commit, the branch Sessions
        // merge into, the commit the checkout started from, the Session's key, and the Tag; a
        // Work Session's first Task also names its title.
        for words in &attached {
            ensure!(
                words.len() >= 16
                    && Path::new(words[2]).is_absolute()
                    && words[3..6] == ["--repo", repository.as_str(), "--base"]
                    && words[7..10] == ["--target", "agents", "--start"]
                    && words[11] == "--task"
                    && words[13..15] == ["--agent", "builder"]
                    && words.last() == Some(&"--json"),
                "{log}"
            );
            // The mapped repository holds every start commit named.
            git(
                &source,
                &["cat-file", "-e", &format!("{}^{{commit}}", words[10])],
            )
            .await?;
        }
        // The conversation's Task attached first, to its own Session.
        let key = format!("builder/{session}");
        ensure!(attached[0][12] == "builder/conversation", "{log}");
        // The Work Session's Task and its check follow-up each attached their own checkout to
        // the same work. Both derive from the base commit: the first starts there, and the
        // follow-up merged the target in, which had not moved. The follow-up starts from the
        // Session's first delivery.
        let work: Vec<&Vec<&str>> = attached.iter().filter(|words| words[12] == key).collect();
        ensure!(work.len() == 2, "{log}");
        ensure!(work[0][6] == base && work[1][6] == base, "{log}");
        ensure!(work[0][10] == base && work[1][10] != base, "{log}");
        ensure!(work[0][2] != work[1][2], "{log}");
        // Each Session's first Task names a title: the conversation's from its prompt, the Work
        // Session's its own. The follow-up names none, so mascc keeps the Work Session's. The
        // machine's own operator asked for all of them, and is named to mascc as nobody.
        ensure!(
            attached[0][15] == "--title" && attached[0][16] != "--json",
            "{log}"
        );
        ensure!(work[0][15] == "--title" && work[1][15] == "--json", "{log}");
        for words in &attached {
            ensure!(!words.contains(&"--for"), "{log}");
            ensure!(!words[15..].contains(&session.as_str()), "{log}");
        }
        // The landing is recorded once, as the commit the target moved to.
        let recorded: Vec<&str> = calls
            .iter()
            .map(|call| call[3])
            .filter(|call| call.starts_with("land "))
            .collect();
        ensure!(
            recorded == [format!("land --record {landed} --task {key}")],
            "{log}"
        );
        // The check ran twice, each time told the Session, the target, the Session's delivery,
        // the merge it judged, the Tag, and the Session's key; the second judged what landed.
        let checks = fs::read_to_string(&checked)?;
        let checks: Vec<Vec<&str>> = checks
            .lines()
            .map(|line| line.split('|').collect())
            .collect();
        ensure!(checks.len() == 2, "{checks:?}");
        for check in &checks {
            ensure!(check[..2] == [session.as_str(), "agents"], "{checks:?}");
            ensure!(check[4..] == ["builder", key.as_str()], "{checks:?}");
            ensure!(check[2].len() == 40 && check[3].len() == 40, "{checks:?}");
        }
        ensure!(checks[0][2] != checks[1][2], "{checks:?}");
        ensure!(
            checks[1][2] == delivered && checks[1][3] == landed,
            "{checks:?}"
        );
        // mascc put nothing into what the Session delivered.
        let files = git(&source, &["ls-tree", "-r", "--name-only", "agents"]).await?;
        ensure!(!files.contains("mascc"), "{files}");
        // The supervisor moved `agents` with update-ref, which fires no git hook, so it had
        // mascc check the open work itself, after it recorded the landing.
        let words: Vec<&str> = calls.iter().map(|call| call[3]).collect();
        let landing = words
            .iter()
            .position(|call| call.starts_with("land --record"))
            .context("no landing recorded")?;
        ensure!(
            words[landing..].contains(&"check --all --warn --quiet --coalesce"),
            "{log}"
        );
        // It read mascc's warnings from the start, then from where the last reading ended.
        ensure!(
            words
                .iter()
                .any(|call| call.starts_with("findings --all --attached --repo ")
                    && call.ends_with(" --json")),
            "{log}"
        );
        ensure!(
            words
                .iter()
                .any(|call| call.starts_with("findings --all --attached --since c0 --repo ")),
            "{log}"
        );

        // mascc holds a conflict warning for a Session that is not running: its work and the
        // conversation's conflict. The supervisor has the Control Plane wake it, once, with a
        // prompt of SuperTag's own that carries none of mascc's words.
        let cli = |args: &[&str]| supervisor.cli(args);
        json(cli(&[
            "task",
            "submit",
            "--tag",
            "builder",
            "--session",
            "second",
            "Wait for news",
        ]))
        .await?;
        let turns = async || {
            let listed = json(cli(&["get", "tasks", "--session", "second"])).await?;
            anyhow::Ok(listed["tasks"].as_array().context("tasks")?.clone())
        };
        timeout(WAIT, async {
            loop {
                let listed = turns().await?;
                if listed.len() == 1 && listed[0]["state"] == "TASK_STATE_SUCCEEDED" {
                    return anyhow::Ok(());
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .with_context(|| format!("the second Session never finished: {}", supervisor.logs()))??;
        fs::write(
            root.join("mascc.feed"),
            r#"{"works": [{"task": "builder/second", "txn_id": 7, "gone": [], "warnings": [
                {"id": "w-00000000000000b1", "severity": "conflict", "delivery": "interrupt",
                 "kind": "ww", "label": "changed the same code", "path": "workspace.txt",
                 "lines": [1, 1],
                 "other": {"task": "builder/conversation", "state": "uncommitted"},
                 "text": "MASCC'S OWN WORDS"},
                {"id": "w-00000000000000b2", "severity": "awareness", "delivery": "interrupt",
                 "label": "read before it changed", "path": "workspace.txt", "lines": null,
                 "other": {"task": "builder/conversation", "state": "uncommitted"},
                 "text": "MASCC'S OWN WORDS"}]}], "cursor": "c1"}"#,
        )?;
        timeout(WAIT, async {
            loop {
                if turns().await?.len() > 1 {
                    return anyhow::Ok(());
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .with_context(|| format!("the Session was never woken: {}", supervisor.logs()))??;
        // The fixture answers a conflict notice with its prompt.
        let woken = timeout(WAIT, async {
            loop {
                let listed = turns().await?;
                if listed
                    .iter()
                    .all(|task| task["state"] == "TASK_STATE_SUCCEEDED")
                {
                    return anyhow::Ok(listed);
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .with_context(|| format!("the woken turn never ended: {}", supervisor.logs()))??;
        let prompts: Vec<&str> = woken
            .iter()
            .filter_map(|task| task["result"].as_str())
            .collect();
        ensure!(
            prompts
                .iter()
                .any(|prompt| prompt.starts_with("This is SuperTag's notice")
                    && prompt.contains("in workspace.txt line 1: changed the same code")
                    && prompt.contains("\"builder/conversation\"")),
            "{woken:?}"
        );
        ensure!(!format!("{woken:?}").contains("MASCC"), "{woken:?}");
        // mascc tells of the same warning on every later reading; the Session is not woken
        // again, whether its turn still runs or has ended.
        let readings = |log: &str| log.matches("findings --all --attached --since c1").count();
        let before = readings(&fs::read_to_string(root.join("mascc.log"))?);
        timeout(WAIT, async {
            while readings(&fs::read_to_string(root.join("mascc.log"))?) < before + 3
                || turns()
                    .await?
                    .iter()
                    .any(|task| task["state"] != "TASK_STATE_SUCCEEDED")
            {
                sleep(Duration::from_millis(200)).await;
            }
            anyhow::Ok(())
        })
        .await
        .with_context(|| format!("mascc was not read again: {}", supervisor.logs()))??;
        let passes = readings(&fs::read_to_string(root.join("mascc.log"))?);
        timeout(WAIT, async {
            while readings(&fs::read_to_string(root.join("mascc.log"))?) < passes + 2 {
                sleep(Duration::from_millis(200)).await;
            }
            anyhow::Ok(())
        })
        .await
        .context("mascc was not read again")??;
        ensure!(turns().await?.len() == 2, "{:?}", turns().await?);
        ensure!(
            supervisor
                .logs()
                .matches("Session second of Tag builder was woken for a conflict")
                .count()
                == 1,
            "{}",
            supervisor.logs()
        );
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A check that fails after three follow-ups in a row gives the Session no fourth: the merge
/// waits for a person, and the target never moves.
async fn a_check_that_keeps_failing_waits_for_a_person(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let check = "! /usr/bin/grep -q stubborn workspace.txt";
    let (supervisor, session, _, base) =
        checked_session(root, &database, check, "stubborn").await?;
    let source = root.join("source");
    let result = async {
        timeout(WAIT * 4, async {
            while !supervisor.logs().contains("waits for a person") {
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .with_context(|| format!("the landing was never held: {}", supervisor.logs()))?;
        let tasks = json(supervisor.cli(&["get", "tasks", "--session", &session])).await?;
        let follow_ups = tasks["tasks"]
            .as_array()
            .context("tasks")?
            .iter()
            .filter(|task| {
                task["result"]
                    .as_str()
                    .is_some_and(|result| result.starts_with("Fixed what the check reported"))
            })
            .count();
        assert_eq!(follow_ups, 3);
        assert_eq!(git(&source, &["rev-parse", "agents"]).await?, base);
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// With `push`, a merge first fast-forwards the local branch to what others pushed to the remote,
/// so the Session merges with their commits and the push succeeds.
async fn a_pushed_merge_first_catches_up_with_what_others_pushed(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let remote = root.join("remote.git");
    let (supervisor, _, _, base) = checked_session_with(
        root,
        &database,
        serde_json::json!({"merge": "agents", "push": "origin"}),
        "/usr/bin/grep -q session workspace.txt",
        "session",
        async |source: &Path| {
            git(root, &["init", "--quiet", "--bare", "remote.git"]).await?;
            git(
                source,
                &["remote", "add", "origin", &remote.to_string_lossy()],
            )
            .await?;
            git(source, &["push", "--quiet", "origin", "agents"]).await?;
            Ok(())
        },
        async |source: &Path| {
            // Someone else's commit reaches the remote's agents, and not this repository's.
            git(
                source,
                &["worktree", "add", "--quiet", "-b", "other", "../other"],
            )
            .await?;
            let other = root.join("other");
            fs::write(other.join("other.txt"), "theirs\n")?;
            git(&other, &["add", "other.txt"]).await?;
            git(&other, &["commit", "--quiet", "-m", "Theirs"]).await?;
            git(source, &["push", "--quiet", "origin", "other:agents"]).await?;
            git(source, &["worktree", "remove", "--force", "../other"]).await?;
            git(source, &["branch", "-D", "--quiet", "other"]).await?;
            Ok(())
        },
    )
    .await?;
    let source = root.join("source");
    let result = async {
        let theirs = git(&remote, &["rev-parse", "agents"]).await?;
        timeout(WAIT, async {
            while git(&remote, &["rev-parse", "agents"]).await? == theirs {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the merge never reached the remote: {}", supervisor.logs()))??;
        let pushed = git(&remote, &["rev-parse", "agents"]).await?;
        // The remote's branch moves first, and this repository's right after it.
        timeout(WAIT, async {
            while git(&source, &["rev-parse", "agents"]).await? != pushed {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the local branch never followed: {}", supervisor.logs()))??;
        // The merge's first parent is their commit: nothing of theirs was lost or rewritten.
        assert_eq!(git(&remote, &["rev-parse", "agents^1"]).await?, theirs);
        assert_eq!(git(&remote, &["show", "agents:other.txt"]).await?, "theirs");
        ensure!(
            git(&remote, &["show", "agents:workspace.txt"])
                .await?
                .contains("session")
        );
        assert_ne!(pushed, base);
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A Work Session closed with `--discard` is done without landing: its check never runs and the
/// target never moves.
async fn a_discarded_work_session_never_lands(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let marker = root.join("checked");
    let check = format!("touch '{}'", marker.display());
    let (supervisor, session, _, base) = checked_session_closed(
        root,
        &database,
        serde_json::json!({"merge": "agents"}),
        &check,
        "rejected",
        async |_: &Path| Ok(()),
        async |_: &Path| Ok(()),
        true,
        &[],
        None,
    )
    .await?;
    let source = root.join("source");
    let result = async {
        let work = json(supervisor.cli(&["get", "session", &session])).await?;
        assert_eq!(work["close_reason"], "WORK_SESSION_CLOSE_REASON_DISCARDED");
        // The supervisor looks for finished Sessions every few seconds.
        sleep(Duration::from_secs(8)).await;
        assert_eq!(git(&source, &["rev-parse", "agents"]).await?, base);
        ensure!(!marker.exists(), "the check ran for a discarded Session");
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A follow-up Task that fails, as one does when the provider's usage limit is reached, doesn't
/// strand the Session's work: the merge runs again and gives it a new follow-up, and after three
/// failed follow-ups it waits for a person.
async fn a_merge_whose_follow_up_fails_is_tried_again_then_waits(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let (supervisor, session, _, base) = checked_session(
        root,
        &database,
        "/usr/bin/grep -q fixed workspace.txt",
        "crash",
    )
    .await?;
    let source = root.join("source");
    let result = async {
        timeout(WAIT * 6, async {
            while !supervisor.logs().contains("follow-up Tasks failed 3 times") {
                sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .with_context(|| format!("the merge never gave up: {}", supervisor.logs()))?;
        ensure!(
            supervisor.logs().contains("merging it again"),
            "{}",
            supervisor.logs()
        );
        let tasks = json(supervisor.cli(&["get", "tasks", "--session", &session])).await?;
        let failed = tasks["tasks"]
            .as_array()
            .context("tasks")?
            .iter()
            .filter(|task| task["state"] == "TASK_STATE_FAILED")
            .count();
        assert_eq!(failed, 3);
        assert_eq!(git(&source, &["rev-parse", "agents"]).await?, base);
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A pushed merge branch follows what others push to its remote even when nothing waits to be
/// merged, so a new Session starts from it.
async fn a_pushed_merge_branch_follows_its_remote_with_nothing_to_merge(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let source = root.join("source");
    fs::create_dir(&source)?;
    git(&source, &["init", "--quiet", "--initial-branch=main"]).await?;
    fs::write(source.join("workspace.txt"), "base\n")?;
    git(&source, &["add", "workspace.txt"]).await?;
    git(&source, &["commit", "--quiet", "-m", "Base"]).await?;
    git(&source, &["branch", "agents"]).await?;
    git(root, &["init", "--quiet", "--bare", "remote.git"]).await?;
    let remote = root.join("remote.git");
    git(
        &source,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    )
    .await?;
    git(&source, &["push", "--quiet", "origin", "agents"]).await?;
    let supervisor = Supervisor::start(
        root,
        &database,
        &["--journey"],
        serde_json::json!({"path": "./source", "land": {"merge": "agents", "push": "origin"}}),
    )?;
    let result = async {
        // Someone else's commit reaches the remote's agents.
        git(
            &source,
            &["worktree", "add", "--quiet", "-b", "other", "../other"],
        )
        .await?;
        let other = root.join("other");
        fs::write(other.join("other.txt"), "theirs\n")?;
        git(&other, &["add", "other.txt"]).await?;
        git(&other, &["commit", "--quiet", "-m", "Theirs"]).await?;
        git(&source, &["push", "--quiet", "origin", "other:agents"]).await?;
        let theirs = git(&remote, &["rev-parse", "agents"]).await?;
        timeout(Duration::from_secs(120), async {
            while git(&source, &["rev-parse", "agents"]).await? != theirs {
                sleep(Duration::from_millis(500)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("agents never caught up: {}", supervisor.logs()))??;
        ensure!(
            supervisor.logs().contains("caught up with origin's"),
            "{}",
            supervisor.logs()
        );
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A closed Work Session whose Task changes the supervisor never saw still lands: the next
/// supervisor reconciles closed Work Sessions when it starts.
async fn a_closed_session_whose_change_was_missed_lands_by_reconciling(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let drop_changes = [("SUPERTAG_TEST_DROP_LANDING_EVENTS", "1")];
    let (supervisor, _, _, base) = checked_session_closed(
        root,
        &database,
        serde_json::json!({"merge": "agents"}),
        "true",
        "missed",
        async |_: &Path| Ok(()),
        async |_: &Path| Ok(()),
        false,
        &drop_changes,
        None,
    )
    .await?;
    let source = root.join("source");
    // Without its change, nothing queued the Session; the next reconcile is a minute away.
    sleep(Duration::from_secs(8)).await;
    let missed = git(&source, &["rev-parse", "agents"]).await;
    supervisor.stop().await;
    assert_eq!(missed?, base);
    let supervisor = Supervisor::start_with(
        root,
        &database,
        &["--journey"],
        serde_json::json!({
            "path": "./source",
            "land": {"merge": "agents"},
            "check": {"command": "true", "timeout-seconds": 60},
        }),
        &drop_changes,
        Value::Null,
    )?;
    let result = async {
        timeout(WAIT, async {
            while git(&source, &["rev-parse", "agents"]).await? == base {
                sleep(Duration::from_millis(100)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("reconciling never merged it: {}", supervisor.logs()))??;
        let text = git(&source, &["show", "agents:workspace.txt"]).await?;
        ensure!(text.contains("missed"), "{text}");
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// A Session its change event merged is merged once: reconciling at the next start finds it
/// A Session closed to land while an earlier release's supervisor ran still lands after the
/// upgrade: the old single landing state file is removed unread, and reconciling finds the Session
/// from its Control Plane.
async fn a_session_closed_before_the_upgrade_lands_after_it(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let (supervisor, session, _, base) = checked_session_closed(
        root,
        &database,
        serde_json::json!({"merge": "agents"}),
        "true",
        "upgraded",
        async |_: &Path| Ok(()),
        async |_: &Path| Ok(()),
        false,
        &[("SUPERTAG_TEST_DROP_LANDING_EVENTS", "1")],
        None,
    )
    .await?;
    supervisor.stop().await;
    let source = root.join("source");
    assert_eq!(git(&source, &["rev-parse", "agents"]).await?, base);
    // The earlier release kept one landing state file with the Session waiting in it.
    let old = root.join("state").join("session-branches.json");
    fs::write(
        &old,
        serde_json::to_vec(&serde_json::json!({
            "resume_token": "earlier-release",
            "pending_merges": {format!("builder {session}"): {}},
        }))?,
    )?;
    let supervisor = Supervisor::start(
        root,
        &database,
        &["--journey"],
        serde_json::json!({
            "path": "./source",
            "land": {"merge": "agents"},
            "check": {"command": "true", "timeout-seconds": 60},
        }),
    )?;
    let result = async {
        timeout(WAIT, async {
            while git(&source, &["rev-parse", "agents"]).await? == base {
                sleep(Duration::from_millis(100)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .with_context(|| format!("the Session never landed: {}", supervisor.logs()))??;
        let text = git(&source, &["show", "agents:workspace.txt"]).await?;
        ensure!(text.contains("upgraded"), "{text}");
        ensure!(!old.exists(), "the old landing state file was kept");
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// landed and leaves the target where it is.
async fn a_session_its_change_merged_is_not_merged_again_by_reconciling(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let (supervisor, _, _, base) = checked_session(root, &database, "true", "once").await?;
    let source = root.join("source");
    // The supervisor's own output starts over; its log files under the state directory don't.
    let landings = |logs: String| logs.matches("merged into agents").count();
    // The branch moves before the supervisor logs the landing, so wait for both.
    let merged = timeout(WAIT, async {
        loop {
            let agents = git(&source, &["rev-parse", "agents"]).await?;
            if agents != base && landings(supervisor.logs()) > 0 {
                return Ok::<_, anyhow::Error>(agents);
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .with_context(|| format!("the Session was not merged: {}", supervisor.logs()));
    let first = landings(supervisor.logs());
    supervisor.stop().await;
    let merged = merged??;
    let supervisor = Supervisor::start(
        root,
        &database,
        &["--journey"],
        serde_json::json!({
            "path": "./source",
            "land": {"merge": "agents"},
            "check": {"command": "true", "timeout-seconds": 60},
        }),
    )?;
    let result = async {
        // The start's reconcile and a few merge rounds run.
        sleep(Duration::from_secs(8)).await;
        assert_eq!(git(&source, &["rev-parse", "agents"]).await?, merged);
        ensure!(
            first == 1 && landings(supervisor.logs()) <= first,
            "{}",
            supervisor.logs()
        );
        Ok(())
    }
    .await;
    supervisor.stop().await;
    result
}

/// One supervisor lands for its own Control Plane and for a remote one its other host names, each
/// from its own landing state, and each resumes from its own token after a restart.
async fn one_supervisor_lands_for_the_local_and_a_remote_control_plane(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let mut bases = Vec::new();
    for name in ["source", "remote-source"] {
        let source = root.join(name);
        fs::create_dir(&source)?;
        git(&source, &["init", "--quiet", "--initial-branch=main"]).await?;
        fs::write(source.join("workspace.txt"), "base\n")?;
        git(&source, &["add", "workspace.txt"]).await?;
        git(&source, &["commit", "--quiet", "-m", "Base"]).await?;
        git(&source, &["branch", "agents"]).await?;
        bases.push(git(&source, &["rev-parse", "HEAD"]).await?);
    }
    let credentials = Credentials::new();
    let mut plane = credentials.command(&["control-plane"]);
    // The remote Control Plane has its own database; the local one uses `database`.
    plane.env(
        "SUPERTAG_DATABASE_URL",
        database::migrated_sqlite(root, "remote.db").await?,
    );
    let (mut plane, public) = service(plane).await?;
    let remote = async |args: &[&str]| json(credentials.operator(args, &public)).await;
    let issued = remote(&[
        "auth-key",
        "create",
        "remote",
        "--role",
        "host",
        "--all-tags",
    ])
    .await?;
    let key = field(&issued, "auth_key")?.to_owned();
    let land = serde_json::json!({
        "land": {"merge": "agents"},
        "check": {"command": "true", "timeout-seconds": 60},
    });
    let workspace = |path: &str| {
        let mut workspace = land.clone();
        workspace["path"] = path.into();
        workspace
    };
    let extra = serde_json::json!({
        "services": {"remote": {
            "type": "host",
            "control-plane": public,
            "auth-key": "remote-key",
            "operator-token": "remote-token",
            "adapter": ADAPTER,
            "adapter-args": ["--journey"],
            "workspaces": {"remote-project": workspace("./remote-source")},
        }},
        "secrets": {
            "remote-key": {"environment": "REMOTE_KEY"},
            "remote-token": {"environment": "REMOTE_TOKEN"},
        },
    });
    let environment = [
        ("REMOTE_KEY", key.as_str()),
        ("REMOTE_TOKEN", credentials.operator.as_str()),
    ];
    let start = || {
        Supervisor::start_with(
            root,
            &database,
            &["--journey"],
            workspace("./source"),
            &environment,
            extra.clone(),
        )
    };
    remote(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Improve the repository",
        "--allow",
        "file:write",
        "--workspace",
        "remote-project",
        "--workspace-base",
        &bases[1],
    ])
    .await?;
    let mut running = Some(start()?);
    let result = async {
        json(running.as_ref().context("supervisor")?.cli(&[
            "tag",
            "put",
            "builder",
            "--instructions",
            "Improve the repository",
            "--allow",
            "file:write",
            "--workspace",
            "project",
            "--workspace-base",
            &bases[0],
        ]))
        .await?;
        for (round, edit) in ["first", "second"].into_iter().enumerate() {
            if round == 1 {
                // Each Control Plane's landing state is its own, and survives a restart.
                if let Some(stopped) = running.take() {
                    stopped.stop().await;
                }
                let landings = root.join("state").join("landings");
                let mut tokens = Vec::new();
                for entry in fs::read_dir(&landings)? {
                    let state: Value = serde_json::from_slice(&fs::read(
                        entry?.path().join("session-branches.json"),
                    )?)?;
                    tokens.push(field(&state, "resume_token")?.to_owned());
                }
                ensure!(
                    tokens.len() == 2 && tokens.iter().all(|token| !token.is_empty()),
                    "{tokens:?}"
                );
                ensure!(landings.join("local").is_dir());
                running = Some(start()?);
            }
            let supervisor = running.as_ref().context("supervisor")?;
            for (source, local) in [("source", true), ("remote-source", false)] {
                let source = root.join(source);
                let before = git(&source, &["rev-parse", "agents"]).await?;
                let cli = |args: &[&str]| {
                    if local {
                        supervisor.cli(args)
                    } else {
                        credentials.operator(args, &public)
                    }
                };
                json(cli(&[
                    "task",
                    "submit",
                    "--tag",
                    "builder",
                    "--session",
                    edit,
                    &format!("start: Glossary | edit: {edit}"),
                ]))
                .await?;
                let session = timeout(WAIT, async {
                    loop {
                        let listed = json(cli(&[
                            "get",
                            "sessions",
                            "--parent-tag",
                            "builder",
                            "--parent-session",
                            edit,
                        ]))
                        .await?;
                        if let Some(work) = listed["work_sessions"].get(0)
                            && work["latest_task_state"] == "TASK_STATE_SUCCEEDED"
                        {
                            return Ok::<_, anyhow::Error>(
                                field(work, "work_session_id")?.to_owned(),
                            );
                        }
                        sleep(Duration::from_millis(50)).await;
                    }
                })
                .await
                .with_context(|| {
                    format!("the Work Session did not finish: {}", supervisor.logs())
                })??;
                let branch = supertag_protocol::session_branch("builder", &session);
                timeout(WAIT, async {
                    while branch_head(&source, &branch).await?.is_none() {
                        sleep(Duration::from_millis(50)).await;
                    }
                    Ok::<_, anyhow::Error>(())
                })
                .await
                .with_context(|| {
                    format!("the delivery reached no branch: {}", supervisor.logs())
                })??;
                success(cli(&["session", "close", &session])).await?;
                timeout(WAIT, async {
                    while git(&source, &["rev-parse", "agents"]).await? == before {
                        sleep(Duration::from_millis(100)).await;
                    }
                    Ok::<_, anyhow::Error>(())
                })
                .await
                .with_context(|| {
                    format!(
                        "{edit} never landed in {}: {}",
                        source.display(),
                        supervisor.logs()
                    )
                })??;
                let text = git(&source, &["show", "agents:workspace.txt"]).await?;
                ensure!(text.contains(edit), "{text}");
            }
        }
        Ok(())
    }
    .await;
    if let Some(supervisor) = running {
        supervisor.stop().await;
    }
    plane.kill().await?;
    result
}

/// `supertag up --foreground` in `root/state`, with one Worker Host that runs the fixture adapter
/// and maps `root/source` as the Workspace `project`.
struct Supervisor {
    child: std::process::Child,
    state: std::path::PathBuf,
    log: std::path::PathBuf,
}

impl Supervisor {
    fn start(root: &Path, database: &str, adapter_args: &[&str], workspace: Value) -> Result<Self> {
        Self::start_with(root, database, adapter_args, workspace, &[], Value::Null)
    }

    /// [`Self::start`], with `environment` set for the supervisor, and `extra`'s `services` and
    /// `secrets` added to its file.
    fn start_with(
        root: &Path,
        database: &str,
        adapter_args: &[&str],
        workspace: Value,
        environment: &[(&str, &str)],
        extra: Value,
    ) -> Result<Self> {
        let state = root.join("state");
        let file = root.join("supertag.yaml");
        let (control_plane, secrets) = if database.starts_with("postgres") {
            let (section, secrets) = database_password::config(database, root)?;
            (
                serde_json::json!({"type": "control-plane", "ports": ["127.0.0.1:0"], "database": section}),
                secrets,
            )
        } else {
            (
                serde_json::json!({"type": "control-plane", "ports": ["127.0.0.1:0"]}),
                serde_json::json!({}),
            )
        };
        let mut config = serde_json::json!({"version": 1, "secrets": secrets, "services": {
            "control-plane": control_plane,
            "laptop": {
                "type": "host",
                "adapter": ADAPTER,
                "adapter-args": adapter_args,
                "workspaces": {"project": workspace},
            },
        }});
        for section in ["services", "secrets"] {
            if let Some(entries) = extra[section].as_object() {
                for (name, value) in entries {
                    config[section][name] = value.clone();
                }
            }
        }
        fs::write(&file, serde_json::to_vec(&config)?)?;
        let log = root.join("supervisor.log");
        let mut child = reaped(std::process::Command::new(BINARY))
            .args(["up", "--foreground", "--state-directory"])
            .arg(&state)
            .arg("--file")
            .arg(&file)
            .env_clear()
            .envs(environment.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(&log)?)
            .spawn()?;
        let stdout = child.stdout.take().context("stdout")?;
        let (sender, ready) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut read = StdBufReader::new(stdout);
            let mut line = String::new();
            let _ = read.read_line(&mut line);
            let _ = sender.send(line);
            let _ = std::io::copy(&mut read, &mut std::io::sink());
        });
        let supervisor = Self { child, state, log };
        let ready = ready.recv_timeout(WAIT);
        if !ready.is_ok_and(|line| !line.trim().is_empty()) {
            let logs = supervisor.logs();
            supervisor.kill();
            anyhow::bail!("supervisor: {logs}");
        }
        Ok(supervisor)
    }

    fn cli(&self, args: &[&str]) -> Command {
        let mut command = reaped(Command::new(BINARY));
        command
            .args(args)
            .arg("--state-directory")
            .arg(&self.state)
            .env_clear()
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    /// The supervisor's own output and every log file under its state directory.
    fn logs(&self) -> String {
        let mut text = fs::read_to_string(&self.log).unwrap_or_default();
        let mut directories = vec![(self.state.clone(), 0)];
        while let Some((directory, depth)) = directories.pop() {
            for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    if depth < 3 {
                        directories.push((path, depth + 1));
                    }
                } else if path.extension().is_some_and(|extension| extension == "log") {
                    text.push_str(&format!(
                        "\n--- {} ---\n{}",
                        path.display(),
                        fs::read_to_string(&path).unwrap_or_default()
                    ));
                }
            }
        }
        text
    }

    async fn stop(mut self) {
        unsafe {
            libc::kill(self.child.id() as i32, libc::SIGTERM);
        }
        let _ = timeout(WAIT, async {
            while self.child.try_wait()?.is_none() {
                sleep(Duration::from_millis(50)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await;
        self.kill();
    }

    fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn branch_head(repository: &Path, branch: &str) -> Result<Option<String>> {
    let mut command = Command::new("/usr/bin/git");
    command
        .arg("-C")
        .arg(repository)
        .args([
            "rev-parse",
            "-q",
            "--verify",
            &format!("refs/heads/{branch}"),
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    let result = output(command).await?;
    Ok(result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned()))
}

async fn service(mut command: Command) -> Result<(Child, String)> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut stdout = BufReader::new(child.stdout.take().context("service stdout missing")?);
    let mut line = String::new();
    timeout(WAIT, stdout.read_line(&mut line))
        .await
        .context("service startup timed out")??;
    let address: SocketAddr = line.trim().parse().context("service endpoint missing")?;
    ensure!(address.ip().is_loopback() && address.port() != 0);
    Ok((child, format!("http://{address}")))
}

async fn output(mut command: Command) -> Result<std::process::Output> {
    Ok(timeout(WAIT, command.output())
        .await
        .context("CLI command timed out")??)
}

async fn success(command: Command) -> Result<std::process::Output> {
    let output = output(command).await?;
    ensure!(
        output.status.success(),
        "CLI failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output)
}

async fn json(command: Command) -> Result<Value> {
    Ok(serde_json::from_slice(&success(command).await?.stdout)?)
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value[name]
        .as_str()
        .with_context(|| format!("missing {name}: {value}"))
}

async fn git(directory: &Path, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new("/usr/bin/git");
    command
        .arg("-C")
        .arg(directory)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid");
    Ok(String::from_utf8(success(command).await?.stdout)?
        .trim()
        .into())
}
