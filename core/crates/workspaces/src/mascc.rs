//! An operator's `mascc`, a separate tool that tracks what each agent reads and writes in a
//! repository to warn about overlapping work. A local Workspace may name its executable; SuperTag
//! then tells it of each Task checkout and of each landing. mascc keeps its records in its own
//! store for the mapped repository and writes nothing into a checkout.
//!
//! Every call is best effort: it runs for at most [`TIMEOUT`] with only `PATH` and `HOME` from the
//! host, and its failure is the caller's to log, never a Task's or a landing's.
use std::{os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use tokio::process::Command;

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
async fn run(mut command: Command, repository: &Path, limit: Duration) -> Result<Vec<u8>> {
    command
        .current_dir(repository)
        .env_clear()
        .envs(
            ["PATH", "HOME"]
                .into_iter()
                .filter_map(|name| std::env::var_os(name).map(|value| (name, value))),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let child = command.spawn().context("mascc could not start")?;
    let group = child.id().context("mascc's process has no ID")? as i32;
    let Ok(output) = tokio::time::timeout(limit, child.wait_with_output()).await else {
        // SAFETY: the group is this mascc call's own process group, whose leader is not reaped.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
        bail!("mascc did not finish within {} seconds", limit.as_secs());
    };
    let output = output.context("mascc could not be waited for")?;
    if !output.status.success() {
        let said = one_line(&String::from_utf8_lossy(&output.stderr))
            .or_else(|| one_line(&String::from_utf8_lossy(&output.stdout)));
        match said {
            Some(reason) => bail!("mascc ended with {}: {reason}", output.status),
            None => bail!("mascc ended with {}", output.status),
        }
    }
    Ok(output.stdout)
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
