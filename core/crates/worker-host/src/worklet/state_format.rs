//! The format of the JSON a Worklet keeps in its state directory, and the one-time migration from
//! the format before a Task was called a Run.
//!
//! Releases up to 0.3.39 named a Run a Task in the keys of the host journal, the Workers' status
//! file, Workspace and memory records, and context owners (`task_id` and the like). On its first
//! start a newer Worklet rewrites those keys in place, the way the Control Plane's migration 0161
//! renames columns, and records the format so it never runs again. Values are never changed, and
//! mascc's own `task` key (the Session's key in a mascc attachment) keeps its name.
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde_json::Value;

/// The file in the state directory that records the format.
pub(crate) const FORMAT_FILE: &str = "state-format";
/// Keys name a Run, not a Task.
pub(crate) const FORMAT: u32 = 2;
/// The largest state file the migration reads; SuperTag's own records are far smaller.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Brings the state directory to [`FORMAT`]. It runs under the host journal's lock, before
/// anything reads the state, and is idempotent: a migration stopped partway runs again whole.
pub(crate) fn migrate(state: &Path) -> Result<()> {
    if recorded(state)? >= FORMAT {
        return Ok(());
    }
    let mut files = Vec::new();
    collect(state, &mut files)?;
    for path in files {
        rewrite(&path).with_context(|| format!("migrate {}", path.display()))?;
    }
    write_atomically(&state.join(FORMAT_FILE), format!("{FORMAT}\n").as_bytes())
}

fn recorded(state: &Path) -> Result<u32> {
    match fs::read_to_string(state.join(FORMAT_FILE)) {
        Ok(text) => text
            .trim()
            .parse()
            .with_context(|| format!("{FORMAT_FILE} holds no format number")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(1),
        Err(error) => Err(error.into()),
    }
}

/// SuperTag's own JSON records under `directory`: never a harness home, a hidden directory, or a
/// git work tree, whose files belong to the harness or the repository.
fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if directory.join(".git").exists() {
        return Ok(());
    }
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !(name.starts_with('.')
                || name == "home"
                || name == "homes"
                || name == "node_modules")
            {
                collect(&entry.path(), files)?;
            }
        } else if kind.is_file()
            && name.ends_with(".json")
            && entry.metadata()?.len() <= MAX_FILE_BYTES
        {
            files.push(entry.path());
        }
    }
    Ok(())
}

/// Renames the keys of one file. A file that is not JSON is not one of SuperTag's records and is
/// left as it is.
fn rewrite(path: &Path) -> Result<()> {
    let bytes = fs::read(path)?;
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    if !rename_keys(&mut value) {
        return Ok(());
    }
    write_atomically(path, &serde_json::to_vec(&value)?)
}

fn rename_keys(value: &mut Value) -> bool {
    match value {
        Value::Object(map) => {
            let mut changed = false;
            let old = std::mem::take(map);
            for (key, mut inner) in old {
                changed |= rename_keys(&mut inner);
                let key = match renamed(&key) {
                    Some(new) => {
                        changed = true;
                        new
                    }
                    None => key,
                };
                map.insert(key, inner);
            }
            changed
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |changed, item| rename_keys(item) | changed),
        _ => false,
    }
}

/// The key's name with Run for Task, or `None` when it names no Task. mascc's `task` key is
/// mascc's, not SuperTag's.
fn renamed(key: &str) -> Option<String> {
    if key == "task" {
        return None;
    }
    let renamed = key
        .split('_')
        .map(|part| match part {
            "task" => "run".to_owned(),
            "tasks" => "runs".to_owned(),
            other => camel(other),
        })
        .collect::<Vec<_>>()
        .join("_");
    (renamed != key).then_some(renamed)
}

/// `taskId` to `runId` and `sourceTaskId` to `sourceRunId`: a camel-case word `task` or `Task`.
fn camel(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    let mut rest = part;
    let mut first = true;
    while !rest.is_empty() {
        let word_end = rest[1..]
            .find(|c: char| c.is_ascii_uppercase())
            .map_or(rest.len(), |index| index + 1);
        let (word, tail) = rest.split_at(word_end);
        out.push_str(match word {
            "task" if first => "run",
            "tasks" if first => "runs",
            "Task" => "Run",
            "Tasks" => "Runs",
            other => other,
        });
        rest = tail;
        first = false;
    }
    out
}

/// Replaces `path` with `bytes` in one rename, keeping it private to the host's user.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("state file has no directory")?;
    let temporary = parent.join(format!(
        ".{}.migrating",
        path.file_name()
            .and_then(|name| name.to_str())
            .context("state file has no name")?
    ));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Moves a state file aside when it still cannot be read, so a record from an unknown format
/// never stops the Worklet: the Control Plane reclaims whatever Attempt it described.
pub(crate) fn set_aside(path: &Path, error: &anyhow::Error) -> Result<()> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".unreadable");
    fs::rename(path, &aside)?;
    tracing::warn!(
        "set aside unreadable Worker Host state {} as {}: {error:#}; the Control Plane reclaims its Attempt",
        path.display(),
        PathBuf::from(aside).display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worklet::journal::{Entry, Journal};

    /// A slot's journal entry as SuperTag 0.3.39 wrote it, while an Attempt executed.
    const EXECUTING_0_3_39: &str = r#"{"stage":"executing","task_id":"t-1","attempt_id":"a-1","lease_token":"lease","attempt_credential":"stat_credential","execution_selection":null,"requires_unsandboxed_commands":false,"joined":[{"task_id":"t-0","text":"Also the flaky test","sent_at_ms":1797000000000}],"native_memory":null,"volume":null,"redelivery":null,"trace_store":null,"trace_search_index":false,"prepared":null}"#;
    /// A Workers status file and a mascc attachment record of the same release.
    const WORKERS_0_3_39: &str = r#"{"workers":[{"slot":"slot-0","task_id":"t-1","attempt_id":"a-1","sourceTaskId":"t-0"}]}"#;
    const MASCC_0_3_39: &str = r#"{"executable":"/opt/mascc","repository":"/repo","workspace":"ws-1","agent":"Builder","task":"builder/work/1"}"#;

    fn private_dir(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn a_0_3_39_state_directory_reads_with_run_names_once_migrated() -> Result<()> {
        let state = tempfile::tempdir()?;
        private_dir(state.path());
        private_dir(&state.path().join("slots/slot-0"));
        fs::write(
            state.path().join("slots/slot-0/attempt.json"),
            EXECUTING_0_3_39,
        )?;
        fs::write(state.path().join("workers.json"), WORKERS_0_3_39)?;
        fs::create_dir_all(state.path().join("mascc"))?;
        fs::write(state.path().join("mascc/attachment.json"), MASCC_0_3_39)?;
        // A repository and a harness home under the state directory are not SuperTag's.
        fs::create_dir_all(state.path().join("workspaces/checkout/.git"))?;
        fs::write(
            state.path().join("workspaces/checkout/data.json"),
            r#"{"task_id":"user"}"#,
        )?;
        fs::create_dir_all(state.path().join("home"))?;
        fs::write(
            state.path().join("home/settings.json"),
            r#"{"task_id":"harness"}"#,
        )?;

        migrate(state.path())?;

        let journal = Journal::open(state.path())?;
        let Some(Entry::Executing { attempt, .. }) = journal.slot("slot-0")?.load()? else {
            panic!("the migrated entry did not read as an executing Attempt");
        };
        assert_eq!(attempt.run_id, "t-1");
        assert_eq!(attempt.joined[0].run_id, "t-0");
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(state.path().join("workers.json"))?)?,
            serde_json::json!({"workers":[{"slot":"slot-0","run_id":"t-1","attempt_id":"a-1","sourceRunId":"t-0"}]})
        );
        assert_eq!(
            fs::read_to_string(state.path().join("mascc/attachment.json"))?,
            MASCC_0_3_39,
            "mascc's task key is mascc's"
        );
        assert_eq!(
            fs::read_to_string(state.path().join("workspaces/checkout/data.json"))?,
            r#"{"task_id":"user"}"#
        );
        assert_eq!(
            fs::read_to_string(state.path().join("home/settings.json"))?,
            r#"{"task_id":"harness"}"#
        );
        assert_eq!(recorded(state.path())?, FORMAT);

        // Once recorded, the format is never migrated again.
        fs::write(state.path().join("workers.json"), WORKERS_0_3_39)?;
        migrate(state.path())?;
        assert_eq!(
            fs::read_to_string(state.path().join("workers.json"))?,
            WORKERS_0_3_39
        );
        Ok(())
    }

    #[test]
    fn a_journal_entry_that_still_cannot_be_read_is_set_aside() -> Result<()> {
        let state = tempfile::tempdir()?;
        private_dir(state.path());
        private_dir(&state.path().join("slots/slot-0"));
        fs::write(
            state.path().join("slots/slot-0/attempt.json"),
            r#"{"stage":"executing","unknown":true}"#,
        )?;
        migrate(state.path())?;
        let journal = Journal::open(state.path())?;
        assert!(journal.slot("slot-0")?.load()?.is_none());
        assert!(
            state
                .path()
                .join("slots/slot-0/attempt.json.unreadable")
                .exists()
        );
        Ok(())
    }

    #[test]
    fn keys_take_run_names_and_mascc_keeps_its_own() {
        assert_eq!(renamed("task_id").as_deref(), Some("run_id"));
        assert_eq!(
            renamed("declared_task_outputs").as_deref(),
            Some("declared_run_outputs")
        );
        assert_eq!(renamed("taskId").as_deref(), Some("runId"));
        assert_eq!(
            renamed("latestTaskState").as_deref(),
            Some("latestRunState")
        );
        assert_eq!(renamed("task"), None);
        assert_eq!(renamed("attempt_id"), None);
        assert_eq!(renamed("subtasks"), None);
    }
}
