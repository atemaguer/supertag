//! A checkout's tracked files, prepared before the Run was authorized.
//!
//! A trusted host may write the files of a tree ahead of time to `<cache>/<tree object ID>` and
//! name the cache in [`DIRECTORY_VARIABLE`]. The cache only saves time. Its content is untrusted:
//! each file is read whole, and its blob ID compared with the pinned tree's, before any of its
//! bytes reach the checkout. Anything unexpected is a miss, which leaves the checkout as it was
//! for Git to write.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, ensure};
use tokio_util::sync::CancellationToken;

use crate::{
    check_cancelled,
    git::{Tree, TreeEntry, blob_oid, parallelism, validate_oid},
    paths,
};

/// The absolute path of the cache. Without it nothing is prepared.
const DIRECTORY_VARIABLE: &str = "SUPERTAG_PREPARED_TREE_DIR";
/// The most files a prepared tree may hold.
const MAX_FILES: usize = 100_000;
/// The largest prepared file. Each worker holds one file in memory while it checks it.
const MAX_FILE: usize = 32 * 1024 * 1024;
/// The most bytes a prepared tree may hold.
const MAX_TOTAL: u64 = 2 * 1024 * 1024 * 1024;
/// The deepest path a prepared tree may hold.
const MAX_DEPTH: usize = 128;

/// The cache the host configured, if any.
pub(crate) fn configured() -> Option<PathBuf> {
    std::env::var_os(DIRECTORY_VARIABLE)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Writes the files of `tree` into the fresh checkout at `directory` from `cache`. Returns
/// whether it did; when it did not, the checkout holds only its `.git`, as before. An error means
/// the operation was cancelled or a partial copy could not be removed.
///
/// `entries` must be the content of `tree`. The caller still verifies the whole checkout.
pub(crate) async fn materialize(
    cache: &Path,
    tree: &str,
    directory: &Path,
    entries: &Tree,
    cancel: &CancellationToken,
) -> Result<bool> {
    validate_oid(tree)?;
    if !eligible(entries) {
        return Ok(false);
    }
    let (cache, tree, directory, files) = (
        cache.to_owned(),
        tree.to_owned(),
        directory.to_owned(),
        entries.files.clone(),
    );
    // A dropped caller stops the copy too, which would otherwise go on in a checkout given up.
    let stop = cancel.child_token();
    let _stop_on_drop = stop.clone().drop_guard();
    tokio::task::spawn_blocking(move || -> Result<bool> {
        if inspect(&cache, &tree, &directory, &files).is_err() {
            return Ok(false);
        }
        if copy(&cache.join(&tree), &directory, &files, tree.len(), &stop).is_ok() {
            return Ok(true);
        }
        clear(&directory).context("remove a partial copy of a prepared tree")?;
        check_cancelled(&stop)?;
        Ok(false)
    })
    .await
    .context("prepared tree copy stopped")?
}

/// Records that a checkout used the prepared `tree`: an empty file beside it. Only evidence, so a
/// failure is ignored.
pub(crate) fn record_use(cache: &Path, tree: &str) {
    let _ = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(cache.join(format!("used-{tree}")));
}

/// Whether a tree holds only what a cache may supply: ordinary files that are not executable.
fn eligible(entries: &Tree) -> bool {
    entries.submodules.is_empty()
        && entries.files.len() <= MAX_FILES
        && entries.files.iter().all(|(path, entry)| {
            entry.mode == "100644"
                && path.split('/').count() <= MAX_DEPTH
                && paths::validate_repo_path(path).is_ok()
        })
}

/// The names each directory of the tree holds, by the directory's path; the root's is empty.
fn directories(files: &BTreeMap<String, TreeEntry>) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut directories = BTreeMap::from([("", BTreeSet::new())]);
    for path in files.keys() {
        let mut rest = path.as_str();
        loop {
            let (parent, name) = rest.rsplit_once('/').unwrap_or(("", rest));
            let known = directories.contains_key(parent);
            directories.entry(parent).or_default().insert(name);
            // The root is known from the start, so every path ends there at the latest.
            if known {
                break;
            }
            rest = parent;
        }
    }
    directories
}

/// Checks, before anything is written, that the cache is private and apart from the checkout,
/// that the checkout is fresh, and that the prepared tree holds exactly the expected names.
fn inspect(
    cache: &Path,
    tree: &str,
    directory: &Path,
    files: &BTreeMap<String, TreeEntry>,
) -> Result<()> {
    ensure!(
        cache.is_absolute()
            && !cache
                .components()
                .any(|part| matches!(part, Component::ParentDir)),
        "the prepared tree cache needs an absolute path"
    );
    ensure!(
        !cache.starts_with(directory) && !directory.starts_with(cache),
        "the prepared tree cache overlaps the checkout"
    );
    let metadata = paths::open_root(cache)?.metadata()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let user = unsafe { libc::geteuid() };
    ensure!(
        metadata.uid() == user && metadata.mode() & 0o077 == 0,
        "the prepared tree cache is not private"
    );
    for entry in fs::read_dir(directory)? {
        ensure!(entry?.file_name() == ".git", "the checkout is not fresh");
    }
    let source = cache.join(tree);
    for (path, expected) in directories(files) {
        // Opened without following links. Names are compared exactly, so an extra entry, a
        // `.git`, or a name that only a case-insensitive disk would match is refused.
        let names = paths::bounded_names(&paths::open_root(&source.join(path))?, expected.len())?;
        ensure!(
            names.iter().map(String::as_str).eq(expected),
            "the prepared tree holds other names"
        );
    }
    Ok(())
}

/// Copies every file, each checked in memory before it is written. Directories and files are
/// created exclusively, so nothing is written through a link or over another file.
fn copy(
    source: &Path,
    directory: &Path,
    files: &BTreeMap<String, TreeEntry>,
    oid_length: usize,
    cancel: &CancellationToken,
) -> Result<()> {
    // In path order, so a parent comes before its children.
    for path in directories(files)
        .into_keys()
        .filter(|path| !path.is_empty())
    {
        check_cancelled(cancel)?;
        fs::create_dir(directory.join(path))?;
    }
    let total = AtomicU64::new(0);
    let files: Vec<_> = files.values().collect();
    let chunk = files.len().div_ceil(parallelism()).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let total = &total;
                scope.spawn(move || -> Result<()> {
                    for entry in part {
                        check_cancelled(cancel)?;
                        let bytes = read(source, entry, oid_length, total)?;
                        OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(directory.join(&entry.path))?
                            .write_all(&bytes)?;
                    }
                    Ok(())
                })
            })
            .collect();
        // Every worker is joined before the result is used, so none writes during a cleanup.
        let results: Vec<_> = workers.into_iter().map(|worker| worker.join()).collect();
        results.into_iter().try_for_each(|result| {
            result.map_err(|_| anyhow::anyhow!("prepared tree copy stopped"))?
        })
    })
}

/// The bytes of one prepared file, once its type, mode, links, size and blob ID are checked.
fn read(source: &Path, entry: &TreeEntry, oid_length: usize, total: &AtomicU64) -> Result<Vec<u8>> {
    let parent = paths::checkout_parent(source, &entry.path)?;
    let name = entry.path.rsplit('/').next().context("missing filename")?;
    let file = paths::open_file_at(&parent, name)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.mode() & 0o7111 == 0,
        "a prepared file is not an ordinary file"
    );
    let bytes = paths::read_file(file, MAX_FILE)?;
    let size = bytes.len() as u64;
    ensure!(
        total.fetch_add(size, Ordering::Relaxed) + size <= MAX_TOTAL,
        "a prepared tree exceeds its size limit"
    );
    ensure!(
        blob_oid(&bytes, oid_length) == entry.oid,
        "a prepared file differs from its pinned tree"
    );
    Ok(bytes)
}

/// Empties the checkout except its `.git`. Only for one that [`inspect`] found fresh, so all it
/// removes is a partial copy. Links are removed, never followed.
fn clear(directory: &Path) -> Result<()> {
    paths::verify_directory(directory)?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Repository;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const FILES: [(&str, &str); 4] = [
        ("README", "hello\n"),
        ("src/a", "first\n"),
        ("src/deep/b", "second\n"),
        ("z", "last\n"),
    ];

    struct Fixture {
        _temporary: tempfile::TempDir,
        root: PathBuf,
        repository: Repository,
        commit: String,
        tree: String,
        entries: Tree,
        cache: PathBuf,
        cancel: CancellationToken,
    }

    impl Fixture {
        /// A repository with one commit of `FILES` and `extra` (path, mode, content), and a
        /// correct prepared copy of `FILES`.
        async fn new(extra: &[(&str, &str, &str)]) -> Result<Self> {
            let temporary = tempfile::tempdir()?;
            // Paths are opened part by part, so resolve macOS's `/var` alias.
            let root = temporary.path().canonicalize()?;
            let state = root.join("state");
            paths::create_private_root(&state.join("temporary"))?;
            let repository = Repository::empty(&state, 40)?;
            let cancel = CancellationToken::new();
            let mut files = BTreeMap::new();
            for (path, mode, content) in FILES
                .iter()
                .map(|(path, content)| (*path, "100644", *content))
                .chain(extra.iter().copied())
            {
                let oid = repository.write_blob(content.as_bytes(), &cancel).await?;
                files.insert(
                    path.to_owned(),
                    TreeEntry {
                        path: path.to_owned(),
                        mode: mode.to_owned(),
                        oid,
                    },
                );
            }
            let tree = repository
                .write_tree(&files, &BTreeMap::new(), &cancel)
                .await?;
            let commit = repository
                .commit(&tree, &[], "fixture", None, 1_700_000_000, &cancel)
                .await?;
            let entries = repository.tree(&commit, &cancel).await?;
            let cache = root.join("cache");
            paths::create_private_root(&cache)?;
            let fixture = Self {
                _temporary: temporary,
                root,
                repository,
                commit,
                tree,
                entries,
                cache,
                cancel,
            };
            fixture.prepare()?;
            Ok(fixture)
        }

        fn source(&self) -> PathBuf {
            self.cache.join(&self.tree)
        }

        /// Replaces the prepared tree with a correct one.
        fn prepare(&self) -> Result<()> {
            let source = self.source();
            if fs::symlink_metadata(&source).is_ok_and(|metadata| metadata.is_dir()) {
                fs::remove_dir_all(&source)?;
            } else if fs::symlink_metadata(&source).is_ok() {
                fs::remove_file(&source)?;
            }
            fs::create_dir_all(source.join("src/deep"))?;
            for (path, content) in FILES {
                fs::write(source.join(path), content)?;
            }
            Ok(())
        }

        /// Checks out the commit, asserts its files are right, and returns whether the prepared
        /// tree was used.
        async fn checkout(
            &self,
            name: &str,
            cache: Option<&Path>,
            index_tree: Option<&str>,
        ) -> Result<bool> {
            let directory = self.root.join(name);
            self.repository
                .checkout_from(
                    &directory,
                    (&self.commit, &self.commit),
                    index_tree,
                    &self.entries,
                    cache,
                    &self.cancel,
                )
                .await?;
            for (path, content) in FILES {
                assert_eq!(fs::read_to_string(directory.join(path))?, content);
                assert_eq!(fs::metadata(directory.join(path))?.nlink(), 1);
            }
            assert!(directory.join(".git/HEAD").exists());
            let marker = self.cache.join(format!("used-{}", self.tree));
            let used = marker.exists();
            if used {
                assert_eq!(fs::metadata(&marker)?.len(), 0);
                fs::remove_file(marker)?;
            }
            Ok(used)
        }
    }

    #[tokio::test]
    async fn a_prepared_tree_is_copied_only_when_configured() -> Result<()> {
        let fixture = Fixture::new(&[]).await?;
        assert!(!fixture.checkout("normal", None, None).await?);
        assert!(fixture.checkout("hit", Some(&fixture.cache), None).await?);
        // The checkout holds copies: writing one leaves the cache good for the next checkout.
        fs::write(fixture.root.join("hit/README"), "changed\n")?;
        assert!(
            fixture
                .checkout("again", Some(&fixture.cache), None)
                .await?
        );
        Ok(())
    }

    #[tokio::test]
    async fn an_unexpected_prepared_tree_falls_back_to_git() -> Result<()> {
        type Damage = fn(&Path) -> std::io::Result<()>;
        let damages: [(&str, Damage); 13] = [
            ("absent", |tree| fs::remove_dir_all(tree)),
            ("stale", |tree| fs::write(tree.join("z"), "LAST\n")),
            ("resized", |tree| fs::write(tree.join("z"), "last\nmore")),
            ("missing", |tree| fs::remove_file(tree.join("src/a"))),
            ("extra", |tree| fs::write(tree.join("src/extra"), "")),
            ("extra-directory", |tree| fs::create_dir(tree.join("empty"))),
            ("git", |tree| fs::create_dir(tree.join(".git"))),
            ("renamed", |tree| {
                fs::rename(tree.join("README"), tree.join("readme"))
            }),
            ("executable", |tree| {
                fs::set_permissions(tree.join("z"), fs::Permissions::from_mode(0o755))
            }),
            // Each link leads to the right bytes, so only its being a link can refuse it.
            ("link", |tree| {
                let outside = tree.with_file_name("outside-file");
                fs::rename(tree.join("z"), &outside)?;
                symlink(outside, tree.join("z"))
            }),
            ("hard-link", |tree| {
                fs::hard_link(tree.join("z"), tree.with_file_name("outside-link"))
            }),
            ("linked-directory", |tree| {
                let outside = tree.with_file_name("outside-directory");
                fs::rename(tree.join("src"), &outside)?;
                symlink(outside, tree.join("src"))
            }),
            ("linked-tree", |tree| {
                let outside = tree.with_file_name("outside-tree");
                fs::rename(tree, &outside)?;
                symlink(outside, tree)
            }),
        ];
        let fixture = Fixture::new(&[]).await?;
        for (name, damage) in damages {
            fixture.prepare()?;
            damage(&fixture.source())?;
            assert!(
                !fixture.checkout(name, Some(&fixture.cache), None).await?,
                "{name}"
            );
        }
        fixture.prepare()?;
        assert!(
            !fixture
                .checkout("relative", Some(Path::new("cache")), None)
                .await?
        );
        fs::set_permissions(&fixture.cache, fs::Permissions::from_mode(0o755))?;
        assert!(
            !fixture
                .checkout("shared", Some(&fixture.cache), None)
                .await?
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_copy_leaves_only_the_git_directory() -> Result<()> {
        let fixture = Fixture::new(&[]).await?;
        fs::write(fixture.source().join("z"), "LAST\n")?;
        let directory = fixture.root.join("partial");
        fs::create_dir_all(directory.join(".git"))?;
        let names = || -> Result<Vec<_>> {
            Ok(fs::read_dir(&directory)?
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<std::io::Result<Vec<_>>>()?)
        };
        let (cache, tree, entries) = (&fixture.cache, &fixture.tree, &fixture.entries);
        assert!(!materialize(cache, tree, &directory, entries, &fixture.cancel).await?);
        assert_eq!(names()?, [".git"]);

        // Cancelling is an error, not a miss, and leaves nothing either.
        fixture.prepare()?;
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(
            materialize(cache, tree, &directory, entries, &cancelled)
                .await
                .is_err()
        );
        assert_eq!(names()?, [".git"]);

        // A checkout that already holds something is left alone.
        fs::write(directory.join("own"), "kept")?;
        assert!(!materialize(cache, tree, &directory, entries, &fixture.cancel).await?);
        assert_eq!(fs::read_to_string(directory.join("own"))?, "kept");
        Ok(())
    }

    #[tokio::test]
    async fn trees_with_more_than_ordinary_files_and_merges_use_git() -> Result<()> {
        for (path, mode, content) in [("run", "100755", "#!/bin/sh\n"), ("link", "120000", "z")] {
            let fixture = Fixture::new(&[(path, mode, content)]).await?;
            fs::write(fixture.source().join(path), content)?;
            assert!(
                !fixture
                    .checkout("checkout", Some(&fixture.cache), None)
                    .await?,
                "{path}"
            );
        }
        let fixture = Fixture::new(&[]).await?;
        assert!(
            !fixture
                .checkout("merge", Some(&fixture.cache), Some(&fixture.tree))
                .await?
        );
        let mut entries = fixture.entries.clone();
        entries
            .submodules
            .insert("module".to_owned(), fixture.commit.clone());
        assert!(!eligible(&entries));
        Ok(())
    }
}
