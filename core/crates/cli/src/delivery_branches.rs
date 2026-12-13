//! Local Workspaces' `land` beyond their Session branches: the supervisor follows each delivered
//! Task of a Workspace one of its Worker Hosts maps and runs the Workspace's `land`
//! ([`crate::local_landing`]).
//!
//! The Worker Host writes each Session branch `supertag/session/<id>` into the mapped repository
//! itself as the Task delivers, from its own copy of the commit; no delivery bytes pass through
//! the Control Plane. The supervisor only checks the branch holds the delivered commit.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        GetTaskRequest, ListWorkSessionsRequest, TaskState, WatchKind, WatchRequest,
        operator_client::OperatorClient, operator_events_client::OperatorEventsClient,
        watch_event::Update, work_sessions_client::WorkSessionsClient,
    },
};
use tonic::Code;

use crate::request;

/// Whether `repository`'s branch `branch` holds `head`: the Worker Host writes each local
/// Session branch itself as the Task delivers.
async fn holds(repository: &Path, branch: &str, head: &str) -> Result<bool> {
    let output = tokio::process::Command::new("git")
        .current_dir(repository)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "merge-base",
            "--is-ancestor",
            "--",
        ])
        .arg(head)
        .arg(format!("refs/heads/{branch}"))
        .output()
        .await
        .context("run git")?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1 | 128) => Ok(false),
        _ => bail!(
            "git could not read {branch}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

pub use crate::local_landing::LocalLanding;

/// Where the local supervisor lands deliveries: each mapped Workspace whose `land` is not
/// `patch`, by Workspace ID.
pub type Repositories = BTreeMap<String, LocalLanding>;

const STATE: &str = "session-branches.json";

/// Remove the single landing state file of earlier releases. Nothing reads it: reconciling finds
/// each closed Work Session that has not landed from its Control Plane.
pub fn remove_single_state(root: &Path) {
    let _ = std::fs::remove_file(root.join(STATE));
}

/// Where the supervisor keeps its landing state for one Control Plane: its resume token, the
/// Sessions waiting to merge, and their checks. The local Control Plane's is `landings/local`;
/// a remote one's is named after its URL, so each lands and resumes on its own.
pub fn state_directory(root: &Path, remote: Option<&str>) -> PathBuf {
    use sha2::{Digest, Sha256};
    let name = remote.map_or_else(
        || "local".to_owned(),
        |url| {
            Sha256::digest(url.as_bytes())[..16]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        },
    );
    root.join("landings").join(name)
}

/// How often the supervisor reconciles closed Work Sessions with what it merged, so a Session
/// whose Task change it missed (a stream reconnect, a restart) still lands. It also runs at start.
const RECONCILE_INTERVAL: Duration = Duration::from_secs(60);

/// How often [`merge_loop`] looks for Sessions to merge.
const MERGE_INTERVAL: Duration = Duration::from_secs(3);

/// Follow Task changes on one Control Plane and import each succeeded Task's delivery into the
/// repository mapped for its Workspace. `directory` is that Control Plane's
/// [`state_directory`]; its resume token survives restarts, so a delivery made while the
/// supervisor was stopped is imported when it starts again.
pub async fn follow(
    endpoint: String,
    server_ca: Option<PathBuf>,
    token: String,
    directory: PathBuf,
    repositories: Repositories,
    log: impl Fn(&str) + Send + Sync + 'static,
) {
    if let Err(error) = create_private_directory(&directory) {
        log(&format!(
            "Session landing state directory was not created: {error:#}"
        ));
    }
    let state = read_state(&directory);
    let mut resume = state.resume_token;
    let pending: crate::local_landing::Pending =
        std::sync::Arc::new(tokio::sync::Mutex::new(state.pending_merges));
    let log = std::sync::Arc::new(log);
    // Sessions of `merge` Workspaces whose work finishes later merge on their own schedule.
    let merges = repositories
        .values()
        .any(|landing| landing.merge.is_some())
        .then(|| {
            tokio::spawn(merge_loop(
                endpoint.clone(),
                server_ca.clone(),
                token.clone(),
                directory.clone(),
                repositories.clone(),
                pending.clone(),
                log.clone(),
            ))
        });
    let _merges = merges.map(AbortOnDrop);
    // The warnings an operator's mascc holds for Sessions that are not running are read on a
    // schedule of their own: a Workspace may name a mascc without merging anywhere.
    let conflicts = repositories
        .values()
        .any(|landing| landing.mascc.is_some())
        .then(|| {
            tokio::spawn(conflict_loop(
                endpoint.clone(),
                server_ca.clone(),
                token.clone(),
                repositories.clone(),
                log.clone(),
            ))
        });
    let _conflicts = conflicts.map(AbortOnDrop);
    // Deliveries already in their branch; a Task's later changes need no second download.
    let mut imported = HashSet::new();
    let mut delay = Duration::from_millis(250);
    loop {
        let result: Result<()> = async {
            // The stream is long lived; each call on the channel sets its own deadline.
            let channel = crate::network::operator_channel(
                &dial(
                    &endpoint,
                    server_ca.as_ref(),
                    Duration::from_secs(u32::MAX as u64),
                )
                .await?,
            )
            .await?;
            let mut stream = OperatorEventsClient::new(channel.clone())
                .watch(supertag_protocol::authenticated_request(
                    WatchRequest {
                        resume_token: resume.clone(),
                        kinds: vec![WatchKind::Task as i32],
                    },
                    &token,
                    None,
                )?)
                .await?
                .into_inner();
            while let Some(event) = stream.message().await? {
                delay = Duration::from_millis(250);
                match event.update {
                    Some(Update::Change(_)) if drops_changes() => {}
                    Some(Update::Change(change)) => {
                        if let Err(error) = import_task(
                            &channel,
                            &token,
                            &change.id,
                            (&repositories, &pending),
                            &mut imported,
                            true,
                            &*log,
                        )
                        .await
                        {
                            log(&format!(
                                "Session branch for Task {} was not landed: {error:#}",
                                change.id
                            ));
                        }
                    }
                    Some(Update::Resync(_)) => log(
                        "Session landing missed Task changes; reconciling closed Work Sessions lands them",
                    ),
                    _ => {}
                }
                if event.resume_token == resume {
                    continue;
                }
                resume = event.resume_token;
                if let Err(error) = write_state(&directory, &resume, &*pending.lock().await) {
                    log(&format!(
                        "Session branch import state was not saved: {error:#}"
                    ));
                }
            }
            Ok(())
        }
        .await;
        if let Err(error) = result
            && let Some(status) = error.downcast_ref::<tonic::Status>()
            && status.code() == Code::InvalidArgument
        {
            // A resume token from another Control Plane database starts over.
            resume.clear();
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

/// Test builds drop every Task change when `SUPERTAG_TEST_DROP_LANDING_EVENTS` is set, so only
/// reconciling lands a Session.
fn drops_changes() -> bool {
    #[cfg(feature = "test-fixtures")]
    if std::env::var_os("SUPERTAG_TEST_DROP_LANDING_EVENTS").is_some() {
        return true;
    }
    false
}

/// Queues each closed Work Session of a `merge` Workspace whose committed delivery was neither
/// merged nor stopped on, through the same path as its Task's change. A Session already queued
/// stays as it is, and one already merged is found merged again, so racing the change event
/// merges it once.
async fn reconcile(
    channel: &ProtocolChannel,
    token: &str,
    repositories: &Repositories,
    pending: &crate::local_landing::Pending,
    log: &(impl Fn(&str) + Send + Sync),
) -> Result<()> {
    let mut sessions =
        WorkSessionsClient::new(channel.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES);
    let mut cursor = String::new();
    loop {
        let page = sessions
            .list(request(
                ListWorkSessionsRequest {
                    unlanded: true,
                    limit: 100,
                    cursor: cursor.clone(),
                    ..Default::default()
                },
                token,
            )?)
            .await?
            .into_inner();
        for work in page.work_sessions {
            let Some(delivery) = &work.workspace_delivery else {
                continue;
            };
            let merges = repositories
                .get(&delivery.workspace_id)
                .is_some_and(|landing| landing.merge.is_some());
            if !merges
                || pending
                    .lock()
                    .await
                    .contains_key(&format!("{} {}", work.tag_id, work.work_session_id))
            {
                continue;
            }
            if let Err(error) = import_task(
                channel,
                token,
                &work.latest_task_id,
                (repositories, pending),
                &mut HashSet::new(),
                false,
                log,
            )
            .await
            {
                log(&format!(
                    "Work Session {} was not reconciled: {error:#}",
                    work.work_session_id
                ));
            }
        }
        if page.next_cursor.is_empty() {
            return Ok(());
        }
        cursor = page.next_cursor;
    }
}

async fn import_task(
    channel: &ProtocolChannel,
    token: &str,
    task_id: &str,
    (repositories, pending): (&Repositories, &crate::local_landing::Pending),
    imported: &mut HashSet<String>,
    replace: bool,
    log: &(impl Fn(&str) + Send + Sync),
) -> Result<()> {
    let mut operator = OperatorClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES);
    let task = match operator
        .get_task(request(
            GetTaskRequest {
                task_id: task_id.into(),
            },
            token,
        )?)
        .await
    {
        Ok(task) => task.into_inner(),
        Err(status) if status.code() == Code::NotFound => return Ok(()),
        Err(status) => return Err(status.into()),
    };
    let Some(delivery) = task.workspace_delivery.clone() else {
        return Ok(());
    };
    let Some(landing) = repositories.get(&delivery.workspace_id) else {
        return Ok(());
    };
    let repository = &landing.path;
    // A remote Workspace lands on its own remote instead.
    if task.state() != TaskState::Succeeded
        || delivery.head_commit == delivery.base_commit
        || task
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.remote.is_some())
        || imported.contains(&delivery.delivery_id)
    {
        return Ok(());
    }
    let branch = supertag_protocol::session_branch(&task.tag_id, &task.session_id);
    ensure!(
        holds(repository, &branch, &delivery.head_commit).await?,
        "the Worklet did not write {} to branch {branch} in {}",
        delivery.head_commit,
        repository.display()
    );
    imported.insert(delivery.delivery_id.clone());
    crate::local_landing::imported(&task, &branch, landing, pending, replace, log).await
}

/// The landing Control Plane's endpoint: `server_ca`, the landing hosts' `control-plane-ca`,
/// replaces `SUPERTAG_SERVER_CA_FILE` when set, as it does for the hosts themselves.
async fn dial(
    endpoint: &str,
    server_ca: Option<&PathBuf>,
    timeout: Duration,
) -> Result<supertag_transport::Target> {
    let files = server_ca.map(|server_ca| crate::network::TlsFiles {
        server_ca: Some(server_ca.clone()),
        client_cert: std::env::var_os("SUPERTAG_CLIENT_CERT_FILE").map(PathBuf::from),
        client_key: std::env::var_os("SUPERTAG_CLIENT_KEY_FILE").map(PathBuf::from),
    });
    crate::network::operator_endpoint(endpoint.into(), timeout, files.as_ref()).await
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// How often each mapped repository's mascc is asked for the warnings it holds: mascc's own
/// measure of a cheap poll. Test builds read a shorter one from
/// `SUPERTAG_TEST_MASCC_FEED_SECONDS`.
fn conflict_interval() -> Duration {
    #[cfg(feature = "test-fixtures")]
    if let Some(seconds) = std::env::var("SUPERTAG_TEST_MASCC_FEED_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .filter(|seconds| *seconds > 0)
    {
        return Duration::from_secs(seconds);
    }
    Duration::from_secs(60)
}

/// About once a minute, reads the conflict warnings each mapped repository's mascc holds for
/// Sessions that are not running, and has the Control Plane wake each such Session once
/// ([`crate::local_mascc`]). The Control Plane is dialed only when a warning waits.
async fn conflict_loop(
    endpoint: String,
    server_ca: Option<PathBuf>,
    token: String,
    repositories: Repositories,
    log: std::sync::Arc<impl Fn(&str) + Send + Sync + 'static>,
) {
    let mut interval = tokio::time::interval(conflict_interval());
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut feeds = crate::local_mascc::Feeds::default();
    loop {
        interval.tick().await;
        let mut channel: Option<ProtocolChannel> = None;
        for waiting in feeds.read(repositories.values(), &*log).await {
            let answer: Result<_> = async {
                let channel = match &channel {
                    Some(channel) => channel.clone(),
                    None => {
                        let dialed = crate::network::operator_channel(
                            &dial(&endpoint, server_ca.as_ref(), Duration::from_secs(30)).await?,
                        )
                        .await?;
                        channel = Some(dialed.clone());
                        dialed
                    }
                };
                let woken = supertag_protocol::v2::mailbox_client::MailboxClient::new(channel)
                    .wake_session_conflict(request(waiting.request.clone(), &token)?)
                    .await?
                    .into_inner();
                Ok(woken.outcome())
            }
            .await;
            if !feeds.settle(&waiting, answer, &*log) {
                break;
            }
        }
    }
}

/// Merges each pending Session once its work is done, every few seconds, and reconciles closed
/// Work Sessions at start and every [`RECONCILE_INTERVAL`].
async fn merge_loop(
    endpoint: String,
    server_ca: Option<PathBuf>,
    token: String,
    directory: PathBuf,
    repositories: Repositories,
    pending: crate::local_landing::Pending,
    log: std::sync::Arc<impl Fn(&str) + Send + Sync + 'static>,
) {
    let mut interval = tokio::time::interval(MERGE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ticks: u64 = 0;
    let mut caught_up_error: BTreeMap<String, String> = BTreeMap::new();
    loop {
        interval.tick().await;
        // About once a minute, each pushed merge branch catches up with its remote, so new
        // Sessions, which start from it, start from what others pushed.
        if ticks.is_multiple_of(20) {
            for (workspace, landing) in &repositories {
                let (Some(target), Some(remote)) = (&landing.merge, &landing.push) else {
                    continue;
                };
                match crate::local_landing::catch_up(&landing.path, remote, target).await {
                    Ok(true) => {
                        caught_up_error.remove(workspace);
                        log(&format!(
                            "{target} in {} caught up with {remote}'s",
                            landing.path.display()
                        ));
                        // The branch moved without a git hook: mascc checks the open work.
                        crate::local_mascc::check(landing, &*log).await;
                    }
                    Ok(false) => {
                        caught_up_error.remove(workspace);
                    }
                    Err(error) => {
                        let reason = format!("{error:#}");
                        if caught_up_error.get(workspace) != Some(&reason) {
                            log(&format!(
                                "{target} in {} did not catch up with {remote}'s: {reason}",
                                landing.path.display()
                            ));
                            caught_up_error.insert(workspace.clone(), reason);
                        }
                    }
                }
            }
        }
        let reconciling =
            ticks.is_multiple_of((RECONCILE_INTERVAL.as_secs() / MERGE_INTERVAL.as_secs()).max(1));
        ticks += 1;
        if !reconciling && pending.lock().await.is_empty() {
            continue;
        }
        let result: Result<bool> = async {
            let channel = crate::network::operator_channel(
                &dial(&endpoint, server_ca.as_ref(), Duration::from_secs(30)).await?,
            )
            .await?;
            if reconciling
                && let Err(error) =
                    reconcile(&channel, &token, &repositories, &pending, &*log).await
            {
                log(&format!(
                    "Closed Work Sessions were not reconciled: {error:#}"
                ));
            }
            crate::local_landing::merge_pending(
                &channel,
                &token,
                &directory.join("landing-checks"),
                &repositories,
                &pending,
                &*log,
            )
            .await
        }
        .await;
        match result {
            Ok(true) => {
                let resume = read_state(&directory).resume_token;
                if let Err(error) = write_state(&directory, &resume, &*pending.lock().await) {
                    log(&format!("Session merge state was not saved: {error:#}"));
                }
            }
            Ok(false) => {}
            Err(error) => log(&format!("Session merges were not checked: {error:#}")),
        }
    }
}

/// The supervisor's resume token and the Sessions waiting to be merged, across restarts.
#[derive(Default, serde::Deserialize, serde::Serialize)]
struct State {
    #[serde(default)]
    resume_token: String,
    #[serde(default)]
    pending_merges: BTreeMap<String, crate::local_landing::PendingMerge>,
}

fn create_private_directory(directory: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
}

fn read_state(directory: &Path) -> State {
    std::fs::read(directory.join(STATE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_state(
    directory: &Path,
    resume: &str,
    pending: &BTreeMap<String, crate::local_landing::PendingMerge>,
) -> Result<()> {
    crate::local::write_private(
        directory,
        STATE,
        &serde_json::to_vec(&State {
            resume_token: resume.to_owned(),
            pending_merges: pending.clone(),
        })?,
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tonic::transport::{Identity, Server, ServerTlsConfig};

    /// A Control Plane whose certificate comes from a CA named only in the landing hosts'
    /// `control-plane-ca` is reachable for landing, and is not without it.
    #[tokio::test]
    async fn landing_trusts_the_hosts_control_plane_ca() {
        let directory = tempfile::tempdir().unwrap();
        let authority_key = rcgen::KeyPair::generate().unwrap();
        let mut authority = rcgen::CertificateParams::default();
        authority.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let authority = authority.self_signed(&authority_key).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let leaf = rcgen::CertificateParams::new(vec!["localhost".into()])
            .unwrap()
            .signed_by(&key, &authority, &authority_key)
            .unwrap();
        let ca = directory.path().join("ca.pem");
        std::fs::write(&ca, authority.pem()).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (_, health) = tonic_health::server::health_reporter();
        tokio::spawn(
            Server::builder()
                .tls_config(
                    ServerTlsConfig::new()
                        .identity(Identity::from_pem(leaf.pem(), key.serialize_pem())),
                )
                .unwrap()
                .add_service(health)
                .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)),
        );
        let url = format!("https://localhost:{port}");

        let trusted = super::dial(&url, Some(&ca), Duration::from_secs(5))
            .await
            .unwrap();
        trusted
            .connect()
            .await
            .expect("control-plane-ca is trusted");
        let untrusted = super::dial(&url, None, Duration::from_secs(5))
            .await
            .unwrap();
        let error = untrusted
            .connect()
            .await
            .expect_err("an unknown CA is refused");
        assert!(format!("{error:?}").contains("UnknownIssuer"), "{error:?}");
    }
}
