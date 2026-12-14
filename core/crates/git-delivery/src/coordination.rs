//! mascc's coordination refs on a remote Workspace's remote: a Worker Host fetches every host's
//! `refs/mascc/hosts/*` and `refs/mascc/wip/*` into its own exchange repository, hands them to its
//! mascc store, and pushes back only its own log and work in progress, with a credential the
//! Control Plane granted for the Attempt. mascc itself never touches the network or a credential.
//!
//! The exchange repository is a private bare repository beside the store. It borrows the objects
//! of the Workspace state repositories this host holds (`objects/info/alternates`), so a fetch
//! brings mascc's objects and not the repository's history again. It also keeps, as
//! `refs/supertag/confirmed/*`, the values the store last took, so what it hands the store holds
//! only what is new. It is a cache: deleting it costs one larger exchange.
use std::{
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Result, ensure};
use supertag_protocol::{git_remote::may_push_coordination, v2::Workspace, valid_git_commit};
use supertag_workspaces::mascc::RefUpdate;
use tokio_util::sync::CancellationToken;

use crate::{Credential, GitDelivery, git};

/// mascc's contract refspecs: a host that fetches for mascc fetches exactly these.
pub const FETCH_REFSPECS: [&str; 2] = [
    "+refs/mascc/hosts/*:refs/mascc/hosts/*",
    "+refs/mascc/wip/*:refs/mascc/wip/*",
];
/// The remote's branches, which a mascc reading the exchange repository itself also needs.
const BRANCH_REFSPEC: &str = "+refs/heads/*:refs/heads/*";
/// Where the exchange repository keeps the values the store last took.
const CONFIRMED: &str = "refs/supertag/confirmed/";
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const PUSH_TIMEOUT: Duration = Duration::from_secs(60);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// The most of the store's repositories' tips that bound a bundle.
const MAX_TIPS: usize = 512;
/// The most refs read from the exchange repository.
const MAX_REFS: usize = 4096;

/// What mascc wrote for this host to push, and where it pushes from.
#[derive(Clone, Copy)]
pub struct Export<'a> {
    /// The exchange repository the push goes from.
    pub exchange: &'a Path,
    /// mascc's `--refs-out` directory, with `push.bundle` when there are objects to send.
    pub out: &'a Path,
    /// The ref updates from its `refs.json`.
    pub updates: &'a [RefUpdate],
    /// This host, as mascc names it: the only host whose log it may push.
    pub machine: &'a str,
}

/// What one push of mascc's refs did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pushed {
    Done,
    /// The remote refused it: another writer moved a ref first. Nothing is acknowledged; the
    /// next exchange fetches again and mascc exports again.
    Rejected(String),
}

/// Creates the exchange repository `exchange` if it is missing, and points it at the object
/// databases of `alternates`, the Workspace state repositories this host holds for the store.
async fn open_exchange(
    exchange: &Path,
    alternates: &[PathBuf],
    cancel: &CancellationToken,
) -> Result<()> {
    if !exchange.join("HEAD").exists() {
        if let Some(parent) = exchange.parent() {
            use std::os::unix::fs::DirBuilderExt as _;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        if exchange.exists() {
            std::fs::remove_dir_all(exchange)?;
        }
        git::init_bare(exchange, cancel).await?;
    }
    let info = exchange.join("objects/info");
    std::fs::create_dir_all(&info)?;
    let listed: Vec<String> = alternates
        .iter()
        .map(|repository| repository.join("objects"))
        .filter(|objects| objects.is_dir())
        .map(|objects| objects.to_string_lossy().into_owned())
        .filter(|objects| !objects.contains('\n'))
        .collect();
    let file = info.join("alternates");
    if listed.is_empty() {
        if let Err(error) = std::fs::remove_file(&file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        return Ok(());
    }
    let mut temporary = tempfile::NamedTempFile::new_in(&info)?;
    temporary.write_all(format!("{}\n", listed.join("\n")).as_bytes())?;
    temporary.persist(&file)?;
    Ok(())
}

/// The refs under `prefix` in `repository`, by name.
async fn list_refs(
    repository: &Path,
    prefix: &str,
    cancel: &CancellationToken,
) -> Result<Vec<(String, String)>> {
    let mut command = git::command(repository, None, &git::Settings::default());
    command.args(["for-each-ref", "--format=%(refname) %(objectname)", prefix]);
    let printed = git::run(command, repository, cancel, 1 << 20, LOCAL_TIMEOUT)
        .await?
        .require("listing mascc's refs")?;
    let mut refs = Vec::new();
    for line in std::str::from_utf8(&printed)?.lines() {
        let Some((name, value)) = line.split_once(' ') else {
            continue;
        };
        if valid_git_commit(value) {
            refs.push((name.to_owned(), value.to_owned()));
        }
        ensure!(
            refs.len() <= MAX_REFS,
            "the remote holds too many mascc refs"
        );
    }
    Ok(refs)
}

/// The remote's mascc refs as the exchange repository last fetched them.
pub async fn fetched_refs(
    exchange: &Path,
    cancel: &CancellationToken,
) -> Result<Vec<(String, String)>> {
    list_refs(exchange, "refs/mascc/", cancel).await
}

/// Writes what mascc reads as `--refs-in` into the directory `into`: `refs.json`, the remote's
/// refs as fetched, and `fetched.bundle`, the objects of those that changed since the store last
/// took them, without what `repository` (the store repository mascc is given) holds. No bundle
/// when nothing is new.
pub async fn write_refs_in(
    exchange: &Path,
    repository: &Path,
    into: &Path,
    cancel: &CancellationToken,
) -> Result<Vec<(String, String)>> {
    let refs = fetched_refs(exchange, cancel).await?;
    std::fs::create_dir_all(into)?;
    let listed: Vec<serde_json::Value> = refs
        .iter()
        .map(|(name, value)| serde_json::json!({"ref": name, "value": value}))
        .collect();
    std::fs::write(into.join("refs.json"), serde_json::to_vec(&listed)?)?;
    let confirmed = list_refs(exchange, CONFIRMED, cancel).await?;
    let unchanged = |(name, value): &(String, String)| {
        confirmed.iter().any(|(kept, held)| {
            kept.strip_prefix(CONFIRMED) == name.strip_prefix("refs/") && held == value
        })
    };
    if refs.iter().all(unchanged) {
        return Ok(refs);
    }
    // The tips of the store repository bound what is sent: mascc reads it as an alternate.
    let tips: Vec<String> = list_refs(repository, "refs/", cancel)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(_, value)| value)
        .take(MAX_TIPS)
        .collect();
    let bundle = into.join("fetched.bundle");
    let mut command = git::command(exchange, None, &git::Settings::default());
    command
        .args(["bundle", "create", "--quiet"])
        .arg(&bundle)
        .args([
            "--glob=refs/mascc/*",
            "--not",
            "--glob=refs/supertag/confirmed/*",
        ])
        .args(&tips);
    let output = git::run(command, exchange, cancel, 64 * 1024, LOCAL_TIMEOUT).await?;
    if !output.success {
        // Every changed ref's objects are already the store's: refs.json alone says it.
        if String::from_utf8_lossy(&output.stderr).contains("empty bundle") {
            let _ = std::fs::remove_file(&bundle);
            return Ok(refs);
        }
        anyhow::bail!("bundling mascc's refs failed: {}", output.explanation());
    }
    Ok(refs)
}

/// Records that the store took the exchange repository's mascc refs as they are now: after a
/// sync that read them, and after an acknowledged push ([`record_pushed`] first).
pub async fn confirm(exchange: &Path, cancel: &CancellationToken) -> Result<()> {
    let mut command = git::command(
        exchange,
        Some(supertag_protocol::git_remote::RemoteTransport::File),
        &git::Settings::default(),
    );
    command.args([
        "fetch",
        "--prune",
        "--no-tags",
        "--no-auto-maintenance",
        "--no-write-fetch-head",
        "--quiet",
        ".",
        "+refs/mascc/*:refs/supertag/confirmed/mascc/*",
    ]);
    git::run(command, exchange, cancel, 16_384, LOCAL_TIMEOUT)
        .await?
        .require("recording mascc's confirmed refs")?;
    Ok(())
}

/// Moves the exchange repository's mascc refs to what was just pushed.
pub async fn record_pushed(
    exchange: &Path,
    updates: &[RefUpdate],
    cancel: &CancellationToken,
) -> Result<()> {
    for update in updates {
        let mut command = git::command(exchange, None, &git::Settings::default());
        match &update.new {
            Some(new) => command.args(["update-ref", "--no-deref", &update.name, new]),
            None => command.args(["update-ref", "--no-deref", "-d", &update.name]),
        };
        git::run(command, exchange, cancel, 4096, LOCAL_TIMEOUT)
            .await?
            .require("recording a pushed mascc ref")?;
    }
    Ok(())
}

impl GitDelivery {
    /// Fetches the remote's mascc refs into the exchange repository `exchange`, created if
    /// missing, with the credential the Control Plane granted. `alternates` are the Workspace
    /// state repositories of the store this host holds; the exchange repository borrows their
    /// objects. With `branches`, the remote's `refs/heads/*` too, which a mascc that reads the
    /// exchange repository itself needs to leave out the base history; their objects come mostly
    /// through the alternates. Returns the mascc refs as fetched; refs the remote no longer has
    /// are pruned.
    pub async fn fetch_coordination(
        &self,
        workspace: &Workspace,
        credential: Option<Credential>,
        exchange: &Path,
        alternates: &[PathBuf],
        branches: bool,
        cancel: &CancellationToken,
    ) -> Result<Vec<(String, String)>> {
        open_exchange(exchange, alternates, cancel).await?;
        let remote = Self::granted(workspace, credential)?;
        let session = self.session(&remote)?;
        let mut fetch = session.command(exchange);
        fetch
            .args([
                "fetch",
                "--prune",
                "--no-tags",
                "--no-auto-maintenance",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--quiet",
                "--",
                &session.url,
            ])
            .args(FETCH_REFSPECS);
        if branches {
            fetch.arg(BRANCH_REFSPEC);
        }
        git::run(fetch, exchange, cancel, 16_384, FETCH_TIMEOUT)
            .await?
            .require("fetching mascc's refs")?;
        fetched_refs(exchange, cancel).await
    }

    /// Pushes the export mascc wrote ([`Export`]) in one atomic push. Every ref must be this
    /// host's own log or a work in progress ([`may_push_coordination`]), whatever the credential
    /// allows. Nothing is forced: the remote's fast-forward rule is the compare-and-swap, and a
    /// refusal is [`Pushed::Rejected`].
    pub async fn push_coordination(
        &self,
        workspace: &Workspace,
        credential: Option<Credential>,
        export: Export<'_>,
        cancel: &CancellationToken,
    ) -> Result<Pushed> {
        let Export {
            exchange,
            out,
            updates,
            machine,
        } = export;
        ensure!(!updates.is_empty(), "there is nothing to push");
        for update in updates {
            ensure!(
                may_push_coordination(&update.name, machine),
                "git delivery refuses to push {}",
                update.name
            );
            ensure!(
                update.new.as_deref().is_none_or(valid_git_commit),
                "mascc named an invalid commit for {}",
                update.name
            );
        }
        let bundle = out.join("push.bundle");
        if bundle.exists() {
            let mut command = git::command(exchange, None, &git::Settings::default());
            command.args(["bundle", "unbundle"]).arg(&bundle);
            git::run(command, exchange, cancel, 1 << 20, LOCAL_TIMEOUT)
                .await?
                .require("reading mascc's push bundle")?;
        }
        let remote = Self::granted(workspace, credential)?;
        let session = self.session(&remote)?;
        let mut command = session.command(exchange);
        command.args([
            "push",
            "--atomic",
            "--porcelain",
            "--no-verify",
            "--",
            &session.url,
        ]);
        for update in updates {
            match &update.new {
                Some(new) => command.arg(format!("{new}:{}", update.name)),
                None => command.arg(format!(":{}", update.name)),
            };
        }
        let output = git::run(command, exchange, cancel, 1 << 20, PUSH_TIMEOUT).await?;
        if output.success {
            return Ok(Pushed::Done);
        }
        let printed = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = printed.lines().find(|line| line.starts_with('!')) {
            let reason = line.rsplit('\t').next().unwrap_or("rejected").to_owned();
            return Ok(Pushed::Rejected(reason));
        }
        anyhow::bail!("pushing mascc's refs failed: {}", output.explanation())
    }
}
