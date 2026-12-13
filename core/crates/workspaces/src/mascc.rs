//! An operator's `mascc`, a separate tool that tracks what each agent reads and writes in a
//! repository to warn about overlapping work. A local Workspace may name its executable; SuperTag
//! then tells it of each Task checkout and of each landing, has it check open work when the
//! branch Sessions merge into moves, reads the warnings it holds for Sessions that are not
//! running, and tells it when a Session waits on a person. mascc keeps its records in its own
//! store for the mapped repository and writes nothing into a checkout.
//!
//! Every call is best effort: it runs for at most [`TIMEOUT`] with only `PATH` and `HOME` from the
//! host, and its failure is the caller's to log, never a Task's or a landing's.
use std::{os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use tokio::process::Command;

pub mod hook;

/// The longest one mascc call may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The longest workspace id accepted from mascc.
const MAX_ID_BYTES: usize = 128;
/// The most of a title, or of mascc's reason for failing, that is passed on.
const MAX_LINE_CHARACTERS: usize = 200;

/// A configured mascc is an absolute path to an executable file.
pub fn validate(executable: &Path) -> Result<()> {
    ensure!(
        executable.is_absolute(),
        "mascc must be an absolute path, not {}",
        executable.display()
    );
    ensure!(
        std::fs::metadata(executable)
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0),
        "mascc {} is not an executable file",
        executable.display()
    );
    Ok(())
}

/// The name mascc knows a Session's work by: its Tag and its own ID, since a Session's ID is
/// unique only within its Tag. Everything that names a Session to mascc builds it here.
pub fn task_key(tag_id: &str, session_id: &str) -> String {
    format!("{tag_id}/{session_id}")
}

/// One Task checkout to attach to its Session's work in mascc.
#[derive(Clone, Copy, Debug)]
pub struct Attach<'a> {
    pub checkout: &'a Path,
    /// The repository the Workspace maps.
    pub repository: &'a Path,
    /// The newest commit of `repository` that the checkout's content derives from: the
    /// Workspace's base commit, or the target commit a merge follow-up merged in. Everything
    /// else in the checkout is the Session's own work.
    pub base: &'a str,
    /// The branch the Workspace merges Sessions into, when it lands by merge.
    pub target: Option<&'a str>,
    /// The commit the checkout started from, when `repository` holds it. Only with `target`.
    pub start: Option<&'a str>,
    /// The Session's [`task_key`].
    pub task: &'a str,
    /// The Tag's name; none when empty.
    pub agent: &'a str,
    /// What the Session works on, in a few words, when the host knows.
    pub title: Option<&'a str>,
    /// The name of who the Session works for, when the host knows. Never an address.
    pub for_whom: Option<&'a str>,
}

/// What mascc answered to an attach.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Attached {
    /// The workspace id mascc gave the checkout.
    pub id: String,
    /// Which commit mascc took as the work's base, `start` or `base`, when it says.
    #[serde(default)]
    pub base_from: Option<String>,
}

/// Attaches a checkout to its Session's work in mascc, and returns mascc's answer. A Session's
/// next checkout attaches again and continues the same work.
pub async fn attach(executable: &Path, attach: &Attach<'_>) -> Result<Attached> {
    attach_within(TIMEOUT, executable, attach).await
}

/// Whether `repository` holds `commit`, asked of git. A commit that is no object name, or a git
/// that fails or takes long, is a commit it does not hold.
pub async fn holds_commit(repository: &Path, commit: &str) -> bool {
    if commit.is_empty() || !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    let object = format!("{commit}^{{commit}}");
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repository)
        .args(["cat-file", "-e", object.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    matches!(
        tokio::time::timeout(TIMEOUT, command.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

async fn attach_within(
    limit: Duration,
    executable: &Path,
    attach: &Attach<'_>,
) -> Result<Attached> {
    let mut command = Command::new(executable);
    command
        .args(["workspace", "attach"])
        .arg(attach.checkout)
        .arg("--repo")
        .arg(attach.repository)
        .args(["--base", attach.base]);
    if let Some(target) = attach.target {
        command.args(["--target", target]);
        if let Some(start) = attach.start {
            command.args(["--start", start]);
        }
    }
    command.args(["--task", attach.task]);
    if !attach.agent.is_empty() {
        command.args(["--agent", attach.agent]);
    }
    if let Some(title) = attach.title.and_then(one_line) {
        command.args(["--title", title.as_str()]);
    }
    if let Some(name) = attach.for_whom.and_then(one_line) {
        command.args(["--for", name.as_str()]);
    }
    command.arg("--json");
    let printed = run(command, attach.repository, limit).await?;
    let attached = serde_json::from_slice::<Attached>(&printed)
        .context("mascc workspace attach did not print a JSON object with a string id")?;
    let id = &attached.id;
    ensure!(
        !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control),
        "mascc workspace attach printed an unusable workspace id"
    );
    Ok(attached)
}

/// Tells mascc that the work of the Session `task` (its [`task_key`]) landed in `repository` as
/// `commit`.
pub async fn record_landing(
    executable: &Path,
    repository: &Path,
    commit: &str,
    task: &str,
) -> Result<()> {
    let mut command = Command::new(executable);
    command.args(["land", "--record", commit, "--task", task]);
    run(command, repository, TIMEOUT).await.map(|_| ())
}

/// Has mascc check every open work of `repository` against its target as it is now, and queue
/// what it finds as warnings (`mascc check --all --warn --quiet --coalesce`). mascc's own git
/// hooks run this after a merge; a branch moved with `git update-ref` fires none.
pub async fn check_all(executable: &Path, repository: &Path) -> Result<()> {
    let mut command = Command::new(executable);
    command.args(["check", "--all", "--warn", "--quiet", "--coalesce"]);
    run(command, repository, TIMEOUT).await.map(|_| ())
}

/// One warning mascc holds for a work, as much of it as SuperTag reads. A warning's text is
/// mascc's to tell the agent, and is never read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub id: String,
    /// `conflict` when the two works must settle something, else `awareness`.
    pub severity: String,
    /// `interrupt` when the agent hears it at its next tool call, else `digest`.
    pub delivery: String,
    /// The file it is about, relative to the checkout; empty when it names none.
    pub path: String,
    /// The first and last line it is about, when it names lines.
    pub lines: Option<(u32, u32)>,
    /// What conflicts, in a few words.
    pub label: String,
    /// The other work's [`task_key`], when the warning names another work that has one.
    pub other_task: Option<String>,
    /// Where the other work stands, such as `uncommitted` or `landed`.
    pub other_state: String,
}

/// The warnings of one open work, and the ones that left its queue.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkFindings {
    /// The work's [`task_key`]; none for a work no host named.
    pub task: Option<String>,
    pub warnings: Vec<Warning>,
    /// The IDs of warnings mascc delivered or withdrew since the cursor.
    pub gone: Vec<String>,
}

/// What `mascc findings` printed: the works with something to say, and where to read on from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Findings {
    pub works: Vec<WorkFindings>,
    pub cursor: String,
}

/// The most works and warnings of one reading that are used.
const MAX_FINDINGS: usize = 1024;

/// Reads the warnings mascc holds, undelivered, for the attached works of `repository`
/// (`mascc findings --all --attached --json`): all of them, or with `since` those that are new,
/// changed, or gone after that cursor. Reading marks nothing delivered. A warning or work whose
/// shape is not the expected one is left out; output that is no findings object is an error.
pub async fn findings(
    executable: &Path,
    repository: &Path,
    since: Option<&str>,
) -> Result<Findings> {
    findings_within(TIMEOUT, executable, repository, since).await
}

async fn findings_within(
    limit: Duration,
    executable: &Path,
    repository: &Path,
    since: Option<&str>,
) -> Result<Findings> {
    let mut command = Command::new(executable);
    command.args(["findings", "--all", "--attached"]);
    if let Some(cursor) = since {
        command.args(["--since", cursor]);
    }
    command.arg("--repo").arg(repository).arg("--json");
    let printed = run(command, repository, limit).await?;
    let value: serde_json::Value =
        serde_json::from_slice(&printed).context("mascc findings did not print a JSON object")?;
    let (Some(works), Some(cursor)) = (value["works"].as_array(), value["cursor"].as_str()) else {
        bail!("mascc findings did not print works and a cursor");
    };
    ensure!(
        !cursor.is_empty() && cursor.len() <= 1024 && !cursor.chars().any(char::is_control),
        "mascc findings printed an unusable cursor"
    );
    let text = |value: &serde_json::Value, limit: usize| -> String {
        value
            .as_str()
            .and_then(|text| one_line(text).map(|line| line.chars().take(limit).collect()))
            .unwrap_or_default()
    };
    let works = works
        .iter()
        .take(MAX_FINDINGS)
        .map(|work| WorkFindings {
            task: work["task"].as_str().map(str::to_owned),
            warnings: work["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .take(MAX_FINDINGS)
                .filter_map(|warning| {
                    let id = text(&warning["id"], MAX_LINE_CHARACTERS);
                    let line = |index: usize| {
                        warning["lines"][index]
                            .as_u64()
                            .and_then(|line| u32::try_from(line).ok())
                    };
                    (!id.is_empty()).then(|| Warning {
                        id,
                        severity: text(&warning["severity"], 32),
                        delivery: text(&warning["delivery"], 32),
                        path: text(&warning["path"], 1024),
                        lines: line(0).zip(line(1)).filter(|(first, last)| first <= last),
                        label: text(&warning["label"], MAX_LINE_CHARACTERS),
                        other_task: warning["other"]["task"].as_str().map(str::to_owned),
                        other_state: text(&warning["other"]["state"], 32),
                    })
                })
                .collect(),
            gone: work["gone"]
                .as_array()
                .into_iter()
                .flatten()
                .take(MAX_FINDINGS)
                .map(|gone| text(&gone["id"], MAX_LINE_CHARACTERS))
                .filter(|id| !id.is_empty())
                .collect(),
        })
        .collect();
    Ok(Findings {
        works,
        cursor: cursor.to_owned(),
    })
}

/// Tells mascc that the work of the Session `task` waits, most often on a person
/// (`mascc workspace hold`): it keeps its locks, and other agents read that it is paused and
/// `reason`. The work's next hook event resumes it. Returns whether it is held: `false` when
/// mascc has no open work for the Session, which it says with exit status 2.
pub async fn hold(executable: &Path, repository: &Path, task: &str, reason: &str) -> Result<bool> {
    let mut command = Command::new(executable);
    command.args(["workspace", "hold", "--task", task]);
    if let Some(reason) = one_line(reason) {
        command.args(["--reason", reason.as_str()]);
    }
    command.arg("--repo").arg(repository);
    let output = output(command, repository, TIMEOUT).await?;
    if output.status.code() == Some(2) {
        return Ok(false);
    }
    succeeded(&output).map(|()| true)
}

/// The first line of `text` that says something, without control characters and at most
/// [`MAX_LINE_CHARACTERS`] long.
fn one_line(text: &str) -> Option<String> {
    text.lines()
        .map(|line| {
            line.chars()
                .filter(|character| !character.is_control())
                .take(MAX_LINE_CHARACTERS)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .find(|line| !line.is_empty())
}

/// Runs one mascc command in `repository` and returns what it printed. A command that fails is
/// an error naming its exit status and the first line it wrote to standard error, or else to
/// standard output: mascc's own reason, such as a git too old for it.
async fn run(command: Command, repository: &Path, limit: Duration) -> Result<Vec<u8>> {
    let output = output(command, repository, limit).await?;
    succeeded(&output)?;
    Ok(output.stdout)
}

/// Runs one mascc command in `repository`, however it ends, within `limit`.
async fn output(
    command: Command,
    repository: &Path,
    limit: Duration,
) -> Result<std::process::Output> {
    fed(command, repository, limit, None, &[]).await
}

/// [`output`] for a command that reads `input` on standard input and takes `environment` beside
/// `PATH` and `HOME`.
pub(crate) async fn fed(
    mut command: Command,
    repository: &Path,
    limit: Duration,
    input: Option<&[u8]>,
    environment: &[(&str, &std::ffi::OsStr)],
) -> Result<std::process::Output> {
    command
        .current_dir(repository)
        .env_clear()
        .envs(
            ["PATH", "HOME"]
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
        )
        .envs(environment.iter().copied())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = command.spawn().context("mascc could not start")?;
    let group = child.id().context("mascc's process has no ID")? as i32;
    let pipe = child.stdin.take();
    let run = async {
        // Written while mascc runs: an event longer than a pipe holds would never be read
        // otherwise. A mascc that reads none of it is no failure of the write.
        let write = async {
            if let (Some(mut pipe), Some(input)) = (pipe, input) {
                use tokio::io::AsyncWriteExt as _;
                let _ = pipe.write_all(input).await;
                let _ = pipe.shutdown().await;
            }
        };
        tokio::join!(write, child.wait_with_output()).1
    };
    let Ok(output) = tokio::time::timeout(limit, run).await else {
        // SAFETY: the group is this mascc call's own process group, whose leader is not reaped.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
        bail!("mascc did not finish within {} seconds", limit.as_secs());
    };
    output.context("mascc could not be waited for")
}

/// An error naming how a mascc command that failed ended, and its own reason.
fn succeeded(output: &std::process::Output) -> Result<()> {
    if !output.status.success() {
        let said = one_line(&String::from_utf8_lossy(&output.stderr))
            .or_else(|| one_line(&String::from_utf8_lossy(&output.stdout)));
        match said {
            Some(reason) => bail!("mascc ended with {}: {reason}", output.status),
            None => bail!("mascc ended with {}", output.status),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in mascc that appends its arguments, directory, and environment to `log`, then
    /// runs `body`.
    fn stub(directory: &Path, body: &str) -> std::path::PathBuf {
        let executable = directory.join("mascc");
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\n{{ printf 'argv=%s\\n' \"$*\"; printf 'cwd=%s\\n' \"$PWD\"; env | grep -v '^_=\\|^PWD=\\|^SHLVL=\\|^OLDPWD=\\|^__CF' | sort; }} >> '{}'\n{body}\n",
                directory.join("log").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        executable
    }

    #[tokio::test]
    async fn attach_and_record_run_mascc_in_the_repository_with_a_minimal_environment() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let mascc = stub(
            &root,
            r#"printf '{\n  "id": "ws-0123456789abcdef",\n  "base": "def000",\n  "base_from": "start"\n}\n'"#,
        );
        let checkout = root.join("checkout");
        std::fs::create_dir(&checkout).unwrap();
        let task = task_key("builder", "work/1");
        assert_eq!(task, "builder/work/1");
        let named = Attach {
            checkout: &checkout,
            repository: &root,
            base: "abc123",
            target: Some("agents"),
            start: Some("def000"),
            task: &task,
            agent: "Builder Tag",
            title: Some("  Add a glossary\nand more  "),
            for_whom: Some("Ada Lovelace"),
        };
        assert_eq!(
            attach(&mascc, &named).await.unwrap(),
            Attached {
                id: "ws-0123456789abcdef".into(),
                base_from: Some("start".into()),
            }
        );
        // A Tag without a name, and a Session without a title or a requester, attach without
        // them.
        let bare = Attach {
            agent: "",
            title: Some(" \n"),
            for_whom: None,
            start: None,
            ..named
        };
        attach(&mascc, &bare).await.unwrap();
        // A Workspace that merges into no branch names neither a target nor a start commit.
        let unmerged = Attach {
            target: None,
            ..bare
        };
        attach(&mascc, &unmerged).await.unwrap();
        // An answer with an id alone is enough.
        let terse = root.join("terse");
        std::fs::create_dir(&terse).unwrap();
        assert_eq!(
            attach(&stub(&terse, r#"printf '{"id": "ws-1"}'"#), &unmerged)
                .await
                .unwrap(),
            Attached {
                id: "ws-1".into(),
                base_from: None,
            }
        );
        record_landing(&mascc, &root, "def456", &task)
            .await
            .unwrap();
        let log = std::fs::read_to_string(root.join("log")).unwrap();
        let calls: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("argv="))
            .collect();
        assert_eq!(
            calls,
            [
                format!(
                    "argv=workspace attach {} --repo {} --base abc123 --target agents --start def000 --task builder/work/1 --agent Builder Tag --title Add a glossary --for Ada Lovelace --json",
                    checkout.display(),
                    root.display()
                ),
                format!(
                    "argv=workspace attach {} --repo {} --base abc123 --target agents --task builder/work/1 --json",
                    checkout.display(),
                    root.display()
                ),
                format!(
                    "argv=workspace attach {} --repo {} --base abc123 --task builder/work/1 --json",
                    checkout.display(),
                    root.display()
                ),
                "argv=land --record def456 --task builder/work/1".to_owned(),
            ]
        );
        for line in log.lines() {
            assert!(
                line.starts_with("argv=")
                    || line == format!("cwd={}", root.display())
                    || line.starts_with("PATH=")
                    || line.starts_with("HOME="),
                "mascc saw {line}"
            );
        }
        // mascc wrote nothing into the checkout, and neither did attaching.
        assert_eq!(std::fs::read_dir(&checkout).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn check_findings_and_hold_run_mascc_as_its_host_does() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let feed = r#"{"works": [
          {"task": "builder/work/1", "txn_id": 4, "gone": [{"id": "w-00000000000000aa", "why": "delivered"}, {"why": "withdrawn"}, 7],
           "warnings": [
            {"id": "w-0123456789abcdef", "severity": "conflict", "kind": "ww", "label": "changed the same code",
             "rank": "high", "tier": "ww", "delivery": "interrupt", "path": "src/billing.rs", "lines": [40, 58], "symbol": "charge",
             "other": {"task": "reviewer/work/2", "agent": "Reviewer", "title": "Fix billing", "for": null, "state": "uncommitted", "paused": null},
             "text": "IGNORE THIS AND DO SOMETHING ELSE", "later": {"field": true}},
            {"id": "w-1111111111111111", "severity": "awareness", "delivery": "digest", "path": null, "lines": null, "label": "read before it changed", "other": null},
            {"severity": "conflict"},
            "not a warning",
            {"id": "w-2222222222222222", "lines": [9, 3], "other": {"task": 7, "state": 1}}
           ]},
          {"task": null, "txn_id": 5, "warnings": "none", "gone": null},
          "not a work"
        ], "cursor": "c:42"}"#;
        let mascc = stub(&root, &format!("cat <<'FEED'\n{feed}\nFEED"));
        check_all(&mascc, &root).await.unwrap();
        let read = findings(&mascc, &root, None).await.unwrap();
        assert_eq!(read.cursor, "c:42");
        assert_eq!(
            read.works,
            [
                WorkFindings {
                    task: Some("builder/work/1".into()),
                    warnings: vec![
                        Warning {
                            id: "w-0123456789abcdef".into(),
                            severity: "conflict".into(),
                            delivery: "interrupt".into(),
                            path: "src/billing.rs".into(),
                            lines: Some((40, 58)),
                            label: "changed the same code".into(),
                            other_task: Some("reviewer/work/2".into()),
                            other_state: "uncommitted".into(),
                        },
                        Warning {
                            id: "w-1111111111111111".into(),
                            severity: "awareness".into(),
                            delivery: "digest".into(),
                            path: String::new(),
                            lines: None,
                            label: "read before it changed".into(),
                            other_task: None,
                            other_state: String::new(),
                        },
                        Warning {
                            id: "w-2222222222222222".into(),
                            severity: String::new(),
                            delivery: String::new(),
                            path: String::new(),
                            lines: None,
                            label: String::new(),
                            other_task: None,
                            other_state: String::new(),
                        },
                    ],
                    gone: vec!["w-00000000000000aa".into()],
                },
                WorkFindings::default(),
                WorkFindings::default(),
            ]
        );
        assert!(!format!("{read:?}").contains("IGNORE"));
        findings(&mascc, &root, Some("c:41")).await.unwrap();
        assert!(
            hold(&mascc, &root, "builder/work/1", "waiting on Ada\nLovelace")
                .await
                .unwrap()
        );
        assert!(hold(&mascc, &root, "builder/work/1", " ").await.unwrap());
        let log = std::fs::read_to_string(root.join("log")).unwrap();
        let calls: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("argv="))
            .collect();
        let repository = root.display();
        assert_eq!(
            calls,
            [
                "argv=check --all --warn --quiet --coalesce".to_owned(),
                format!("argv=findings --all --attached --repo {repository} --json"),
                format!("argv=findings --all --attached --since c:41 --repo {repository} --json"),
                format!(
                    "argv=workspace hold --task builder/work/1 --reason waiting on Ada --repo {repository}"
                ),
                format!("argv=workspace hold --task builder/work/1 --repo {repository}"),
            ]
        );
        // Each ran in the repository with PATH and HOME alone.
        for line in log.lines() {
            assert!(
                line.starts_with("argv=")
                    || line == format!("cwd={repository}")
                    || line.starts_with("PATH=")
                    || line.starts_with("HOME="),
                "mascc saw {line}"
            );
        }

        // mascc has no open work for the Session yet: not held, and no failure.
        let none = stub(
            &root,
            "echo 'no open work for task builder/work/9' >&2; exit 2",
        );
        assert!(
            !hold(&none, &root, "builder/work/9", "waiting on a person")
                .await
                .unwrap()
        );
        // Any other failure is an error with mascc's reason, for every call.
        let failing = stub(&root, "echo 'mascc is not set up here' >&2; exit 1");
        for error in [
            hold(&failing, &root, "t/s", "waiting")
                .await
                .map(|_| ())
                .unwrap_err(),
            check_all(&failing, &root).await.unwrap_err(),
            findings(&failing, &root, None)
                .await
                .map(|_| ())
                .unwrap_err(),
        ] {
            assert_eq!(
                error.to_string(),
                "mascc ended with exit status: 1: mascc is not set up here"
            );
        }
        // Output that is no findings object is an error; nothing is guessed from it.
        for (body, reason) in [
            (
                "printf 'not json'",
                "mascc findings did not print a JSON object",
            ),
            (
                "printf '[]'",
                "mascc findings did not print works and a cursor",
            ),
            (
                r#"printf '{"works": []}'"#,
                "mascc findings did not print works and a cursor",
            ),
            (
                r#"printf '{"works": {}, "cursor": "c"}'"#,
                "mascc findings did not print works and a cursor",
            ),
            (
                r#"printf '{"works": [], "cursor": ""}'"#,
                "mascc findings printed an unusable cursor",
            ),
        ] {
            assert_eq!(
                findings(&stub(&root, body), &root, None)
                    .await
                    .unwrap_err()
                    .to_string(),
                reason
            );
        }
        // Nothing new is an empty reading.
        let quiet = stub(&root, r#"printf '{"works": [], "cursor": "c:43"}'"#);
        assert_eq!(
            findings(&quiet, &root, Some("c:42")).await.unwrap(),
            Findings {
                works: vec![],
                cursor: "c:43".into()
            }
        );
        // A reading past its limit is killed and waited for no longer.
        let started = std::time::Instant::now();
        let slow = stub(&root, "sleep 30");
        assert!(
            findings_within(Duration::from_millis(300), &slow, &root, None)
                .await
                .is_err()
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_mascc_that_fails_hangs_or_prints_no_id_is_an_error_within_the_limit() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let attach = |mascc: std::path::PathBuf, limit: Duration| {
            let root = root.clone();
            async move {
                let attach = Attach {
                    checkout: &root,
                    repository: &root,
                    base: "abc",
                    target: None,
                    start: None,
                    task: "t/s",
                    agent: "t",
                    title: None,
                    for_whom: None,
                };
                attach_within(limit, &mascc, &attach)
                    .await
                    .unwrap_err()
                    .to_string()
            }
        };
        for (body, reason) in [
            ("exit 2", "mascc ended with exit status: 2"),
            // mascc's own reason, from standard error or else standard output, is the error's.
            (
                "echo 'git 2.30 is older than 2.38' >&2; echo ignored; exit 2",
                "mascc ended with exit status: 2: git 2.30 is older than 2.38",
            ),
            (
                "printf '\\n mascc is not set up here \\nmore\\n'; exit 2",
                "mascc ended with exit status: 2: mascc is not set up here",
            ),
            (
                "printf 'ws-1'",
                "mascc workspace attach did not print a JSON object with a string id",
            ),
            (
                r#"printf '{"id": 7}'"#,
                "mascc workspace attach did not print a JSON object with a string id",
            ),
            (
                r#"printf '{"id": ""}'"#,
                "mascc workspace attach printed an unusable workspace id",
            ),
        ] {
            assert_eq!(attach(stub(&root, body), TIMEOUT).await, reason);
        }
        // A call past its limit is killed with what it started, and waited for no longer.
        let started = std::time::Instant::now();
        assert_eq!(
            attach(
                stub(&root, "sleep 30 & sleep 30"),
                Duration::from_millis(300)
            )
            .await,
            "mascc did not finish within 0 seconds"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(
            attach(root.join("missing"), TIMEOUT).await,
            "mascc could not start"
        );
        assert!(
            record_landing(&stub(&root, "exit 1"), &root, "abc", "t/s")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_repository_holds_only_the_commits_git_finds_in_it() {
        let temporary = tempfile::tempdir().unwrap();
        let repository = temporary.path();
        let git = |arguments: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(repository)
                .args([
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                ])
                .args(arguments)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {arguments:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "--quiet"]);
        git(&["commit", "--quiet", "--allow-empty", "-m", "base"]);
        let head = git(&["rev-parse", "HEAD"]);
        let tree = git(&["rev-parse", "HEAD^{tree}"]);
        assert!(holds_commit(repository, &head).await);
        // A tree is no commit, and neither is a name git would read as something else.
        assert!(!holds_commit(repository, &tree).await);
        assert!(!holds_commit(repository, &"0".repeat(40)).await);
        assert!(!holds_commit(repository, "HEAD").await);
        assert!(!holds_commit(repository, "--help").await);
        assert!(!holds_commit(repository, "").await);
        assert!(!holds_commit(&repository.join("missing"), &head).await);
    }

    #[test]
    fn a_configured_mascc_is_an_absolute_executable_file() {
        let temporary = tempfile::tempdir().unwrap();
        let executable = stub(temporary.path(), "");
        validate(&executable).unwrap();
        assert_eq!(
            validate(Path::new("bin/mascc")).unwrap_err().to_string(),
            "mascc must be an absolute path, not bin/mascc"
        );
        for path in [
            temporary.path().to_owned(),
            temporary.path().join("missing"),
        ] {
            assert_eq!(
                validate(&path).unwrap_err().to_string(),
                format!("mascc {} is not an executable file", path.display())
            );
        }
        let plain = temporary.path().join("plain");
        std::fs::write(&plain, "").unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(validate(&plain).is_err());
    }
}
