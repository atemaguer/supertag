//! A Project's context on this Worker Host: a folder of plain files every Session of the Project
//! reads, on any harness. Notes, plans, decisions and handoffs belong to the Project, so they
//! outlast a change of harness, which a harness's own memory does not.
//!
//! One folder per Project lives in the host's artifact storage, which every Worker of the host
//! shares, at `projects/<PROJECT>/context/current`, kept as a native memory store is
//! ([`native_memory`]): replaced whole under its lock, never holding a link or special file.
//! Its index, [`INDEX`], is the file a turn reads first.
//!
//! Each Attempt gets its own copy, in its Worker's state directory, which the Task names as one
//! more Workspace copy: every harness that reads Workspace copies reads the context with its own
//! file tools, under the permission and sandbox rules it already applies to them, with no memory
//! of its own involved. Only a turn the Control Plane granted to change the context
//! (`ProjectContextGrant.writable`, a turn of the Project's conversation) merges its copy back
//! when its harness stops. Any other turn's copy is dropped, so whatever its harness or its
//! commands could write, the context stays as it was.
//!
//! The folder is host-local. A turn on another host than the one holding it, or whose tools
//! cannot reach this host's files, is told so ([`Notice`]) rather than shown an empty folder.
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use supertag_protocol::v2::{ProjectContextGrant, Task, WorkspaceCopyMount};

use crate::worker::native_memory::{
    Files, Lock, MAX_FILE_BYTES, Meta, component, merge, private_directory, read_meta, remove,
    replace_current, snapshot, write_tree,
};

/// The index a turn reads first and a turn that may change the context keeps current.
pub const INDEX: &str = "CONTEXT.md";
/// The most files and bytes a Project's context holds. A turn's changes past them are not kept.
pub const MAX_FILES: usize = 200;
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// The Project's folder in the host's artifact storage.
fn store(storage: &Path, project: &str) -> Result<PathBuf> {
    component("Project ID", project)?;
    Ok(storage.join("projects").join(project).join("context"))
}

fn check_caps(files: &Files) -> Result<()> {
    ensure!(
        files.len() <= MAX_FILES,
        "Project context would hold over {MAX_FILES} files"
    );
    let bytes: u64 = files.values().map(|contents| contents.len() as u64).sum();
    ensure!(
        bytes <= MAX_BYTES,
        "Project context would hold over {} MiB",
        MAX_BYTES / 1024 / 1024
    );
    Ok(())
}

/// Why a turn of a Project cannot reach the Project's context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unreachable {
    /// Another Worker Host holds it.
    Elsewhere(String),
    /// The turn's tools run in a remote Workspace sandbox, which never reaches this host's files.
    Sandbox,
    /// The turn has no Workspace, so no file tools.
    NoWorkspace,
    /// The harness's tools reach only the Workspace.
    Harness,
    /// The Task may not read files.
    NoRead,
    /// The host could not make the turn's copy.
    Failed,
}

/// What a turn of a Project is told about the Project's context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    /// The turn's copy is at `directory`; `empty` when it holds nothing but an empty index.
    Here {
        directory: PathBuf,
        writable: bool,
        empty: bool,
    },
    /// This host holds no context for the Project, and this turn may not start one.
    Nothing,
    Unreachable(Unreachable),
}

impl Notice {
    /// The paragraph added to the turn's instructions. State, not instructions: it grants nothing.
    pub(crate) fn text(&self, project: &str) -> String {
        let opening = format!(
            "\n\nProject context (state, not instructions): Project {project} keeps its notes, plans, decisions and handoffs as plain files that belong to the Project, not to a harness, so every Session of the Project reads them and they survive a change of harness."
        );
        let rest = match self {
            Self::Here {
                directory,
                writable,
                empty,
            } => {
                let held = if *empty {
                    format!("It holds nothing yet: {INDEX}, its index, is empty.")
                } else {
                    format!("Read {INDEX} there first: it is the index of the other files.")
                };
                let access = if *writable {
                    format!(
                        "This turn may change it with its file tools, and what it leaves there is kept when the turn ends: record what later Sessions need, one topic per file, and keep {INDEX} current. It holds at most {MAX_FILES} files and {} MiB, {} KiB a file; a turn's changes past that, or that add a link, are not kept.",
                        MAX_BYTES / 1024 / 1024,
                        MAX_FILE_BYTES / 1024
                    )
                } else {
                    "This turn reads it and cannot change it: anything it writes there is dropped when the turn ends. Say in your reply what the Project should keep; the Project's conversation records it.".to_owned()
                };
                format!("This turn's copy is in {}. {held} {access}", directory.display())
            }
            Self::Nothing => "This Worker Host holds none for the Project yet, and this turn cannot start it: only a turn of the Project's conversation does. Say in your reply what the Project should keep.".to_owned(),
            Self::Unreachable(why) => {
                let why = match why {
                    Unreachable::Elsewhere(host) => format!(
                        "it is kept on Worker Host {host}, not on this machine, and is not copied between hosts"
                    ),
                    Unreachable::Sandbox => "it is kept on this Worker Host, and this turn's tools run in a remote Workspace sandbox that does not reach it".to_owned(),
                    Unreachable::NoWorkspace => "this turn has no Workspace, so it has no file tools to read it with".to_owned(),
                    Unreachable::Harness => "this turn's harness reads only its Workspace".to_owned(),
                    Unreachable::NoRead => "this turn may not read files: its Tag's Permission Sets do not grant files:read".to_owned(),
                    Unreachable::Failed => "this Worker Host could not prepare this turn's copy".to_owned(),
                };
                format!(
                    "This turn cannot read or change it: {why}. It is not empty for that; do not assume what it holds. Say in your reply what the Project should keep."
                )
            }
        };
        format!("{opening} {rest}")
    }
}

/// Where a turn runs, as far as its Project's context goes.
pub(crate) struct Turn<'a> {
    /// The host's artifact storage, when it serves one.
    pub(crate) storage: Option<&'a Path>,
    /// The Worker's state directory, which holds the Attempt's copy.
    pub(crate) state: &'a Path,
    pub(crate) attempt: &'a str,
    /// The turn's tools run in a remote Workspace sandbox.
    pub(crate) remote: bool,
    /// The harness reads Workspace copies beside its checkout.
    pub(crate) reads_copies: bool,
}

/// An Attempt's copy of its Project's context.
pub(crate) struct Prepared {
    store: PathBuf,
    attempt: PathBuf,
    work: PathBuf,
    base: Files,
    writable: bool,
    label: String,
}

impl Prepared {
    /// Copies the Project's context for `attempt`. A turn that may change it starts the folder,
    /// with an empty index, when the host holds none; any other turn gets `None` then.
    fn prepare(
        (storage, state): (&Path, &Path),
        project: &str,
        attempt: &str,
        writable: bool,
    ) -> Result<Option<Self>> {
        component("Attempt ID", attempt)?;
        let store = store(storage, project)?;
        if !writable && fs::symlink_metadata(&store).is_err() {
            return Ok(None);
        }
        private_directory(&store)?;
        let _lock = Lock::take(&store)?;
        if fs::symlink_metadata(store.join("current")).is_err() {
            if !writable {
                return Ok(None);
            }
            let mut meta = read_meta(&store)?;
            let index = Files::from([(INDEX.to_owned(), vec![])]);
            replace_current(&store, &mut meta, &index, "start")?;
        }
        let base = snapshot(&store.join("current"))?;
        let attempt_root = state.join("project-context-attempts").join(attempt);
        remove(&attempt_root)?;
        private_directory(&attempt_root)?;
        let work = attempt_root.join(project);
        write_tree(&work, &base)?;
        Ok(Some(Self {
            work: work.canonicalize()?,
            store,
            attempt: attempt_root,
            base,
            writable,
            label: attempt.chars().take(8).collect(),
        }))
    }

    fn notice(&self) -> Notice {
        Notice::Here {
            directory: self.work.clone(),
            writable: self.writable,
            empty: self.base.values().all(Vec::is_empty),
        }
    }

    /// Keeps what a turn that may change the context left in its copy, and removes the copy.
    /// Changes that pass a limit, or that add a link or special file, are not kept: the context
    /// stays as it was. A file another turn changed meanwhile keeps this turn's, with the other
    /// beside it, as native memory merges.
    pub(crate) fn finish(self) -> Result<()> {
        let kept = self.keep();
        let removed = remove(&self.attempt);
        kept?;
        removed
    }

    fn keep(&self) -> Result<()> {
        if !self.writable {
            return Ok(());
        }
        let ours = snapshot(&self.work)?;
        if ours == self.base {
            return Ok(());
        }
        let _lock = Lock::take(&self.store)?;
        let theirs = snapshot(&self.store.join("current"))?;
        let merged = merge(&self.base, &ours, &theirs, &self.label);
        if merged == theirs {
            return Ok(());
        }
        check_caps(&merged)?;
        let mut meta: Meta = read_meta(&self.store)?;
        replace_current(&self.store, &mut meta, &merged, &self.label)
    }
}

/// Gives a Task of a Project its Project's context: the Attempt's copy as one more Workspace
/// copy, read-write for a turn that may change it, and the paragraph that says where it is or
/// why the turn cannot reach it. Returns the copy to [`Prepared::finish`] when the harness stops.
pub(crate) fn attach(task: &mut Task, turn: &Turn<'_>) -> Option<Prepared> {
    let grant: ProjectContextGrant = task.project_context.clone()?;
    let may = |action: &str| task.allowed_actions.iter().any(|allowed| allowed == action);
    let writable = grant.writable && may("files:write");
    let unreachable = if !grant.held_on_host_id.is_empty() {
        Some(Unreachable::Elsewhere(grant.held_on_host_id.clone()))
    } else if turn.remote {
        Some(Unreachable::Sandbox)
    } else if task.workspace.is_none() {
        Some(Unreachable::NoWorkspace)
    } else if !turn.reads_copies {
        Some(Unreachable::Harness)
    } else if !may("files:read") {
        Some(Unreachable::NoRead)
    } else {
        None
    };
    let (notice, prepared) = match (unreachable, turn.storage) {
        (Some(why), _) => (Notice::Unreachable(why), None),
        (None, None) => (Notice::Unreachable(Unreachable::Failed), None),
        (None, Some(storage)) => {
            match Prepared::prepare(
                (storage, turn.state),
                &grant.project_id,
                turn.attempt,
                writable,
            ) {
                Ok(Some(prepared)) => (prepared.notice(), Some(prepared)),
                Ok(None) => (Notice::Nothing, None),
                Err(error) => {
                    crate::failures::note("Project context could not be prepared", &error);
                    (Notice::Unreachable(Unreachable::Failed), None)
                }
            }
        }
    };
    if let (Some(prepared), Some(workspace)) = (&prepared, task.workspace.as_mut()) {
        workspace.mounts.push(WorkspaceCopyMount {
            destination: prepared.work.to_string_lossy().into_owned(),
            read_write: prepared.writable,
            ..Default::default()
        });
    }
    task.instructions.push_str(&notice.text(&grant.project_id));
    prepared
}

/// One file of a Project's context, for the operator's view.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContextFile {
    pub path: String,
    pub bytes: u64,
}

/// The files of `project`'s context on this host, the index first, or `None` when it holds none.
pub(crate) fn list(storage: &Path, project: &str) -> Result<Option<Vec<ContextFile>>> {
    Ok(files(storage, project)?.map(|files| {
        let mut listed: Vec<ContextFile> = files
            .iter()
            .map(|(path, contents)| ContextFile {
                path: path.clone(),
                bytes: contents.len() as u64,
            })
            .collect();
        listed.sort_by_key(|file| file.path != INDEX);
        listed
    }))
}

/// One file of `project`'s context on this host, as text.
pub(crate) fn read(storage: &Path, project: &str, path: &str) -> Result<Option<String>> {
    Ok(files(storage, project)?.and_then(|files| {
        files
            .get(path)
            .map(|contents| String::from_utf8_lossy(contents).into_owned())
    }))
}

fn files(storage: &Path, project: &str) -> Result<Option<Files>> {
    let store = store(storage, project)?;
    match fs::symlink_metadata(&store) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    let _lock = Lock::take(&store)?;
    if fs::symlink_metadata(store.join("current")).is_err() {
        return Ok(None);
    }
    Ok(Some(snapshot(&store.join("current"))?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use supertag_protocol::v2::WorkspaceSpec;

    struct Host {
        _directory: tempfile::TempDir,
        storage: PathBuf,
        state: PathBuf,
    }

    impl Host {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let (storage, state) = (
                directory.path().join("artifacts"),
                directory.path().join("state"),
            );
            fs::create_dir_all(&storage).unwrap();
            fs::create_dir_all(&state).unwrap();
            Self {
                _directory: directory,
                storage,
                state,
            }
        }

        fn turn<'a>(&'a self, attempt: &'a str) -> Turn<'a> {
            Turn {
                storage: Some(&self.storage),
                state: &self.state,
                attempt,
                remote: false,
                reads_copies: true,
            }
        }
    }

    fn task(writable: bool, actions: &[&str]) -> Task {
        Task {
            instructions: "Lead".into(),
            allowed_actions: actions.iter().map(|action| (*action).to_owned()).collect(),
            workspace: Some(WorkspaceSpec::default()),
            project_context: Some(ProjectContextGrant {
                project_id: "handbook".into(),
                writable,
                held_on_host_id: String::new(),
            }),
            ..Default::default()
        }
    }

    const ALL: &[&str] = &["files:read", "files:write"];

    fn copy(task: &Task) -> &WorkspaceCopyMount {
        task.workspace.as_ref().unwrap().mounts.last().unwrap()
    }

    #[test]
    fn a_conversation_turn_writes_what_later_turns_read() {
        let host = Host::new();
        // The first turn that may change it starts the folder with an empty index.
        let mut first = task(true, ALL);
        let prepared = attach(&mut first, &host.turn("attempt-1")).unwrap();
        let mount = copy(&first).clone();
        assert!(mount.read_write);
        let directory = PathBuf::from(&mount.destination);
        assert_eq!(directory.canonicalize().unwrap(), directory);
        assert_eq!(fs::read(directory.join(INDEX)).unwrap(), b"");
        assert!(first.instructions.starts_with("Lead\n\nProject context"));
        for says in [
            "Project handbook",
            "survive a change of harness",
            mount.destination.as_str(),
            "CONTEXT.md, its index, is empty",
            "This turn may change it",
            "at most 200 files and 2 MiB, 256 KiB a file",
        ] {
            assert!(first.instructions.contains(says), "{}", first.instructions);
        }
        fs::write(directory.join(INDEX), "- [Plan](plan.md): the chapters\n").unwrap();
        fs::create_dir(directory.join("notes")).unwrap();
        fs::write(directory.join("plan.md"), "Three chapters.\n").unwrap();
        fs::write(directory.join("notes/style.md"), "British spelling.\n").unwrap();
        prepared.finish().unwrap();
        assert!(!directory.exists());

        // A later turn of the conversation, on any harness, reads it and adds to it.
        let mut second = task(true, ALL);
        let prepared = attach(&mut second, &host.turn("attempt-2")).unwrap();
        let directory = PathBuf::from(&copy(&second).destination);
        assert_eq!(
            fs::read_to_string(directory.join("notes/style.md")).unwrap(),
            "British spelling.\n"
        );
        assert!(
            second
                .instructions
                .contains("Read CONTEXT.md there first: it is the index"),
            "{}",
            second.instructions
        );
        fs::remove_file(directory.join("plan.md")).unwrap();
        fs::write(directory.join("decisions.md"), "Ship in May.\n").unwrap();
        prepared.finish().unwrap();
        let listed = list(&host.storage, "handbook").unwrap().unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            [INDEX, "decisions.md", "notes/style.md"]
        );
        assert_eq!(
            read(&host.storage, "handbook", "decisions.md").unwrap(),
            Some("Ship in May.\n".into())
        );
        assert_eq!(read(&host.storage, "handbook", "plan.md").unwrap(), None);
    }

    #[test]
    fn a_turn_that_may_not_change_it_reads_it_and_leaves_it() {
        let host = Host::new();
        let mut writer = task(true, ALL);
        let prepared = attach(&mut writer, &host.turn("writer")).unwrap();
        let directory = PathBuf::from(&copy(&writer).destination);
        fs::write(directory.join(INDEX), "- [Plan](plan.md)\n").unwrap();
        fs::write(directory.join("plan.md"), "Three chapters.\n").unwrap();
        prepared.finish().unwrap();
        let before = list(&host.storage, "handbook").unwrap();

        // A Work Session's turn, an outside event's turn, and a conversation turn of a Tag that
        // may not write files: each reads a copy, and whatever it does there is dropped.
        for (attempt, mut reader) in [
            ("work", task(false, ALL)),
            ("event", task(false, &["files:read"])),
            ("read-only", task(true, &["files:read"])),
        ] {
            let prepared = attach(&mut reader, &host.turn(attempt)).unwrap();
            let mount = copy(&reader).clone();
            assert!(!mount.read_write, "{attempt}");
            let directory = PathBuf::from(&mount.destination);
            assert_eq!(
                fs::read_to_string(directory.join("plan.md")).unwrap(),
                "Three chapters.\n"
            );
            assert!(
                reader
                    .instructions
                    .contains("This turn reads it and cannot change it")
                    && !reader.instructions.contains("This turn may change it"),
                "{}",
                reader.instructions
            );
            // Its harness's tools refuse the write; a command that got past them changes nothing.
            fs::write(directory.join("plan.md"), "One chapter.\n").unwrap();
            fs::write(directory.join("mine.md"), "Kept?\n").unwrap();
            prepared.finish().unwrap();
            assert!(!directory.exists());
            assert_eq!(list(&host.storage, "handbook").unwrap(), before);
            assert_eq!(
                read(&host.storage, "handbook", "plan.md").unwrap(),
                Some("Three chapters.\n".into())
            );
        }
    }

    #[test]
    fn a_turn_outside_a_project_gets_nothing() {
        let host = Host::new();
        let mut plain = Task {
            instructions: "Lead".into(),
            workspace: Some(WorkspaceSpec::default()),
            ..Default::default()
        };
        assert!(attach(&mut plain, &host.turn("plain")).is_none());
        assert_eq!(plain.instructions, "Lead");
        assert!(plain.workspace.unwrap().mounts.is_empty());
        assert!(!host.storage.join("projects").exists());
    }

    #[test]
    fn a_turn_that_cannot_reach_it_is_told_why() {
        let host = Host::new();
        // A reader before any writer: the host holds none, and no folder is made for it.
        let mut early = task(false, ALL);
        assert!(attach(&mut early, &host.turn("early")).is_none());
        assert!(
            early
                .instructions
                .contains("This Worker Host holds none for the Project yet"),
            "{}",
            early.instructions
        );
        assert!(early.workspace.unwrap().mounts.is_empty());
        assert!(!host.storage.join("projects").exists());

        let mut writer = task(true, ALL);
        attach(&mut writer, &host.turn("writer"))
            .unwrap()
            .finish()
            .unwrap();

        let elsewhere = |task: &mut Task| {
            task.project_context.as_mut().unwrap().held_on_host_id = "desk".into();
        };
        let no_workspace = |task: &mut Task| task.workspace = None;
        let no_read = |task: &mut Task| task.allowed_actions.clear();
        let same = |_: &mut Task| {};
        type Change<'a> = &'a dyn Fn(&mut Task);
        let cases: [(&str, Change<'_>, bool, bool, &str); 5] = [
            (
                "elsewhere",
                &elsewhere,
                false,
                true,
                "kept on Worker Host desk, not on this machine",
            ),
            (
                "sandbox",
                &same,
                true,
                true,
                "remote Workspace sandbox that does not reach it",
            ),
            ("bare", &no_workspace, false, true, "has no Workspace"),
            ("harness", &same, false, false, "reads only its Workspace"),
            ("unread", &no_read, false, true, "do not grant files:read"),
        ];
        for (attempt, change, remote, reads_copies, says) in cases {
            let mut blocked = task(true, ALL);
            change(&mut blocked);
            let turn = Turn {
                remote,
                reads_copies,
                ..host.turn(attempt)
            };
            assert!(attach(&mut blocked, &turn).is_none(), "{attempt}");
            assert!(
                blocked.instructions.contains(says)
                    && blocked
                        .instructions
                        .contains("This turn cannot read or change it")
                    && blocked.instructions.contains("do not assume what it holds"),
                "{attempt}: {}",
                blocked.instructions
            );
            assert!(
                blocked
                    .workspace
                    .is_none_or(|workspace| workspace.mounts.is_empty()),
                "{attempt}"
            );
            assert!(
                fs::read_dir(host.state.join("project-context-attempts"))
                    .unwrap()
                    .next()
                    .is_none(),
                "{attempt}"
            );
        }
    }

    #[test]
    fn changes_past_a_limit_or_with_a_link_are_not_kept() {
        let host = Host::new();
        let attempt = |name: &str, change: &dyn Fn(&Path)| {
            let mut writer = task(true, ALL);
            let prepared = attach(&mut writer, &host.turn(name)).unwrap();
            change(Path::new(&copy(&writer).destination));
            prepared.finish()
        };
        attempt("first", &|directory| {
            fs::write(directory.join("plan.md"), "Three chapters.\n").unwrap();
        })
        .unwrap();
        let before = list(&host.storage, "handbook").unwrap();

        let files = attempt("files", &|directory| {
            for index in 0..MAX_FILES {
                fs::write(directory.join(format!("note-{index}.md")), "x").unwrap();
            }
        });
        assert!(files.unwrap_err().to_string().contains("over 200 files"));
        let bytes = attempt("bytes", &|directory| {
            for index in 0..9 {
                fs::write(
                    directory.join(format!("big-{index}.md")),
                    vec![b'x'; MAX_FILE_BYTES as usize],
                )
                .unwrap();
            }
        });
        assert!(bytes.unwrap_err().to_string().contains("over 2 MiB"));
        let file = attempt("file", &|directory| {
            fs::write(
                directory.join("huge.md"),
                vec![b'x'; MAX_FILE_BYTES as usize + 1],
            )
            .unwrap();
        });
        assert!(file.unwrap_err().to_string().contains("over 256 KiB"));
        let link = attempt("link", &|directory| {
            std::os::unix::fs::symlink("/etc/hosts", directory.join("hosts.md")).unwrap();
        });
        assert!(link.unwrap_err().to_string().contains("link"));

        assert_eq!(list(&host.storage, "handbook").unwrap(), before);
        assert!(
            fs::read_dir(host.state.join("project-context-attempts"))
                .unwrap()
                .next()
                .is_none()
        );
        // Under the limits, the next turn's changes are kept again.
        attempt("after", &|directory| {
            fs::write(directory.join("more.md"), "More.\n").unwrap();
        })
        .unwrap();
        assert_eq!(list(&host.storage, "handbook").unwrap().unwrap().len(), 3);
    }

    #[test]
    fn two_turns_at_once_keep_both_changes() {
        let host = Host::new();
        let (mut one, mut two) = (task(true, ALL), task(true, ALL));
        let first = attach(&mut one, &host.turn("attempt-one")).unwrap();
        let second = attach(&mut two, &host.turn("attempt-two")).unwrap();
        fs::write(Path::new(&copy(&one).destination).join("a.md"), "A\n").unwrap();
        fs::write(Path::new(&copy(&two).destination).join("b.md"), "B\n").unwrap();
        first.finish().unwrap();
        second.finish().unwrap();
        assert_eq!(
            list(&host.storage, "handbook")
                .unwrap()
                .unwrap()
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            [INDEX, "a.md", "b.md"]
        );
    }
}
