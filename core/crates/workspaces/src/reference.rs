//! Workspace references: another repository a Task reads beside its own, written as a plain,
//! read-only file tree outside its checkout.
//!
//! The commit's objects are copied from the source repository into private state, never read in
//! place, and the files are checked out from them and verified as a Task checkout is. The tree
//! keeps no `.git`: a reference is read, never delivered, so it carries no history or metadata a
//! harness could write through.
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use tokio_util::sync::CancellationToken;

use crate::{ExclusiveLock, check_cancelled, git, paths};

/// Writes `commit` of the repository at `source` (a mapped local repository, or a remote
/// Workspace's materialized source) at `destination`, which must not exist, and returns the
/// bytes its files hold. `state` keeps the private copy of the commit's objects between calls.
/// A tree over `max_bytes` is removed and refused.
pub async fn export(
    state: &Path,
    source: &Path,
    commit: &str,
    destination: &Path,
    max_bytes: u64,
    cancel: &CancellationToken,
) -> Result<u64> {
    check_cancelled(cancel)?;
    git::validate_oid(commit)?;
    let state = paths::planned_path(state)?;
    paths::create_private_root(&state)?;
    // Another Attempt reading the same reference holds its state for a moment; wait for it.
    let _lock = loop {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(state.join("reference.lock"))?;
        match ExclusiveLock::try_acquire(file) {
            Ok(lock) => break lock,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                tokio::select! {
                    _ = cancel.cancelled() => anyhow::bail!("Workspace reference cancelled"),
                    _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
                }
            }
            Err(error) => return Err(error).context("lock the Workspace reference's state"),
        }
    };
    let source = source.canonicalize()?;
    let destination = &paths::planned_path(destination)?;
    ensure!(
        !state.starts_with(&source) && !source.starts_with(&state),
        "a Workspace reference must use separate private state"
    );
    ensure!(
        fs::symlink_metadata(destination).is_err(),
        "a Workspace reference's destination already exists"
    );
    let repository =
        git::Repository::open(&state, &source, commit, git::ShallowSource::Adopted, cancel).await?;
    let entries = repository.tree(commit, cancel).await?;
    repository
        .checkout(destination, (commit, commit), None, &entries, cancel)
        .await?;
    // The checkout's own Git metadata goes: a reference is files only.
    paths::remove_owned_directory(&destination.join(".git"))?;
    let destination = destination.to_owned();
    tokio::task::spawn_blocking(move || -> Result<u64> {
        let bytes = seal(&destination)?;
        if bytes > max_bytes {
            remove(&destination)?;
            anyhow::bail!(
                "the Workspace reference holds {bytes} bytes, more than the {max_bytes} a reference may"
            );
        }
        paths::sync_tree(&destination)?;
        Ok(bytes)
    })
    .await
    .context("sealing the Workspace reference stopped")?
}

/// The commit `branch` names in the mapped repository at `source`, or with no branch the commit
/// its checked-out branch names: what a local Workspace reference reads.
pub async fn resolve(source: &Path, branch: &str, cancel: &CancellationToken) -> Result<String> {
    if !branch.is_empty() {
        return crate::base_ref::resolve(source, branch, cancel)
            .await?
            .with_context(|| format!("the repository has no branch {branch}"));
    }
    let commit = crate::session_branch::status(
        source,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            "HEAD^{commit}",
        ],
        cancel,
    )
    .await
    .context("read the repository's checked-out commit")?
    .context("the repository has no commit checked out")?;
    let commit = commit.trim_end_matches('\n');
    git::validate_oid(commit)?;
    Ok(commit.to_owned())
}

/// Makes every file and directory under `root` read-only, and returns the bytes its regular
/// files hold. Symbolic links are left as they are; the checkout already verified each one
/// points inside the tree.
fn seal(root: &Path) -> Result<u64> {
    let mut bytes = 0;
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let metadata = entry.metadata()?;
                bytes += metadata.len();
                let executable = metadata.permissions().mode() & 0o100 != 0;
                fs::set_permissions(
                    &path,
                    fs::Permissions::from_mode(if executable { 0o555 } else { 0o444 }),
                )?;
            }
        }
    }
    // Directories last, deepest first, so each stays writable while its entries change.
    let mut directories = vec![];
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
        directories.push(directory);
    }
    for directory in directories.into_iter().rev() {
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o555))?;
    }
    Ok(bytes)
}

/// Removes an exported reference, making its directories writable again first. A missing
/// destination is already removed.
pub fn remove(destination: &Path) -> Result<()> {
    let destination = &paths::planned_path(destination)?;
    let metadata = match fs::symlink_metadata(destination) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "a Workspace reference is not a directory: {}",
        destination.display()
    );
    let mut pending = vec![destination.to_owned()];
    while let Some(directory) = pending.pop() {
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    paths::remove_owned_directory(destination)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn git(directory: &Path, args: &[&str]) -> String {
        let output = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(directory)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Ada")
            .env("GIT_AUTHOR_EMAIL", "ada@example.com")
            .env("GIT_COMMITTER_NAME", "Ada")
            .env("GIT_COMMITTER_EMAIL", "ada@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    #[tokio::test]
    async fn a_reference_is_the_commits_files_read_only_and_without_git() {
        let temporary = tempfile::tempdir().unwrap();
        let source = temporary.path().join("api");
        fs::create_dir_all(source.join("src")).unwrap();
        git(&source, &["init", "-q", "-b", "main"]);
        fs::write(source.join("src/handler.rs"), "fn handle() {}\n").unwrap();
        fs::write(source.join("run.sh"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(source.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        git(&source, &["add", "."]);
        git(&source, &["commit", "-q", "-m", "first"]);
        let commit = git(&source, &["rev-parse", "HEAD"]);
        let cancel = CancellationToken::new();
        assert_eq!(resolve(&source, "", &cancel).await.unwrap(), commit);
        assert_eq!(resolve(&source, "main", &cancel).await.unwrap(), commit);
        assert!(resolve(&source, "elsewhere", &cancel).await.is_err());
        // A later uncommitted change never reaches the reference.
        fs::write(source.join("src/handler.rs"), "dirty\n").unwrap();

        let state = temporary.path().join("state");
        let destination = temporary.path().join("attempt/api");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        let bytes = export(&state, &source, &commit, &destination, 1 << 20, &cancel)
            .await
            .unwrap();
        assert_eq!(bytes, 15 + 10);
        assert_eq!(
            fs::read_to_string(destination.join("src/handler.rs")).unwrap(),
            "fn handle() {}\n"
        );
        assert!(!destination.join(".git").exists());
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&destination.join("src/handler.rs")), 0o444);
        assert_eq!(mode(&destination.join("run.sh")), 0o555);
        assert_eq!(mode(&destination.join("src")), 0o555);
        assert!(fs::write(destination.join("src/new.rs"), "x").is_err());

        // An existing destination is refused, and removal undoes the seal.
        assert!(
            export(&state, &source, &commit, &destination, 1 << 20, &cancel)
                .await
                .is_err()
        );
        remove(&destination).unwrap();
        assert!(!destination.exists());
        remove(&destination).unwrap();

        // A tree over its bound is removed and refused.
        let error = export(&state, &source, &commit, &destination, 10, &cancel)
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("more than the 10"),
            "{error:#}"
        );
        assert!(!destination.exists());
    }
}
