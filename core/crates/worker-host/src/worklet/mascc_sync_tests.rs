//! Exchanges between two Worker Hosts' stores through a local bare remote, with a stand-in
//! mascc that pushes one log batch per exchange and remembers the refs it was handed.
use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicUsize,
};

use supertag_protocol::v2::WorkspaceMascc;

use super::*;

fn git(directory: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .current_dir(directory)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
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

/// A stand-in mascc with every feature SuperTag uses, mascc's identity of a `file://` remote, and
/// a sync that adds one batch to this host's log in its own database and writes it for the host
/// to push, after listing the mascc refs of the git directory it was handed.
fn stub(directory: &Path) -> PathBuf {
    let executable = directory.join("mascc");
    std::fs::write(
        &executable,
        format!(
            r#"#!/bin/sh
echo "$* store=$MASCC_STORE machine=$MASCC_MACHINE remote=$MASCC_REMOTE_ID content=$MASCC_SYNC_CONTENT" >> '{log}'
export GIT_AUTHOR_NAME=mascc GIT_AUTHOR_EMAIL=mascc@localhost GIT_COMMITTER_NAME=mascc GIT_COMMITTER_EMAIL=mascc@localhost GIT_CONFIG_GLOBAL=/dev/null
case "$1 $2" in
"version --json") printf '{{"version": "0.1.0", "git": {{"ok": true}}, "features": ["land-record-unknown-commit", "sync-refs-in-git-dir", "sync-remote-id"]}}'; exit 0 ;;
"sync remote-id") echo "$3" | sed -e 's|^file://||' -e 's|\.git$||'; exit 0 ;;
"workspace list") printf '[{{"kind":"attached","task":"one","machine":"%s","txn":1}},{{"kind":"attached","task":"two","machine":"%s","txn":2}}]' "$MASCC_MACHINE" "$MASCC_MACHINE"; exit 0 ;;
sync*) ;;
*) exit 2 ;;
esac
if [ "$3" = "--ack" ]; then printf '{{"updated": [], "already": [], "moved": []}}'; exit 0; fi
[ -f "$MASCC_STORE.busy" ] && {{ echo 'another sync of this store is running' >&2; exit 75; }}
if [ "$5" = "--repo" ]; then printf '{{"applied": [], "errors": []}}'; exit 0; fi
refs_in="$4"; out="$6"
mkdir -p "$MASCC_STORE"; db="$MASCC_STORE/db.git"
[ -d "$db" ] || git init --bare --quiet "$db"
count=$(ls "$MASCC_STORE" | grep -c seen)
git --git-dir="$refs_in" for-each-ref --format='%(refname)' refs/mascc > "$MASCC_STORE/seen-$count.json"
ref="refs/mascc/hosts/$MASCC_MACHINE/log"
old=$(git --git-dir="$db" rev-parse -q --verify "$ref")
tree=$(git --git-dir="$db" mktree </dev/null)
if [ -n "$old" ]; then
  new=$(echo batch | git --git-dir="$db" commit-tree "$tree" -p "$old")
  git --git-dir="$db" update-ref "$ref" "$new"
  git --git-dir="$db" bundle create --quiet "$out/push.bundle" "$ref" "^$old"
  printf '[{{"ref": "%s", "old": "%s", "new": "%s"}}]' "$ref" "$old" "$new" > "$out/refs.json"
else
  new=$(echo batch | git --git-dir="$db" commit-tree "$tree")
  git --git-dir="$db" update-ref "$ref" "$new"
  git --git-dir="$db" bundle create --quiet "$out/push.bundle" "$ref"
  printf '[{{"ref": "%s", "old": null, "new": "%s"}}]' "$ref" "$new" > "$out/refs.json"
fi
printf '{{"applied": [], "errors": []}}'
"#,
            log = directory.join("calls").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    executable
}

struct Granting {
    workspace: Workspace,
    calls: AtomicUsize,
}

#[tonic::async_trait]
impl Grants for Granting {
    async fn read(&self, run: &str, attempt: &str) -> Result<WorkspaceGitGrant, Status> {
        assert_eq!(run, format!("task-{attempt}"));
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if n >= 2 {
            return Err(Status::permission_denied("no delivery"));
        }
        Ok(WorkspaceGitGrant {
            workspace: Some(self.workspace.clone()),
            expires_at_ms: if n == 0 { 1 } else { now_ms() + 60_000 },
            ..Default::default()
        })
    }
    async fn coordination(&self, attempt: &Attempt) -> Result<WorkspaceGitGrant, Status> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if attempt.attempt_id == "finished" {
            return Err(Status::failed_precondition(
                "Workspace source requires a live running Attempt",
            ));
        }
        Ok(WorkspaceGitGrant {
            workspace: Some(self.workspace.clone()),
            credential: None,
            expires_at_ms: 0,
            ..Default::default()
        })
    }
}

fn attempt(id: &str) -> Attempt {
    Attempt {
        trace_store: None,
        trace_search_index: false,
        run_id: format!("task-{id}"),
        attempt_id: id.into(),
        lease_token: "lease".into(),
        attempt_credential: "stat_worker".into(),
        execution_selection: None,
        requires_unsandboxed_commands: false,
        joined: vec![],
        redelivery: None,
        native_memory: None,
        volume: None,
    }
}

struct Host {
    sync: MasccSync,
    store: Store,
    repository: PathBuf,
    grants: Arc<Granting>,
    _directory: tempfile::TempDir,
}

async fn host(machine: &str, mascc: &Path, workspace: &Workspace) -> Host {
    let directory = tempfile::tempdir().unwrap();
    let state = directory.path().canonicalize().unwrap();
    let grants = Arc::new(Granting {
        workspace: workspace.clone(),
        calls: AtomicUsize::new(0),
    });
    let sync = MasccSync::start(
        &state,
        machine.into(),
        BTreeSet::from([mascc.to_owned()]),
        grants.clone(),
        CancellationToken::new(),
    )
    .await
    .unwrap()
    .expect("a mascc with every feature SuperTag uses is used");
    let store = sync.store(mascc, workspace).await.unwrap();
    let repository = state.join("repository.git");
    std::fs::create_dir(&repository).unwrap();
    git(&repository, &["init", "--bare", "--quiet"]);
    Host {
        sync,
        store,
        repository,
        grants,
        _directory: directory,
    }
}

fn remote_log(remote: &Path, machine: &str) -> Option<String> {
    let listed = git(
        remote,
        &[
            "for-each-ref",
            "--format=%(objectname)",
            &format!("refs/mascc/hosts/{machine}/log"),
        ],
    );
    (!listed.is_empty()).then_some(listed)
}

#[test]
fn a_host_is_named_by_its_control_plane_and_its_id() {
    let named = machine("https://cp.example.com:7001", "host-1");
    assert!(named.starts_with("st-"), "{named}");
    let (deployment, host) = named.split_once('.').unwrap();
    assert_eq!(deployment.len(), 3 + 8);
    assert_eq!(host.len(), 16);
    assert_eq!(named, machine("https://cp.example.com:7001", "host-1"));
    assert_ne!(named, machine("https://cp.example.com:7001", "host-2"));
    assert_ne!(named, machine("https://other.example.com", "host-1"));
    assert!(supertag_protocol::git_remote::may_push_coordination(
        &format!("refs/mascc/hosts/{named}/log"),
        &named
    ));
}

#[test]
fn the_workspace_says_what_leaves_the_host() {
    let with = |content: Option<WorkspaceMasccContent>| Workspace {
        mascc: content.map(|content| WorkspaceMascc {
            content: content as i32,
        }),
        ..Default::default()
    };
    assert_eq!(content(&with(None)), Content::Full);
    assert_eq!(
        content(&with(Some(WorkspaceMasccContent::Unspecified))),
        Content::Full
    );
    assert_eq!(
        content(&with(Some(WorkspaceMasccContent::Full))),
        Content::Full
    );
    assert_eq!(
        content(&with(Some(WorkspaceMasccContent::Metadata))),
        Content::Metadata
    );
}

#[tokio::test]
async fn two_hosts_exchange_their_logs_through_the_remote() {
    let shared = tempfile::tempdir().unwrap();
    let root = shared.path().canonicalize().unwrap();
    let remote = root.join("remote.git");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--bare", "--quiet"]);
    let mascc = stub(&root);
    let workspace = Workspace {
        workspace_id: "app".into(),
        remote: format!("file://{}", remote.display()),
        mascc: Some(WorkspaceMascc::default()),
        ..Default::default()
    };
    let a = host("st-aaaaaaaa.0000000000000001", &mascc, &workspace).await;
    let b = host("st-bbbbbbbb.0000000000000002", &mascc, &workspace).await;
    // One remote, one identity on both hosts; a store each.
    assert_eq!(a.store.remote_id, b.store.remote_id);
    assert_eq!(
        a.store.remote_id,
        remote.display().to_string().trim_end_matches(".git")
    );
    assert_ne!(a.store.directory, b.store.directory);
    assert_eq!(a.store.content, Content::Full);
    // A Workspace that did not opt in has no store.
    let plain = Workspace {
        mascc: None,
        ..workspace.clone()
    };
    assert!(a.sync.store(&mascc, &plain).await.is_none());
    // Nor does a mascc this host was not started with.
    assert!(
        a.sync
            .store(&root.join("other"), &workspace)
            .await
            .is_none()
    );

    // Host a attaches: one exchange in the background pushes its log.
    a.sync.attached(
        &attempt("a-1"),
        "builder/work/1",
        &mascc,
        &a.store,
        &a.repository,
        &workspace,
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while remote_log(&remote, &a.store.machine).is_none() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "host a never pushed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let first = remote_log(&remote, &a.store.machine).unwrap();
    // Its finish exchanges once more: the log moves on, fast-forward.
    a.sync.finish("a-1").await;
    let second = remote_log(&remote, &a.store.machine).unwrap();
    assert_ne!(first, second);
    assert_eq!(git(&remote, &["rev-parse", &format!("{second}^")]), first);
    // A finished Attempt exchanges no more, and the grant was asked for once.
    a.sync.finish("a-1").await;
    assert_eq!(remote_log(&remote, &a.store.machine).unwrap(), second);
    assert_eq!(a.grants.calls.load(Ordering::SeqCst), 1);

    // Host b attaches and finishes: it was handed host a's log, and pushed only its own.
    b.sync.attached(
        &attempt("b-1"),
        "reviewer/work/2",
        &mascc,
        &b.store,
        &b.repository,
        &workspace,
    );
    b.sync.finish("b-1").await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while remote_log(&remote, &b.store.machine).is_none() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "host b never pushed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let seen: String = std::fs::read_dir(&b.store.directory)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("seen-"))
        .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
        .collect();
    assert!(
        seen.contains(&format!("refs/mascc/hosts/{}/log", a.store.machine)),
        "{seen}"
    );
    assert_eq!(remote_log(&remote, &a.store.machine).unwrap(), second);
    assert_eq!(
        git(&remote, &["for-each-ref", "--format=%(refname)"]),
        format!(
            "refs/mascc/hosts/{}/log\nrefs/mascc/hosts/{}/log",
            a.store.machine, b.store.machine
        )
    );
    // Every sync and acknowledgement named the store, the host and the remote; naming the
    // remote needs no store.
    let calls = std::fs::read_to_string(root.join("calls")).unwrap();
    for line in calls
        .lines()
        .filter(|line| line.starts_with("sync") && !line.starts_with("sync remote-id"))
    {
        assert!(
            line.contains("store=/")
                && line.contains("machine=st-")
                && line.contains("remote=/")
                && line.contains("content=full"),
            "{line}"
        );
    }

    // Another sync of the store holds its lock: the exchange is skipped and nothing moves.
    std::fs::write(format!("{}.busy", a.store.directory.display()), "").unwrap();
    a.sync.attached(
        &attempt("a-2"),
        "builder/work/1",
        &mascc,
        &a.store,
        &a.repository,
        &workspace,
    );
    a.sync.finish("a-2").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(remote_log(&remote, &a.store.machine).unwrap(), second);
}

#[tokio::test]
async fn a_mascc_without_a_feature_supertag_uses_is_not_used() {
    let directory = tempfile::tempdir().unwrap();
    let state = directory.path().canonicalize().unwrap();
    let older = state.join("older-mascc");
    std::fs::write(
        &older,
        r#"#!/bin/sh
[ "$1" = version ] && printf '{"version": "0.0.9", "git": {"ok": true}, "features": ["sync-remote-id"]}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&older, std::fs::Permissions::from_mode(0o755)).unwrap();
    let grants = Arc::new(Granting {
        workspace: Workspace::default(),
        calls: AtomicUsize::new(0),
    });
    let started = MasccSync::start(
        &state,
        "st-aaaaaaaa.0000000000000001".into(),
        BTreeSet::from([older]),
        grants,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(started.is_none());
}

#[tokio::test]
async fn an_attempt_the_control_plane_no_longer_grants_for_pushes_nothing() {
    let shared = tempfile::tempdir().unwrap();
    let root = shared.path().canonicalize().unwrap();
    let remote = root.join("remote.git");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--bare", "--quiet"]);
    let mascc = stub(&root);
    let workspace = Workspace {
        workspace_id: "app".into(),
        remote: format!("file://{}", remote.display()),
        mascc: Some(WorkspaceMascc::default()),
        ..Default::default()
    };
    let a = host("st-aaaaaaaa.0000000000000001", &mascc, &workspace).await;
    a.sync.attached(
        &attempt("finished"),
        "builder/work/1",
        &mascc,
        &a.store,
        &a.repository,
        &workspace,
    );
    a.sync.finish("finished").await;
    assert_eq!(git(&remote, &["for-each-ref"]), "");
    assert!(
        !root.join("calls").exists()
            || !std::fs::read_to_string(root.join("calls"))
                .unwrap()
                .contains("sync --once")
    );
}

#[tokio::test]
async fn idle_reads_reject_expired_grants_share_a_fetch_and_stop_on_revocation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let remote = root.join("remote.git");
    git(
        &root,
        &["init", "--bare", "--quiet", remote.to_str().unwrap()],
    );
    let mascc = stub(&root);
    let workspace = Workspace {
        workspace_id: "app".into(),
        remote: format!("file://{}", remote.display()),
        mascc: Some(Default::default()),
        ..Default::default()
    };
    let a = host("st-aaaaaaaa.0000000000000001", &mascc, &workspace).await;
    std::fs::create_dir_all(&a.store.directory).unwrap();
    let state = a.sync.state(&mascc, &a.store, &workspace);
    for task in ["one", "two"] {
        a.sync.watch(
            state.clone(),
            idle::Watch::new(&attempt(task), task, &a.repository, &workspace),
        );
    }
    for file in std::fs::read_dir(&a.store.directory).unwrap() {
        let marker = std::fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(!marker.contains("lease") && !marker.contains("stat_worker"));
    }
    let err = a.sync.exchange_once(&state).await.unwrap_err();
    assert!(err.to_string().contains("expired"));
    assert!(!state.exchange_path().exists());
    a.sync.exchange_once(&state).await.unwrap();
    assert_eq!(a.grants.calls.load(Ordering::SeqCst), 2);
    assert!(state.exchange_path().is_dir());
    a.sync.exchange_once(&state).await.unwrap();
    assert!(state.watches.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&a.store.directory).unwrap().count(), 0);
    let calls = std::fs::read_to_string(root.join("calls")).unwrap();
    assert_eq!(calls.matches("sync --once --refs-in").count(), 1);
    assert!(!calls.contains("--refs-out") && !calls.contains("--ack"));
}
