//! An operator's `mascc`, a separate tool that tracks what each agent reads and writes in a
//! repository to warn about overlapping work. A local Workspace may name its executable; SuperTag
//! then tells it of each Task checkout and of each landing, has it check open work when the
//! branch Sessions merge into moves, reads the warnings it holds for Sessions that are not
//! running, and tells it when a Session waits on a person. mascc keeps its records in its own
//! store for the mapped repository and writes nothing into a checkout.
//!
//! A remote Workspace that opts in to mascc is coordinated across Worker Hosts: each host keeps
//! its own mascc [`Store`] per remote, attaches its checkouts there, and exchanges its records
//! with the other hosts' through `refs/mascc/*` on the remote ([`sync`], [`acknowledge`]). The
//! Worker Host moves those refs itself; mascc never touches the network or a credential.
//!
//! Every call is best effort: it runs for at most [`TIMEOUT`] (a sync [`SYNC_TIMEOUT`]) with only
//! `PATH` and `HOME` from the host, plus the store's variables for a remote Workspace, and its
//! failure is the caller's to log, never a Task's or a landing's.
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use tokio::process::Command;

pub mod hook;

/// The longest one mascc call may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The longest one `mascc sync --once` may take: it applies every other host's new records.
pub const SYNC_TIMEOUT: Duration = Duration::from_secs(60);
/// mascc's exit status when another sync of the store holds its lock.
const BUSY: i32 = 75;

/// What mascc may push to the remote about a Workspace's work, `MASCC_SYNC_CONTENT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    /// Tool calls, command output and uncommitted file content: mascc's default.
    #[default]
    Full,
    /// Paths, line ranges, blob ids and symbol names; no file content.
    Metadata,
}

impl Content {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Metadata => "metadata",
        }
    }
}

/// A Worker Host's mascc store for one remote: every Workspace on that remote that this host
/// serves keeps its works there, and one sync exchanges them all with the other hosts'. Every
/// call for a remote Workspace names it, so mascc never guesses the store from a directory.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Store {
    /// `MASCC_STORE`: the store's own directory, which mascc creates at first use.
    pub directory: PathBuf,
    /// `MASCC_MACHINE`: this host, as the other hosts know it on this remote.
    pub machine: String,
    /// `MASCC_REMOTE_ID`: the remote, as every host of it names it.
    pub remote_id: String,
    /// `MASCC_SYNC_CONTENT`: what may leave this host about the Workspace's works.
    #[serde(default)]
    pub content: Content,
}

impl Store {
    /// The variables every mascc call for this store runs with.
    pub fn environment(&self) -> [(&'static str, &OsStr); 4] {
        [
            ("MASCC_STORE", self.directory.as_os_str()),
            ("MASCC_MACHINE", OsStr::new(&self.machine)),
            ("MASCC_REMOTE_ID", OsStr::new(&self.remote_id)),
            ("MASCC_SYNC_CONTENT", OsStr::new(self.content.as_str())),
        ]
    }
}

/// The environment of a call: a remote Workspace's store, or nothing for a local one.
fn store_environment(store: Option<&Store>) -> Vec<(&'static str, &OsStr)> {
    store
        .map(|store| store.environment().to_vec())
        .unwrap_or_default()
}

/// The features in `mascc version --json` that SuperTag uses when they are there.
pub mod feature {
    /// `mascc sync remote-id <url>` prints a remote's identity (mascc's M8).
    pub const SYNC_REMOTE_ID: &str = "sync-remote-id";
    /// `mascc sync --once --refs-in <git dir>` reads the remote's refs and objects from a git
    /// directory whose `refs/mascc/*` and `refs/heads/*` mirror the remote's (mascc's M4),
    /// instead of from a bundle and `refs.json`.
    pub const SYNC_REFS_IN_GIT_DIR: &str = "sync-refs-in-git-dir";
    /// `mascc land --record <commit>` takes a commit the store's repositories lack, such as a
    /// landing on the remote (mascc's M3).
    pub const LAND_RECORD_UNKNOWN_COMMIT: &str = "land-record-unknown-commit";
}

/// What `mascc version --json` says of the installed mascc, as far as SuperTag reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// The version mascc names, when it names one.
    pub version: String,
    /// Whether mascc found a git it can use.
    pub git_ok: bool,
    pub features: BTreeSet<String>,
}

impl Version {
    pub fn has(&self, feature: &str) -> bool {
        self.features.contains(feature)
    }
}

/// Asks mascc what it is and can do (`mascc version --json`), in `directory`. `None` when this
/// mascc has no `version` command, as development builds before it don't: SuperTag then takes
/// it to have no optional feature, and uses its fallbacks.
pub async fn version(executable: &Path, directory: &Path) -> Result<Option<Version>> {
    let mut command = Command::new(executable);
    command.args(["version", "--json"]);
    let output = output(command, directory, TIMEOUT, &[]).await?;
    if !output.status.success() {
        if String::from_utf8_lossy(&output.stderr).contains("unknown command") {
            return Ok(None);
        }
        succeeded(&output)?;
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)
        .context("mascc version did not print a JSON object")?;
    ensure!(
        value.is_object(),
        "mascc version did not print a JSON object"
    );
    Ok(Some(Version {
        version: value["version"]
            .as_str()
            .and_then(one_line)
            .unwrap_or_default(),
        git_ok: value["git"]["ok"].as_bool().unwrap_or(false),
        features: value["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str())
            .filter(|name| {
                !name.is_empty()
                    && name.len() <= 64
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            })
            .map(str::to_owned)
            .collect(),
    }))
}

/// The identity mascc gives the remote `url`: mascc's own (`mascc sync remote-id <url>`) when
/// `version` says it has that command, else a copy of its rule.
pub async fn remote_id(
    executable: &Path,
    directory: &Path,
    version: Option<&Version>,
    url: &str,
) -> Result<String> {
    if !version.is_some_and(|version| version.has(feature::SYNC_REMOTE_ID)) {
        return Ok(fallback_remote_id(url));
    }
    let mut command = Command::new(executable);
    command.args(["sync", "remote-id"]).arg(url);
    let printed = run(command, directory, TIMEOUT, &[]).await?;
    let id = String::from_utf8_lossy(&printed).trim().to_owned();
    ensure!(
        !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control),
        "mascc sync remote-id printed an unusable identity"
    );
    Ok(id)
}

/// mascc's identity of a remote URL (`spec/distributed.md` §5): its host and path, without
/// user, scheme, port 22 or 443, or a trailing `/` or `.git`; a local path's real path. A copy
/// of mascc's `remote_identity` (mascc 473f63a), quirks included, since every host must agree.
///
/// TODO(mascc M8): delete once every supported mascc has `sync remote-id`; it is kept only for
/// mascc builds without that command.
fn fallback_remote_id(url: &str) -> String {
    let url = url.trim();
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
        match rest.split_once('/') {
            Some((host, path)) => (host.to_owned(), path.to_owned()),
            None => (rest.to_owned(), String::new()),
        }
    } else if let Some((host, path)) = url.split_once(':').filter(|(host, _)| !host.contains('/')) {
        // scp-style `user@host:path`.
        (
            host.rsplit_once('@')
                .map_or(host, |(_, host)| host)
                .to_owned(),
            path.to_owned(),
        )
    } else {
        let real = std::fs::canonicalize(url).map_or_else(
            |_| url.to_owned(),
            |path| path.to_string_lossy().into_owned(),
        );
        (String::new(), real)
    };
    let host = host.to_ascii_lowercase();
    let host = match host.split_once(':') {
        Some((name, "22" | "443")) => name.to_owned(),
        _ => host,
    };
    let path = path
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .trim_start_matches('/');
    if host.is_empty() {
        format!("/{path}")
    } else {
        format!("{host}/{path}")
    }
}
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
    /// A remote Workspace's store on this host; none for a local Workspace.
    pub store: Option<&'a Store>,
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

/// Makes `store` before its first attach in this process: `mascc setup` in `repository`, a bare
/// state repository of the store's remote, with the store's variables, as mascc's
/// docs/host-managed-checkouts.md gives it for a host-managed store. With `MASCC_STORE` it
/// writes nothing into the repository or the home, and running it again changes nothing, so a
/// restarted Worklet runs it once more.
///
/// TODO(mascc M5): mascc 473f63a refuses a store's first attach with "mascc is not set up ...
/// no mascc store". mascc will make attach create the store on first use (dist-host-followups);
/// then gate this off on that feature and delete it.
async fn set_up(
    limit: Duration,
    executable: &Path,
    repository: &Path,
    store: &Store,
) -> Result<()> {
    static READY: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());
    let ready = |store: &Store| {
        READY
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&store.directory)
    };
    if ready(store) {
        return Ok(());
    }
    let mut command = Command::new(executable);
    command.arg("setup");
    run(command, repository, limit, &store.environment())
        .await
        .context("mascc setup")?;
    READY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(store.directory.clone());
    Ok(())
}

async fn attach_within(
    limit: Duration,
    executable: &Path,
    attach: &Attach<'_>,
) -> Result<Attached> {
    if let Some(store) = attach.store {
        set_up(limit, executable, attach.repository, store).await?;
    }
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
    let printed = run(
        command,
        attach.repository,
        limit,
        &store_environment(attach.store),
    )
    .await?;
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
/// `commit`. A remote Workspace's landing names its `store` and the branch it landed on: the
/// commit is on the remote, not in `repository`.
pub async fn record_landing(
    executable: &Path,
    repository: &Path,
    commit: &str,
    task: &str,
    store: Option<&Store>,
    target: Option<&str>,
) -> Result<()> {
    let mut command = Command::new(executable);
    command.args(["land", "--record", commit, "--task", task]);
    if let Some(target) = target {
        command.args(["--target", target]);
    }
    run(command, repository, TIMEOUT, &store_environment(store))
        .await
        .map(|_| ())
}

/// Has mascc check every open work of `repository` against its target as it is now, and queue
/// what it finds as warnings (`mascc check --all --warn --quiet --coalesce`). mascc's own git
/// hooks run this after a merge; a branch moved with `git update-ref` fires none.
pub async fn check_all(executable: &Path, repository: &Path) -> Result<()> {
    let mut command = Command::new(executable);
    command.args(["check", "--all", "--warn", "--quiet", "--coalesce"]);
    run(command, repository, TIMEOUT, &[]).await.map(|_| ())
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
    let printed = run(command, repository, limit, &[]).await?;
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
pub async fn hold(
    executable: &Path,
    repository: &Path,
    task: &str,
    reason: &str,
    store: Option<&Store>,
) -> Result<bool> {
    let mut command = Command::new(executable);
    command.args(["workspace", "hold", "--task", task]);
    if let Some(reason) = one_line(reason) {
        command.args(["--reason", reason.as_str()]);
    }
    command.arg("--repo").arg(repository);
    let output = output(command, repository, TIMEOUT, &store_environment(store)).await?;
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

/// Runs one mascc command in `repository` with `environment` beside `PATH` and `HOME`, and
/// returns what it printed. A command that fails is an error naming its exit status and the
/// first line it wrote to standard error, or else to standard output: mascc's own reason, such
/// as a git too old for it.
async fn run(
    command: Command,
    repository: &Path,
    limit: Duration,
    environment: &[(&str, &OsStr)],
) -> Result<Vec<u8>> {
    let output = output(command, repository, limit, environment).await?;
    succeeded(&output)?;
    Ok(output.stdout)
}

/// Runs one mascc command in `repository`, however it ends, within `limit`.
async fn output(
    command: Command,
    repository: &Path,
    limit: Duration,
    environment: &[(&str, &OsStr)],
) -> Result<std::process::Output> {
    fed(command, repository, limit, None, environment).await
}

/// One ref mascc asks the host to move on the remote: from `old`, the value mascc last saw
/// there (none: absent), to `new` (none: delete).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct RefUpdate {
    #[serde(rename = "ref")]
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// What one exchange did, as far as SuperTag reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// The other hosts' entries this store applied.
    pub applied: u64,
    /// mascc's errors, such as another host's batch that failed to apply.
    pub errors: Vec<String>,
    /// The refs to push, from `refs.json` in the `--refs-out` directory. Empty when mascc wrote
    /// none: nothing to push.
    pub push: Vec<RefUpdate>,
}

/// How a `mascc sync --once` ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Synced {
    Done(SyncReport),
    /// Another sync of the store holds its lock: skip this one.
    Busy,
}

/// The most refs one exchange moves.
const MAX_REFS: usize = 4096;

/// One exchange of the store's records with the other hosts', with this host moving the refs:
/// `mascc sync --once --refs-in <refs_in> --refs-out <refs_out> --repo <repository> --json`.
/// `refs_in` holds the remote's `refs/mascc/hosts/*` and `refs/mascc/wip/*` as this host
/// fetched them. mascc writes what to push into `refs_out`, which counts as pushed only after
/// [`acknowledge`]. `repository` is one of the store's repositories.
pub async fn sync(
    executable: &Path,
    store: &Store,
    repository: &Path,
    refs_in: &Path,
    refs_out: &Path,
) -> Result<Synced> {
    sync_within(
        SYNC_TIMEOUT,
        executable,
        store,
        repository,
        refs_in,
        refs_out,
    )
    .await
}

async fn sync_within(
    limit: Duration,
    executable: &Path,
    store: &Store,
    repository: &Path,
    refs_in: &Path,
    refs_out: &Path,
) -> Result<Synced> {
    let mut command = Command::new(executable);
    command
        .args(["sync", "--once", "--refs-in"])
        .arg(refs_in)
        .arg("--refs-out")
        .arg(refs_out)
        .arg("--repo")
        .arg(repository)
        .arg("--json");
    let output = output(command, repository, limit, &store.environment()).await?;
    if output.status.code() == Some(BUSY) {
        return Ok(Synced::Busy);
    }
    succeeded(&output)?;
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("mascc sync did not print a JSON object")?;
    ensure!(value.is_object(), "mascc sync did not print a JSON object");
    let applied = value["applied"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|host| host["applied"].as_u64())
        .sum();
    let errors = value["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|error| error.as_str().and_then(one_line))
        .take(16)
        .collect();
    let push = match std::fs::read(refs_out.join("refs.json")) {
        Ok(bytes) => {
            let updates: Vec<RefUpdate> = serde_json::from_slice(&bytes)
                .context("mascc sync wrote a refs.json that is no list of ref updates")?;
            ensure!(
                updates.len() <= MAX_REFS,
                "mascc sync asked to push more than {MAX_REFS} refs"
            );
            for update in &updates {
                ensure!(
                    update.name.starts_with("refs/mascc/")
                        && (update.old.is_some() || update.new.is_some())
                        && [&update.old, &update.new]
                            .into_iter()
                            .flatten()
                            .all(|value| supertag_protocol::valid_git_commit(value)),
                    "mascc sync asked to push an unusable ref update"
                );
            }
            updates
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error).context("read mascc sync's refs.json"),
    };
    Ok(Synced::Done(SyncReport {
        applied,
        errors,
        push,
    }))
}

/// What `mascc sync --once --ack` did with each pushed ref.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Acknowledged {
    #[serde(default)]
    pub updated: Vec<String>,
    #[serde(default)]
    pub already: Vec<String>,
    #[serde(default)]
    pub moved: Vec<String>,
}

/// Tells the store that this host pushed the export [`sync`] wrote into `refs_out`:
/// `mascc sync --once --ack <refs_out> --repo <repository> --json`. Only after a push that
/// succeeded: a push that failed is exported again at the next exchange.
pub async fn acknowledge(
    executable: &Path,
    store: &Store,
    repository: &Path,
    refs_out: &Path,
) -> Result<Acknowledged> {
    let mut command = Command::new(executable);
    command
        .args(["sync", "--once", "--ack"])
        .arg(refs_out)
        .arg("--repo")
        .arg(repository)
        .arg("--json");
    let printed = run(command, repository, SYNC_TIMEOUT, &store.environment()).await?;
    serde_json::from_slice(&printed).context("mascc sync --ack did not print a JSON object")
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
        // A process another test forks while this file is open for writing holds it open until it
        // execs; executing the stub meanwhile fails with ETXTBSY on Linux. Let that pass.
        std::thread::sleep(std::time::Duration::from_millis(50));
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
            store: None,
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
        record_landing(&mascc, &root, "def456", &task, None, None)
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
            hold(
                &mascc,
                &root,
                "builder/work/1",
                "waiting on Ada\nLovelace",
                None
            )
            .await
            .unwrap()
        );
        assert!(
            hold(&mascc, &root, "builder/work/1", " ", None)
                .await
                .unwrap()
        );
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
            !hold(&none, &root, "builder/work/9", "waiting on a person", None)
                .await
                .unwrap()
        );
        // Any other failure is an error with mascc's reason, for every call.
        let failing = stub(&root, "echo 'mascc is not set up here' >&2; exit 1");
        for error in [
            hold(&failing, &root, "t/s", "waiting", None)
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
                    store: None,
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
            record_landing(&stub(&root, "exit 1"), &root, "abc", "t/s", None, None)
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

    fn store(root: &Path, content: Content) -> Store {
        Store {
            directory: root.join("store"),
            machine: "st-0123abcd.0123456789abcdef".into(),
            remote_id: "git.example.com/acme/app".into(),
            content,
        }
    }

    /// The lines of the stub's log that name mascc's store variables, in order.
    fn store_lines(log: &str) -> Vec<&str> {
        log.lines()
            .filter(|line| {
                [
                    "MASCC_STORE=",
                    "MASCC_MACHINE=",
                    "MASCC_REMOTE_ID=",
                    "MASCC_SYNC_CONTENT=",
                ]
                .iter()
                .any(|name| line.starts_with(name))
            })
            .collect()
    }

    #[tokio::test]
    async fn every_call_for_a_remote_workspace_names_its_store() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let mascc = stub(&root, r#"printf '{"id": "ws-1"}'"#);
        let remote = store(&root, Content::Metadata);
        let attach = Attach {
            checkout: &root,
            repository: &root,
            base: "abc123",
            target: Some("main"),
            start: None,
            task: "builder/work/1",
            agent: "Builder",
            title: None,
            for_whom: None,
            store: Some(&remote),
        };
        super::attach(&mascc, &attach).await.unwrap();
        record_landing(
            &mascc,
            &root,
            "def456",
            "builder/work/1",
            Some(&remote),
            Some("main"),
        )
        .await
        .unwrap();
        hold(&mascc, &root, "builder/work/1", "waiting", Some(&remote))
            .await
            .unwrap();
        let log = std::fs::read_to_string(root.join("log")).unwrap();
        let expected = [
            format!("MASCC_MACHINE={}", remote.machine),
            format!("MASCC_REMOTE_ID={}", remote.remote_id),
            format!("MASCC_STORE={}", remote.directory.display()),
            "MASCC_SYNC_CONTENT=metadata".to_owned(),
        ];
        // `env | sort` puts them in this order: setup, attach, land and hold.
        assert_eq!(
            store_lines(&log),
            [&expected[..], &expected, &expected, &expected].concat()
        );
        assert_eq!(log.lines().next(), Some("argv=setup"));
        assert!(log.contains("argv=land --record def456 --task builder/work/1 --target main"));
        // A local Workspace's calls name none.
        std::fs::remove_file(root.join("log")).unwrap();
        super::attach(
            &mascc,
            &Attach {
                store: None,
                ..attach
            },
        )
        .await
        .unwrap();
        record_landing(&mascc, &root, "def456", "builder/work/1", None, None)
            .await
            .unwrap();
        let log = std::fs::read_to_string(root.join("log")).unwrap();
        assert!(store_lines(&log).is_empty(), "{log}");
    }

    #[tokio::test]
    async fn a_sync_hands_mascc_the_fetched_refs_and_reads_what_to_push() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let remote = store(&root, Content::Full);
        let refs_in = root.join("in");
        let refs_out = root.join("out");
        std::fs::create_dir_all(&refs_out).unwrap();
        let report = r#"{"host": "h", "remoteId": "r", "fetched": true,
            "applied": [{"host": "a", "applied": 3, "skipped": 0, "last": 9}, {"host": "b", "applied": 2}],
            "errors": ["host c: batch 4 failed\nmore"], "batch": null, "updates": [], "push": "written"}"#;
        let one = "1".repeat(40);
        let two = "2".repeat(40);
        let written = format!(
            r#"[{{"ref": "refs/mascc/hosts/h/log", "old": "{one}", "new": "{two}"}},
               {{"ref": "refs/mascc/wip/w-1", "old": null, "new": "{one}"}},
               {{"ref": "refs/mascc/wip/w-0", "old": "{two}", "new": null}}]"#
        );
        std::fs::write(root.join("refs.json"), &written).unwrap();
        let mascc = stub(
            &root,
            &format!(
                "cp '{}' '{}/refs.json'\ncat <<'REPORT'\n{report}\nREPORT",
                root.join("refs.json").display(),
                refs_out.display()
            ),
        );
        let Synced::Done(done) = sync(&mascc, &remote, &root, &refs_in, &refs_out)
            .await
            .unwrap()
        else {
            panic!("not busy");
        };
        assert_eq!(done.applied, 5);
        assert_eq!(done.errors, ["host c: batch 4 failed"]);
        assert_eq!(
            done.push,
            [
                RefUpdate {
                    name: "refs/mascc/hosts/h/log".into(),
                    old: Some(one.clone()),
                    new: Some(two.clone()),
                },
                RefUpdate {
                    name: "refs/mascc/wip/w-1".into(),
                    old: None,
                    new: Some(one.clone()),
                },
                RefUpdate {
                    name: "refs/mascc/wip/w-0".into(),
                    old: Some(two.clone()),
                    new: None,
                },
            ]
        );
        // No refs.json: nothing to push.
        std::fs::remove_file(refs_out.join("refs.json")).unwrap();
        let quiet = stub(&root, &format!("cat <<'REPORT'\n{report}\nREPORT"));
        let Synced::Done(done) = sync(&quiet, &remote, &root, &refs_in, &refs_out)
            .await
            .unwrap()
        else {
            panic!("not busy");
        };
        assert!(done.push.is_empty());
        // Another sync of the store holds its lock: busy, not failed.
        let busy = stub(&root, "echo 'another sync is running' >&2; exit 75");
        assert_eq!(
            sync(&busy, &remote, &root, &refs_in, &refs_out)
                .await
                .unwrap(),
            Synced::Busy
        );
        // The push is acknowledged with the same store.
        let acknowledging = stub(
            &root,
            r#"printf '{"updated": ["refs/mascc/hosts/h/log"], "already": [], "moved": []}'"#,
        );
        assert_eq!(
            acknowledge(&acknowledging, &remote, &root, &refs_out)
                .await
                .unwrap(),
            Acknowledged {
                updated: vec!["refs/mascc/hosts/h/log".into()],
                ..Default::default()
            }
        );
        let log = std::fs::read_to_string(root.join("log")).unwrap();
        let calls: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("argv="))
            .collect();
        let sync_call = format!(
            "argv=sync --once --refs-in {} --refs-out {} --repo {} --json",
            refs_in.display(),
            refs_out.display(),
            root.display()
        );
        assert_eq!(
            calls,
            [
                sync_call.clone(),
                sync_call.clone(),
                sync_call,
                format!(
                    "argv=sync --once --ack {} --repo {} --json",
                    refs_out.display(),
                    root.display()
                ),
            ]
        );
        // Every call ran with the store's variables.
        assert_eq!(store_lines(&log).len(), 4 * 4);
        assert!(log.contains("MASCC_SYNC_CONTENT=full"));

        // Output that is no report, and refs it may not push, are errors.
        for (body, refs, reason) in [
            (
                "printf 'not json'",
                None,
                "mascc sync did not print a JSON object",
            ),
            (
                "printf '[]'",
                None,
                "mascc sync did not print a JSON object",
            ),
            (
                "printf '{}'",
                Some("not json"),
                "mascc sync wrote a refs.json that is no list of ref updates",
            ),
            (
                "printf '{}'",
                Some(
                    r#"[{"ref": "refs/heads/main", "old": null, "new": "1111111111111111111111111111111111111111"}]"#,
                ),
                "mascc sync asked to push an unusable ref update",
            ),
            (
                "printf '{}'",
                Some(r#"[{"ref": "refs/mascc/wip/w", "old": null, "new": "HEAD"}]"#),
                "mascc sync asked to push an unusable ref update",
            ),
            (
                "printf '{}'",
                Some(r#"[{"ref": "refs/mascc/wip/w", "old": null, "new": null}]"#),
                "mascc sync asked to push an unusable ref update",
            ),
            (
                "echo 'log owned by another store' >&2; exit 1",
                None,
                "mascc ended with exit status: 1: log owned by another store",
            ),
        ] {
            let _ = std::fs::remove_file(refs_out.join("refs.json"));
            if let Some(refs) = refs {
                std::fs::write(refs_out.join("refs.json"), refs).unwrap();
            }
            assert_eq!(
                sync(&stub(&root, body), &remote, &root, &refs_in, &refs_out)
                    .await
                    .unwrap_err()
                    .to_string(),
                reason
            );
        }
        // A sync past its limit is killed.
        let started = std::time::Instant::now();
        assert!(
            sync_within(
                Duration::from_millis(300),
                &stub(&root, "sleep 30"),
                &remote,
                &root,
                &refs_in,
                &refs_out
            )
            .await
            .is_err()
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn the_installed_mascc_says_what_it_can_do_or_is_taken_to_do_nothing_optional() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let current = stub(
            &root,
            r#"printf '{"version": "0.1.0", "git": {"ok": true, "version": "2.47"}, "features": ["sync-remote-id", "bad name", 7, "sync-refs-in-git-dir"]}'"#,
        );
        let said = version(&current, &root).await.unwrap().unwrap();
        assert_eq!(said.version, "0.1.0");
        assert!(said.git_ok);
        assert!(said.has(feature::SYNC_REMOTE_ID) && said.has(feature::SYNC_REFS_IN_GIT_DIR));
        assert_eq!(said.features.len(), 2);
        let no_git = stub(&root, r#"printf '{"version": "0.1.0", "features": []}'"#);
        assert!(!version(&no_git, &root).await.unwrap().unwrap().git_ok);
        // A development build without `version`.
        let older = stub(
            &root,
            "printf \"mascc: unknown command 'version'\\n\\nusage: mascc <command>\\n\" >&2; exit 1",
        );
        assert_eq!(version(&older, &root).await.unwrap(), None);
        let broken = stub(&root, "echo 'store is corrupt' >&2; exit 1");
        assert!(version(&broken, &root).await.is_err());

        // mascc's own remote identity when it has the command, its rule copied otherwise.
        let naming = stub(&root, "printf 'github.com/acme/app\\n'");
        assert_eq!(
            remote_id(
                &naming,
                &root,
                Some(&said),
                "https://github.com/acme/app.git"
            )
            .await
            .unwrap(),
            "github.com/acme/app"
        );
        let log = std::fs::read_to_string(root.join("log")).unwrap();
        assert!(log.contains("argv=sync remote-id https://github.com/acme/app.git"));
        let unused = root.join("unused");
        for version in [None, Some(&Version::default())] {
            assert_eq!(
                remote_id(&unused, &root, version, "git@GitHub.com:acme/app.git")
                    .await
                    .unwrap(),
                "github.com/acme/app"
            );
        }
    }

    #[test]
    fn the_fallback_remote_identity_is_mascc_s_rule() {
        let temporary = tempfile::tempdir().unwrap();
        let bare = temporary.path().join("app.git");
        std::fs::create_dir(&bare).unwrap();
        let real = bare.canonicalize().unwrap();
        let real = real.to_string_lossy();
        // mascc's own cases, then SuperTag's remote forms.
        for (url, id) in [
            ("git@github.com:o/r.git", "github.com/o/r"),
            ("ssh://git@github.com/o/r", "github.com/o/r"),
            ("https://github.com/o/r.git", "github.com/o/r"),
            ("https://user@GitHub.com/o/r/", "github.com/o/r"),
            ("ssh://git@github.com:22/o/r.git", "github.com/o/r"),
            ("https://host:8443/x.git", "host:8443/x"),
            ("/nonexistent/remote.git", "/nonexistent/remote"),
            (
                "https://x-access-token@github.com:443/acme/app.git",
                "github.com/acme/app",
            ),
            (
                "ssh://git@git.example.com:2222/acme/app.git",
                "git.example.com:2222/acme/app",
            ),
            ("http://localhost:8080/app.git", "localhost:8080/app"),
            ("https://github.com", "github.com/"),
            // A `file://` remote is its path as written, as mascc reads it.
            ("file:///srv/git/app.git", "/srv/git/app"),
        ] {
            assert_eq!(fallback_remote_id(url), id, "{url}");
        }
        // A local path is its real path, without `.git`.
        assert_eq!(
            fallback_remote_id(&format!("{}/", bare.display())),
            real.strip_suffix(".git").unwrap()
        );
    }
}
