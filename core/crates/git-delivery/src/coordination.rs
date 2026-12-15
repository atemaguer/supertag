//! mascc's coordination refs on a remote Workspace's remote: a Worker Host fetches every host's
//! `refs/mascc/hosts/*` and `refs/mascc/wip/*` into its own exchange repository, hands them to its
//! mascc store, and pushes back only its own log and work in progress, with a credential the
//! Control Plane granted for the Attempt. mascc itself never touches the network or a credential.
//!
//! The exchange repository is a private bare repository beside the store, which mascc reads
//! itself (`--refs-in`). It borrows the objects of the Workspace state repositories this host
//! holds (`objects/info/alternates`), so a fetch brings mascc's objects and not the repository's
//! history again. It is a cache: deleting it costs one larger exchange.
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
/// The remote's branches, which mascc reads from the exchange repository to leave out the base
/// history.
const BRANCH_REFSPEC: &str = "+refs/heads/*:refs/heads/*";
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const PUSH_TIMEOUT: Duration = Duration::from_secs(60);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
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
    /// Fetches the remote's mascc refs and its branches into the exchange repository
    /// `exchange`, created if missing, with the credential the Control Plane granted.
    /// `alternates` are the Workspace state repositories of the store this host holds; the
    /// exchange repository borrows their objects, so the branches' objects come mostly through
    /// them. Returns the mascc refs as fetched; refs the remote no longer has are pruned.
    pub async fn fetch_coordination(
        &self,
        workspace: &Workspace,
        credential: Option<Credential>,
        exchange: &Path,
        alternates: &[PathBuf],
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
            .args(FETCH_REFSPECS)
            .arg(BRANCH_REFSPEC);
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
