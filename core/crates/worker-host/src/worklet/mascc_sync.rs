//! mascc across Worker Hosts: for a remote Workspace that opts in (`mascc` on the Workspace, and
//! `mascc` on this host's mapping), this host keeps one mascc store per remote and exchanges its
//! records with the other hosts' through `refs/mascc/*` on the Workspace's own remote.
//!
//! The Worklet syncs, never a Worker or an adapter: once after a checkout is attached (in the
//! background, so the turn's first tool calls see the other hosts' work), every
//! [`INTERVAL`] while an Attempt attached to the store is live on this host, and once when an
//! Attempt finishes, before the Worklet reports it. Idle stores receive only, with a fresh read
//! grant for a current delivery. Each active exchange fetches the remote's mascc refs
//! with a credential the Control Plane grants for a live Attempt (`COORDINATION`), hands them to
//! mascc, and pushes back only this host's own log and work in progress. mascc never sees a
//! credential and never reaches the network.
mod idle;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use supertag_git_delivery::{
    GitDelivery,
    coordination::{self, Pushed},
};
use supertag_protocol::v2::{
    InspectAttemptRequest, MintWorkspaceGitAccessRequest, Workspace, WorkspaceGitGrant,
    WorkspaceGitPermission, WorkspaceLanding, WorkspaceLandingMode, WorkspaceLandingState,
    WorkspaceMasccContent, workspace_git_access_client::WorkspaceGitAccessClient,
};
use supertag_workspaces::mascc::{self, Content, Store, Synced};
use tokio_util::sync::CancellationToken;
use tonic::{Status, codegen::InterceptedService, transport::Channel};

use crate::{HostHeaders, worklet::journal::Attempt};

/// How often a store exchanges while an Attempt attached to it is live on this host.
pub(crate) const INTERVAL: Duration = Duration::from_secs(45);
/// The longest the exchange at an Attempt's finish holds up its Finish.
const FINISH_LIMIT: Duration = Duration::from_secs(30);
/// A granted credential is used until this long before it expires.
const GRANT_MARGIN_MS: i64 = 5 * 60 * 1000;
/// The most Sessions whose works this host remembers, to record their landings.
const MAX_WORKS: usize = 1024;
/// The most distinct reasons one store logs.
const MAX_NOTES: usize = 64;

/// The Control Plane's grant of coordination access, for one live Attempt.
#[tonic::async_trait]
pub(crate) trait Grants: Send + Sync + 'static {
    async fn coordination(&self, attempt: &Attempt) -> Result<WorkspaceGitGrant, Status>;
    async fn read(&self, run: &str, attempt: &str) -> Result<WorkspaceGitGrant, Status>;
}

/// [`Grants`] from the Control Plane's `WorkspaceGitAccess`.
pub(crate) struct ControlPlaneGrants {
    pub access: WorkspaceGitAccessClient<InterceptedService<Channel, HostHeaders>>,
    pub token: String,
}

#[tonic::async_trait]
impl Grants for ControlPlaneGrants {
    async fn read(&self, run: &str, attempt: &str) -> Result<WorkspaceGitGrant, Status> {
        let mut request = crate::request(
            MintWorkspaceGitAccessRequest {
                attempt: Some(InspectAttemptRequest {
                    run_id: run.into(),
                    attempt_id: attempt.into(),
                    lease_token: String::new(),
                }),
                permission: WorkspaceGitPermission::CoordinationRead as i32,
                ..Default::default()
            },
            &self.token,
        )
        .map_err(|e| Status::internal(e.to_string()))?;
        request.set_timeout(Duration::from_secs(35));
        Ok(self.access.clone().mint(request).await?.into_inner())
    }
    async fn coordination(&self, attempt: &Attempt) -> Result<WorkspaceGitGrant, Status> {
        let mut request = crate::request(
            MintWorkspaceGitAccessRequest {
                attempt: Some(InspectAttemptRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                }),
                permission: WorkspaceGitPermission::Coordination as i32,
                ..Default::default()
            },
            &self.token,
        )
        .map_err(|error| Status::internal(error.to_string()))?;
        request.set_timeout(Duration::from_secs(35));
        Ok(self.access.clone().mint(request).await?.into_inner())
    }
}

/// This host's name on every remote it coordinates through: `st-<8 hex of the Control Plane's
/// origin>.<16 hex of the Worker Host's ID>`. Two deployments' hosts never share a name, and a
/// host keeps its name for as long as it keeps its ID and Control Plane.
pub(crate) fn machine(control_plane: &str, host_id: &str) -> String {
    let deployment = format!("{:x}", Sha256::digest(control_plane.as_bytes()));
    let host = format!("{:x}", Sha256::digest(host_id.as_bytes()));
    format!("st-{}.{}", &deployment[..8], &host[..16])
}

/// What the Workspace lets mascc push about its works.
pub(crate) fn content(workspace: &Workspace) -> Content {
    match workspace.mascc.as_ref().map(|mascc| mascc.content()) {
        Some(WorkspaceMasccContent::Metadata) => Content::Metadata,
        _ => Content::Full,
    }
}

/// One live Attempt whose checkout is attached to a store.
#[derive(Clone)]
struct Live {
    watch: idle::Watch,
    attempt: Attempt,
    /// The Workspace state repository the checkout was attached with.
    repository: PathBuf,
    content: Content,
}

/// What this host attached a Session's work with, to record its landing.
#[derive(Clone)]
struct Work {
    executable: PathBuf,
    store: Store,
    repository: PathBuf,
}

/// One store: one remote, on this host.
struct StoreState {
    executable: PathBuf,
    store: Store,
    /// The remote Workspace, from the latest Run copy that attached to the store.
    remote: std::sync::Mutex<Workspace>,
    live: std::sync::Mutex<BTreeMap<String, Live>>,
    watches: std::sync::Mutex<BTreeMap<String, idle::Watch>>,
    grant: tokio::sync::Mutex<Option<WorkspaceGitGrant>>,
    /// Held by the exchange in progress: a second one in this process is skipped.
    running: tokio::sync::Mutex<()>,
    /// Whether a timer loop runs for the store.
    looping: AtomicBool,
    /// Set when mascc refuses the store for good, such as a log another store owns.
    stopped: AtomicBool,
    notes: std::sync::Mutex<BTreeSet<String>>,
}

impl StoreState {
    /// Logs `reason` once for this store.
    fn note(&self, what: &str, reason: &str) {
        let mut notes = self.notes.lock().unwrap_or_else(|error| error.into_inner());
        if notes.len() < MAX_NOTES && notes.insert(format!("{what}: {reason}")) {
            tracing::warn!(
                "mascc store for {} on {}: {what}: {reason}",
                self.store.remote_id,
                self.store.machine
            );
        }
    }

    fn exchange_path(&self) -> PathBuf {
        self.store
            .directory
            .parent()
            .unwrap_or(&self.store.directory)
            .join("exchange.git")
    }
}

/// mascc across this host's remote Workspaces.
#[derive(Clone)]
pub(crate) struct MasccSync(Arc<Inner>);

struct Inner {
    /// `<state directory>/mascc`: a directory per store.
    directory: PathBuf,
    machine: String,
    grants: Arc<dyn Grants>,
    git: GitDelivery,
    /// The mascc executables this host may use: each has a usable git and every feature
    /// SuperTag uses.
    executables: BTreeSet<PathBuf>,
    stores: std::sync::Mutex<BTreeMap<PathBuf, Arc<StoreState>>>,
    works: std::sync::Mutex<BTreeMap<String, Work>>,
    shutdown: CancellationToken,
}

impl MasccSync {
    /// Checks each of `executables` once (`mascc version --json`) and keeps those it may use: a
    /// mascc whose git is unusable, that lacks a feature SuperTag uses, or that cannot say what
    /// it is, is skipped with one line in the log. `None` when no executable is left.
    pub(crate) async fn start(
        state_directory: &Path,
        machine: String,
        executables: BTreeSet<PathBuf>,
        grants: Arc<dyn Grants>,
        shutdown: CancellationToken,
    ) -> Result<Option<Self>> {
        if executables.is_empty() {
            return Ok(None);
        }
        let directory = state_directory.join("mascc");
        std::fs::create_dir_all(&directory)?;
        let mut usable = BTreeSet::new();
        for executable in executables {
            match mascc::version(&executable, &directory).await {
                Ok(version) if !version.git_ok => tracing::warn!(
                    "mascc {} finds no git it can use; remote Workspaces mapped with it are not coordinated across Worker Hosts",
                    executable.display()
                ),
                Ok(version) if !version.missing().is_empty() => tracing::warn!(
                    "mascc {} {} lacks {}; remote Workspaces mapped with it are not coordinated across Worker Hosts. Use the mascc released with SuperTag (mascc: true)",
                    executable.display(),
                    version.version,
                    version.missing().join(", ")
                ),
                Ok(_) => {
                    usable.insert(executable);
                }
                Err(error) => tracing::warn!(
                    "mascc {} could not say what it is ({error:#}); remote Workspaces mapped with it are not coordinated across Worker Hosts",
                    executable.display()
                ),
            }
        }
        if usable.is_empty() {
            return Ok(None);
        }
        let git = GitDelivery::for_host(&directory.join("git"))?;
        Ok(Some(Self(Arc::new(Inner {
            directory,
            machine,
            grants,
            git,
            executables: usable,
            stores: std::sync::Mutex::default(),
            works: std::sync::Mutex::default(),
            shutdown,
        }))))
    }

    /// The store a checkout of `remote` attaches with, when `executable` may be used and the
    /// Workspace opted in. Its directory is keyed by the remote and this host's name, so a
    /// changed name starts a fresh store.
    pub(crate) async fn store(&self, executable: &Path, remote: &Workspace) -> Option<Store> {
        remote.mascc.as_ref()?;
        if !self.0.executables.contains(executable) {
            return None;
        }
        let remote_id = match mascc::remote_id(executable, &self.0.directory, &remote.remote).await
        {
            Ok(id) => id,
            Err(error) => {
                crate::failures::note_unrecorded(
                    "mascc gave the Workspace's remote no identity",
                    &format!("{error:#}"),
                );
                return None;
            }
        };
        let key = format!(
            "{:x}",
            Sha256::digest(format!("{remote_id}\0{}", self.0.machine).as_bytes())
        );
        Some(Store {
            directory: self.0.directory.join(&key[..16]).join("store"),
            machine: self.0.machine.clone(),
            remote_id,
            content: content(remote),
        })
    }

    fn state(&self, executable: &Path, store: &Store, remote: &Workspace) -> Arc<StoreState> {
        let mut stores = self
            .0
            .stores
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let state = stores
            .entry(store.directory.clone())
            .or_insert_with(|| {
                Arc::new(StoreState {
                    executable: executable.to_owned(),
                    store: store.clone(),
                    remote: std::sync::Mutex::new(remote.clone()),
                    live: std::sync::Mutex::default(),
                    watches: Default::default(),
                    grant: tokio::sync::Mutex::default(),
                    running: tokio::sync::Mutex::default(),
                    looping: AtomicBool::new(false),
                    stopped: AtomicBool::new(false),
                    notes: std::sync::Mutex::default(),
                })
            })
            .clone();
        *state
            .remote
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = remote.clone();
        state
    }

    /// Records that `attempt`'s checkout is attached to `store` with `repository`, starts one
    /// exchange in the background, and keeps the store exchanging every [`INTERVAL`] while an
    /// Attempt attached to it is live.
    pub(crate) fn attached(
        &self,
        attempt: &Attempt,
        task: &str,
        executable: &Path,
        store: &Store,
        repository: &Path,
        remote: &Workspace,
    ) {
        let state = self.state(executable, store, remote);
        state
            .live
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                attempt.attempt_id.clone(),
                Live {
                    watch: idle::Watch::new(attempt, task, repository, remote),
                    attempt: Attempt {
                        attempt_credential: String::new(),
                        ..attempt.clone()
                    },
                    repository: repository.to_owned(),
                    content: store.content,
                },
            );
        {
            let mut works = self
                .0
                .works
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if works.len() >= MAX_WORKS && !works.contains_key(task) {
                works.pop_first();
            }
            works.insert(
                task.to_owned(),
                Work {
                    executable: executable.to_owned(),
                    store: store.clone(),
                    repository: repository.to_owned(),
                },
            );
        }
        let sync = self.clone();
        let once = state.clone();
        tokio::spawn(async move { sync.exchange(&once, false).await });
        self.schedule(state);
    }

    fn schedule(&self, state: Arc<StoreState>) {
        if !state.looping.swap(true, Ordering::AcqRel) {
            let sync = self.clone();
            tokio::spawn(async move { sync.keep_exchanging(state).await });
        }
    }

    /// One timer per store for both active publication and idle reads.
    async fn keep_exchanging(&self, state: Arc<StoreState>) {
        let idle = || {
            state
                .live
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .is_empty()
                && state
                    .watches
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty()
        };
        loop {
            tokio::select! {
                () = tokio::time::sleep(INTERVAL) => {}
                () = self.0.shutdown.cancelled() => {
                    state.looping.store(false, Ordering::Release);
                    return;
                }
            }
            if state.stopped.load(Ordering::Acquire) {
                state.looping.store(false, Ordering::Release);
                return;
            }
            if idle() {
                state.looping.store(false, Ordering::Release);
                // An Attempt that attached meanwhile found the loop running: keep it.
                if idle() || state.looping.swap(true, Ordering::AcqRel) {
                    return;
                }
                continue;
            }
            self.exchange(&state, false).await;
        }
    }

    /// The Attempt finished: one last exchange, so its last events and its work in progress
    /// reach the other hosts, within [`FINISH_LIMIT`]; then the store stops exchanging for it.
    pub(crate) async fn finish(&self, attempt_id: &str) -> Option<impl FnOnce() + use<>> {
        let state = self.attached_store(attempt_id)?;
        let _ = tokio::time::timeout(FINISH_LIMIT, self.exchange(&state, true)).await;
        let watch = state
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(attempt_id)?
            .watch
            .clone();
        self.forget(attempt_id);
        // No cross-idle reuse of a live Attempt's push credential.
        if let Ok(mut grant) = state.grant.try_lock()
            && state
                .live
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        {
            grant.take();
        }
        let sync = self.clone();
        Some(move || sync.watch(state, watch))
    }

    /// The Attempt ended without a finish this host reports: the store no longer exchanges for
    /// it.
    pub(crate) fn forget(&self, attempt_id: &str) {
        if let Some(state) = self.attached_store(attempt_id) {
            state
                .live
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(attempt_id);
        }
    }

    fn attached_store(&self, attempt_id: &str) -> Option<Arc<StoreState>> {
        self.0
            .stores
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .find(|state| {
                state
                    .live
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .contains_key(attempt_id)
            })
            .cloned()
    }

    /// Tells mascc that a Session whose work this host attached landed on the remote by merge
    /// (`mascc land --record <commit> --task <key> --target <branch>`), when this mascc records
    /// a commit its repositories lack (M3, `land-record-unknown-commit`). With an older one the
    /// work ends by mascc's own expiry instead. The record reaches the other hosts with the next
    /// exchange.
    pub(crate) async fn record_landing(&self, landing: &WorkspaceLanding) {
        if landing.state() != WorkspaceLandingState::Landed
            || landing.mode() != WorkspaceLandingMode::Merge
            || landing.landed_commit.is_empty()
        {
            return;
        }
        let task = mascc::task_key(&landing.tag_id, &landing.session_id);
        let Some(work) = self
            .0
            .works
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&task)
            .cloned()
        else {
            return;
        };
        if !work.repository.is_dir() {
            return;
        }
        if let Err(error) = mascc::record_landing(
            &work.executable,
            &work.repository,
            &landing.landed_commit,
            &task,
            Some(&work.store),
            (!landing.target.is_empty()).then_some(landing.target.as_str()),
        )
        .await
        {
            tracing::debug!("mascc did not record the landing of {task}: {error:#}");
        }
    }

    /// One exchange of `state`'s store with the other hosts'. With `wait`, after the exchange in
    /// progress, if any; otherwise one in progress makes this one unneeded. Every failure is
    /// logged once per reason and leaves the next exchange to try again.
    async fn exchange(&self, state: &StoreState, wait: bool) {
        if state.stopped.load(Ordering::Acquire) || self.0.shutdown.is_cancelled() {
            return;
        }
        // A store exchanges one at a time; mascc's lock covers other processes.
        let _running = if wait {
            state.running.lock().await
        } else {
            let Ok(running) = state.running.try_lock() else {
                return;
            };
            running
        };
        if let Err(error) = self.exchange_once(state).await {
            let reason = format!("{error:#}");
            if reason.contains("owned by another store") {
                // A host that lost its state but kept its ID: mascc refuses its log for good.
                state.stopped.store(true, Ordering::Release);
                state.note(
                    "stopped syncing; re-enroll this Worker Host for a new ID",
                    &reason,
                );
            } else {
                state.note("an exchange failed", &reason);
            }
        }
    }

    async fn exchange_once(&self, state: &StoreState) -> Result<()> {
        let live: Vec<Live> = state
            .live
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .cloned()
            .collect();
        if live.is_empty() {
            state.grant.lock().await.take();
            return self.receive_idle(state).await;
        }
        // mascc reads one of the store's repositories; the exchange repository borrows all of
        // their objects.
        let Some(first) = live.iter().find(|live| live.repository.is_dir()) else {
            return Ok(());
        };
        let repositories: Vec<PathBuf> = live
            .iter()
            .map(|live| live.repository.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        // Content is decided per work at attach; the exchange lets out what the loosest live
        // work allows, and mascc keeps each work to its own.
        let store = Store {
            content: if live.iter().any(|live| live.content == Content::Full) {
                Content::Full
            } else {
                Content::Metadata
            },
            ..state.store.clone()
        };
        let grant = self.grant(state, &live).await?;
        let workspace = grant
            .workspace
            .clone()
            .context("the coordination grant names no Workspace")?;
        let credential = crate::worklet::workspaces::granted_credential(grant.credential.clone());
        let exchange = state.exchange_path();
        let cancel = self.0.shutdown.child_token();
        // mascc reads the exchange repository itself: the remote's mascc refs and branches.
        let fetched = self
            .0
            .git
            .fetch_coordination(
                &workspace,
                credential.clone(),
                &exchange,
                &repositories,
                &cancel,
            )
            .await;
        if let Err(error) = &fetched {
            reset_if_broken(&exchange, error);
        }
        fetched?;
        let scratch = tempfile::Builder::new()
            .prefix("exchange-")
            .tempdir_in(exchange.parent().unwrap_or(&self.0.directory))?;
        let out = scratch.path().join("out");
        std::fs::create_dir(&out)?;
        let report = match mascc::sync(
            &state.executable,
            &store,
            &first.repository,
            &exchange,
            &out,
        )
        .await?
        {
            Synced::Busy => return Ok(()),
            Synced::Done(report) => report,
        };
        for error in &report.errors {
            state.note("mascc", error);
        }
        if report.push.is_empty() {
            return Ok(());
        }
        let pushed = self
            .0
            .git
            .push_coordination(
                &workspace,
                credential,
                coordination::Export {
                    exchange: &exchange,
                    out: &out,
                    updates: &report.push,
                    machine: &store.machine,
                },
                &cancel,
            )
            .await?;
        match pushed {
            Pushed::Done => {
                mascc::acknowledge(&state.executable, &store, &first.repository, &out).await?;
                coordination::record_pushed(&exchange, &report.push, &cancel).await?;
            }
            // Not acknowledged: the next exchange fetches again and mascc exports again.
            Pushed::Rejected(reason) => {
                tracing::debug!(
                    "the remote refused mascc's refs ({reason}); the next exchange tries again"
                )
            }
        }
        Ok(())
    }

    /// The coordination credential for `state`'s remote: the one held, until shortly before it
    /// expires, or a new one for a live Attempt.
    async fn grant(&self, state: &StoreState, live: &[Live]) -> Result<WorkspaceGitGrant> {
        let mut held = state.grant.lock().await;
        let now = now_ms();
        if let Some(grant) = held.as_ref()
            && (grant.expires_at_ms == 0 || now < grant.expires_at_ms - GRANT_MARGIN_MS)
        {
            return Ok(grant.clone());
        }
        let expected = state
            .remote
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remote
            .clone();
        let mut refused = None;
        for live in live {
            match self.0.grants.coordination(&live.attempt).await {
                Ok(grant) => {
                    ensure!(
                        grant
                            .workspace
                            .as_ref()
                            .is_some_and(|workspace| workspace.remote == expected),
                        "the Control Plane granted coordination access to another remote"
                    );
                    *held = Some(grant.clone());
                    return Ok(grant);
                }
                Err(status) => refused = Some(status),
            }
        }
        Err(refused.map_or_else(
            || anyhow::anyhow!("no live Attempt to ask the Control Plane with"),
            |status| {
                anyhow::anyhow!(
                    "the Control Plane granted no coordination access: {}",
                    status.message()
                )
            },
        ))
    }
}

/// Deletes the exchange repository when git found it broken, such as after a Workspace state
/// repository it borrowed objects from was removed: it is a cache, and the next exchange
/// starts it again.
fn reset_if_broken(exchange: &Path, error: &anyhow::Error) {
    let reason = format!("{error:#}");
    if [
        "missing",
        "corrupt",
        "bad object",
        "did not send all necessary objects",
        "unable to read",
    ]
    .iter()
    .any(|sign| reason.contains(sign))
    {
        let _ = std::fs::remove_dir_all(exchange);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
#[path = "mascc_sync_tests.rs"]
mod tests;
