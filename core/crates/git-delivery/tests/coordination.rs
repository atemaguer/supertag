//! mascc's coordination refs against a local bare remote: what a Worker Host fetches, hands its
//! store, and pushes back, and the refs it refuses to push.
use std::{path::Path, process::Command};

use supertag_git_delivery::{
    GitDelivery,
    coordination::{self, Pushed},
};
use supertag_protocol::v2::Workspace;
use supertag_workspaces::mascc::RefUpdate;
use tokio_util::sync::CancellationToken;

const MACHINE: &str = "st-0123abcd.0123456789abcdef";

fn git(directory: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .current_dir(directory)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "mascc")
        .env("GIT_AUTHOR_EMAIL", "mascc@localhost")
        .env("GIT_COMMITTER_NAME", "mascc")
        .env("GIT_COMMITTER_EMAIL", "mascc@localhost")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A commit in `repository` with one file, on top of `parent`.
fn batch(repository: &Path, text: &str, parent: Option<&str>) -> String {
    std::fs::write(repository.join("events.jsonl"), text).unwrap();
    let blob = git(repository, &["hash-object", "-w", "events.jsonl"]);
    let entry = format!("100644 blob {blob}\tevents.jsonl\n");
    let tree = {
        use std::io::Write as _;
        let mut child = Command::new("/usr/bin/git")
            .current_dir(repository)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["mktree"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(entry.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let mut args = vec!["commit-tree", tree.as_str(), "-m", "mascc log"];
    if let Some(parent) = parent {
        args.extend(["-p", parent]);
    }
    git(repository, &args)
}

struct Fixture {
    root: tempfile::TempDir,
    remote: std::path::PathBuf,
    workspace: Workspace,
    delivery: GitDelivery,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        let remote = base.join("remote.git");
        std::fs::create_dir(&remote).unwrap();
        git(&remote, &["init", "--bare", "--quiet"]);
        let workspace = Workspace {
            workspace_id: "app".into(),
            remote: format!("file://{}", remote.display()),
            ..Default::default()
        };
        let delivery = GitDelivery::for_host(&base.join("git")).unwrap();
        Self {
            root,
            remote,
            workspace,
            delivery,
        }
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.root.path().canonicalize().unwrap().join(name)
    }

    fn remote_refs(&self) -> String {
        git(
            &self.remote,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    }
}

#[tokio::test]
async fn a_host_fetches_every_host_s_refs_and_hands_its_store_only_what_is_new() {
    let fixture = Fixture::new();
    let cancel = CancellationToken::new();
    // Another host's log and work in progress, and a branch mascc must not fetch.
    let other = batch(&fixture.remote, "{\"seq\": 1}\n", None);
    git(
        &fixture.remote,
        &[
            "update-ref",
            "refs/mascc/hosts/st-other.0000000000000000/log",
            &other,
        ],
    );
    git(
        &fixture.remote,
        &["update-ref", "refs/mascc/wip/ws-other", &other],
    );
    git(&fixture.remote, &["update-ref", "refs/heads/main", &other]);
    // A state repository the exchange repository borrows objects from.
    let state = fixture.path("state.git");
    std::fs::create_dir(&state).unwrap();
    git(&state, &["init", "--bare", "--quiet"]);
    let exchange = fixture.path("mascc/store-hash/exchange.git");
    let fetched = fixture
        .delivery
        .fetch_coordination(
            &fixture.workspace,
            None,
            &exchange,
            std::slice::from_ref(&state),
            false,
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(
        fetched,
        [
            (
                "refs/mascc/hosts/st-other.0000000000000000/log".to_owned(),
                other.clone()
            ),
            ("refs/mascc/wip/ws-other".to_owned(), other.clone()),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(exchange.join("objects/info/alternates")).unwrap(),
        format!("{}\n", state.join("objects").display())
    );
    // The store gets the refs and a bundle of what it has not taken yet.
    let refs_in = fixture.path("in");
    coordination::write_refs_in(&exchange, &state, &refs_in, &cancel)
        .await
        .unwrap();
    let listed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(refs_in.join("refs.json")).unwrap()).unwrap();
    assert_eq!(
        listed,
        serde_json::json!([
            {"ref": "refs/mascc/hosts/st-other.0000000000000000/log", "value": other},
            {"ref": "refs/mascc/wip/ws-other", "value": other},
        ])
    );
    let bundle = refs_in.join("fetched.bundle");
    assert!(
        git(
            &exchange,
            &["bundle", "list-heads", bundle.to_str().unwrap()]
        )
        .contains(&other)
    );
    // Once the store took them, the next hand-in has no bundle.
    coordination::confirm(&exchange, &cancel).await.unwrap();
    let again = fixture.path("again");
    coordination::write_refs_in(&exchange, &state, &again, &cancel)
        .await
        .unwrap();
    assert!(again.join("refs.json").exists());
    assert!(!again.join("fetched.bundle").exists());
    // A ref gone from the remote is gone from the exchange repository too.
    git(
        &fixture.remote,
        &["update-ref", "-d", "refs/mascc/wip/ws-other"],
    );
    let fetched = fixture
        .delivery
        .fetch_coordination(&fixture.workspace, None, &exchange, &[], false, &cancel)
        .await
        .unwrap();
    assert_eq!(fetched.len(), 1);
    assert!(!exchange.join("objects/info/alternates").exists());
    // The remote's branches only for a mascc that reads the exchange repository itself.
    let branches = |exchange: &Path| {
        git(
            exchange,
            &["for-each-ref", "--format=%(refname)", "refs/heads"],
        )
    };
    assert_eq!(branches(&exchange), "");
    let fetched = fixture
        .delivery
        .fetch_coordination(&fixture.workspace, None, &exchange, &[], true, &cancel)
        .await
        .unwrap();
    assert_eq!(fetched.len(), 1);
    assert_eq!(branches(&exchange), "refs/heads/main");
}

#[tokio::test]
async fn a_host_pushes_only_its_own_log_and_work_in_progress_and_never_forces() {
    let fixture = Fixture::new();
    let cancel = CancellationToken::new();
    let exchange = fixture.path("exchange.git");
    fixture
        .delivery
        .fetch_coordination(&fixture.workspace, None, &exchange, &[], false, &cancel)
        .await
        .unwrap();
    // mascc's export: a log batch and a work in progress, as push.bundle and refs.json.
    let scratch = fixture.path("scratch.git");
    std::fs::create_dir(&scratch).unwrap();
    git(&scratch, &["init", "--bare", "--quiet"]);
    let log = batch(&scratch, "{\"seq\": 1}\n", None);
    let wip = batch(&scratch, "work\n", None);
    let own_log = format!("refs/mascc/hosts/{MACHINE}/log");
    git(&scratch, &["update-ref", &own_log, &log]);
    git(&scratch, &["update-ref", "refs/mascc/wip/ws-1", &wip]);
    let out = fixture.path("out");
    std::fs::create_dir(&out).unwrap();
    git(
        &scratch,
        &[
            "bundle",
            "create",
            "--quiet",
            out.join("push.bundle").to_str().unwrap(),
            "--glob=refs/mascc/*",
        ],
    );
    let updates = vec![
        RefUpdate {
            name: own_log.clone(),
            old: None,
            new: Some(log.clone()),
        },
        RefUpdate {
            name: "refs/mascc/wip/ws-1".into(),
            old: None,
            new: Some(wip.clone()),
        },
    ];
    let push = |updates: Vec<RefUpdate>| {
        let fixture = &fixture;
        let exchange = exchange.clone();
        let out = out.clone();
        let cancel = cancel.clone();
        async move {
            fixture
                .delivery
                .push_coordination(
                    &fixture.workspace,
                    None,
                    coordination::Export {
                        exchange: &exchange,
                        out: &out,
                        updates: &updates,
                        machine: MACHINE,
                    },
                    &cancel,
                )
                .await
        }
    };
    assert_eq!(push(updates.clone()).await.unwrap(), Pushed::Done);
    assert_eq!(
        fixture.remote_refs(),
        format!("{own_log} {log}\nrefs/mascc/wip/ws-1 {wip}")
    );
    coordination::record_pushed(&exchange, &updates, &cancel)
        .await
        .unwrap();
    coordination::confirm(&exchange, &cancel).await.unwrap();

    // Another host's log, a branch, or a lock: refused before anything is pushed, all or none.
    for refused in [
        "refs/mascc/hosts/st-other.0000000000000000/log",
        "refs/heads/main",
        "refs/mascc/locks/abc",
    ] {
        let error = push(vec![
            RefUpdate {
                name: "refs/mascc/wip/ws-2".into(),
                old: None,
                new: Some(wip.clone()),
            },
            RefUpdate {
                name: refused.into(),
                old: None,
                new: Some(log.clone()),
            },
        ])
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("git delivery refuses to push {refused}")
        );
    }
    assert_eq!(
        fixture.remote_refs(),
        format!("{own_log} {log}\nrefs/mascc/wip/ws-1 {wip}")
    );
    // A log that is no fast-forward of the remote's is rejected, never forced.
    let rewritten = batch(&exchange, "{\"seq\": 9}\n", None);
    assert!(matches!(
        push(vec![RefUpdate {
            name: own_log.clone(),
            old: Some(log.clone()),
            new: Some(rewritten),
        }])
        .await
        .unwrap(),
        Pushed::Rejected(_)
    ));
    // A fast-forward and a delete go together.
    std::fs::remove_file(out.join("push.bundle")).unwrap();
    let next = batch(&exchange, "{\"seq\": 2}\n", Some(&log));
    assert_eq!(
        push(vec![
            RefUpdate {
                name: own_log.clone(),
                old: Some(log.clone()),
                new: Some(next.clone()),
            },
            RefUpdate {
                name: "refs/mascc/wip/ws-1".into(),
                old: Some(wip),
                new: None,
            },
        ])
        .await
        .unwrap(),
        Pushed::Done
    );
    assert_eq!(fixture.remote_refs(), format!("{own_log} {next}"));
}
