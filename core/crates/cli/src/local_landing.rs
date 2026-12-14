//! `land` for local Workspaces, run by the `supertag up` supervisor in the operator's own
//! repository with the machine's own git configuration:
//!
//! - `{push: REMOTE}` pushes each imported Session branch to that remote.
//! - `{merge: BRANCH}` merges a Session into that local branch once its work is reported done
//!   (its Work Session closed by its Tag, an operator, or its Project), and again after a
//!   merge follow-up Task succeeds; with `push`, it pushes the branch.
//!
//! Like git delivery for remote Workspaces, it never rewrites history: branches move only
//! forward, nothing is force-pushed, and a conflict is never resolved here. The Session gets a
//! follow-up Task that merges the target and resolves it.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    git_remote::{author_name, tag_author_email, valid_merge_target},
    negotiation::ProtocolChannel,
    v2::{
        GetTagRequest, GetTaskRequest, GetWorkSessionRequest, RecordLocalLandingRequest,
        ReturnLandingCheckFailureRequest, ReturnLandingConflictRequest, Task, TaskState,
        WorkSessionCloseReason, operator_client::OperatorClient,
        work_sessions_client::WorkSessionsClient,
        workspace_landings_client::WorkspaceLandingsClient,
    },
};
use tokio::{process::Command, sync::Mutex};

use crate::request;

/// A local Workspace's repository and where its Session changes land beyond it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalLanding {
    pub path: PathBuf,
    /// The local branch finished Sessions merge into.
    pub merge: Option<String>,
    /// The repository's remote that Session branches, or the merge branch, are pushed to.
    pub push: Option<String>,
    /// The Workspace's setup command, which runs before `check` in its checkout.
    pub setup: Option<String>,
    /// What must pass on a Session's merge before the merge branch moves to it.
    pub check: Option<supertag_workspaces::check::Check>,
    /// The operator's mascc executable, which is told of each Session this machine merges.
    pub mascc: Option<PathBuf>,
}

impl LocalLanding {
    /// Session branches imported into `path`, and nothing more.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            merge: None,
            push: None,
            setup: None,
            check: None,
            mascc: None,
        }
    }
}

/// A Session whose delivery waits to be merged.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct PendingMerge {
    pub workspace_id: String,
    pub task_id: String,
    pub head_commit: String,
    pub branch: String,
    /// A merge follow-up's delivery merges at once; others wait for the Session to finish.
    pub ready: bool,
    /// Why the last attempt stopped, logged once.
    #[serde(default)]
    pub blocked: String,
    /// The follow-up Task a conflict or failed check gave the Session, while it runs. Its
    /// delivery replaces this entry; if it fails instead, the merge is tried again.
    #[serde(default)]
    pub follow_up: String,
    /// Follow-up Tasks of this delivery that failed; after [`MAX_FOLLOW_UP_FAILURES`] the merge
    /// waits for a person.
    #[serde(default)]
    pub follow_up_failures: u32,
}

/// Failed follow-up Tasks after which a merge stops trying and waits for a person.
const MAX_FOLLOW_UP_FAILURES: u32 = 3;

/// Pending merges by `TAG_ID SESSION_ID`.
pub(crate) type Pending = Arc<Mutex<BTreeMap<String, PendingMerge>>>;

/// The user's own git, as their shell finds it, in `repository`: their configuration, remotes,
/// and credentials. Local operations run without hooks.
fn git(repository: &Path, local: bool) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(repository)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if local {
        command.args(["-c", "core.hooksPath=/dev/null"]);
    }
    command
}

async fn run(mut command: Command) -> Result<(Option<i32>, String, String)> {
    let output = tokio::time::timeout(Duration::from_secs(300), command.output())
        .await
        .context("git timed out")?
        .context("run git")?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    ))
}

async fn checked(command: Command, what: &str) -> Result<String> {
    let (code, stdout, stderr) = run(command).await?;
    ensure!(code == Some(0), "{what} failed: {stderr}");
    Ok(stdout.trim().to_owned())
}

/// Pushes `branch` to `remote`, fast-forward only.
async fn push(repository: &Path, remote: &str, branch: &str) -> Result<()> {
    let mut command = git(repository, false);
    command
        .args(["push", "--porcelain", "--", remote])
        .arg(format!("refs/heads/{branch}:refs/heads/{branch}"));
    let (code, stdout, stderr) = run(command).await?;
    if code != Some(0) {
        if stdout.lines().any(|line| line.starts_with('!')) {
            bail!(
                "{remote} refused {branch}: it moved there outside SuperTag, and SuperTag never force-pushes"
            );
        }
        bail!("pushing {branch} to {remote} failed: {stderr}");
    }
    Ok(())
}

/// Pushes `commit` as `remote`'s `branch`, fast-forward only. Returns false when the remote's
/// branch moved since this machine last saw it: nothing was pushed.
async fn push_commit(repository: &Path, remote: &str, commit: &str, branch: &str) -> Result<bool> {
    let mut command = git(repository, false);
    command
        .args(["push", "--porcelain", "--", remote])
        .arg(format!("{commit}:refs/heads/{branch}"));
    let (code, stdout, stderr) = run(command).await?;
    if code == Some(0) {
        return Ok(true);
    }
    if stdout.lines().any(|line| line.starts_with('!')) {
        return Ok(false);
    }
    bail!("pushing {branch} to {remote} failed: {stderr}");
}

/// After a delivered Task's Session branch was imported: push it, or queue its merge. A
/// reconciled Task (`replace` unset) leaves a Session already queued as it is.
pub(crate) async fn imported(
    task: &Task,
    branch: &str,
    landing: &LocalLanding,
    pending: &Pending,
    replace: bool,
    log: &(impl Fn(&str) + Send + Sync),
) -> Result<()> {
    let delivery = task
        .workspace_delivery
        .as_ref()
        .context("Task has no delivery")?;
    if let Some(remote) = &landing.push {
        push(&landing.path, remote, branch).await?;
        log(&format!(
            "Task {} pushed {branch} to {remote} from {}",
            task.task_id,
            landing.path.display()
        ));
    }
    if landing.merge.is_some() {
        let ready = task
            .workspace
            .as_ref()
            .is_some_and(|workspace| !workspace.merge_commit.is_empty());
        let key = format!("{} {}", task.tag_id, task.session_id);
        let mut pending = pending.lock().await;
        if !replace && pending.contains_key(&key) {
            return Ok(());
        }
        pending.insert(
            key,
            PendingMerge {
                workspace_id: delivery.workspace_id.clone(),
                task_id: task.task_id.clone(),
                head_commit: delivery.head_commit.clone(),
                branch: branch.to_owned(),
                ready,
                blocked: String::new(),
                follow_up: String::new(),
                follow_up_failures: 0,
            },
        );
    }
    Ok(())
}

/// What one merge attempt ended with.
enum Merged {
    /// Not yet: the Session's work is still going on.
    Waiting,
    /// Merged into this target, which now names this commit.
    Done(String, String),
    /// The merge conflicted with this target, and the Session got this follow-up Task.
    Conflict(String, Vec<String>, String),
    /// The check failed on the merge with this target: the Session got this follow-up Task, or
    /// none, for this reason, and waits for a person.
    CheckFailed(String, std::result::Result<String, String>),
    /// The target moved while the merge was checked: merge and check again.
    Moved(String),
    /// Its Work Session was discarded: nothing of it lands, follow-up or not.
    Discarded,
}

/// Tries every pending merge whose Session's work is done.
pub(crate) async fn merge_pending(
    channel: &ProtocolChannel,
    token: &str,
    checks: &Path,
    repositories: &BTreeMap<String, LocalLanding>,
    pending: &Pending,
    log: &(impl Fn(&str) + Send + Sync),
) -> Result<bool> {
    let entries: Vec<(String, PendingMerge)> = pending
        .lock()
        .await
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut changed = false;
    for (key, entry) in entries {
        let Some(landing) = repositories.get(&entry.workspace_id) else {
            pending.lock().await.remove(&key);
            changed = true;
            continue;
        };
        let (tag_id, session_id) = key.split_once(' ').context("invalid pending merge")?;
        // A follow-up Task is fixing this delivery: wait for it, and try again if it failed.
        let mut entry = entry;
        if !entry.follow_up.is_empty() {
            let state = match follow_up_state(channel, token, &entry.follow_up).await {
                Ok(state) => state,
                Err(_) => continue,
            };
            if !matches!(state, TaskState::Failed | TaskState::Cancelled) {
                continue;
            }
            let mut pending = pending.lock().await;
            let Some(stored) = pending.get_mut(&key).filter(|stored| **stored == entry) else {
                continue;
            };
            stored.follow_up_failures += 1;
            stored.follow_up.clear();
            changed = true;
            if stored.follow_up_failures >= MAX_FOLLOW_UP_FAILURES {
                let target = landing.merge.as_deref().unwrap_or("its branch");
                log(&format!(
                    "Session {session_id}'s follow-up Tasks failed {MAX_FOLLOW_UP_FAILURES} times, so it was not merged into {target}; continue its Work Session to try again"
                ));
                pending.remove(&key);
                drop(pending);
                tell(
                    channel,
                    token,
                    (tag_id, session_id, target),
                    (
                        &format!("local-follow-ups-failed-{}-{}", entry.task_id, entry.head_commit),
                        "",
                        &format!("its follow-up Tasks failed {MAX_FOLLOW_UP_FAILURES} times; continue the Work Session to try again"),
                    ),
                    log,
                )
                .await;
                continue;
            }
            log(&format!(
                "Session {session_id}'s follow-up Task {} ended {}; merging it again",
                entry.follow_up,
                state.as_str_name()
            ));
            stored.ready = true;
            entry = stored.clone();
        }
        let outcome = merge_one(
            channel, token, checks, landing, tag_id, session_id, &entry, log,
        )
        .await;
        let mut pending = pending.lock().await;
        // A newer delivery replaced this entry while it was being merged.
        if pending.get(&key) != Some(&entry) {
            continue;
        }
        changed = true;
        match outcome {
            Ok(Merged::Waiting) => {
                changed = false;
            }
            Ok(Merged::Done(target, commit)) => {
                pending.remove(&key);
                log(&format!(
                    "Session {session_id} merged into {target} in {}",
                    landing.path.display()
                ));
                drop(pending);
                if let Some(mascc) = &landing.mascc
                    && let Err(error) = supertag_workspaces::mascc::record_landing(
                        mascc,
                        &landing.path,
                        &commit,
                        &supertag_workspaces::mascc::task_key(tag_id, session_id),
                        None,
                        None,
                    )
                    .await
                {
                    log(&format!(
                        "mascc was not told that Session {session_id} landed as {commit}: {error:#}"
                    ));
                }
                // The branch moved without a git hook: mascc checks the open work against it.
                crate::local_mascc::check(landing, log).await;
                tell(
                    channel,
                    token,
                    (tag_id, session_id, &target),
                    (
                        &format!("local-landed-{}-{commit}", entry.task_id),
                        &commit,
                        "",
                    ),
                    log,
                )
                .await;
            }
            Ok(Merged::Conflict(target, conflicts, follow_up)) => {
                pending.get_mut(&key).expect("present").follow_up = follow_up;
                log(&format!(
                    "Session {session_id} conflicts with {target} in {}; it received a follow-up Task to resolve them",
                    conflicts.join(", ")
                ));
            }
            Ok(Merged::CheckFailed(target, Ok(follow_up))) => {
                pending.get_mut(&key).expect("present").follow_up = follow_up;
                log(&format!(
                    "Session {session_id} failed {target}'s check in {}; it received a follow-up Task to fix it",
                    landing.path.display()
                ));
            }
            Ok(Merged::CheckFailed(target, Err(reason))) => {
                pending.remove(&key);
                log(&format!(
                    "Session {session_id} failed {target}'s check in {} and was not merged: {reason}",
                    landing.path.display()
                ));
                drop(pending);
                tell(
                    channel,
                    token,
                    (tag_id, session_id, &target),
                    (
                        &format!(
                            "local-check-stopped-{}-{}",
                            entry.task_id, entry.head_commit
                        ),
                        "",
                        &format!("its changes fail the Workspace's check and {reason}"),
                    ),
                    log,
                )
                .await;
            }
            Ok(Merged::Discarded) => {
                pending.remove(&key);
                log(&format!(
                    "Session {session_id} was discarded, so it was not merged"
                ));
            }
            Ok(Merged::Moved(target)) => {
                changed = false;
                log(&format!(
                    "{target} moved while Session {session_id} was checked; merging and checking it again"
                ));
            }
            Err(error) => {
                let reason = format!("{error:#}");
                let entry = pending.get_mut(&key).expect("present");
                if entry.blocked != reason {
                    log(&format!(
                        "Session {session_id} was not merged in {}: {reason}",
                        landing.path.display()
                    ));
                    entry.blocked = reason;
                } else {
                    changed = false;
                }
            }
        }
    }
    Ok(changed)
}

#[allow(clippy::too_many_arguments)]
async fn merge_one(
    channel: &ProtocolChannel,
    token: &str,
    checks: &Path,
    landing: &LocalLanding,
    tag_id: &str,
    session_id: &str,
    entry: &PendingMerge,
    log: &(impl Fn(&str) + Send + Sync),
) -> Result<Merged> {
    let target = landing.merge.as_deref().context("no merge branch")?;
    ensure!(
        valid_merge_target(target),
        "{target} is not a branch SuperTag may merge into"
    );
    match standing(channel, token, session_id).await? {
        Standing::Discarded => return Ok(Merged::Discarded),
        Standing::Open if !entry.ready => return Ok(Merged::Waiting),
        Standing::Open | Standing::Done => {}
    }
    let repository = &landing.path;
    let head = &entry.head_commit;
    let target_ref = format!("refs/heads/{target}");
    if let Some(remote) = &landing.push
        && catch_up(repository, remote, target).await?
    {
        // Others' commits moved the branch, whatever becomes of this merge.
        crate::local_mascc::check(landing, log).await;
    }
    let mut resolve = git(repository, true);
    resolve.args([
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("{target_ref}^{{commit}}"),
    ]);
    let (code, current, _) = run(resolve).await?;
    let current = current.trim().to_owned();
    // The commit the target moves to, and the commit it must still name then ("" to create it).
    let (candidate, expected) = if code != Some(0) || current.is_empty() {
        // The first Session to land creates the branch.
        (head.clone(), String::new())
    } else {
        let mut ancestor = git(repository, true);
        ancestor.args(["merge-base", "--is-ancestor", head, &current]);
        if run(ancestor).await?.0 == Some(0) {
            // Already merged, by an earlier attempt or by a person.
            return finish(repository, landing, entry, target, &current).await;
        }
        let mut merge = git(repository, true);
        merge.args([
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
            &current,
            head,
        ]);
        let (code, output, stderr) = run(merge).await?;
        let mut fields = output.split('\0');
        let tree = fields.next().unwrap_or_default().trim().to_owned();
        match code {
            Some(0) => {}
            Some(1) => {
                let conflicts: Vec<String> = fields
                    .take_while(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .take(100)
                    .collect();
                ensure!(
                    !conflicts.is_empty(),
                    "the merge conflicted without naming files"
                );
                let follow_up = landings(channel)
                    .return_conflict(request(
                        ReturnLandingConflictRequest {
                            operation_id: format!(
                                "local-merge-{}-{current}-{}",
                                entry.task_id, entry.follow_up_failures
                            ),
                            tag_id: tag_id.into(),
                            session_id: session_id.into(),
                            target: target.into(),
                            target_commit: current.clone(),
                            conflicts: conflicts.clone(),
                        },
                        token,
                    )?)
                    .await?
                    .into_inner()
                    .task_id;
                return Ok(Merged::Conflict(target.into(), conflicts, follow_up));
            }
            _ => bail!("merging into {target} failed: {stderr}"),
        }
        // The branch the operator has checked out is never moved under their work tree.
        let mut worktrees = git(repository, true);
        worktrees.args(["worktree", "list", "--porcelain"]);
        let listed = checked(worktrees, "listing work trees").await?;
        ensure!(
            !listed
                .lines()
                .any(|line| line == format!("branch {target_ref}")),
            "{target} is checked out; merge into a branch you do not have checked out"
        );
        let (name, email) = author(channel, token, tag_id).await?;
        let mut trailers = git(repository, true);
        trailers.args([
            "log",
            "-1",
            "--format=%(trailers:key=Co-authored-by,valueonly,separator=%x0A)",
            head,
        ]);
        let co_authors = checked(trailers, "reading the Session's co-authors").await?;
        let mut message = format!(
            "Merge {} into {target}\n\nSuperTag-Session: {session_id}\nSuperTag-Task: {}\n",
            entry.branch, entry.task_id
        );
        if let Some(co_author) = co_authors
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            message.push_str(&format!("Co-authored-by: {co_author}\n"));
        }
        let mut commit = git(repository, true);
        commit
            .env("GIT_AUTHOR_NAME", &name)
            .env("GIT_AUTHOR_EMAIL", &email)
            .env("GIT_COMMITTER_NAME", &name)
            .env("GIT_COMMITTER_EMAIL", &email)
            .args([
                "commit-tree",
                &tree,
                "-p",
                &current,
                "-p",
                head,
                "-m",
                &message,
            ]);
        (
            checked(commit, "recording the merge").await?,
            current.clone(),
        )
    };
    if let Some(check) = &landing.check {
        let scratch = checks.join(&entry.workspace_id);
        // A Session's ID is unique only within its Tag; the key names it among all of them.
        let key = supertag_workspaces::mascc::task_key(tag_id, session_id);
        let variables = [
            ("SUPERTAG_TAG_ID", tag_id),
            ("SUPERTAG_SESSION_ID", session_id),
            ("SUPERTAG_SESSION_KEY", key.as_str()),
            ("SUPERTAG_TARGET_BRANCH", target),
            ("SUPERTAG_SESSION_COMMIT", head.as_str()),
            ("SUPERTAG_CANDIDATE_COMMIT", candidate.as_str()),
        ];
        if let supertag_workspaces::check::Verdict::Failed(failure) =
            run_check(repository, &scratch, &candidate, landing, check, &variables).await?
        {
            let target_commit = if expected.is_empty() {
                head.clone()
            } else {
                expected.clone()
            };
            let returned = landings(channel)
                .return_check_failure(request(
                    ReturnLandingCheckFailureRequest {
                        operation_id: format!(
                            "local-check-{}-{candidate}-{}",
                            entry.task_id, entry.follow_up_failures
                        ),
                        tag_id: tag_id.into(),
                        session_id: session_id.into(),
                        target: target.into(),
                        target_commit,
                        failure,
                    },
                    token,
                )?)
                .await;
            return match returned {
                Ok(task) => Ok(Merged::CheckFailed(
                    target.into(),
                    Ok(task.into_inner().task_id),
                )),
                Err(status) if status.code() == tonic::Code::FailedPrecondition => Ok(
                    Merged::CheckFailed(target.into(), Err(status.message().to_owned())),
                ),
                Err(status) => Err(status.into()),
            };
        }
    }
    // The remote's branch moves first: when someone pushed there meanwhile, nothing moves here
    // either, and the Session is merged with theirs and checked again, instead of this
    // machine's branch diverging from the remote's.
    if let Some(remote) = &landing.push
        && !push_commit(repository, remote, &candidate, target).await?
    {
        return Ok(Merged::Moved(target.into()));
    }
    // Only the exact commit that passed lands: if the target moved meanwhile, merge again.
    let mut update = git(repository, true);
    update.args(["update-ref", &target_ref, &candidate, &expected]);
    let (code, _, stderr) = run(update).await?;
    if code != Some(0) {
        let mut reread = git(repository, true);
        reread.args(["rev-parse", "--verify", "--quiet", &target_ref]);
        let now = run(reread).await?.1.trim().to_owned();
        if now != expected {
            return Ok(Merged::Moved(target.into()));
        }
        bail!("moving {target} failed: {stderr}");
    }
    finish(repository, landing, entry, target, &candidate).await
}

async fn finish(
    repository: &Path,
    landing: &LocalLanding,
    entry: &PendingMerge,
    target: &str,
    commit: &str,
) -> Result<Merged> {
    if let Some(remote) = &landing.push {
        push(repository, remote, &entry.branch).await?;
        push(repository, remote, target).await?;
    }
    Ok(Merged::Done(target.into(), commit.into()))
}

/// Fast-forwards `target`, which is pushed to `remote`, to the remote's when others pushed there:
/// before each merge, so their commits are merged with instead of making the push fail, and
/// regularly, so new Sessions start from them. A branch that diverged from the remote's waits for
/// a person: nothing is rewritten. Returns whether the branch moved.
pub(crate) async fn catch_up(repository: &Path, remote: &str, target: &str) -> Result<bool> {
    let mut fetch = git(repository, false);
    fetch.args([
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-write-fetch-head",
        "--",
        remote,
        &format!("+refs/heads/{target}:refs/supertag/landing/{target}"),
    ]);
    let (code, _, stderr) = run(fetch).await?;
    if code != Some(0) {
        if stderr.contains("couldn't find remote ref") {
            // The first merge creates the remote's branch.
            return Ok(false);
        }
        bail!("fetching {target} from {remote} failed: {stderr}");
    }
    let resolve = |name: String| {
        let mut command = git(repository, true);
        command.args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ]);
        command
    };
    let upstream = checked(
        resolve(format!("refs/supertag/landing/{target}")),
        &format!("reading {remote}'s {target}"),
    )
    .await?;
    let (code, local, _) = run(resolve(format!("refs/heads/{target}"))).await?;
    let local = local.trim().to_owned();
    if code == Some(0) && !local.is_empty() {
        if local == upstream {
            return Ok(false);
        }
        let mut ancestor = git(repository, true);
        ancestor.args(["merge-base", "--is-ancestor", &local, &upstream]);
        if run(ancestor).await?.0 != Some(0) {
            let mut behind = git(repository, true);
            behind.args(["merge-base", "--is-ancestor", &upstream, &local]);
            ensure!(
                run(behind).await?.0 == Some(0),
                "{target} and {remote}'s {target} have diverged; merge them yourself, since SuperTag never rewrites a branch"
            );
            // Ahead of the remote: the next push sends it.
            return Ok(false);
        }
    }
    let mut worktrees = git(repository, true);
    worktrees.args(["worktree", "list", "--porcelain"]);
    let listed = checked(worktrees, "listing work trees").await?;
    ensure!(
        !listed
            .lines()
            .any(|line| line == format!("branch refs/heads/{target}")),
        "{target} is checked out; merge into a branch you do not have checked out"
    );
    let mut update = git(repository, true);
    update.args([
        "update-ref",
        &format!("refs/heads/{target}"),
        &upstream,
        if code == Some(0) { local.as_str() } else { "" },
    ]);
    checked(update, &format!("moving {target} to {remote}'s")).await?;
    Ok(true)
}

/// Tells the Control Plane that a Session `landed` this commit, or waits for a person for
/// `reason`, so the Project its Work Session serves hears of it. Best effort: the merge itself
/// already happened or stopped, and a failure here is only logged.
async fn tell(
    channel: &ProtocolChannel,
    token: &str,
    (tag_id, session_id, target): (&str, &str, &str),
    (operation, landed, reason): (&str, &str, &str),
    log: &(impl Fn(&str) + Send + Sync),
) {
    let recorded = async {
        landings(channel)
            .record_local(request(
                RecordLocalLandingRequest {
                    operation_id: operation.into(),
                    tag_id: tag_id.into(),
                    session_id: session_id.into(),
                    target: target.into(),
                    landed_commit: landed.into(),
                    reason: reason.chars().take(2000).collect(),
                },
                token,
            )?)
            .await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(error) = recorded {
        log(&format!(
            "Could not tell the Control Plane how Session {session_id} landed: {error:#}"
        ));
    }
}

fn landings(channel: &ProtocolChannel) -> WorkspaceLandingsClient<ProtocolChannel> {
    WorkspaceLandingsClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

/// Checks out `candidate` from the operator's repository into `scratch` and runs the Workspace's
/// setup and check there; the check sees `variables`. The checkout is removed afterwards, and
/// before, if an interrupted run left one behind.
async fn run_check(
    repository: &Path,
    scratch: &Path,
    candidate: &str,
    landing: &LocalLanding,
    check: &supertag_workspaces::check::Check,
    variables: &[(&str, &str)],
) -> Result<supertag_workspaces::check::Verdict> {
    let checkout = scratch.join("checkout");
    remove_checkout(repository, scratch, &checkout).await?;
    std::fs::create_dir_all(scratch)?;
    // Check paths are verified one component at a time, so platform aliases go first.
    let scratch = scratch.canonicalize()?;
    let checkout = scratch.join("checkout");
    let mut add = git(repository, true);
    add.args(["worktree", "add", "--detach", "--quiet"])
        .arg(&checkout)
        .arg(candidate);
    checked(add, "checking out the merge to check it").await?;
    let verdict = supertag_workspaces::check::run(
        &checkout,
        &scratch.join("run"),
        landing.setup.as_deref(),
        check,
        variables,
        &tokio_util::sync::CancellationToken::new(),
    )
    .await;
    remove_checkout(repository, &scratch, &checkout).await?;
    verdict
}

async fn remove_checkout(repository: &Path, scratch: &Path, checkout: &Path) -> Result<()> {
    if checkout.exists() {
        let mut remove = git(repository, true);
        remove.args(["worktree", "remove", "--force"]).arg(checkout);
        let _ = run(remove).await?;
    }
    // A process the check started may still be writing into the scratch directory as it goes
    // (os error 66, "Directory not empty"); give it a few seconds before refusing the landing.
    for attempt in 0.. {
        match std::fs::remove_dir_all(scratch) {
            Ok(()) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty && attempt < 10 => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            // A check can leave directories without write permission, such as a test's read-only
            // mount; the scratch directory is this supervisor's own, so make it removable.
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied && attempt < 10 => {
                make_writable(scratch)?;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("removing {}", scratch.display()));
            }
        }
    }
    let mut prune = git(repository, true);
    prune.args(["worktree", "prune"]);
    checked(prune, "pruning work trees").await?;
    Ok(())
}

/// Gives the owner write and search permission on every directory under `root`, without
/// following symbolic links, so `remove_dir_all` can delete what a check left read-only.
fn make_writable(root: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = match std::fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", root.display())),
    };
    if !metadata.is_dir() {
        return Ok(());
    }
    let mut permissions = metadata.permissions();
    if permissions.mode() & 0o700 != 0o700 {
        permissions.set_mode(permissions.mode() | 0o700);
        std::fs::set_permissions(root, permissions)
            .with_context(|| format!("making {} writable", root.display()))?;
    }
    for entry in std::fs::read_dir(root).with_context(|| format!("reading {}", root.display()))? {
        make_writable(&entry?.path())?;
    }
    Ok(())
}

/// The state of a merge's follow-up Task.
async fn follow_up_state(
    channel: &ProtocolChannel,
    token: &str,
    task_id: &str,
) -> Result<TaskState> {
    let task = OperatorClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .get_task(request(
            GetTaskRequest {
                task_id: task_id.into(),
            },
            token,
        )?)
        .await?
        .into_inner();
    Ok(task.state())
}

/// Where a Session stands for its merge.
enum Standing {
    /// Its work goes on: a conversation's own Session always, or an open Work Session.
    Open,
    /// Its work was reported done: its Work Session closed for its Tag, an operator, or its
    /// Project.
    Done,
    /// Its Work Session was discarded.
    Discarded,
}

async fn standing(channel: &ProtocolChannel, token: &str, session_id: &str) -> Result<Standing> {
    if !session_id.starts_with("work/") {
        return Ok(Standing::Open);
    }
    let work = WorkSessionsClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .get(request(
            GetWorkSessionRequest {
                work_session_id: session_id.into(),
                report_task_id: None,
            },
            token,
        )?)
        .await?
        .into_inner();
    if work.closed_at_ms.is_none() {
        return Ok(Standing::Open);
    }
    Ok(match work.close_reason() {
        WorkSessionCloseReason::Tag
        | WorkSessionCloseReason::Operator
        | WorkSessionCloseReason::ProjectClosed => Standing::Done,
        WorkSessionCloseReason::Discarded => Standing::Discarded,
        _ => Standing::Open,
    })
}

async fn author(channel: &ProtocolChannel, token: &str, tag_id: &str) -> Result<(String, String)> {
    let tag = OperatorClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .get_tag(request(
            GetTagRequest {
                tag_id: tag_id.into(),
            },
            token,
        )?)
        .await?
        .into_inner();
    let name = if tag.name.is_empty() {
        tag_id.to_owned()
    } else {
        tag.name
    };
    Ok((author_name(&name), tag_author_email(tag_id)))
}

#[cfg(test)]
mod scratch_tests {
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn removes_a_scratch_directory_a_check_left_read_only() {
        let root = tempfile::tempdir().unwrap();
        let repository = root.path().join("repository");
        std::fs::create_dir(&repository).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&repository)
                .status()
                .unwrap()
                .success()
        );
        let scratch = root.path().join("scratch");
        let mount = scratch.join("run/tmp/mounts/data/nested");
        std::fs::create_dir_all(&mount).unwrap();
        std::fs::write(mount.join("rows.csv"), "a,b\n").unwrap();
        // A test's read-only mount: no write permission on the directories that hold files.
        for directory in [mount.as_path(), mount.parent().unwrap()] {
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        assert!(std::fs::remove_dir_all(&scratch).is_err());
        super::remove_checkout(&repository, &scratch, &scratch.join("checkout"))
            .await
            .unwrap();
        assert!(!scratch.exists());
    }
}
