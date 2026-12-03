//! Placement through real Control Plane, Worker Host, and CLI processes: one Worker Host
//! serving several named Workspace checkouts, operator-named Auth Keys, and Worker Host credential
//! rotation. Mirrors tests/workspace-advertisement.test.ts (repeated `--workspace NAME=PATH`),
//! tests/workspace-git-resolver.test.ts (two Workspace names on one checkout),
//! tests/auth-key-cli.test.ts, and tests/worker-host-cli.test.ts (`rotate worker-host-credential`).
#[path = "support/children.rs"]
mod children;
use children::reaped;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;

use std::{net::SocketAddr, path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const WAIT: Duration = Duration::from_secs(30);

database_tests! {
    #[tokio::test]
    one_host_serves_several_named_workspaces;
    #[tokio::test]
    named_auth_keys_and_rotated_host_credentials;
    #[tokio::test]
    workspace_setup_prepares_checkouts_and_a_failure_fails_the_task;
    #[tokio::test]
    a_tag_following_a_branch_starts_each_session_at_its_current_commit;
    #[tokio::test]
    a_sessions_next_task_reuses_its_checkout_on_the_same_host;
    #[tokio::test]
    a_repository_that_cannot_be_prepared_fails_the_task_with_its_cause;
    #[tokio::test]
    a_shallow_clone_runs_a_session_and_lands_its_branch;
    #[tokio::test]
    a_repository_with_submodules_runs_a_task_and_keeps_their_pins;
}

struct Services {
    operator: String,
    host: String,
    public: String,
    _plane: Child,
}

impl Services {
    async fn start(database: &str, _directory: &Path) -> Result<Self> {
        let gateway = supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let operator = Uuid::new_v4().to_string();
        let host = supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let mut plane = bare(&["control-plane"]);
        plane
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway)
            .env("SUPERTAG_OPERATOR_TOKEN", &operator)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &host)
            .env("SUPERTAG_DATABASE_URL", database);
        let (plane, public) = service(plane).await?;
        Ok(Self {
            operator,
            host,
            public,
            _plane: plane,
        })
    }

    fn cli(&self, args: &[&str]) -> Command {
        let mut command = bare(&[args[0], "--gateway", &self.public]);
        command
            .args(&args[1..])
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator);
        command
    }

    /// A Worker Host that runs one Task, if any, and exits.
    fn worker(&self, state: &Path, token: Option<&str>, workspaces: &[(&str, &Path)]) -> Command {
        let mut command = bare(&[
            "worklet",
            "--control-plane",
            &self.public,
            "--adapter",
            ADAPTER,
            "--adapter-arg=--workspace-fixture",
            "--once",
        ]);
        command.arg("--state-directory").arg(state);
        for (id, source) in workspaces {
            command
                .args(["--workspace-id", id, "--workspace-source"])
                .arg(source);
        }
        if let Some(token) = token {
            command.env("SUPERTAG_HOST_TOKEN", token);
        }
        command
    }
}

fn bare(args: &[&str]) -> Command {
    let mut command = reaped(Command::new(BINARY));
    command
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn repository(path: &Path, content: &str) -> Result<String> {
    std::fs::create_dir(path)?;
    git(path, &["init", "--quiet"]).await?;
    std::fs::write(path.join("workspace.txt"), content)?;
    git(path, &["add", "workspace.txt"]).await?;
    git(path, &["commit", "--quiet", "-m", "Initial source"]).await?;
    git(path, &["rev-parse", "HEAD"]).await
}

async fn one_host_serves_several_named_workspaces(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let app = root.join("app");
    let docs = root.join("docs");
    let app_base = repository(&app, "app source\n").await?;
    let docs_base = repository(&docs, "docs source\n").await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);

    // Two Workspace names map one checkout; a third maps another; a fourth names a missing path.
    let missing = root.join("missing");
    for (tag, workspace, base) in [
        ("app-builder", "app", &app_base),
        ("alias-builder", "alias", &app_base),
        ("docs-writer", "docs", &docs_base),
        ("missing-builder", "missing", &app_base),
        ("other-builder", "other", &app_base),
    ] {
        json(cli(&[
            "tag",
            "put",
            tag,
            "--instructions",
            "Edit the repository",
            "--allow",
            "files:write",
            "--workspace-id",
            workspace,
            "--workspace-base",
            base,
        ]))
        .await?;
    }
    let mut tasks = Vec::new();
    for tag in [
        "app-builder",
        "alias-builder",
        "docs-writer",
        "missing-builder",
        "other-builder",
    ] {
        let task = json(cli(&[
            "task",
            "submit",
            "--tag",
            tag,
            "--session",
            "work",
            tag,
        ]))
        .await?;
        tasks.push(field(&task, "task_id")?.to_owned());
    }

    let mappings: [(&str, &Path); 4] = [
        ("app", &app),
        ("alias", &app),
        ("docs", &docs),
        ("missing", &missing),
    ];
    let state = root.join("host-state");
    // A Workspace may be mapped once, and every ID needs its own source.
    let mut duplicate = services.worker(&state, Some(&services.host), &mappings[..1]);
    duplicate
        .args(["--workspace-id", "app", "--workspace-source"])
        .arg(&docs);
    let refused = output(duplicate).await?;
    ensure!(!refused.status.success());
    ensure!(
        String::from_utf8_lossy(&refused.stderr).contains("Workspace app is mapped more than once"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let mut unpaired = services.worker(&state, Some(&services.host), &mappings[..1]);
    unpaired.args(["--workspace-id", "docs"]);
    let refused = output(unpaired).await?;
    ensure!(!refused.status.success());
    ensure!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("give each --workspace-id its own --workspace-source"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );

    for _ in 0..3 {
        success(services.worker(&state, Some(&services.host), &mappings)).await?;
    }
    let get = |id: &str| cli(&["get", "task", id]);
    for (index, (workspace, before)) in [
        ("app", "app source\n"),
        ("alias", "app source\n"),
        ("docs", "docs source\n"),
    ]
    .into_iter()
    .enumerate()
    {
        let task = json(get(&tasks[index])).await?;
        assert_eq!(task["state"], "TASK_STATE_SUCCEEDED", "{task}");
        // Each Task ran in a checkout of its own Workspace's source.
        assert_eq!(
            task["result"],
            format!(
                "{}\nWorkspace before:\n{before}",
                ["app-builder", "alias-builder", "docs-writer"][index]
            )
        );
        assert_eq!(task["workspace_delivery"]["workspace_id"], workspace);
        assert_ne!(
            task["workspace_delivery"]["head_commit"],
            task["workspace_delivery"]["base_commit"]
        );
    }
    // Aliases deliver independently. The host lands each delivery in its source checkout as
    // that Session's branch, and leaves the operator's working tree and HEAD alone.
    let head = |task: &Value| {
        task["workspace_delivery"]["head_commit"]
            .as_str()
            .map(str::to_owned)
            .context("delivery head")
    };
    let app_head = head(&json(get(&tasks[0])).await?)?;
    let alias_head = head(&json(get(&tasks[1])).await?)?;
    let docs_head = head(&json(get(&tasks[2])).await?)?;
    assert_ne!(app_head, alias_head);
    untouched_but_for_session_branches(&app, &app_base, &[&app_head, &alias_head]).await?;
    untouched_but_for_session_branches(&docs, &docs_base, &[&docs_head]).await?;
    assert_eq!(
        std::fs::read_to_string(app.join("workspace.txt"))?,
        "app source\n"
    );

    // A mapping whose source is missing is not advertised, and an unmapped Workspace never runs.
    success(services.worker(&state, Some(&services.host), &mappings)).await?;
    for task in &tasks[3..] {
        assert_eq!(json(get(task)).await?["state"], "TASK_STATE_QUEUED");
    }
    let host = json(cli(&["get", "host", "local"])).await?;
    assert_eq!(host["workspace_ids"], json!(["alias", "app", "docs"]));
    let labels = host["labels"].as_array().context("labels")?;
    for label in ["workspace:alias", "workspace:app", "workspace:docs"] {
        ensure!(labels.contains(&json!(label)), "{host}");
    }
    ensure!(!labels.contains(&json!("workspace:missing")), "{host}");
    let diagnosis = json(cli(&["placement", "explain", &tasks[4]])).await?;
    assert_eq!(diagnosis["missing_labels"], json!(["workspace:other"]));

    // Once the missing source appears, the same configuration advertises and runs it.
    git(root, &["clone", "--quiet", "app", "missing"]).await?;
    success(services.worker(&state, Some(&services.host), &mappings)).await?;
    let ran = json(get(&tasks[3])).await?;
    assert_eq!(ran["state"], "TASK_STATE_SUCCEEDED", "{ran}");
    assert_eq!(ran["workspace_delivery"]["workspace_id"], "missing");
    assert_eq!(json(get(&tasks[4])).await?["state"], "TASK_STATE_QUEUED");
    Ok(())
}

/// tests/workspace-setup-outputs.test.ts: `setup` prepares each Task checkout on the base commit,
/// its ignored outputs reach the Task, and a failed setup fails the Task before the harness starts
/// with its untrusted output.
async fn workspace_setup_prepares_checkouts_and_a_failure_fails_the_task(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let app = root.join("app");
    std::fs::create_dir(&app)?;
    git(&app, &["init", "--quiet"]).await?;
    std::fs::write(app.join("workspace.txt"), "app source\n")?;
    std::fs::write(app.join(".gitignore"), "deps/\n")?;
    git(&app, &["add", "-A"]).await?;
    git(&app, &["commit", "--quiet", "-m", "Initial source"]).await?;
    let base = git(&app, &["rev-parse", "HEAD"]).await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    json(cli(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Edit the repository",
        "--allow",
        "files:write",
        "--workspace-id",
        "app",
        "--workspace-base",
        &base,
    ]))
    .await?;
    let submit = |session: &str| {
        cli(&[
            "task",
            "submit",
            "--tag",
            "builder",
            "--session",
            session,
            session,
        ])
    };
    let runs = root.join("setup-runs");
    let install = format!(
        "pwd -P >> '{}' && mkdir deps && echo installed > deps/marker",
        runs.display()
    );
    let state = root.join("host-state");
    let worker = |setup: &str| {
        let mut command = services.worker(&state, Some(&services.host), &[("app", &app)]);
        command.arg(format!("--workspace-setup=app={setup}"));
        command
    };
    let mut tasks = Vec::new();
    for session in ["first", "second"] {
        tasks.push(field(&json(submit(session)).await?, "task_id")?.to_owned());
        success(worker(&install)).await?;
    }
    for task in &tasks {
        let task = json(cli(&["get", "task", task])).await?;
        assert_eq!(task["state"], "TASK_STATE_SUCCEEDED", "{task}");
        // Setup's ignored output reached the checkout; the delivery holds only the Task's edit.
        assert_ne!(
            task["workspace_delivery"]["head_commit"],
            task["workspace_delivery"]["base_commit"]
        );
    }
    // Setup ran once in each Task's own checkout in host state, never in the mapped source.
    let runs = std::fs::read_to_string(&runs)?;
    let directories = runs.lines().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(directories.len(), 2, "{runs}");
    let state = state.canonicalize()?;
    ensure!(
        directories
            .iter()
            .all(|directory| Path::new(directory).starts_with(&state)),
        "{runs}"
    );

    let failed = field(&json(submit("broken")).await?, "task_id")?.to_owned();
    success(worker(
        "echo resolving packages; echo 'registry unreachable' >&2; exit 7",
    ))
    .await?;
    let failed = json(cli(&["get", "task", &failed])).await?;
    assert_eq!(failed["state"], "TASK_STATE_FAILED", "{failed}");
    let result = failed["result"].as_str().context("result")?;
    ensure!(result.starts_with("Workspace setup failed"), "{result}");
    ensure!(result.contains("registry unreachable"), "{result}");
    ensure!(
        !result.contains("Workspace before:"),
        "the harness never ran: {result}"
    );
    Ok(())
}

/// A repository SuperTag cannot check out fails the Task before its harness starts, and the
/// Task's result, which is the reply its sender reads, says what the repository is and where the
/// full detail is.
async fn a_repository_that_cannot_be_prepared_fails_the_task_with_its_cause(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let app = root.join("app");
    std::fs::create_dir(&app)?;
    git(&app, &["init", "--quiet"]).await?;
    std::fs::write(app.join("workspace.txt"), "app source\n")?;
    git(&app, &["add", "-A"]).await?;
    git(&app, &["commit", "--quiet", "-m", "Initial source"]).await?;
    // A symbolic link to somewhere outside the repository.
    std::os::unix::fs::symlink("../outside", app.join("link"))?;
    git(&app, &["add", "-A"]).await?;
    git(&app, &["commit", "--quiet", "-m", "Add a link"]).await?;
    let base = git(&app, &["rev-parse", "HEAD"]).await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    json(cli(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Edit the repository",
        "--allow",
        "files:write",
        "--workspace-id",
        "app",
        "--workspace-base",
        &base,
    ]))
    .await?;
    let task = json(cli(&[
        "task",
        "submit",
        "--tag",
        "builder",
        "--session",
        "first",
        "first",
    ]))
    .await?;
    let task = field(&task, "task_id")?.to_owned();
    let state = root.join("host-state");
    success(services.worker(&state, Some(&services.host), &[("app", &app)])).await?;
    let failed = json(cli(&["get", "task", &task])).await?;
    assert_eq!(failed["state"], "TASK_STATE_FAILED", "{failed}");
    assert_eq!(
        failed["result"],
        "Task workspace could not be prepared safely: the repository tracks a symbolic link that points outside the repository (`link`), which SuperTag does not check out. Run `supertag logs` on its Worker Host for the full detail."
    );
    Ok(())
}

/// The one `supertag/session/*` branch of `checkout`, and the commit it names.
async fn session_branch(checkout: &Path) -> Result<(String, String)> {
    let listed = git(
        checkout,
        &[
            "for-each-ref",
            "--format=%(refname:short) %(objectname)",
            "refs/heads/supertag/session/",
        ],
    )
    .await?;
    let mut lines = listed.lines();
    let (name, commit) = lines
        .next()
        .and_then(|line| line.split_once(' '))
        .with_context(|| format!("no Session branch in {}", checkout.display()))?;
    ensure!(lines.next().is_none(), "several Session branches: {listed}");
    Ok((name.to_owned(), commit.to_owned()))
}

/// A Workspace mapped to a shallow clone, such as `git clone --depth 1` makes: a Session's Tasks
/// run, and its branch lands in the clone with the history the clone has. Making the clone
/// complete between two Tasks changes nothing for the Session.
async fn a_shallow_clone_runs_a_session_and_lands_its_branch(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let origin = root.join("origin");
    repository(&origin, "app source\n").await?;
    std::fs::write(origin.join("workspace.txt"), "app source v2\n")?;
    git(&origin, &["commit", "--quiet", "-am", "Second"]).await?;
    let url = format!("file://{}", origin.canonicalize()?.display());
    git(root, &["clone", "--quiet", "--depth=1", &url, "app"]).await?;
    let app = root.join("app");
    let base = git(&app, &["rev-parse", "HEAD"]).await?;
    assert_eq!(
        std::fs::read_to_string(app.join(".git/shallow"))?.trim(),
        base
    );
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    json(cli(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Edit the repository",
        "--allow",
        "files:write",
        "--workspace-id",
        "app",
        "--workspace-base",
        &base,
    ]))
    .await?;
    let state = root.join("host-state");
    let run = |prompt: &'static str| {
        let submit = cli(&[
            "task",
            "submit",
            "--tag",
            "builder",
            "--session",
            "work",
            prompt,
        ]);
        let worker = services.worker(&state, Some(&services.host), &[("app", &app)]);
        async {
            let task = field(&json(submit).await?, "task_id")?.to_owned();
            success(worker).await?;
            let task = json(services.cli(&["get", "task", &task])).await?;
            assert_eq!(task["state"], "TASK_STATE_SUCCEEDED", "{task}");
            Ok::<_, anyhow::Error>(task)
        }
    };

    let first = run("first").await?;
    assert_eq!(first["result"], "first\nWorkspace before:\napp source v2\n");
    let delivery = &first["workspace_delivery"];
    assert_eq!(delivery["start_commit"], base.as_str(), "{first}");
    let first_head = field(delivery, "head_commit")?.to_owned();
    assert_ne!(first_head, base);
    // The branch is in the clone, on top of the one commit the clone holds, and the clone is
    // as shallow, as sound, and as untouched as it was.
    let (branch, landed) = session_branch(&app).await?;
    assert_eq!(landed, first_head);
    assert_eq!(git(&app, &["rev-list", "--count", &branch]).await?, "2");
    assert_eq!(
        git(&app, &["show", &format!("{branch}:workspace.txt")]).await?,
        "app source v2\nfirst"
    );
    assert_eq!(
        std::fs::read_to_string(app.join(".git/shallow"))?.trim(),
        base
    );
    git(&app, &["fsck", "--strict", "--no-dangling"]).await?;
    assert_eq!(git(&app, &["rev-parse", "HEAD"]).await?, base);
    assert_eq!(git(&app, &["status", "--porcelain"]).await?, "");

    // The clone is made complete, and the Session's next Task continues its delivery.
    git(&app, &["fetch", "--quiet", "--unshallow"]).await?;
    ensure!(!app.join(".git/shallow").exists());
    let second = run("second").await?;
    assert_eq!(
        second["result"],
        "second\nWorkspace before:\napp source v2\nfirst\n"
    );
    let delivery = &second["workspace_delivery"];
    assert_eq!(delivery["start_commit"], first_head.as_str(), "{second}");
    let (_, landed) = session_branch(&app).await?;
    assert_eq!(landed, field(delivery, "head_commit")?);
    // Both of the origin's commits and the Session's two.
    assert_eq!(git(&app, &["rev-list", "--count", &branch]).await?, "4");
    git(&app, &["fsck", "--strict", "--no-dangling"]).await?;
    Ok(())
}

/// A Workspace whose repository has a submodule: the Task's checkout holds an empty directory
/// for it, the delivery changes the repository's own file and pins the submodule where it was,
/// and the Task's result says that what it left in the submodule was not delivered.
async fn a_repository_with_submodules_runs_a_task_and_keeps_their_pins(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let app = root.join("app");
    let pinned = repository(&app, "app source\n").await?;
    // A submodule, as the index records one: a commit of another repository at a path, and an
    // address in `.gitmodules` that nothing may contact.
    std::fs::write(
        app.join(".gitmodules"),
        "[submodule \"vendor/library\"]\n\tpath = vendor/library\n\turl = https://supertag.invalid/library.git\n",
    )?;
    git(&app, &["add", ".gitmodules"]).await?;
    let entry = format!("160000,{pinned},vendor/library");
    git(&app, &["update-index", "--add", "--cacheinfo", &entry]).await?;
    git(&app, &["commit", "--quiet", "-m", "Add a submodule"]).await?;
    let base = git(&app, &["rev-parse", "HEAD"]).await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    json(cli(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Edit the repository",
        "--allow",
        "files:write",
        "--workspace-id",
        "app",
        "--workspace-base",
        &base,
    ]))
    .await?;
    let prompt = "fill submodule vendor/library";
    let task = json(cli(&[
        "task",
        "submit",
        "--tag",
        "builder",
        "--session",
        "first",
        prompt,
    ]))
    .await?;
    let task = field(&task, "task_id")?.to_owned();
    let state = root.join("host-state");
    success(services.worker(&state, Some(&services.host), &[("app", &app)])).await?;
    let task = json(cli(&["get", "task", &task])).await?;
    assert_eq!(task["state"], "TASK_STATE_SUCCEEDED", "{task}");
    assert_eq!(
        task["result"],
        format!(
            "{prompt}\nWorkspace before:\napp source\n\nSuperTag did not deliver what this Task left inside Git submodules (`vendor/library`). A delivery holds the repository's own files and keeps each submodule at the commit the repository pins."
        )
    );
    let head = field(&task["workspace_delivery"], "head_commit")?.to_owned();
    let (branch, landed) = session_branch(&app).await?;
    assert_eq!(landed, head);
    // The delivery holds the Task's edits to the repository's own files and nothing else.
    assert_eq!(
        git(&app, &["diff", "--name-only", &base, &branch]).await?,
        "artifact.bin\nworkspace.txt"
    );
    assert_eq!(
        git(&app, &["ls-tree", &branch, "vendor/library"]).await?,
        format!("160000 commit {pinned}\tvendor/library")
    );
    assert_eq!(
        git(&app, &["ls-tree", &branch, "vendor/library"]).await?,
        git(&app, &["ls-tree", &base, "vendor/library"]).await?
    );
    assert_eq!(git(&app, &["rev-parse", "HEAD"]).await?, base);
    Ok(())
}

/// A Session's later Tasks on the same host move its delivered checkout instead of writing it
/// again: setup runs once, an unchanged file keeps its inode, and each delivery still continues the
/// last one.
async fn a_sessions_next_task_reuses_its_checkout_on_the_same_host(database: String) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let app = root.join("app");
    std::fs::create_dir(&app)?;
    git(&app, &["init", "--quiet"]).await?;
    std::fs::write(app.join("workspace.txt"), "app source\n")?;
    std::fs::write(app.join("keep.txt"), "unchanged\n")?;
    std::fs::write(app.join(".gitignore"), "deps/\n")?;
    git(&app, &["add", "-A"]).await?;
    git(&app, &["commit", "--quiet", "-m", "Initial source"]).await?;
    let base = git(&app, &["rev-parse", "HEAD"]).await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    json(cli(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Edit the repository",
        "--allow",
        "files:write",
        "--workspace-id",
        "app",
        "--workspace-base",
        &base,
    ]))
    .await?;
    let runs = root.join("setup-runs");
    let install = format!("echo run >> '{}' && mkdir deps", runs.display());
    let state = root.join("host-state");
    // The checkout the host kept for the Session, and its unchanged file's inode.
    let parked = || -> Result<u64> {
        let slots = std::fs::read_dir(state.join("slots/0/workspaces"))?
            .flatten()
            .map(|entry| entry.path().join("parked"))
            .filter(|parked| parked.is_dir())
            .flat_map(|parked| std::fs::read_dir(parked).into_iter().flatten().flatten())
            .collect::<Vec<_>>();
        ensure!(slots.len() == 1, "{slots:?}");
        Ok(std::fs::metadata(slots[0].path().join("checkout/keep.txt"))?.ino())
    };
    let mut inodes = Vec::new();
    let mut heads = Vec::new();
    for prompt in ["first", "second", "third"] {
        let task = field(
            &json(cli(&[
                "task",
                "submit",
                "--tag",
                "builder",
                "--session",
                "reused",
                prompt,
            ]))
            .await?,
            "task_id",
        )?
        .to_owned();
        let mut worker = services.worker(&state, Some(&services.host), &[("app", &app)]);
        worker.arg(format!("--workspace-setup=app={install}"));
        // The host keeps the checkout whatever this machine's free space.
        worker.env("SUPERTAG_TEST_PARK_MIN_FREE_BYTES", "0");
        success(worker).await?;
        let task = json(cli(&["get", "task", &task])).await?;
        assert_eq!(task["state"], "TASK_STATE_SUCCEEDED", "{task}");
        let delivery = &task["workspace_delivery"];
        if let Some(previous) = heads.last() {
            assert_eq!(&delivery["start_commit"], previous, "{task}");
        }
        heads.push(delivery["head_commit"].clone());
        inodes.push(parked()?);
    }
    // Setup ran for the first checkout only; the later two reused it.
    assert_eq!(std::fs::read_to_string(&runs)?.lines().count(), 1);
    assert!(
        inodes.windows(2).all(|pair| pair[0] == pair[1]),
        "{inodes:?}"
    );
    Ok(())
}

async fn a_tag_following_a_branch_starts_each_session_at_its_current_commit(
    database: String,
) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let app = root.join("app");
    let first = repository(&app, "app source\n").await?;
    let branch = git(&app, &["symbolic-ref", "--short", "HEAD"]).await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    let put = |tag: &str, base: &[&str]| {
        let mut args = vec![
            "tag",
            "put",
            tag,
            "--instructions",
            "Edit the repository",
            "--allow",
            "files:write",
            "--workspace-id",
            "app",
        ];
        args.extend_from_slice(base);
        cli(&args)
    };
    // A Tag pins a commit or follows a branch, never both.
    let both = output(put(
        "builder",
        &["--workspace-base", &first, "--workspace-ref", &branch],
    ))
    .await?;
    ensure!(!both.status.success());
    ensure!(
        String::from_utf8_lossy(&both.stderr).contains("cannot be used with"),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    json(put("builder", &["--workspace-ref", &branch])).await?;
    json(put("ghost", &["--workspace-ref", "no-such-branch"])).await?;
    let tag = json(cli(&["describe", "tag", "builder", "--output", "json"])).await?;
    assert_eq!(
        tag["workspace"],
        json!({"workspace_id": "app", "base_commit": null, "ref": branch}),
        "{tag}"
    );
    let described = String::from_utf8(success(cli(&["describe", "tag", "builder"])).await?.stdout)?;
    ensure!(described.contains(&format!("Ref: {branch}")), "{described}");
    // A manifest names the branch as `ref`, and refuses it beside `baseCommit`.
    let manifest = root.join("follower.yaml");
    let tag_manifest = |workspace: &str| {
        format!(
            "apiVersion: supertag/v1\nkind: Tag\nmetadata: {{name: follower}}\nspec:\n  instructions: Edit the repository\n  workspace: {workspace}\n"
        )
    };
    std::fs::write(
        &manifest,
        tag_manifest(&format!("{{id: app, ref: {branch}, baseCommit: {first}}}")),
    )?;
    let manifest_path = manifest.to_str().context("manifest path")?;
    let refused = output(cli(&["apply", "-f", manifest_path])).await?;
    ensure!(!refused.status.success());
    ensure!(
        String::from_utf8_lossy(&refused.stderr).contains("sets baseCommit or ref, not both"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    std::fs::write(
        &manifest,
        tag_manifest(&format!("{{id: app, ref: {branch}}}")),
    )?;
    success(cli(&["apply", "-f", manifest_path])).await?;
    let follower = json(cli(&["get", "tag", "follower"])).await?;
    assert_eq!(follower["workspace"]["ref"], branch.as_str(), "{follower}");
    assert_eq!(
        String::from_utf8(success(cli(&["diff", "-f", manifest_path])).await?.stdout)?.trim(),
        "No changes."
    );

    let submit = |tag: &str, session: &str| {
        cli(&[
            "task",
            "submit",
            "--tag",
            tag,
            "--session",
            session,
            session,
        ])
    };
    let state = root.join("host-state");
    let worker = || services.worker(&state, Some(&services.host), &[("app", &app)]);
    let get = |id: &str| cli(&["get", "task", id]);

    // The first Session starts from the branch's commit when its first Attempt starts.
    let alpha = field(&json(submit("builder", "alpha")).await?, "task_id")?.to_owned();
    let queued = json(get(&alpha)).await?;
    assert_eq!(queued["workspace"]["base_commit"], "", "{queued}");
    assert_eq!(queued["workspace"]["ref"], branch.as_str(), "{queued}");
    success(worker()).await?;
    let alpha = json(get(&alpha)).await?;
    assert_eq!(alpha["state"], "TASK_STATE_SUCCEEDED", "{alpha}");
    assert_eq!(alpha["result"], "alpha\nWorkspace before:\napp source\n");
    assert_eq!(alpha["workspace"]["base_commit"], first.as_str(), "{alpha}");
    assert_eq!(alpha["workspace_delivery"]["base_commit"], first.as_str());

    // The branch moves on. A later Task of the same Session keeps its commit; a new Session
    // starts from the branch's new commit.
    std::fs::write(app.join("workspace.txt"), "app source v2\n")?;
    git(&app, &["commit", "--quiet", "-am", "Advance the branch"]).await?;
    let second = git(&app, &["rev-parse", "HEAD"]).await?;
    let again = field(&json(submit("builder", "alpha")).await?, "task_id")?.to_owned();
    assert_eq!(
        json(get(&again)).await?["workspace"]["base_commit"],
        first.as_str()
    );
    success(worker()).await?;
    let again = json(get(&again)).await?;
    assert_eq!(again["state"], "TASK_STATE_SUCCEEDED", "{again}");
    assert_eq!(again["workspace_delivery"]["base_commit"], first.as_str());
    let beta = field(&json(submit("builder", "beta")).await?, "task_id")?.to_owned();
    success(worker()).await?;
    let beta = json(get(&beta)).await?;
    assert_eq!(beta["state"], "TASK_STATE_SUCCEEDED", "{beta}");
    assert_eq!(beta["result"], "beta\nWorkspace before:\napp source v2\n");
    assert_eq!(beta["workspace"]["base_commit"], second.as_str(), "{beta}");
    assert_eq!(beta["workspace_delivery"]["base_commit"], second.as_str());

    // A branch the host's checkout lacks fails the Task before the harness runs.
    let ghost = field(&json(submit("ghost", "gamma")).await?, "task_id")?.to_owned();
    success(worker()).await?;
    let ghost = json(get(&ghost)).await?;
    assert_eq!(ghost["state"], "TASK_STATE_FAILED", "{ghost}");
    assert_eq!(
        ghost["result"],
        "Workspace branch no-such-branch does not name a commit on this Worker Host"
    );
    assert_eq!(ghost["workspace"]["base_commit"], "", "{ghost}");
    // The operator's HEAD and working tree are untouched; each delivered Session has its branch,
    // at its latest delivery, and the failed Task added none.
    let again_head = again["workspace_delivery"]["head_commit"]
        .as_str()
        .context("delivery head")?;
    let beta_head = beta["workspace_delivery"]["head_commit"]
        .as_str()
        .context("delivery head")?;
    untouched_but_for_session_branches(&app, &second, &[again_head, beta_head]).await?;
    Ok(())
}

async fn named_auth_keys_and_rotated_host_credentials(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let source = root.join("source");
    let base = repository(&source, "base\n").await?;
    let services = Services::start(&database, root).await?;
    let cli = |args: &[&str]| services.cli(args);
    json(cli(&[
        "tag",
        "put",
        "builder",
        "--instructions",
        "Edit the repository",
        "--allow",
        "files:write",
        "--workspace-id",
        "project",
        "--workspace-base",
        &base,
    ]))
    .await?;

    // Keys carry the operator's name, which is never reused.
    let issued = json(cli(&[
        "auth-key", "create", "laptop", "--role", "host", "--tag", "builder",
    ]))
    .await?;
    assert_eq!(
        (&issued["name"], &issued["role"], &issued["phase"]),
        (&json!("laptop"), &json!("host"), &json!("active"))
    );
    let key = field(&issued, "auth_key")?.to_owned();
    for (args, message) in [
        (
            [
                "auth-key",
                "create",
                "laptop",
                "--role",
                "host",
                "--reusable",
                "--all-tags",
            ],
            "never reused",
        ),
        (
            [
                "auth-key",
                "create",
                "Laptop",
                "--role",
                "host",
                "--reusable",
                "--all-tags",
            ],
            "Auth Key name must be 1–63 lowercase letters, digits, and hyphens, starting and ending with a letter or digit",
        ),
    ] {
        let refused = output(cli(&args)).await?;
        ensure!(!refused.status.success());
        ensure!(
            String::from_utf8_lossy(&refused.stderr).contains(message),
            "{}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
    json(cli(&[
        "auth-key",
        "create",
        "ci",
        "--role",
        "host",
        "--reusable",
        "--all-tags",
    ]))
    .await?;
    json(cli(&["auth-key", "revoke", "ci"])).await?;

    let state = root.join("laptop-state");
    let mut enroll = bare(&[
        "host",
        "enroll",
        "laptop-host",
        "--control-plane",
        &services.public,
        "--auth-key",
        &key,
    ]);
    enroll.arg("--state-directory").arg(&state);
    json(enroll).await?;

    let listed = json(cli(&["get", "auth-keys"])).await?;
    let keys = listed["auth_keys"].as_array().context("auth_keys")?;
    let summary: Vec<(&str, &str)> = keys
        .iter()
        .map(|key| {
            (
                key["name"].as_str().unwrap_or_default(),
                key["phase"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(summary, [("laptop", "used"), ("ci", "revoked")]);
    ensure!(
        !listed.to_string().contains(&key),
        "a listed Auth Key exposed its secret"
    );
    let page = json(cli(&["get", "auth-keys", "--limit", "1"])).await?;
    assert_eq!(page["next_cursor"], "laptop");
    let rest = json(cli(&[
        "get",
        "auth-keys",
        "--limit",
        "1",
        "--cursor",
        "laptop",
    ]))
    .await?;
    assert_eq!(rest["auth_keys"][0]["name"], "ci");
    assert_eq!(
        json(cli(&["get", "auth-key", "laptop"])).await?["used"],
        true
    );

    let submit = |prompt: &str| {
        let mut command = cli(&["task", "submit", "--tag", "builder", "--session", "work"]);
        command.arg(prompt);
        command
    };
    let mappings: [(&str, &Path); 1] = [("project", &source)];
    let run = |token: Option<&str>| services.worker(&state, token, &mappings);
    let first = json(submit("first")).await?;
    success(run(None)).await?;
    assert_eq!(
        json(cli(&["get", "task", field(&first, "task_id")?])).await?["state"],
        "TASK_STATE_SUCCEEDED"
    );
    let host = json(cli(&["get", "host", "laptop-host"])).await?;
    assert_eq!(host["credential_revision"], 1);

    // The host rotates its own credential in its state directory, presenting the current one.
    let rotated = json({
        let mut command = cli(&["host", "rotate-credential", "laptop-host"]);
        command.arg("--host-state-directory").arg(&state);
        command
    })
    .await?;
    assert_eq!(rotated["credential_revision"], 2);
    let second = json(submit("second")).await?;
    success(run(None)).await?;
    assert_eq!(
        json(cli(&["get", "task", field(&second, "task_id")?])).await?["state"],
        "TASK_STATE_SUCCEEDED"
    );

    // Rotating to a file stops the installed credential at once.
    let out = root.join("laptop.credential");
    let rotated = json({
        let mut command = cli(&["host", "rotate-credential", "laptop-host"]);
        command.arg("--out").arg(&out);
        command
    })
    .await?;
    assert_eq!(rotated["credential_revision"], 3);
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&out)?.permissions().mode() & 0o777, 0o600);
    }
    let token = std::fs::read_to_string(&out)?.trim().to_owned();
    let third = json(submit("third")).await?;
    let third_id = field(&third, "task_id")?.to_owned();
    let stale = output(run(None)).await?;
    ensure!(
        !stale.status.success()
            && String::from_utf8_lossy(&stale.stderr).contains("valid bearer credential required"),
        "the replaced credential still worked: {}",
        String::from_utf8_lossy(&stale.stderr)
    );
    assert_eq!(
        json(cli(&["get", "task", &third_id])).await?["state"],
        "TASK_STATE_QUEUED"
    );
    success(run(Some(&token))).await?;
    assert_eq!(
        json(cli(&["get", "task", &third_id])).await?["state"],
        "TASK_STATE_SUCCEEDED"
    );
    // An existing output file is refused before anything rotates.
    let refused = output({
        let mut command = cli(&["host", "rotate-credential", "laptop-host"]);
        command.arg("--out").arg(&out);
        command
    })
    .await?;
    ensure!(!refused.status.success());
    assert_eq!(
        json(cli(&["get", "host", "laptop-host"])).await?["credential_revision"],
        3
    );
    // The bootstrap host's credential is configured at Control Plane startup instead.
    let refused = output({
        let mut command = cli(&["host", "rotate-credential", "local"]);
        command.arg("--out").arg(root.join("local.credential"));
        command
    })
    .await?;
    ensure!(!refused.status.success());
    ensure!(!root.join("local.credential").exists());

    // The audit log names the keys and the rotated host.
    let audit = json(cli(&["audit", "--output", "json", "--limit", "100"])).await?;
    let entries: Vec<(String, String)> = audit["entries"]
        .as_array()
        .context("entries")?
        .iter()
        .filter(|entry| entry["outcome"] == "succeeded")
        .map(|entry| {
            (
                entry["action"].as_str().unwrap_or_default().to_owned(),
                entry["target"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    for expected in [
        ("auth-key.create", "AuthKey/laptop"),
        ("auth-key.revoke", "AuthKey/ci"),
        ("credential.rotate", "WorkerHost/laptop-host"),
    ] {
        ensure!(
            entries.contains(&(expected.0.to_owned(), expected.1.to_owned())),
            "{expected:?} missing from {entries:?}"
        );
    }
    Ok(())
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

/// The operator's checkout still has its own HEAD at `head`, a clean working tree, and no refs
/// but its branch and one `supertag/session/*` branch per delivered Session, at exactly the
/// delivered commits.
async fn untouched_but_for_session_branches(
    checkout: &Path,
    head: &str,
    delivered: &[&str],
) -> Result<()> {
    assert_eq!(git(checkout, &["rev-parse", "HEAD"]).await?, head);
    assert_eq!(git(checkout, &["status", "--porcelain"]).await?, "");
    let current = git(checkout, &["symbolic-ref", "HEAD"]).await?;
    let mut sessions = Vec::new();
    for line in git(
        checkout,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )
    .await?
    .lines()
    {
        let (name, commit) = line.split_once(' ').context("ref line")?;
        if name == current {
            continue;
        }
        ensure!(
            name.starts_with("refs/heads/supertag/session/"),
            "unexpected ref {name} in {}",
            checkout.display()
        );
        sessions.push(commit.to_owned());
    }
    sessions.sort();
    let mut expected: Vec<String> = delivered
        .iter()
        .map(|commit| (*commit).to_owned())
        .collect();
    expected.sort();
    assert_eq!(
        sessions,
        expected,
        "Session branches in {}",
        checkout.display()
    );
    Ok(())
}

async fn git(source: &Path, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new("/usr/bin/git");
    command
        .arg("-C")
        .arg(source)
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
