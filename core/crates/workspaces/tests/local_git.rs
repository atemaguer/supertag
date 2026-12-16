use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};
use supertag_workspaces::{
    Checkout, FinalizeRequest, Outcome, PrepareRequest, Workspace, WorkspaceConfig,
    held_delivery_file,
};
use tokio_util::sync::CancellationToken;

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .current_dir(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

struct Fixture {
    _root: tempfile::TempDir,
    source: PathBuf,
    state: PathBuf,
    base: String,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        fs::create_dir(&source).unwrap();
        git(&source, &["init", "--quiet", "--initial-branch=main"]);
        fs::write(source.join("README.md"), "original\n").unwrap();
        fs::write(source.join(".gitignore"), "*.log\nnode_modules/\n").unwrap();
        git(&source, &["add", "-A"]);
        git(&source, &["commit", "--quiet", "-m", "Initial commit"]);
        let base = git(&source, &["rev-parse", "HEAD"]);
        let state = root.path().join("state");
        Self {
            _root: root,
            source,
            state,
            base,
        }
    }
    fn workspace(&self) -> Workspace {
        Workspace::open(WorkspaceConfig {
            state_dir: self.state.clone(),
            source: self.source.clone(),
            base_commit: self.base.clone(),
        })
        .unwrap()
    }
}

fn request(run: &str, attempt: &str, head: Option<String>) -> PrepareRequest {
    PrepareRequest {
        run_id: run.into(),
        attempt_id: attempt.into(),
        session_id: "session".into(),
        expected_head: head,
        setup: None,
        merge_commit: None,
        author: None,
        title: None,
    }
}
fn complete() -> FinalizeRequest {
    FinalizeRequest {
        output_directory: None,
        file_scope: None,
        summary: "Add the requested behavior\n\nReview complete".into(),
        outcome: Outcome::Completed,
    }
}
async fn prepare(
    workspace: &Workspace,
    run: &str,
    attempt: &str,
    head: Option<String>,
) -> Checkout {
    workspace
        .prepare(request(run, attempt, head), &CancellationToken::new())
        .await
        .unwrap()
}

#[tokio::test]
async fn isolated_capture_is_durable_exact_and_continues_only_an_explicit_pin() {
    let fixture = Fixture::new();
    fs::write(
        fixture.source.join("README.md"),
        "operator's uncommitted edit\n",
    )
    .unwrap();
    fs::write(fixture.source.join("operator.txt"), "leave alone\n").unwrap();
    let original_status = git(&fixture.source, &["status", "--porcelain=v1"]);
    let workspace = fixture.workspace();
    assert!(
        Workspace::open(WorkspaceConfig {
            state_dir: fixture.state.clone(),
            source: fixture.source.clone(),
            base_commit: fixture.base.clone()
        })
        .is_err()
    );
    let checkout = prepare(&workspace, "run-1", "attempt-1", None).await;
    assert_eq!(
        fs::read_to_string(checkout.path.join("README.md")).unwrap(),
        "original\n"
    );
    assert!(!checkout.path.join("operator.txt").exists());
    fs::write(checkout.path.join("README.md"), "run change\n").unwrap();
    fs::write(checkout.path.join("binary.bin"), [0, 255, 2, 0, 4]).unwrap();
    fs::write(checkout.path.join("ignored.log"), "not delivered\n").unwrap();
    fs::write(checkout.path.join("script.sh"), "#!/bin/sh\necho done\n").unwrap();
    fs::set_permissions(
        checkout.path.join("script.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    symlink("README.md", checkout.path.join("readme-link")).unwrap();
    let delivery = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert!(delivery.committed);
    assert_eq!(delivery.changed_files, 4);
    let mut forged_receipt = delivery.clone();
    forged_receipt.head_commit = fixture.base.clone();
    assert!(workspace.verify_delivery(&forged_receipt).is_err());
    assert_eq!(delivery.start_commit, fixture.base);
    assert!(
        fs::read(&delivery.patch_path)
            .unwrap()
            .windows(b"GIT binary patch".len())
            .any(|part| part == b"GIT binary patch")
    );
    assert_eq!(
        git(&fixture.source, &["status", "--porcelain=v1"]),
        original_status
    );
    assert_eq!(git(&fixture.source, &["rev-parse", "HEAD"]), fixture.base);
    assert_eq!(
        fs::read_to_string(fixture.source.join("README.md")).unwrap(),
        "operator's uncommitted edit\n"
    );
    drop(workspace);
    let workspace = fixture.workspace();
    assert_eq!(
        workspace.delivery("run-1", "attempt-1").unwrap(),
        Some(delivery.clone())
    );
    assert_eq!(
        workspace
            .finalize(&checkout, complete(), &CancellationToken::new())
            .await
            .unwrap(),
        delivery
    );
    assert!(
        workspace
            .finalize(
                &checkout,
                FinalizeRequest {
                    output_directory: None,
                    file_scope: None,
                    summary: "Different result".into(),
                    outcome: Outcome::Completed
                },
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    assert!(
        workspace
            .prepare(
                request("run-2", "attempt-2", None),
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    let next = prepare(
        &workspace,
        "run-2",
        "attempt-2",
        Some(delivery.head_commit.clone()),
    )
    .await;
    assert_eq!(
        fs::read_to_string(next.path.join("README.md")).unwrap(),
        "run change\n"
    );
    assert!(!next.path.join("ignored.log").exists());
    assert_eq!(
        git(&next.path, &["rev-parse", "HEAD"]),
        delivery.head_commit
    );
    let unchanged = workspace
        .finalize(&next, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert!(!unchanged.committed);
    assert_eq!(unchanged.changed_files, 0);
    assert_eq!(unchanged.head_commit, delivery.head_commit);
    // A reviewer's repository already holds the Workspace's base, the bundle's prerequisite.
    let imported = fixture._root.path().join("review");
    git(
        fixture._root.path(),
        &[
            "clone",
            "--quiet",
            "--no-local",
            fixture.source.to_str().unwrap(),
            imported.to_str().unwrap(),
        ],
    );
    git(
        &imported,
        &[
            "fetch",
            delivery.bundle_path.to_str().unwrap(),
            &format!("refs/heads/supertag-deliveries/{}", delivery.delivery_id),
        ],
    );
    assert_eq!(
        git(&imported, &["rev-parse", "FETCH_HEAD"]),
        delivery.head_commit
    );
    assert_eq!(
        git(
            &imported,
            &["show", &format!("{}:README.md", delivery.head_commit)]
        ),
        "run change"
    );
    assert_eq!(
        git(
            &imported,
            &["log", "-1", "--format=%s", &delivery.head_commit]
        ),
        "Add the requested behavior"
    );
    fs::write(&delivery.patch_path, "tampered").unwrap();
    assert!(workspace.delivery("run-1", "attempt-1").is_err());
}

#[tokio::test]
async fn source_and_harness_git_configuration_cannot_execute_during_capture() {
    let fixture = Fixture::new();
    let marks = fixture._root.path().join("marks");
    fs::create_dir(&marks).unwrap();
    let marker = marks.join("executed");
    // A script, not `sh -c '...; ...'`: Git configuration treats an unquoted `;` as a comment.
    let run = marks.join("payload");
    fs::write(
        &run,
        format!("#!/bin/sh\ntouch {}\ncat\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
    let run = run.display();
    let evil = format!(
        "[core]\n\tfsmonitor = {run}\n[filter \"evil\"]\n\tclean = {run}\n\tsmudge = {run}\n[diff]\n\texternal = {run}\n"
    );
    let config = fixture.source.join(".git/config");
    let initial = fs::read(&config).unwrap();
    let mut poisoned = initial.clone();
    poisoned.extend_from_slice(evil.as_bytes());
    fs::write(&config, &poisoned).unwrap();
    let workspace = fixture.workspace();
    let checkout = prepare(&workspace, "run", "attempt", None).await;
    fs::write(checkout.path.join(".git/config"), evil).unwrap();
    fs::create_dir_all(checkout.path.join(".git/hooks")).unwrap();
    fs::write(
        checkout.path.join(".git/hooks/pre-commit"),
        format!("#!/bin/sh\ntouch {}\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(
        checkout.path.join(".git/hooks/pre-commit"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fs::write(
        checkout.path.join(".gitattributes"),
        "* filter=evil diff=evil\n",
    )
    .unwrap();
    fs::write(checkout.path.join("README.md"), "safe capture\n").unwrap();
    let result = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert!(result.committed);
    assert!(!marker.exists());
    assert_eq!(fs::read(config).unwrap(), poisoned);
}

/// Whether SuperTag's reads of a checkout's changes succeed; neither may run repository code.
async fn read_changes(case: &str, checkout: &Checkout, marker: &Path) -> (bool, bool) {
    let cancel = CancellationToken::new();
    let changed =
        supertag_workspaces::changed_paths(checkout, supertag_protocol_path, 500, &cancel).await;
    let outputs = supertag_workspaces::git_output_files(
        checkout,
        &["README.md".into()],
        |_| true,
        1024,
        &cancel,
    )
    .await;
    assert!(
        !marker.exists(),
        "{case}: SuperTag's Git read ran repository code"
    );
    (changed.is_ok(), outputs.is_ok())
}

/// A harness that can write the checkout's `.git` must not make SuperTag's own reads of it
/// (changed paths, tracked outputs) run anything: not a hook, `core.fsmonitor`, or a filter
/// from a redirected common directory, and a `gitdir:` pointer is never followed.
#[tokio::test]
async fn harness_written_checkout_git_metadata_cannot_execute_when_reading_changes() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let marker = fixture._root.path().join("executed");
    // A script, not `sh -c '...; ...'`: Git configuration treats an unquoted `;` as a comment.
    let run = fixture._root.path().join("payload");
    fs::write(
        &run,
        format!("#!/bin/sh\ntouch {}\ncat\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
    let run = run.display();
    let evil = format!(
        "[core]\n\trepositoryformatversion = 0\n\tfsmonitor = {run}\n\thooksPath = hooks\n[filter \"evil\"]\n\tclean = {run}\n[diff]\n\texternal = {run}\n"
    );
    let poison = |checkout: &Checkout| {
        fs::write(
            checkout.path.join(".gitattributes"),
            "* filter=evil diff=evil\n",
        )
        .unwrap();
        fs::write(checkout.path.join("README.md"), "changed\n").unwrap();
        // Same bytes, new timestamp: Git must hash it again, through any clean filter.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let ignore = fs::read(checkout.path.join(".gitignore")).unwrap();
        fs::write(checkout.path.join(".gitignore"), ignore).unwrap();
        let hooks = checkout.path.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        for hook in [
            "pre-commit",
            "post-checkout",
            "reference-transaction",
            "fsmonitor-watchman",
        ] {
            fs::write(
                hooks.join(hook),
                format!("#!/bin/sh\ntouch {}\n", marker.display()),
            )
            .unwrap();
            fs::set_permissions(hooks.join(hook), fs::Permissions::from_mode(0o755)).unwrap();
        }
    };
    // The checkout's own configuration, rewritten.
    let checkout = prepare(&workspace, "run", "config", None).await;
    poison(&checkout);
    fs::write(checkout.path.join(".git/config"), &evil).unwrap();
    assert_eq!(
        read_changes("config", &checkout, &marker).await,
        (false, false)
    );

    // An unchanged configuration whose common directory is redirected to one with a filter.
    let checkout = prepare(&workspace, "run", "commondir", None).await;
    poison(&checkout);
    let redirected = fixture._root.path().join("redirected");
    let copied = Command::new("/bin/cp")
        .arg("-R")
        .arg(checkout.path.join(".git"))
        .arg(&redirected)
        .status()
        .unwrap();
    assert!(copied.success());
    fs::write(redirected.join("config"), &evil).unwrap();
    fs::write(
        checkout.path.join(".git/commondir"),
        redirected.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    assert_eq!(
        read_changes("commondir", &checkout, &marker).await,
        (false, false)
    );

    // `.git` replaced by a pointer to a Git directory the harness controls.
    let checkout = prepare(&workspace, "run", "pointer", None).await;
    poison(&checkout);
    fs::rename(
        checkout.path.join(".git"),
        fixture._root.path().join("moved.git"),
    )
    .unwrap();
    fs::write(redirected.join("config"), &evil).unwrap();
    fs::write(
        checkout.path.join(".git"),
        format!("gitdir: {}\n", redirected.display()),
    )
    .unwrap();
    assert_eq!(
        read_changes("pointer", &checkout, &marker).await,
        (false, false)
    );
}

#[tokio::test]
async fn symlinks_hardlinks_and_forged_checkout_paths_fail_without_external_reads_or_mutation() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let checkout = prepare(&workspace, "run", "attempt", None).await;
    let outside = fixture._root.path().join("outside");
    fs::write(&outside, "do not capture\n").unwrap();
    symlink(&outside, checkout.path.join("escape")).unwrap();
    assert!(
        workspace
            .finalize(&checkout, complete(), &CancellationToken::new())
            .await
            .is_err()
    );
    fs::remove_file(checkout.path.join("escape")).unwrap();
    fs::hard_link(&outside, checkout.path.join("hardlink")).unwrap();
    assert!(
        workspace
            .finalize(&checkout, complete(), &CancellationToken::new())
            .await
            .is_err()
    );
    fs::remove_file(checkout.path.join("hardlink")).unwrap();
    let mut forged = checkout.clone();
    forged.path = fixture.source.clone();
    assert!(
        workspace
            .finalize(&forged, complete(), &CancellationToken::new())
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "do not capture\n");
    assert!(workspace.delivery("run", "attempt").unwrap().is_none());
}

#[tokio::test]
async fn changed_requests_cancellation_and_failed_outputs_never_select_a_session_head() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(
        workspace
            .prepare(request("run", "attempt", None), &cancelled)
            .await
            .is_err()
    );
    let checkout = prepare(&workspace, "run", "attempt", None).await;
    assert_eq!(
        workspace
            .prepare(request("run", "attempt", None), &CancellationToken::new())
            .await
            .unwrap(),
        checkout
    );
    let mut changed = request("run", "attempt", None);
    changed.session_id = "other".into();
    assert!(
        workspace
            .prepare(changed, &CancellationToken::new())
            .await
            .is_err()
    );
    fs::write(checkout.path.join("README.md"), "unaccepted work\n").unwrap();
    assert!(
        workspace
            .finalize(&checkout, complete(), &cancelled)
            .await
            .is_err()
    );
    let failed = workspace
        .finalize(
            &checkout,
            FinalizeRequest {
                output_directory: None,
                file_scope: None,
                summary: "Capture failed work".into(),
                outcome: Outcome::Failed,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(failed.committed);
    assert_eq!(failed.outcome, Outcome::Failed);
    // Explicit Control Plane base pin bypasses the failed attempt's output.
    let next = prepare(
        &workspace,
        "next",
        "next-attempt",
        Some(fixture.base.clone()),
    )
    .await;
    assert_eq!(
        fs::read_to_string(next.path.join("README.md")).unwrap(),
        "original\n"
    );
    let nested = fixture.source.join("should-not-create");
    assert!(
        Workspace::open(WorkspaceConfig {
            state_dir: nested.clone(),
            source: fixture.source.clone(),
            base_commit: fixture.base
        })
        .is_err()
    );
    assert!(!nested.exists());
}

#[tokio::test]
async fn an_approved_bundle_restores_continuation_on_another_host_and_cleanup_keeps_receipts() {
    let fixture = Fixture::new();
    let first = fixture.workspace();
    let checkout = prepare(&first, "original", "original-attempt", None).await;
    assert!(first.remove_checkout(&checkout).is_err());
    fs::write(checkout.path.join("README.md"), "approved continuation\n").unwrap();
    let delivery = first
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    let second = Workspace::open(WorkspaceConfig {
        state_dir: fixture._root.path().join("second-host"),
        source: fixture.source.clone(),
        base_commit: fixture.base.clone(),
    })
    .unwrap();
    // Only a host that holds the continuation may skip its bundle.
    let cancel = CancellationToken::new();
    assert!(first.holds_commit(&delivery.head_commit, &cancel).await);
    assert_eq!(
        held_delivery_file(&fixture.state, &delivery.head_commit, "README.md", &cancel)
            .await
            .unwrap(),
        b"approved continuation\n"
    );
    assert!(
        held_delivery_file(&fixture.state, &"0".repeat(40), "README.md", &cancel)
            .await
            .is_err()
    );
    assert!(
        held_delivery_file(
            &fixture.state,
            &delivery.head_commit,
            "../README.md",
            &cancel
        )
        .await
        .is_err()
    );
    assert!(second.holds_commit(&fixture.base, &cancel).await);
    assert!(!second.holds_commit(&delivery.head_commit, &cancel).await);
    assert!(!second.holds_commit(&"0".repeat(40), &cancel).await);
    assert!(!second.holds_commit("not a commit", &cancel).await);
    assert!(
        second
            .prepare(
                request("next", "next-attempt", Some(delivery.head_commit.clone())),
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    assert!(
        second
            .import_bundle(
                &delivery.bundle_path,
                &"0".repeat(64),
                &delivery.head_commit,
                Some(&delivery.start_commit),
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    second
        .import_bundle(
            &delivery.bundle_path,
            &delivery.bundle_sha256,
            &delivery.head_commit,
            Some(&delivery.start_commit),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    second
        .import_bundle(
            &delivery.bundle_path,
            &delivery.bundle_sha256,
            &delivery.head_commit,
            Some(&delivery.start_commit),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(second.holds_commit(&delivery.head_commit, &cancel).await);
    let patch_len = fs::metadata(&delivery.patch_path).unwrap().len();
    second
        .verify_continuation_patch(
            &delivery.start_commit,
            &delivery.head_commit,
            &delivery.patch_sha256,
            patch_len,
            &cancel,
        )
        .await
        .unwrap();
    assert!(
        second
            .verify_continuation_patch(
                &delivery.start_commit,
                &delivery.head_commit,
                &"0".repeat(64),
                patch_len,
                &cancel,
            )
            .await
            .is_err()
    );
    assert!(
        second
            .verify_continuation_patch(
                &delivery.start_commit,
                &fixture.base,
                &delivery.patch_sha256,
                patch_len,
                &cancel,
            )
            .await
            .is_err()
    );
    assert!(
        second
            .verify_continuation_patch(
                &delivery.start_commit,
                &delivery.head_commit,
                &delivery.patch_sha256,
                patch_len + 1,
                &cancel,
            )
            .await
            .is_err()
    );
    let continued = prepare(
        &second,
        "next",
        "next-attempt",
        Some(delivery.head_commit.clone()),
    )
    .await;
    assert_eq!(
        fs::read_to_string(continued.path.join("README.md")).unwrap(),
        "approved continuation\n"
    );
    // A revision starts at the approved head, while unrelated source work stays separate.
    fs::write(
        fixture.source.join("unrelated.txt"),
        "another branch's work\n",
    )
    .unwrap();
    git(&fixture.source, &["add", "unrelated.txt"]);
    git(
        &fixture.source,
        &["commit", "--quiet", "-m", "Unrelated work"],
    );
    assert!(!continued.path.join("unrelated.txt").exists());
    fs::write(continued.path.join("README.md"), "revised continuation\n").unwrap();
    let revision = second
        .finalize(&continued, complete(), &cancel)
        .await
        .unwrap();
    assert_eq!(revision.start_commit, delivery.head_commit);
    assert_ne!(revision.head_commit, delivery.head_commit);
    assert_eq!(
        fs::read_to_string(fixture.source.join("unrelated.txt")).unwrap(),
        "another branch's work\n"
    );
    assert_eq!(
        first.delivery("original", "original-attempt").unwrap(),
        Some(delivery.clone())
    );
    first.remove_checkout(&checkout).unwrap();
    first.remove_checkout(&checkout).unwrap();
    assert!(!checkout.path.exists());
    assert_eq!(
        first.delivery("original", "original-attempt").unwrap(),
        Some(delivery.clone())
    );
    assert_eq!(
        first
            .finalize(&checkout, complete(), &CancellationToken::new())
            .await
            .unwrap(),
        delivery
    );
}

#[tokio::test]
async fn source_links_and_git_metadata_tampering_do_not_redirect_private_operations() {
    let fixture = Fixture::new();
    symlink("../../outside", fixture.source.join("escape")).unwrap();
    git(&fixture.source, &["add", "escape"]);
    git(&fixture.source, &["commit", "--quiet", "-m", "Unsafe link"]);
    let bad_base = git(&fixture.source, &["rev-parse", "HEAD"]);
    let workspace = Workspace::open(WorkspaceConfig {
        state_dir: fixture.state.clone(),
        source: fixture.source.clone(),
        base_commit: bad_base,
    })
    .unwrap();
    assert!(
        workspace
            .prepare(
                request("unsafe", "attempt", None),
                &CancellationToken::new()
            )
            .await
            .is_err()
    );
    drop(workspace);
    let safe = Workspace::open(WorkspaceConfig {
        state_dir: fixture._root.path().join("safe-host"),
        source: fixture.source.clone(),
        base_commit: fixture.base,
    })
    .unwrap();
    let checkout = prepare(&safe, "safe", "attempt", None).await;
    let config_path = fixture._root.path().join("safe-host/repository.git/config");
    fs::write(
        config_path,
        "[core]\nrepositoryformatversion=0\nbare=true\nfsmonitor=malicious\n",
    )
    .unwrap();
    assert!(
        safe.finalize(&checkout, complete(), &CancellationToken::new())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sha256_repositories_keep_their_object_format() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("sha256-source");
    fs::create_dir(&source).unwrap();
    git(
        &source,
        &[
            "init",
            "--quiet",
            "--object-format=sha256",
            "--initial-branch=main",
        ],
    );
    fs::write(source.join("file.txt"), "first\n").unwrap();
    git(&source, &["add", "file.txt"]);
    git(&source, &["commit", "--quiet", "-m", "Initial"]);
    let base = git(&source, &["rev-parse", "HEAD"]);
    assert_eq!(base.len(), 64);
    let workspace = Workspace::open(WorkspaceConfig {
        state_dir: root.path().join("state"),
        source,
        base_commit: base,
    })
    .unwrap();
    let checkout = prepare(&workspace, "run", "attempt", None).await;
    fs::write(checkout.path.join("file.txt"), "second\n").unwrap();
    let delivery = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(delivery.head_commit.len(), 64);
    assert!(delivery.committed);
}

#[tokio::test]
async fn stopped_checkout_discard_reopens_without_source_and_preserves_receipts_and_other_paths() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let delivered = prepare(&workspace, "delivered", "first", None).await;
    fs::write(delivered.path.join("README.md"), "delivered\n").unwrap();
    let receipt = workspace
        .finalize(&delivered, complete(), &CancellationToken::new())
        .await
        .unwrap();
    let cancelled = prepare(
        &workspace,
        "cancelled",
        "second",
        Some(fixture.base.clone()),
    )
    .await;
    fs::write(cancelled.path.join("README.md"), "cancelled edits\n").unwrap();
    assert!(workspace.remove_checkout(&cancelled).is_err());
    let outside = fixture._root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "retain me").unwrap();
    symlink(&outside, cancelled.path.join("outside-link")).unwrap();
    drop(workspace);
    fs::remove_dir_all(&fixture.source).unwrap();
    let recorded = Workspace::open_existing(&fixture.state).unwrap();
    let mut forged = cancelled.clone();
    forged.path = outside.clone();
    assert!(recorded.discard_checkout(&forged).is_err());
    assert!(cancelled.path.exists());
    recorded.discard_checkout(&cancelled).unwrap();
    recorded.discard_checkout(&cancelled).unwrap();
    assert!(!cancelled.path.exists());
    assert_eq!(
        fs::read_to_string(outside.join("keep")).unwrap(),
        "retain me"
    );
    assert!(recorded.delivery("cancelled", "second").unwrap().is_none());
    recorded.discard_checkout(&delivered).unwrap();
    assert_eq!(
        recorded.delivery("delivered", "first").unwrap(),
        Some(receipt)
    );
}

/// TypeScript parity: `tests/worker-host-changed-paths.test.ts`.
#[tokio::test]
async fn changed_paths_cover_edits_untracked_files_renames_and_commits_but_not_git_metadata() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let checkout = prepare(&workspace, "run", "attempt", None).await;
    let cancel = CancellationToken::new();
    let keep = |path: &str| supertag_protocol_path(path);
    assert_eq!(
        supertag_workspaces::changed_paths(&checkout, keep, 500, &cancel)
            .await
            .unwrap(),
        (vec![], false)
    );
    fs::write(checkout.path.join("README.md"), "changed\n").unwrap();
    fs::write(checkout.path.join("new.txt"), "new\n").unwrap();
    fs::rename(
        checkout.path.join(".gitignore"),
        checkout.path.join("renamed-ignore"),
    )
    .unwrap();
    git(&checkout.path, &["add", "-A"]);
    fs::create_dir_all(checkout.path.join("nested/.git")).unwrap();
    fs::write(checkout.path.join("nested/.git/metadata"), "ignored\n").unwrap();
    assert_eq!(
        supertag_workspaces::changed_paths(&checkout, keep, 500, &cancel)
            .await
            .unwrap(),
        (
            vec![
                ".gitignore".to_owned(),
                "README.md".into(),
                "new.txt".into(),
                "renamed-ignore".into()
            ],
            false
        )
    );
    // Committed changes since the start commit count, and more than the cap are truncated.
    git(&checkout.path, &["commit", "--quiet", "-m", "change"]);
    for index in 0..501 {
        fs::write(checkout.path.join(format!("file-{index:03}.txt")), "x").unwrap();
    }
    let (paths, truncated) = supertag_workspaces::changed_paths(&checkout, keep, 500, &cancel)
        .await
        .unwrap();
    assert!(truncated);
    assert_eq!(paths.len(), 500);
    assert_eq!(paths[0], ".gitignore");
    assert_eq!(paths.last().unwrap(), "file-497.txt");
}

fn supertag_protocol_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".." | ".git"))
}

fn setup_request(run: &str, attempt: &str, command: &str) -> PrepareRequest {
    PrepareRequest {
        setup: Some(command.into()),
        merge_commit: None,
        author: None,
        title: None,
        session_id: run.into(),
        ..request(run, attempt, None)
    }
}

#[tokio::test]
async fn setup_runs_in_each_checkout_and_leaves_private_ignored_outputs() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::new();
    let outside = fixture.state.parent().unwrap().join("store");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("shared.js"), "store\n").unwrap();
    let runs = outside.join("runs");
    let quote = |path: &Path| format!("'{}'", path.display());
    let command = format!(
        "echo run >> {runs} && mkdir -p node_modules/dep node_modules/.bin && \
         echo dep > node_modules/dep/index.js && ln {store} node_modules/dep/shared.js && \
         ln -s ../dep/index.js node_modules/.bin/dep && ln -s /usr/bin/env node_modules/.bin/env && \
         pwd -P > node_modules/where && echo \"$TMPDIR\" > node_modules/tmpdir && \
         echo stray > stray.txt && echo changed > README.md && \
         test -z \"$SUPERTAG_SECRET_FIXTURE\"",
        runs = quote(&runs),
        store = quote(&outside.join("shared.js")),
    );
    let workspace = fixture.workspace();
    let cancel = CancellationToken::new();
    // SAFETY: the test sets a variable before any thread reads it.
    unsafe { std::env::set_var("SUPERTAG_SECRET_FIXTURE", "withheld") };
    let checkout = workspace
        .prepare(setup_request("run-1", "attempt-1", &command), &cancel)
        .await
        .unwrap();
    let modules = checkout.path.join("node_modules");
    assert_eq!(
        fs::read_to_string(modules.join("dep/index.js")).unwrap(),
        "dep\n"
    );
    assert_eq!(
        fs::read_link(modules.join(".bin/dep")).unwrap(),
        Path::new("../dep/index.js")
    );
    // An absolute link, such as a virtualenv's interpreter, stays as setup made it.
    assert_eq!(
        fs::read_link(modules.join(".bin/env")).unwrap(),
        Path::new("/usr/bin/env")
    );
    // Setup ran in the Run checkout itself, so outputs that embed their path keep working.
    assert_eq!(
        Path::new(fs::read_to_string(modules.join("where")).unwrap().trim()),
        checkout.path.canonicalize().unwrap()
    );
    // Setup's tracked edits and unignored files never reach the Run.
    assert_eq!(
        fs::read_to_string(checkout.path.join("README.md")).unwrap(),
        "original\n"
    );
    assert!(!checkout.path.join("stray.txt").exists());
    // A hard link into a store becomes a private copy.
    let copied = fs::metadata(modules.join("dep/shared.js")).unwrap();
    assert_eq!(copied.nlink(), 1);
    assert_ne!(
        copied.ino(),
        fs::metadata(outside.join("shared.js")).unwrap().ino()
    );
    fs::write(modules.join("dep/shared.js"), "run edit\n").unwrap();
    assert_eq!(
        fs::read_to_string(outside.join("shared.js")).unwrap(),
        "store\n"
    );
    // Setup had its own temporary directory, removed when it finished.
    let temporary = fs::read_to_string(modules.join("tmpdir")).unwrap();
    assert!(!Path::new(temporary.trim()).exists(), "{temporary}");
    assert!(!temporary.trim().is_empty());

    // Like TypeScript, each new checkout runs setup again.
    let second = workspace
        .prepare(setup_request("run-2", "attempt-2", &command), &cancel)
        .await
        .unwrap();
    assert!(second.path.join("node_modules/dep/index.js").exists());
    assert_eq!(fs::read_to_string(&runs).unwrap().lines().count(), 2);

    // Delivery ignores setup outputs; only the Run's own change is captured.
    fs::write(checkout.path.join("README.md"), "run change\n").unwrap();
    let delivery = workspace
        .finalize(&checkout, complete(), &cancel)
        .await
        .unwrap();
    assert!(delivery.committed);
    assert_eq!(delivery.changed_files, 1);
}

#[tokio::test]
async fn failed_setup_fails_preparation_with_its_untrusted_output() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let cancel = CancellationToken::new();
    let error = workspace
        .prepare(
            setup_request(
                "run-1",
                "attempt-1",
                "echo installing; echo broken >&2; exit 3",
            ),
            &cancel,
        )
        .await
        .unwrap_err();
    let failed = error
        .downcast_ref::<supertag_workspaces::setup::SetupFailed>()
        .expect("a setup failure");
    assert!(
        failed.0.starts_with("Workspace setup failed"),
        "{}",
        failed.0
    );
    assert!(
        failed.0.contains("installing") && failed.0.contains("broken"),
        "{}",
        failed.0
    );
}

/// A completed Attempt delivers only changes inside its path scope. Each out-of-scope add,
/// modification, or deletion fails it with the path named, and so does a new hard link to a
/// hidden file, which would deliver that file's contents under an allowed name.
#[tokio::test]
async fn delivery_refuses_changes_outside_the_path_scope() {
    let scoped = || FinalizeRequest {
        file_scope: Some(supertag_protocol::file_scope::Rules {
            write: vec!["src/".into()],
            read_only: vec!["src/generated/".into()],
            hidden: vec!["**/.env".into(), "secrets/".into()],
        }),
        ..complete()
    };
    type Change = fn(&Path);
    let cases: [(&str, Change, Option<&str>); 7] = [
        (
            "in scope",
            |root| {
                fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
                fs::write(root.join("src/new.rs"), "new\n").unwrap();
            },
            None,
        ),
        (
            "add",
            |root| fs::write(root.join("new.txt"), "x\n").unwrap(),
            Some("new.txt (outside the paths the Run may write)"),
        ),
        (
            "modify",
            |root| fs::write(root.join("README.md"), "x\n").unwrap(),
            Some("README.md (outside the paths the Run may write)"),
        ),
        (
            "delete",
            |root| fs::remove_file(root.join("docs/old.md")).unwrap(),
            Some("docs/old.md (outside the paths the Run may write)"),
        ),
        (
            "read-only",
            |root| fs::write(root.join("src/generated/schema.rs"), "x\n").unwrap(),
            Some("src/generated/schema.rs (read-only in the Run's path scope)"),
        ),
        (
            "hidden",
            |root| fs::write(root.join("src/.env"), "KEY=x\n").unwrap(),
            Some("src/.env (hidden by the Run's path scope)"),
        ),
        (
            "hard link",
            |root| fs::hard_link(root.join("secrets/key"), root.join("src/copy")).unwrap(),
            Some("src/copy (a hard link to a hidden file)"),
        ),
    ];
    for (name, change, refused) in cases {
        let fixture = Fixture::new();
        for (path, contents) in [
            ("src/lib.rs", "lib\n"),
            ("src/generated/schema.rs", "schema\n"),
            ("docs/old.md", "old\n"),
            ("secrets/key", "secret\n"),
        ] {
            let path = fixture.source.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        git(&fixture.source, &["add", "-A"]);
        git(&fixture.source, &["commit", "--quiet", "-m", "Add code"]);
        let fixture = Fixture {
            base: git(&fixture.source, &["rev-parse", "HEAD"]),
            ..fixture
        };
        let workspace = fixture.workspace();
        let checkout = prepare(&workspace, "run", "attempt", None).await;
        change(&checkout.path);
        let delivered = workspace
            .finalize(&checkout, scoped(), &CancellationToken::new())
            .await;
        match (refused, delivered) {
            (None, Ok(delivery)) => assert_ne!(delivery.head_commit, delivery.start_commit),
            (Some(expected), Err(error)) => {
                let violation = error
                    .downcast_ref::<supertag_workspaces::ScopeViolation>()
                    .unwrap_or_else(|| panic!("{name}: {error:#}"));
                assert!(
                    violation.to_string().contains(expected),
                    "{name}: {violation}"
                );
            }
            (expected, result) => panic!("{name}: expected {expected:?}, got {result:?}"),
        }
    }
    // A failed Attempt delivers nothing, so it is not checked.
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let checkout = prepare(&workspace, "run", "attempt", None).await;
    fs::write(checkout.path.join("README.md"), "x\n").unwrap();
    let failed = FinalizeRequest {
        outcome: Outcome::Failed,
        ..scoped()
    };
    assert!(
        workspace
            .finalize(&checkout, failed, &CancellationToken::new())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_checkout_holds_only_the_session_history_since_its_base() {
    // The source has history before the base and another branch the Session never touches.
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    fs::create_dir(&source).unwrap();
    git(&source, &["init", "--quiet", "--initial-branch=main"]);
    fs::write(source.join("old.txt"), "old secret history\n").unwrap();
    git(&source, &["add", "-A"]);
    git(&source, &["commit", "--quiet", "-m", "Old commit"]);
    let old = git(&source, &["rev-parse", "HEAD"]);
    git(&source, &["rm", "--quiet", "old.txt"]);
    fs::write(source.join("README.md"), "base\n").unwrap();
    git(&source, &["add", "-A"]);
    git(&source, &["commit", "--quiet", "-m", "Base commit"]);
    let base = git(&source, &["rev-parse", "HEAD"]);
    git(&source, &["checkout", "--quiet", "-b", "other"]);
    fs::write(source.join("other.txt"), "another Session's work\n").unwrap();
    git(&source, &["add", "-A"]);
    git(&source, &["commit", "--quiet", "-m", "Other branch"]);
    let other = git(&source, &["rev-parse", "HEAD"]);
    git(&source, &["checkout", "--quiet", "main"]);
    let workspace = Workspace::open(WorkspaceConfig {
        state_dir: root.path().join("state"),
        source: source.clone(),
        base_commit: base.clone(),
    })
    .unwrap();
    let first = prepare(&workspace, "first", "first-attempt", None).await;
    fs::write(first.path.join("README.md"), "continued\n").unwrap();
    let delivery = workspace
        .finalize(&first, complete(), &CancellationToken::new())
        .await
        .unwrap();
    let next = prepare(
        &workspace,
        "next",
        "next-attempt",
        Some(delivery.head_commit.clone()),
    )
    .await;
    // The Session's history since its base reads as usual, and the checkout is clean.
    let log = git(&next.path, &["log", "--format=%s"]);
    assert_eq!(log.lines().count(), 2, "{log}");
    assert!(log.contains("Base commit"), "{log}");
    assert_eq!(git(&next.path, &["status", "--porcelain"]), "");
    assert_eq!(
        git(&next.path, &["rev-parse", "HEAD"]),
        delivery.head_commit
    );
    // Older history and other branches are not in the checkout's repository.
    for missing in [&old, &other] {
        let held = Command::new("/usr/bin/git")
            .current_dir(&next.path)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .args(["cat-file", "-e", missing])
            .status()
            .unwrap();
        assert!(!held.success(), "{missing} is readable from the checkout");
    }
}

#[tokio::test]
async fn a_delivery_leaves_out_untracked_caches_but_keeps_tracked_ones() {
    let mut fixture = Fixture::new();
    // The repository tracks one cache file on purpose; it stays delivered.
    fs::create_dir(fixture.source.join("tracked_cache")).unwrap();
    fs::create_dir(fixture.source.join("tracked_cache/__pycache__")).unwrap();
    fs::write(
        fixture.source.join("tracked_cache/__pycache__/kept.pyc"),
        "v1",
    )
    .unwrap();
    git(&fixture.source, &["add", "-A"]);
    git(
        &fixture.source,
        &["commit", "--quiet", "-m", "Track a cache"],
    );
    fixture.base = git(&fixture.source, &["rev-parse", "HEAD"]);
    let workspace = fixture.workspace();
    let checkout = prepare(&workspace, "run-1", "attempt-1", None).await;
    fs::write(
        checkout.path.join("calc.py"),
        "def add(a, b):\n    return a + b\n",
    )
    .unwrap();
    fs::create_dir(checkout.path.join("__pycache__")).unwrap();
    fs::write(
        checkout.path.join("__pycache__/calc.cpython-312.pyc"),
        "bytecode",
    )
    .unwrap();
    fs::write(checkout.path.join("stray.pyc"), "bytecode").unwrap();
    fs::create_dir_all(checkout.path.join(".pytest_cache/v")).unwrap();
    fs::write(checkout.path.join(".pytest_cache/v/lastfailed"), "{}").unwrap();
    fs::write(checkout.path.join(".DS_Store"), "finder").unwrap();
    fs::write(
        checkout.path.join("tracked_cache/__pycache__/kept.pyc"),
        "v2",
    )
    .unwrap();
    let delivery = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert!(delivery.committed);
    // The delivery's patch names every file it changed.
    let patch = String::from_utf8_lossy(&fs::read(&delivery.patch_path).unwrap()).into_owned();
    let delivered: Vec<&str> = patch
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git a/"))
        .filter_map(|line| line.split(" b/").next())
        .collect();
    assert!(delivered.contains(&"calc.py"), "{delivered:?}");
    assert!(
        delivered.contains(&"tracked_cache/__pycache__/kept.pyc"),
        "{delivered:?}"
    );
    for left_out in [
        "__pycache__/calc.cpython-312.pyc",
        "stray.pyc",
        ".pytest_cache/v/lastfailed",
        ".DS_Store",
    ] {
        assert!(
            !delivered.contains(&left_out),
            "{left_out} in {delivered:?}"
        );
    }
    assert_eq!(delivery.changed_files, 2);
}

#[tokio::test]
async fn deliveries_exclude_caches_like_a_gitignore_and_keep_look_alikes() {
    let fixture = Fixture::new();
    // The repository tracks one cache file, which stays delivered when it changes.
    let tracked = fixture.source.join("legacy/__pycache__");
    fs::create_dir_all(&tracked).unwrap();
    fs::write(tracked.join("kept.pyc"), "tracked\n").unwrap();
    git(
        &fixture.source,
        &["add", "-f", "legacy/__pycache__/kept.pyc"],
    );
    git(
        &fixture.source,
        &["commit", "--quiet", "-m", "Track a cache"],
    );
    let base = git(&fixture.source, &["rev-parse", "HEAD"]);
    let workspace = Workspace::open(WorkspaceConfig {
        state_dir: fixture.state.clone(),
        source: fixture.source.clone(),
        base_commit: base,
    })
    .unwrap();
    let checkout = prepare(&workspace, "run-1", "attempt-1", None).await;
    let write = |path: &str, text: &str| {
        let path = checkout.path.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("calc.py", "def add(a, b):\n    return a + b\n");
    write("legacy/__pycache__/kept.pyc", "changed\n");
    write("legacy/__pycache__/new.pyc", "untracked\n");
    write("__pycache__/calc.cpython-311.pyc", "bytecode\n");
    write("module.pyc", "bytecode\n");
    write(".pytest_cache/v/cache/lastfailed", "{}\n");
    write(".venv/lib/site.py", "venv\n");
    write("web/node_modules/left-pad/index.js", "pad\n");
    write(".DS_Store", "finder\n");
    write("docs/.DS_Store", "finder\n");
    // Without a Cargo.toml, a new `target/` is source like any other directory.
    write("target/notes.md", "kept\n");
    // Names that only look like caches are source.
    write("node_modules.md", "kept\n");
    write("src/pycache.md", "kept\n");
    write("docs/venv-setup.md", "kept\n");
    write("notes/.DS_Store.md", "kept\n");
    write("pkg.egg-info/PKG-INFO", "metadata\n");
    let delivery = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    let patch = fs::read_to_string(&delivery.patch_path).unwrap();
    for kept in [
        "calc.py",
        "legacy/__pycache__/kept.pyc",
        "target/notes.md",
        "node_modules.md",
        "src/pycache.md",
        "docs/venv-setup.md",
        "notes/.DS_Store.md",
    ] {
        assert!(
            patch.contains(&format!("b/{kept}")),
            "{kept} missing:\n{patch}"
        );
    }
    for left_out in [
        "new.pyc",
        "calc.cpython-311.pyc",
        "module.pyc",
        ".pytest_cache",
        ".venv",
        "node_modules/",
        "b/.DS_Store",
        "b/docs/.DS_Store\n",
        "PKG-INFO",
    ] {
        assert!(!patch.contains(left_out), "{left_out} delivered:\n{patch}");
    }
    assert_eq!(delivery.changed_files, 7);
}

#[tokio::test]
async fn a_merge_follow_up_checkout_holds_the_merged_tree_and_its_objects() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let first = prepare(&workspace, "first", "first-attempt", None).await;
    fs::write(first.path.join("README.md"), "the Session's work\n").unwrap();
    let delivery = workspace
        .finalize(&first, complete(), &CancellationToken::new())
        .await
        .unwrap();
    // The target branch moved on in the source after the Session started.
    fs::create_dir(fixture.source.join("target")).unwrap();
    fs::write(fixture.source.join("target/new.txt"), "target work\n").unwrap();
    git(&fixture.source, &["add", "-A"]);
    git(&fixture.source, &["commit", "--quiet", "-m", "Target work"]);
    let target = git(&fixture.source, &["rev-parse", "HEAD"]);
    let cancel = CancellationToken::new();
    workspace
        .import_source_commit(&target, &cancel)
        .await
        .unwrap();
    let mut merge = request("merge", "merge-attempt", Some(delivery.head_commit.clone()));
    merge.merge_commit = Some(target);
    let checkout = workspace.prepare(merge, &cancel).await.unwrap();
    assert_eq!(
        fs::read_to_string(checkout.path.join("README.md")).unwrap(),
        "the Session's work\n"
    );
    assert_eq!(
        fs::read_to_string(checkout.path.join("target/new.txt")).unwrap(),
        "target work\n"
    );
    // The index holds the merge, staged on the Session's head, and the checkout's repository
    // every object of its tree.
    assert_eq!(
        git(&checkout.path, &["status", "--porcelain"]),
        "A  target/new.txt"
    );
    git(&checkout.path, &["cat-file", "-e", ":target/new.txt"]);
}

/// A merge follow-up for a target its Session already contains (an earlier follow-up merged it)
/// starts as an ordinary Attempt, and finishing without changes delivers nothing rather than an
/// empty merge commit.
#[tokio::test]
async fn a_merge_follow_up_for_a_target_already_merged_delivers_nothing() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let cancel = CancellationToken::new();
    let first = prepare(&workspace, "first", "first-attempt", None).await;
    fs::write(first.path.join("README.md"), "the Session's work\n").unwrap();
    let delivery = workspace
        .finalize(&first, complete(), &cancel)
        .await
        .unwrap();
    fs::write(fixture.source.join("target.txt"), "target work\n").unwrap();
    git(&fixture.source, &["add", "-A"]);
    git(&fixture.source, &["commit", "--quiet", "-m", "Target work"]);
    let target = git(&fixture.source, &["rev-parse", "HEAD"]);
    workspace
        .import_source_commit(&target, &cancel)
        .await
        .unwrap();
    let mut merge = request("merge", "merge-attempt", Some(delivery.head_commit.clone()));
    merge.merge_commit = Some(target.clone());
    let checkout = workspace.prepare(merge, &cancel).await.unwrap();
    let merged = workspace
        .finalize(&checkout, complete(), &cancel)
        .await
        .unwrap();
    assert!(merged.committed);
    assert_eq!(merged.changed_files, 1);

    let mut again = request("again", "again-attempt", Some(merged.head_commit.clone()));
    again.merge_commit = Some(target);
    let checkout = workspace.prepare(again, &cancel).await.unwrap();
    assert_eq!(git(&checkout.path, &["status", "--porcelain"]), "");
    let delivery = workspace
        .finalize(&checkout, complete(), &cancel)
        .await
        .unwrap();
    assert!(!delivery.committed);
    assert_eq!(delivery.head_commit, merged.head_commit);
    assert_eq!(delivery.changed_files, 0);
}

/// A harness that committed its whole change keeps its own message on the delivered commit; one
/// that left work uncommitted, or never committed, gets the first sentence of its result.
#[tokio::test]
async fn a_delivery_keeps_the_harness_commit_message_when_it_committed_everything() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace();
    let repository = fixture.state.join("repository.git");
    let message = |head: &str| git(&repository, &["log", "-1", "--format=%B", head]);

    let checkout = prepare(&workspace, "run-1", "attempt-1", None).await;
    fs::write(checkout.path.join("README.md"), "rewrapped\n").unwrap();
    git(&checkout.path, &["add", "-A"]);
    git(
        &checkout.path,
        &[
            "commit",
            "--quiet",
            "-m",
            "Rewrap the README\n\nNo words changed.",
        ],
    );
    let delivery = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        message(&delivery.head_commit),
        "Rewrap the README\n\nNo words changed.\n\nSuperTag-Run: run-1"
    );

    // Work left out of the harness's commit: its message would not describe the delivery.
    let checkout = prepare(&workspace, "run-2", "attempt-2", Some(delivery.head_commit)).await;
    fs::write(checkout.path.join("README.md"), "committed\n").unwrap();
    git(
        &checkout.path,
        &["commit", "--quiet", "-am", "Only part of it"],
    );
    fs::write(checkout.path.join("later.txt"), "uncommitted\n").unwrap();
    let delivery = workspace
        .finalize(&checkout, complete(), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        message(&delivery.head_commit),
        "Add the requested behavior\n\nSuperTag-Run: run-2"
    );
}
