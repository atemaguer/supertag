//! Host-local repository mappings and independently captured delivery artifacts.
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use supertag_protocol::{
    MAX_MESSAGE_BYTES, MAX_WORKSPACE_BLOB_BYTES,
    v2::{
        transfers_client::TransfersClient, workspace_git_access_client::WorkspaceGitAccessClient, *,
    },
    valid_resource_id, validate_workspace_delivery,
};
use supertag_workspaces::{
    Checkout, Delivery, FinalizeRequest, Outcome, PrepareRequest, PreparedExport, TransferArtifact,
    Workspace, WorkspaceConfig,
};
use tempfile::NamedTempFile;
use tokio_util::sync::CancellationToken;
use tonic::Status;

use crate::{request, worklet::checkpoints::Transfers, worklet::journal::Attempt};

/// The only repository path accepted by a Host comes from its local configuration.
#[derive(Clone, Debug)]
pub struct WorkspaceMapping {
    pub workspace_id: String,
    pub source: WorkspaceSource,
    /// Shell command run in each new Run checkout on its base commit.
    pub setup: Option<String>,
    /// A local Workspace whose Session branches `supertag/session/<id>` this host writes into its
    /// repository as each Run delivers; `false` delivers patches only.
    pub session_branches: bool,
    /// The operator's mascc executable, which is told of each Run checkout of a local Workspace.
    pub mascc: Option<PathBuf>,
    /// The branch the Workspace's Sessions merge into on this machine, which mascc is told with
    /// each checkout; none when they merge into no branch.
    pub mascc_target: Option<String>,
}

impl WorkspaceMapping {
    pub(crate) fn local_root(&self) -> Option<&Path> {
        match &self.source {
            WorkspaceSource::Local(path) => Some(path),
            WorkspaceSource::ControlPlane => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum WorkspaceSource {
    Local(PathBuf),
    /// A remote Workspace, which this host reads itself with a credential the Control Plane
    /// grants for each read.
    ControlPlane,
}

/// Passed only to the adapter; it never contains the operator's source path.
pub const WORKSPACE_DIRECTORY: &str = "SUPERTAG_WORKSPACE_DIRECTORY";

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct PreparedWorkspace {
    pub workspace_id: String,
    pub checkout: Checkout,
    /// The Run's Workspace references, checked out read-only outside the checkout.
    #[serde(default)]
    pub referenced: Vec<ReferencedWorkspace>,
    /// The checkout as the operator's mascc knows it, when the Workspace names one and it took
    /// the checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mascc: Option<MasccAttachment>,
}

/// A Run checkout attached to its Session's work in the operator's mascc.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct MasccAttachment {
    pub executable: PathBuf,
    /// The repository the Workspace maps, where mascc keeps its store.
    pub repository: PathBuf,
    /// The id mascc gave the checkout.
    pub workspace: String,
    /// The Tag's name.
    pub agent: String,
    /// The Session's key in mascc: its Tag's ID and its own.
    pub task: String,
    /// A remote Workspace's store on this host, which every call names; none for a local
    /// Workspace, whose store mascc finds from its repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<supertag_workspaces::mascc::Store>,
}

impl MasccAttachment {
    /// What tells a harness adapter that runs in the checkout to report its tool calls to mascc.
    pub(crate) fn adapter_environment(&self) -> Vec<(String, std::ffi::OsString)> {
        let mut environment = vec![
            ("SUPERTAG_MASCC".into(), self.executable.clone().into()),
            ("SUPERTAG_MASCC_REPO".into(), self.repository.clone().into()),
            (
                "SUPERTAG_MASCC_WORKSPACE".into(),
                self.workspace.clone().into(),
            ),
            ("SUPERTAG_MASCC_AGENT".into(), self.agent.clone().into()),
            ("SUPERTAG_MASCC_TASK".into(), self.task.clone().into()),
        ];
        if let Some(store) = &self.store {
            environment.extend([
                (
                    "SUPERTAG_MASCC_STORE".into(),
                    store.directory.clone().into(),
                ),
                (
                    "SUPERTAG_MASCC_MACHINE".into(),
                    store.machine.clone().into(),
                ),
            ]);
        }
        environment
    }
}

/// A remote Workspace's checkout as mascc attaches it: to this host's store for the remote,
/// with the Workspace state repository that holds its base and the Session's deliveries.
#[derive(Clone, Copy)]
struct RemoteAttach<'a> {
    store: &'a supertag_workspaces::mascc::Store,
    repository: &'a Path,
    /// The branch the Workspace merges Sessions into on the remote, if it lands by merge.
    target: Option<&'a str>,
}

/// What tells the adapter of an Attempt to report its harness's tool calls to mascc: set only
/// when the checkout is attached and the adapter runs in the checkout on this host rather than
/// beside a sandbox that holds it. Every harness gets it: the built-in adapters report what
/// their harness shows them, and a custom adapter may.
///
/// With it go this host's own `HOME` and `PATH`, as `SUPERTAG_MASCC_HOME` and
/// `SUPERTAG_MASCC_PATH`: mascc keeps its state under the operator's home and needs the host's
/// git, and an adapter's own environment holds a home only for some harnesses. An adapter runs
/// mascc with these and gives them to nothing else.
pub(crate) fn mascc_adapter_environment(
    attached: Option<&MasccAttachment>,
    runs_in_checkout: bool,
) -> Vec<(String, std::ffi::OsString)> {
    mascc_adapter_environment_on(attached, runs_in_checkout, |name| std::env::var_os(name))
}

/// [`mascc_adapter_environment`] on a host whose own variables `host` reads.
fn mascc_adapter_environment_on(
    attached: Option<&MasccAttachment>,
    runs_in_checkout: bool,
    host: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(String, std::ffi::OsString)> {
    let Some(attached) = attached.filter(|_| runs_in_checkout) else {
        return Vec::new();
    };
    let mut environment = attached.adapter_environment();
    environment.extend(
        [
            ("SUPERTAG_MASCC_HOME", "HOME"),
            ("SUPERTAG_MASCC_PATH", "PATH"),
        ]
        .into_iter()
        .filter_map(|(name, own)| Some((name.to_owned(), host(own)?))),
    );
    environment
}

/// Attaches a Run checkout to its Session's work in the operator's mascc: a local Workspace's
/// in the store of its mapped repository, a remote one's (`remote`) in this host's store for
/// its remote. mascc refusing, failing, or taking too long leaves the checkout unattached and
/// the Run as it was.
async fn attach_to_mascc(
    mapping: &WorkspaceMapping,
    run: &Run,
    checkout: &Checkout,
    remote: Option<RemoteAttach<'_>>,
) -> Option<MasccAttachment> {
    let executable = mapping.mascc.as_ref()?;
    let (repository, target) = match remote {
        Some(remote) => (remote.repository, remote.target),
        None => (mapping.local_root()?, mapping.mascc_target.as_deref()),
    };
    let store = remote.map(|remote| remote.store);
    let spec = run.workspace.as_ref();
    let agent = spec
        .map(|spec| spec.author_name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(&run.tag_id);
    // The newest commit of the mapped repository the checkout's content derives from: the
    // target commit a merge follow-up merged in, or else the Workspace's base commit. The
    // Session's own deliveries are its work, not its base.
    let base = spec
        .map(|spec| spec.merge_commit.as_str())
        .filter(|commit| !commit.is_empty())
        .unwrap_or(&checkout.base_commit);
    let title = mascc_title(run, checkout);
    // Who asked for the Run, by name: the part of the `Co-authored-by` value before its
    // address, which never goes to mascc. The machine's own operator, `operator:local`, is
    // nobody's name: a Run it asked for names no one.
    let requester = mascc_requester(run);
    // Where the Sessions merge, and the commit this checkout started from when the repository
    // holds it, as a local Workspace's does once the Session's delivery is written there as its
    // branch, and a remote Workspace's state repository holds the Session's deliveries.
    let start = match target {
        Some(_)
            if supertag_workspaces::mascc::holds_commit(repository, &checkout.start_commit)
                .await =>
        {
            Some(checkout.start_commit.as_str())
        }
        _ => None,
    };
    let key = supertag_workspaces::mascc::task_key(&run.tag_id, &run.session_id);
    let attach = supertag_workspaces::mascc::Attach {
        checkout: &checkout.path,
        repository,
        base,
        target,
        start,
        task: &key,
        agent,
        title: title.as_deref(),
        for_whom: requester,
        store,
    };
    let attached = supertag_workspaces::mascc::attach(executable, &attach).await;
    match attached {
        Ok(attached) => {
            tracing::debug!(
                "mascc attached the checkout of {key} as {}, based on its {}",
                attached.id,
                attached.base_from.as_deref().unwrap_or("base"),
            );
            Some(MasccAttachment {
                executable: executable.clone(),
                repository: repository.to_owned(),
                workspace: attached.id,
                agent: agent.to_owned(),
                task: key,
                store: store.cloned(),
            })
        }
        Err(error) => {
            crate::failures::note_unrecorded(
                "the Run checkout was not attached to mascc",
                &format!("{error:#}"),
            );
            None
        }
    }
}

/// One Workspace reference as this host checked it out for an Attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ReferencedWorkspace {
    pub workspace_id: String,
    /// The directory name the Run sees it under.
    pub name: String,
    pub directory: PathBuf,
    pub commit: String,
}

/// What the harness reads about the Run's Workspace references: where each one's files are.
pub(crate) fn referenced_instructions(referenced: &[ReferencedWorkspace]) -> Result<String> {
    let paths: std::collections::BTreeMap<&str, String> = referenced
        .iter()
        .map(|reference| {
            (
                reference.name.as_str(),
                reference.directory.to_string_lossy().into_owned(),
            )
        })
        .collect();
    Ok(format!(
        "\n\nOther repositories this Run reads are checked out read-only at these paths, by name: {}. Read them as you need; they are never delivered, so change only your own Workspace.",
        serde_json::to_string(&paths)?
    ))
}

/// The most one Workspace reference's files may hold.
const MAX_REFERENCE_BYTES: u64 = 2 << 30;
/// The most one Attempt's Workspace references may hold together.
const MAX_REFERENCES_BYTES: u64 = 4 << 30;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct PendingWorkspace {
    pub workspace_id: String,
    pub checkout: Checkout,
    pub delivery: Delivery,
    pub uploaded: bool,
}

pub(crate) struct Workspaces {
    directory: PathBuf,
    mappings: Vec<WorkspaceMapping>,
    /// Git for remote Workspaces, opened on first use: its private scratch is swept when it opens.
    git: std::sync::OnceLock<supertag_git_delivery::GitDelivery>,
    /// mascc across Worker Hosts, for remote Workspaces this host maps with mascc.
    mascc_sync: Option<super::mascc_sync::MasccSync>,
}

/// How long reading one commit of a remote Workspace may take.
const SOURCE_READ_TIMEOUT: Duration = Duration::from_secs(120);

/// The git-delivery credential a Control Plane grant carries.
pub(crate) fn granted_credential(
    credential: Option<workspace_git_grant::Credential>,
) -> Option<supertag_git_delivery::Credential> {
    credential.map(|credential| match credential {
        workspace_git_grant::Credential::Https(https) => {
            supertag_git_delivery::Credential::HttpsToken {
                username: https.username,
                token: https.token,
            }
        }
        workspace_git_grant::Credential::Ssh(ssh) => supertag_git_delivery::Credential::SshKey {
            private_key: ssh.private_key,
            known_hosts: (!ssh.known_hosts.is_empty()).then_some(ssh.known_hosts),
        },
    })
}

/// A Work Session's Session ID begins with this.
const WORK_SESSION_PREFIX: &str = "work/";

/// Most read-only references one checkout gets: its Workspace's branch and its Work Sessions'.
const MAX_CHECKOUT_REFERENCES: usize = 64;

/// Who a Run is for, by name, when a person asked for it.
fn mascc_requester(run: &Run) -> Option<&str> {
    run.workspace
        .as_ref()
        .filter(|spec| {
            spec.co_author != supertag_protocol::git_remote::requester_co_author("operator:local")
        })
        .and_then(|spec| spec.co_author.split('<').next())
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.contains('@'))
}

/// The longest title made from a Run's prompt.
const MASCC_TITLE_CHARACTERS: usize = 60;

/// What a Session's work is called in mascc, where other Sessions' warnings name it. mascc keeps
/// a title for the Session's later attaches, so a Run with nothing better to say names none.
///
/// A Work Session's first Run names the Work Session's title; its later Runs name none, and
/// the title stays. A Tag's inbox Session is `inbox`. Any other Session is named after the
/// start of its first Run's prompt: the Run whose checkout starts where the Workspace does,
/// before the Session delivered anything. The Worklet has the Run and nothing else of its
/// Session, so a Session summary written later does not reach mascc. Never the Session's ID.
fn mascc_title(run: &Run, checkout: &Checkout) -> Option<String> {
    match commit_title(run) {
        Some(supertag_workspaces::CommitTitle::Given(title)) => return Some(title),
        Some(supertag_workspaces::CommitTitle::FirstCommit) => return None,
        None => {}
    }
    if run.session_id.starts_with("inbox:") {
        return Some("inbox".to_owned());
    }
    let delivered = checkout.start_commit != checkout.base_commit
        || run
            .workspace
            .as_ref()
            .is_some_and(|spec| !spec.merge_commit.is_empty());
    if delivered {
        return None;
    }
    prompt_title(&run.prompt)
}

/// The start of a prompt's first line that says something, in at most
/// [`MASCC_TITLE_CHARACTERS`] characters, cut at a word where it is longer.
fn prompt_title(prompt: &str) -> Option<String> {
    let line = prompt
        .lines()
        .map(|line| {
            line.split(|character: char| character.is_whitespace() || character.is_control())
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .find(|line| !line.is_empty())?;
    if line.chars().count() <= MASCC_TITLE_CHARACTERS {
        return Some(line);
    }
    let mut title = String::new();
    for word in line.split(' ') {
        // Room is kept for the ellipsis.
        if title.chars().count() + word.chars().count() + 1 >= MASCC_TITLE_CHARACTERS {
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    if title.is_empty() {
        // One word longer than a title: its start.
        title = line.chars().take(MASCC_TITLE_CHARACTERS - 1).collect();
    }
    title.push('…');
    Some(title)
}

/// A Work Session's commits are titled after the Work Session: its first Run's prompt names
/// it as `Work Session: <title>`, and a later Run's commit takes its first commit's subject.
fn commit_title(run: &Run) -> Option<supertag_workspaces::CommitTitle> {
    if !run.session_id.starts_with(WORK_SESSION_PREFIX) {
        return None;
    }
    Some(
        match run
            .prompt
            .strip_prefix("Work Session: ")
            .and_then(|rest| rest.lines().next())
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            Some(title) => supertag_workspaces::CommitTitle::Given(title.to_owned()),
            None => supertag_workspaces::CommitTitle::FirstCommit,
        },
    )
}

/// Adds `references` that the Workspace's source holds to the prepared `checkout`.
async fn add_references(
    workspace: &Workspace,
    checkout: &Checkout,
    mut references: Vec<(String, String)>,
    cancel: &CancellationToken,
) -> Result<()> {
    references.truncate(MAX_CHECKOUT_REFERENCES);
    let mut held = Vec::with_capacity(references.len());
    for (branch, commit) in references {
        // A Work Session delivered on another host is not in this host's source.
        match workspace.import_source_commit(&commit, cancel).await {
            Ok(()) => held.push((branch, commit)),
            Err(error) => tracing::debug!("checkout reference {branch} is not held: {error:#}"),
        }
    }
    if !held.is_empty() {
        workspace.add_references(checkout, &held, cancel).await?;
    }
    Ok(())
}

/// The Attempt cannot read its Session's last delivery yet, and waits for `holder`: it has not
/// pushed it, or it holds a local Workspace, which continues only there.
fn waits_for(holder: &str) -> Status {
    Status::unavailable(format!(
        "this Attempt {}, Worker Host {holder}",
        supertag_protocol::WAITS_FOR_HOLDER
    ))
}

/// A Worker Host advertises at most this many Workspaces, as the Control Plane accepts.
const MAX_WORKSPACE_MAPPINGS: usize = 128;

impl Workspaces {
    /// Several IDs may map the same source: each (ID, base commit) pair gets its own private
    /// state directory, and no checkout ever writes a branch or ref into the source repository,
    /// so aliases cannot collide.
    pub fn new(directory: &Path, mappings: Vec<WorkspaceMapping>) -> Result<Self> {
        ensure!(
            mappings.len() <= MAX_WORKSPACE_MAPPINGS,
            "a Worker Host maps at most {MAX_WORKSPACE_MAPPINGS} Workspaces"
        );
        let mut seen = std::collections::BTreeSet::new();
        let mappings = mappings
            .into_iter()
            .map(|mut mapping| -> Result<_> {
                ensure!(
                    valid_resource_id(&mapping.workspace_id),
                    "invalid hosted workspace identity"
                );
                ensure!(
                    seen.insert(mapping.workspace_id.clone()),
                    "Workspace {} is mapped more than once",
                    mapping.workspace_id
                );
                if let Some(command) = &mapping.setup {
                    supertag_workspaces::setup::validate_command(command)?;
                }
                // An unavailable source cannot be advertised for new work, but
                // must not prevent recovery cleanup from recorded private state.
                if let WorkspaceSource::Local(path) = &mapping.source
                    && let Ok(source) = path.canonicalize()
                {
                    mapping.source = WorkspaceSource::Local(source);
                }
                Ok(mapping)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            directory: directory.join("workspaces"),
            mappings,
            git: std::sync::OnceLock::new(),
            mascc_sync: None,
        })
    }

    /// Coordinates the remote Workspaces this host maps with mascc across Worker Hosts.
    pub(crate) fn set_mascc_sync(&mut self, sync: Option<super::mascc_sync::MasccSync>) {
        self.mascc_sync = sync;
    }

    fn git(&self) -> Result<&supertag_git_delivery::GitDelivery> {
        if let Some(git) = self.git.get() {
            return Ok(git);
        }
        let git = supertag_git_delivery::GitDelivery::for_host(&self.directory.join("git"))?;
        Ok(self.git.get_or_init(|| git))
    }

    /// Reads a Session's delivered `commit` from its Session branch on the remote, with the
    /// credential the Control Plane granted. None while the branch does not hold it yet.
    async fn fetch_session(
        &self,
        grant: WorkspaceGitGrant,
        session_branch: &str,
        commit: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<supertag_git_delivery::source::FetchedSource>> {
        let workspace = grant
            .workspace
            .context("Workspace grant has no Workspace")?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)?;
        tokio::time::timeout(
            SOURCE_READ_TIMEOUT,
            self.git()?.fetch_session(
                &workspace,
                session_branch,
                commit,
                granted_credential(grant.credential),
                cancel,
            ),
        )
        .await
        .map_err(|_| Status::deadline_exceeded("reading the Workspace remote timed out"))?
        .map_err(|error| {
            Status::unavailable(format!("Session branch could not be read: {error:#}")).into()
        })
    }

    /// Reads `commit` of a remote Workspace with the credential the Control Plane granted for it.
    async fn fetch_granted(
        &self,
        grant: WorkspaceGitGrant,
        cancel: &CancellationToken,
    ) -> Result<supertag_git_delivery::source::FetchedSource> {
        let workspace = grant
            .workspace
            .context("Workspace grant has no Workspace")?;
        let credential = granted_credential(grant.credential);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)?;
        tokio::time::timeout(
            SOURCE_READ_TIMEOUT,
            self.git()?
                .fetch(&workspace, &grant.commit, credential, cancel),
        )
        .await
        .map_err(|_| Status::deadline_exceeded("reading the Workspace remote timed out"))?
        .map_err(|error| {
            Status::unavailable(format!("Workspace source could not be read: {error:#}")).into()
        })
    }

    fn mapping(&self, workspace_id: &str) -> Option<&WorkspaceMapping> {
        self.mappings
            .iter()
            .find(|mapping| mapping.workspace_id == workspace_id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.mappings
            .iter()
            .filter(|mapping| match &mapping.source {
                WorkspaceSource::Local(source) => source.is_dir(),
                WorkspaceSource::ControlPlane => false,
            })
            .map(|mapping| mapping.workspace_id.clone())
            .collect()
    }

    pub fn control_plane_ids(&self) -> Vec<String> {
        self.mappings
            .iter()
            .filter(|mapping| matches!(mapping.source, WorkspaceSource::ControlPlane))
            .map(|mapping| mapping.workspace_id.clone())
            .collect()
    }

    fn open(&self, workspace_id: &str, base_commit: &str) -> Result<Workspace> {
        let mapping = self
            .mapping(workspace_id)
            .context("Run workspace is not configured on this Worker Host")?;
        Workspace::open(WorkspaceConfig {
            state_dir: self.state_directory(workspace_id, base_commit)?,
            source: match &mapping.source {
                WorkspaceSource::Local(source) => source.clone(),
                WorkspaceSource::ControlPlane => self
                    .source_directory(workspace_id, base_commit)
                    .join("repository.git"),
            },
            base_commit: base_commit.to_owned(),
        })
    }

    /// The state directory of one Workspace and base commit on this lane.
    fn state_directory(&self, workspace_id: &str, base_commit: &str) -> Result<PathBuf> {
        Ok(self.directory.join(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(workspace_id, base_commit))?)
        )))
    }

    fn source_directory(&self, workspace_id: &str, base_commit: &str) -> PathBuf {
        self.directory.join("sources").join(format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&(workspace_id, base_commit)).expect("string pair serializes")
            )
        ))
    }

    /// The commit the branch a Run's Workspace follows names now in this host's mapped source.
    /// Only a local checkout resolves branches; a remote Workspace pins its own branch.
    pub async fn resolve_ref(
        &self,
        workspace_id: &str,
        branch: &str,
        cancel: &CancellationToken,
    ) -> BranchResolution {
        let source = match self.mapping(workspace_id) {
            None => {
                return BranchResolution::Failed(
                    "Run workspace is not configured on this Worker Host".into(),
                );
            }
            Some(mapping) => match mapping.local_root() {
                Some(source) => source,
                None => {
                    return BranchResolution::Failed(
                        "only a local Workspace follows a branch".into(),
                    );
                }
            },
        };
        if !supertag_protocol::valid_git_branch(branch) {
            return BranchResolution::Failed(format!(
                "Workspace ref {branch} is not a branch name"
            ));
        }
        let resolved = supertag_workspaces::base_ref::resolve(source, branch, cancel).await;
        branch_resolution(branch, resolved, cancel)
    }

    /// Attaches the Run's checkout to mascc when its mapping names one: a local Workspace's
    /// always, a remote one's when the Workspace opted in, to this host's store for its remote,
    /// which then starts exchanging with the other hosts'.
    async fn attach(
        &self,
        mapping: &WorkspaceMapping,
        run: &Run,
        attempt: &Attempt,
        checkout: &Checkout,
    ) -> Option<MasccAttachment> {
        if mapping.local_root().is_some() {
            return attach_to_mascc(mapping, run, checkout, None).await;
        }
        let executable = mapping.mascc.as_ref()?;
        let spec = run.workspace.as_ref()?;
        let remote = spec
            .remote
            .as_ref()
            .filter(|remote| remote.mascc.is_some())?;
        let sync = self.mascc_sync.as_ref()?;
        let store = sync.store(executable, remote).await?;
        let repository = self
            .state_directory(&spec.workspace_id, &spec.base_commit)
            .ok()
            .map(|state| supertag_workspaces::repository_path(&state))?;
        let target = match remote.land.as_ref().and_then(|land| land.mode.as_ref()) {
            Some(workspace_land::Mode::Merge(merge)) => Some(merge.target.as_str()),
            _ => None,
        };
        let attached = attach_to_mascc(
            mapping,
            run,
            checkout,
            Some(RemoteAttach {
                store: &store,
                repository: &repository,
                target,
            }),
        )
        .await?;
        sync.attached(
            attempt,
            &attached.task,
            executable,
            &store,
            &repository,
            remote,
        );
        Some(attached)
    }

    pub async fn prepare(
        &self,
        run: &Run,
        attempt: &Attempt,
        transfers: &Transfers,
        cancel: &CancellationToken,
    ) -> Result<Option<PreparedWorkspace>> {
        let Some(spec) = &run.workspace else {
            return Ok(None);
        };
        ensure!(
            !spec.base_commit.is_empty(),
            "Run Workspace branch was not resolved before preparation"
        );
        let mapping = self
            .mapping(&spec.workspace_id)
            .context("Run workspace is not configured on this Worker Host")?;
        match (&mapping.source, &spec.remote) {
            (WorkspaceSource::ControlPlane, Some(expected)) => {
                let grant = tokio::select! {
                    result = transfers.grant_source(attempt, false) => result?,
                    _ = cancel.cancelled() => return Err(Status::cancelled("source read cancelled").into()),
                };
                ensure!(
                    grant.workspace.as_ref() == Some(expected)
                        && expected.workspace_id == spec.workspace_id
                        && expected.commit == spec.base_commit
                        && grant.commit == spec.base_commit,
                    "Control Plane granted a different Workspace source"
                );
                let fetched = self.fetch_granted(grant, cancel).await?;
                supertag_workspaces::source::materialize(
                    &self.source_directory(&spec.workspace_id, &spec.base_commit),
                    &fetched.bundle,
                    &spec.base_commit,
                    cancel,
                )
                .await?;
            }
            (WorkspaceSource::Local(_), _) => {}
            _ => {
                anyhow::bail!("Workspace source does not match this Host's configured source mode")
            }
        }
        let workspace = self.open(&spec.workspace_id, &spec.base_commit)?;
        // The Session's last delivery: this host may hold it already, such as one it delivered
        // itself; another lane of this host may hold it; or, for a remote Workspace, the Session's
        // branch on the remote holds it once its holder pushed it. No delivery passes through the
        // Control Plane.
        let previous = tokio::select! {
            previous = transfers.workspace_continuation(attempt) => previous?,
            _ = cancel.cancelled() => return Err(Status::cancelled("workspace preparation cancelled").into()),
        };
        let expected_head = match previous {
            None => Some(spec.base_commit.clone()),
            Some((reference, holder)) => {
                ensure!(
                    reference.workspace_id == spec.workspace_id
                        && reference.base_commit == spec.base_commit,
                    "approved continuation belongs to another workspace"
                );
                if !workspace.holds_commit(&reference.head_commit, cancel).await {
                    match transfers.held_workspace(&holder.attempt_id) {
                        // Another lane of this host delivered it: copy the Session's commits from
                        // that lane's repository. A complete bundle would carry the Workspace's
                        // whole history, gigabytes for a monorepo.
                        Some(state) => {
                            workspace
                                .import_held_commit(&state, &reference.head_commit, cancel)
                                .await?;
                        }
                        None if matches!(mapping.source, WorkspaceSource::ControlPlane) => {
                            let grant = tokio::select! {
                                result = transfers.grant_source(attempt, false) => result?,
                                _ = cancel.cancelled() => return Err(Status::cancelled("workspace preparation cancelled").into()),
                            };
                            let fetched = self
                                .fetch_session(
                                    grant,
                                    &supertag_protocol::session_branch(
                                        &run.tag_id,
                                        &run.session_id,
                                    ),
                                    &reference.head_commit,
                                    cancel,
                                )
                                .await?
                                .ok_or_else(|| waits_for(&holder.host_id))?;
                            workspace
                                .import_bundle(
                                    &fetched.bundle.path,
                                    &fetched.bundle.sha256,
                                    &reference.head_commit,
                                    Some(&reference.start_commit),
                                    cancel,
                                )
                                .await?;
                        }
                        // A local Workspace's Session continues only on the host holding it.
                        None => return Err(waits_for(&holder.host_id).into()),
                    }
                }
                let patch = reference.patch.as_ref().ok_or_else(|| {
                    Status::data_loss("workspace continuation has no patch receipt")
                })?;
                workspace
                    .verify_continuation_patch(
                        &reference.start_commit,
                        &reference.head_commit,
                        &patch.sha256,
                        patch.byte_length,
                        cancel,
                    )
                    .await?;
                Some(reference.head_commit)
            }
        };
        // A merge follow-up starts from its Session's work with the target merged in.
        let merge_commit = (!spec.merge_commit.is_empty()).then(|| spec.merge_commit.clone());
        if let Some(commit) = &merge_commit {
            match &mapping.source {
                WorkspaceSource::ControlPlane => {
                    let grant = tokio::select! {
                        result = transfers.grant_source(attempt, true) => result?,
                        _ = cancel.cancelled() => return Err(Status::cancelled("merge source read cancelled").into()),
                    };
                    ensure!(
                        &grant.commit == commit,
                        "Control Plane granted a different merge commit"
                    );
                    let fetched = self.fetch_granted(grant, cancel).await?;
                    workspace
                        .import_merge_bundle(
                            &fetched.bundle.path,
                            &fetched.bundle.sha256,
                            commit,
                            cancel,
                        )
                        .await?;
                }
                WorkspaceSource::Local(_) => {
                    workspace.import_source_commit(commit, cancel).await?;
                }
            }
        }
        let author = (!spec.author_name.is_empty()).then(|| supertag_workspaces::CommitAuthor {
            name: spec.author_name.clone(),
            email: spec.author_email.clone(),
            co_author: spec.co_author.clone(),
        });
        let checkout = workspace
            .prepare(
                PrepareRequest {
                    run_id: run.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    session_id: run.session_id.clone(),
                    expected_head,
                    setup: mapping.setup.clone(),
                    merge_commit,
                    author,
                    title: commit_title(run),
                },
                cancel,
            )
            .await
            .map_err(
                |error| match error.downcast::<supertag_workspaces::setup::SetupFailed>() {
                    Ok(failed) => Status::failed_precondition(failed.0).into(),
                    Err(error) => error,
                },
            )?;
        // A Session that is no Work Session reads what it may integrate with git: its
        // Workspace's current branch and its Work Sessions' delivered branches.
        if !run.session_id.starts_with(WORK_SESSION_PREFIX)
            && let WorkspaceSource::Local(source) = &mapping.source
        {
            let references = self
                .read_references(run, attempt, (spec, source), transfers, cancel)
                .await;
            if let Err(error) = add_references(&workspace, &checkout, references, cancel).await {
                crate::failures::note("the checkout's read-only references were not added", &error);
            }
        }
        let referenced = match self
            .check_out_references(
                spec,
                &attempt.attempt_id,
                Some((transfers, attempt)),
                cancel,
            )
            .await
        {
            Ok(referenced) => referenced,
            Err(error) => {
                self.remove_referenced(&attempt.attempt_id);
                return Err(error);
            }
        };
        let mascc = self.attach(mapping, run, attempt, &checkout).await;
        Ok(Some(PreparedWorkspace {
            workspace_id: spec.workspace_id.clone(),
            checkout,
            referenced,
            mascc,
        }))
    }

    /// Where an Attempt's Workspace references are checked out: beside, never inside, every
    /// checkout.
    fn referenced_root(&self, attempt_id: &str) -> PathBuf {
        self.directory
            .join("referenced")
            .join(format!("{:x}", Sha256::digest(attempt_id.as_bytes())))
    }

    /// Checks out each of the Run's Workspace references read-only: a local one at the commit
    /// its branch names now on this host, a remote one at the commit its Session pinned, read with
    /// a credential the Control Plane grants for it.
    async fn check_out_references(
        &self,
        spec: &WorkspaceSpec,
        attempt_id: &str,
        reader: Option<(&Transfers, &Attempt)>,
        cancel: &CancellationToken,
    ) -> Result<Vec<ReferencedWorkspace>> {
        if spec.references.is_empty() {
            return Ok(Vec::new());
        }
        let root = self.referenced_root(attempt_id);
        // A restarted Attempt starts its references again.
        self.remove_referenced(attempt_id);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)?;
        let mut left = MAX_REFERENCES_BYTES;
        let mut referenced = Vec::with_capacity(spec.references.len());
        for reference in &spec.references {
            let id = &reference.workspace_id;
            let mapping = self.mapping(id).with_context(|| {
                format!("Workspace reference {id} is not configured on this Worker Host")
            })?;
            let (source, commit) = match (&mapping.source, &reference.remote) {
                (WorkspaceSource::Local(source), None) => {
                    let commit = supertag_workspaces::reference::resolve(
                        source,
                        &reference.base_ref,
                        cancel,
                    )
                    .await
                    .with_context(|| format!("Workspace reference {id} could not be read"))?;
                    (source.clone(), commit)
                }
                (WorkspaceSource::ControlPlane, Some(expected)) => {
                    let (transfers, attempt) =
                        reader.context("a remote Workspace reference is read with its Attempt")?;
                    let grant = tokio::select! {
                        result = transfers.grant_reference(attempt, id) => result?,
                        _ = cancel.cancelled() => return Err(Status::cancelled("reference read cancelled").into()),
                    };
                    ensure!(
                        grant.workspace.as_ref() == Some(expected)
                            && expected.commit == reference.base_commit
                            && grant.commit == reference.base_commit,
                        "Control Plane granted a different Workspace reference source"
                    );
                    let fetched = self.fetch_granted(grant, cancel).await?;
                    let source = supertag_workspaces::source::materialize(
                        &self.source_directory(id, &reference.base_commit),
                        &fetched.bundle,
                        &reference.base_commit,
                        cancel,
                    )
                    .await?;
                    (source, reference.base_commit.clone())
                }
                _ => anyhow::bail!(
                    "Workspace reference {id} does not match this Host's configured source mode"
                ),
            };
            let name = if reference.path.is_empty() {
                id.clone()
            } else {
                reference.path.clone()
            };
            ensure!(
                valid_resource_id(&name),
                "Workspace reference {id} has an invalid path"
            );
            let directory = root.join(&name);
            let bytes = supertag_workspaces::reference::export(
                &self
                    .directory
                    .join("reference-sources")
                    .join(format!("{:x}", Sha256::digest(id.as_bytes()))),
                &source,
                &commit,
                &directory,
                MAX_REFERENCE_BYTES.min(left),
                cancel,
            )
            .await
            .with_context(|| format!("Workspace reference {id} could not be checked out"))?;
            left -= bytes;
            referenced.push(ReferencedWorkspace {
                workspace_id: id.clone(),
                name,
                directory: directory.canonicalize()?,
                commit,
            });
        }
        Ok(referenced)
    }

    /// Removes an Attempt's Workspace references; best effort, as a later start or recovery
    /// removes them again.
    pub(crate) fn remove_referenced(&self, attempt_id: &str) {
        let root = self.referenced_root(attempt_id);
        let Ok(entries) = fs::read_dir(&root) else {
            return;
        };
        for entry in entries.flatten() {
            if let Err(error) = supertag_workspaces::reference::remove(&entry.path()) {
                crate::failures::note_unrecorded(
                    "A Workspace reference could not be deleted",
                    &error,
                );
            }
        }
        let _ = fs::remove_dir(&root);
    }

    /// The branches a root Session's checkout may read, and their commits: the branch its
    /// Workspace follows, as the source names it now, and its Work Sessions' delivered branches.
    /// Each lookup that fails is left out.
    async fn read_references(
        &self,
        run: &Run,
        attempt: &Attempt,
        (spec, source): (&WorkspaceSpec, &Path),
        transfers: &Transfers,
        cancel: &CancellationToken,
    ) -> Vec<(String, String)> {
        let mut references = Vec::new();
        if !spec.base_ref.is_empty() {
            match supertag_workspaces::base_ref::resolve(source, &spec.base_ref, cancel).await {
                Ok(Some(commit)) => references.push((spec.base_ref.clone(), commit)),
                Ok(None) => {}
                Err(error) => crate::failures::note("the Workspace branch was not read", &error),
            }
        }
        if !attempt.attempt_credential.is_empty() {
            let delivered = tokio::select! {
                delivered = transfers.delivered_work_sessions(attempt, &run.session_id, &spec.workspace_id) => delivered,
                _ = cancel.cancelled() => return references,
            };
            match delivered {
                Ok(delivered) => references.extend(delivered),
                // A turn of no Project has none to read.
                Err(error) if error.code() == tonic::Code::NotFound => {}
                Err(error) => crate::failures::note(
                    "the Session's Work Session deliveries were not read",
                    &error.message(),
                ),
            }
        }
        references
    }

    /// A Worker-owned snapshot of the Run's base commit for its Workspace MCP servers.
    pub(crate) async fn mcp_snapshot(
        &self,
        prepared: &PreparedWorkspace,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?
            .mcp_snapshot(
                &prepared.checkout.run_id,
                &prepared.checkout.attempt_id,
                cancel,
            )
            .await
    }

    /// Writes the repository Skills of the commit the Run's checkout starts at into the empty
    /// directory `destination`.
    pub(crate) async fn repository_skills(
        &self,
        prepared: &PreparedWorkspace,
        destination: &std::path::Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<supertag_workspaces::repository_skills::SkippedRepositorySkill>> {
        self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?
            .repository_skills(&prepared.checkout.start_commit, destination, cancel)
            .await
    }

    /// The remote sandbox translated from the base commit's devcontainer subset, if any.
    /// Refusals name the property, before any provider call.
    pub(crate) async fn remote_environment(
        &self,
        prepared: &PreparedWorkspace,
        cancel: &CancellationToken,
    ) -> Result<Option<supertag_workspaces::devcontainer::RemoteDevcontainer>> {
        self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?
            .trusted_devcontainer(cancel)
            .await?
            .as_ref()
            .map(supertag_workspaces::devcontainer::remote_devcontainer)
            .transpose()
    }

    /// Removes an Attempt's MCP snapshot after its servers stopped; best effort.
    pub(crate) fn remove_mcp_snapshot(&self, prepared: &PreparedWorkspace) {
        if let Ok(workspace) = self.open(&prepared.workspace_id, &prepared.checkout.base_commit) {
            let _ = workspace
                .remove_mcp_snapshot(&prepared.checkout.run_id, &prepared.checkout.attempt_id);
        }
    }

    pub(crate) async fn output_remote(
        &self,
        workspace: &PreparedWorkspace,
        commit: &str,
        authority: (&Transfers, &Attempt),
        cancel: &CancellationToken,
    ) -> Option<String> {
        let mapping = self.mapping(&workspace.workspace_id)?;
        match &mapping.source {
            WorkspaceSource::Local(source) => supertag_workspaces::advertised_output_remote(
                source,
                &self.directory,
                commit,
                cancel,
            )
            .await
            .ok()
            .flatten(),
            WorkspaceSource::ControlPlane => {
                let (transfers, attempt) = authority;
                tokio::select! {
                    remote = transfers.verify_output_remote(attempt, commit) => remote.ok().flatten(),
                    _ = cancel.cancelled() => None,
                }
            }
        }
    }

    pub async fn finalize(
        &self,
        prepared: &PreparedWorkspace,
        summary: &str,
        (succeeded, file_scope): (bool, Option<supertag_protocol::file_scope::Rules>),
        output_directory: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<PendingWorkspace> {
        let workspace = self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?;
        let delivery = workspace
            .finalize(
                &prepared.checkout,
                FinalizeRequest {
                    summary: summary.to_owned(),
                    output_directory: output_directory.map(str::to_owned),
                    file_scope,
                    outcome: if succeeded {
                        Outcome::Completed
                    } else {
                        Outcome::Failed
                    },
                },
                cancel,
            )
            .await?;
        workspace.verify_delivery(&delivery)?;
        Ok(PendingWorkspace {
            workspace_id: prepared.workspace_id.clone(),
            checkout: prepared.checkout.clone(),
            delivery,
            uploaded: false,
        })
    }

    pub async fn export_remote(
        &self,
        prepared: &PreparedWorkspace,
        cancel: &CancellationToken,
    ) -> Result<PreparedExport> {
        self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?
            .export_prepared(&prepared.checkout, cancel)
            .await
    }

    /// A bundle of the Workspace's trusted base commit alone, for a preparation sandbox.
    pub async fn export_trusted(
        &self,
        prepared: &PreparedWorkspace,
        cancel: &CancellationToken,
    ) -> Result<TransferArtifact> {
        self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?
            .export_trusted(&prepared.checkout, cancel)
            .await
    }

    /// Whether `ancestor` is the Run's base commit or an ancestor of it.
    pub async fn base_descends_from(
        &self,
        prepared: &PreparedWorkspace,
        ancestor: &str,
        cancel: &CancellationToken,
    ) -> bool {
        let descends = match self.open(&prepared.workspace_id, &prepared.checkout.base_commit) {
            Ok(workspace) => workspace.base_descends_from(ancestor, cancel).await,
            Err(error) => Err(error),
        };
        match descends {
            Ok(descends) => descends,
            Err(error) => {
                crate::failures::note(
                    "Workspace could not be opened to find a warm preparation",
                    &error,
                );
                false
            }
        }
    }

    pub async fn restore_remote(
        &self,
        prepared: &PreparedWorkspace,
        tree: &TransferArtifact,
        cancel: &CancellationToken,
    ) -> Result<()> {
        self.open(&prepared.workspace_id, &prepared.checkout.base_commit)?
            .restore_tree(&prepared.checkout, tree, cancel)
            .await
    }

    /// Writes the Session's branch for `pending`'s delivery into its local Workspace's own
    /// repository, as `supertag up` once imported it: only the delivered commit, which moves the
    /// branch forward only. `None` when the Workspace takes no Session branches.
    pub async fn write_session_branch(
        &self,
        pending: &PendingWorkspace,
        tag_id: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<supertag_workspaces::session_branch::Imported>> {
        let Some(mapping) = self
            .mapping(&pending.workspace_id)
            .filter(|mapping| mapping.session_branches)
        else {
            return Ok(None);
        };
        let (WorkspaceSource::Local(repository), delivery) = (&mapping.source, &pending.delivery)
        else {
            return Ok(None);
        };
        if delivery.head_commit == delivery.base_commit {
            return Ok(None);
        }
        let session = supertag_workspaces::session_branch::SessionDelivery {
            branch: supertag_protocol::session_branch(tag_id, &delivery.session_id),
            delivery_id: delivery.delivery_id.clone(),
            base_commit: delivery.base_commit.clone(),
            start_commit: delivery.start_commit.clone(),
            head_commit: delivery.head_commit.clone(),
            bundle_sha256: delivery.bundle_sha256.clone(),
            bundle_byte_length: fs::metadata(&delivery.bundle_path)?.len(),
        };
        use supertag_workspaces::session_branch::import;
        match import(repository, &session, &delivery.bundle_path, false, cancel).await {
            // The repository lacks a commit the delivery's bundle builds on: import the
            // complete history.
            Err(error) if error.is::<supertag_workspaces::MissingPrerequisite>() => {
                let state = self.state_directory(&pending.workspace_id, &delivery.base_commit)?;
                let bytes = supertag_workspaces::complete_delivery_bundle(
                    &state,
                    &delivery.head_commit,
                    &delivery.delivery_id,
                    cancel,
                )
                .await?;
                let mut file = NamedTempFile::new_in(self.directory.canonicalize()?)?;
                file.write_all(&bytes)?;
                file.as_file().sync_all()?;
                import(repository, &session, file.path(), true, cancel)
                    .await
                    .map(Some)
            }
            result => result.map(Some),
        }
    }

    pub fn verify(&self, pending: &PendingWorkspace) -> Result<WorkspaceDeliveryReference> {
        let delivery = &pending.delivery;
        self.open(&pending.workspace_id, &delivery.base_commit)?
            .verify_delivery(delivery)?;
        let patch = blob(&delivery.patch_path, &delivery.patch_sha256)?;
        let bundle = blob(&delivery.bundle_path, &delivery.bundle_sha256)?;
        let reference = WorkspaceDeliveryReference {
            workspace_id: pending.workspace_id.clone(),
            delivery_id: delivery.delivery_id.clone(),
            base_commit: delivery.base_commit.clone(),
            start_commit: delivery.start_commit.clone(),
            head_commit: delivery.head_commit.clone(),
            committed: delivery.committed,
            changed_files: delivery.changed_files,
            patch: Some(patch),
            bundle: Some(bundle),
        };
        validate_workspace_delivery(&reference)?;
        Ok(reference)
    }

    /// Moves the Attempt's checkout aside and returns the workspace state directory whose
    /// `purge_discarded` deletes it, which the caller may run in the background. A completed
    /// Attempt's checkout is kept instead for its Session's next Attempt on this host.
    pub fn discard(&self, prepared: &PreparedWorkspace) -> Result<PathBuf> {
        let identity = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                &prepared.workspace_id,
                &prepared.checkout.base_commit
            ))?)
        );
        let state = self.directory.join(identity);
        Workspace::open_existing(&state)?.park_checkout(&prepared.checkout)?;
        Ok(state)
    }

    /// Deletes checkouts moved aside in every workspace state directory, as a crash may have
    /// left them. Runs in a background thread; failures go to the Worker Host log.
    pub fn purge_all_discarded_in_background(&self) {
        let directory = self.directory.clone();
        std::thread::spawn(move || {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                return;
            };
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir())
                    && let Err(error) = supertag_workspaces::purge_discarded(&entry.path())
                {
                    crate::failures::note_unrecorded(
                        "Discarded checkouts could not be deleted",
                        &error,
                    );
                }
            }
        });
    }
}

fn blob(path: &Path, digest: &str) -> Result<BlobReference> {
    let bytes = fs::symlink_metadata(path)?.len();
    ensure!(
        bytes <= MAX_WORKSPACE_BLOB_BYTES as u64,
        "workspace artifact exceeds transfer size limit"
    );
    Ok(BlobReference {
        sha256: digest.to_owned(),
        byte_length: bytes,
    })
}

fn read_blob(path: &Path, reference: &BlobReference) -> Result<Vec<u8>, Status> {
    let read = || -> Result<Vec<u8>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        ensure!(
            file.metadata()?.is_file() && file.metadata()?.len() == reference.byte_length,
            "workspace artifact changed"
        );
        let mut bytes = Vec::new();
        file.take(MAX_WORKSPACE_BLOB_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == reference.byte_length
                && format!("{:x}", Sha256::digest(&bytes)) == reference.sha256,
            "workspace artifact digest changed"
        );
        Ok(bytes)
    };
    read().map_err(|error| {
        crate::failures::noted(
            Status::data_loss("staged workspace artifact does not match its receipt"),
            &error,
        )
    })
}

impl Transfers {
    /// The `(branch, commit)` each Work Session `parent` started delivered in Workspace
    /// `workspace_id` last, as the Control Plane's view of the Attempt's Project names them.
    /// The Attempt's own credential reads it, so it sees what the turn may see; a turn of no
    /// Project reads none.
    async fn delivered_work_sessions(
        &self,
        attempt: &Attempt,
        parent: &str,
        workspace_id: &str,
    ) -> Result<Vec<(String, String)>, Status> {
        let mut request = supertag_protocol::authenticated_request(
            ReadTagProjectRequest { project_id: None },
            &attempt.attempt_credential,
            None,
        )?;
        request.set_timeout(Duration::from_secs(10));
        let view = attempt_tag_sessions_client::AttemptTagSessionsClient::with_interceptor(
            self.channel.clone(),
            self.headers.clone(),
        )
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .read_project(request)
        .await?
        .into_inner();
        Ok(view
            .sessions
            .into_iter()
            .filter(|session| session.parent_session_id == parent)
            .filter_map(|session| session.delivery)
            .filter(|delivery| {
                delivery.committed
                    && delivery.workspace_id == workspace_id
                    && supertag_protocol::valid_git_commit(&delivery.head_commit)
                    && delivery.branch.starts_with("supertag/session/")
                    && supertag_protocol::valid_git_branch(&delivery.branch)
            })
            .map(|delivery| (delivery.branch, delivery.head_commit))
            .collect())
    }

    /// Verifies a Worker's output remote for it, as the host.
    pub(crate) async fn verify_output_remote_request(
        &self,
        verify: VerifyWorkspaceOutputRemoteRequest,
    ) -> Result<supertag_protocol::v2::VerifyWorkspaceOutputRemoteResponse, Status> {
        let mut request = request(verify, self.secret()?).map_err(|error| {
            crate::failures::noted(
                Status::internal("cannot authenticate Git output verification"),
                &error,
            )
        })?;
        request.set_timeout(Duration::from_secs(32));
        Ok(
            TransfersClient::with_interceptor(self.channel.clone(), self.headers.clone())
                .verify_workspace_output_remote(request)
                .await?
                .into_inner(),
        )
    }
}

/// The verified output remote, when it is an exact GitHub HTTPS URL.
fn github_remote(remote: Option<String>) -> Option<String> {
    remote.filter(|remote| {
        supertag_protocol::git_outputs::remote_url(remote).is_some_and(|url| {
            url.scheme() == "https"
                && url.host_str() == Some("github.com")
                && url.as_str() == remote
        })
    })
}

impl Transfers {
    async fn verify_output_remote(
        &self,
        attempt: &Attempt,
        commit: &str,
    ) -> Result<Option<String>, Status> {
        let verify = VerifyWorkspaceOutputRemoteRequest {
            attempt: Some(attempt.inspect()),
            commit: commit.into(),
        };
        if let crate::worklet::HostSigner::Worklet(link) = &self.credential {
            let response: supertag_protocol::v2::VerifyWorkspaceOutputRemoteResponse = link
                .host_call(
                    crate::local::HostCall::VerifyOutputRemote(crate::local::Proto(verify)),
                    crate::local::Answer::of(),
                )
                .await?;
            return Ok(github_remote(response.remote));
        }
        let mut request = request(verify, self.secret()?).map_err(|error| {
            crate::failures::noted(
                Status::internal("cannot authenticate Git output verification"),
                &error,
            )
        })?;
        request.set_timeout(Duration::from_secs(32));
        let response =
            TransfersClient::with_interceptor(self.channel.clone(), self.headers.clone())
                .verify_workspace_output_remote(request)
                .await?
                .into_inner();
        Ok(github_remote(response.remote))
    }

    /// A credential to read one of this Attempt's remote Workspace references at the commit its
    /// Session pinned.
    async fn grant_reference(
        &self,
        attempt: &Attempt,
        workspace_id: &str,
    ) -> Result<WorkspaceGitGrant, Status> {
        self.mint_read(MintWorkspaceGitAccessRequest {
            attempt: Some(attempt.inspect()),
            permission: WorkspaceGitPermission::Read as i32,
            reference: workspace_id.to_owned(),
            ..Default::default()
        })
        .await
    }

    /// A credential to read this Attempt's Workspace source, or with `merge` its merge commit,
    /// from the remote: the Control Plane passes no source bytes.
    async fn grant_source(
        &self,
        attempt: &Attempt,
        merge: bool,
    ) -> Result<WorkspaceGitGrant, Status> {
        self.mint_read(MintWorkspaceGitAccessRequest {
            attempt: Some(attempt.inspect()),
            merge,
            permission: WorkspaceGitPermission::Read as i32,
            ..Default::default()
        })
        .await
    }

    async fn mint_read(
        &self,
        input: MintWorkspaceGitAccessRequest,
    ) -> Result<WorkspaceGitGrant, Status> {
        let mut request = request(input, self.secret()?).map_err(|error| {
            crate::failures::noted(
                Status::internal("cannot authenticate the Workspace read"),
                &error,
            )
        })?;
        request.set_timeout(Duration::from_secs(35));
        Ok(
            WorkspaceGitAccessClient::with_interceptor(self.channel.clone(), self.headers.clone())
                .mint(request)
                .await?
                .into_inner(),
        )
    }

    /// Keeps the delivery's patch and bundle in this host's artifact storage, then records the
    /// delivery. The Control Plane stores and relays neither.
    pub(crate) async fn upload_workspace(
        &self,
        attempt: &Attempt,
        pending: &PendingWorkspace,
        reference: WorkspaceDeliveryReference,
    ) -> Result<WorkspaceDeliveryReference, Status> {
        let storage = self.storage.clone().ok_or_else(|| {
            Status::failed_precondition("this Worker Host has no artifact storage for deliveries")
        })?;
        let patch_blob = reference
            .patch
            .clone()
            .ok_or_else(|| Status::data_loss("missing patch receipt"))?;
        let bundle_blob = reference
            .bundle
            .clone()
            .ok_or_else(|| Status::data_loss("missing bundle receipt"))?;
        let patch = read_blob(&pending.delivery.patch_path, &patch_blob)?;
        let bundle = read_blob(&pending.delivery.bundle_path, &bundle_blob)?;
        let attempt_id = attempt.attempt_id.clone();
        // The delivery's files live in its Workspace state directory, `<state>/artifacts/<id>/`.
        let state = pending
            .delivery
            .bundle_path
            .ancestors()
            .nth(3)
            .map(Path::to_path_buf)
            .ok_or_else(|| Status::internal("Workspace delivery has no state directory"))?;
        tokio::task::spawn_blocking(move || {
            storage.retain_blob(&attempt_id, &patch_blob, &patch)?;
            storage.retain_blob(&attempt_id, &bundle_blob, &bundle)?;
            // Any lane of this host can then build a complete bundle of the delivery.
            storage.retain_workspace(&attempt_id, &state)
        })
        .await
        .map_err(|error| {
            crate::failures::noted(
                Status::internal("Workspace delivery storage failed"),
                &error,
            )
        })?
        .map_err(|error| {
            crate::failures::noted(
                Status::data_loss("could not keep the Workspace delivery on this Worker Host"),
                &error,
            )
        })?;
        let mut upstream = request(
            WorkspaceDeliveryRequest {
                attempt: Some(attempt.inspect()),
                delivery: Some(reference.clone()),
            },
            self.secret()?,
        )
        .map_err(|error| {
            crate::failures::noted(
                Status::internal("cannot authenticate workspace delivery"),
                &error,
            )
        })?;
        upstream.set_timeout(Duration::from_secs(30));
        let received =
            TransfersClient::with_interceptor(self.channel.clone(), self.headers.clone())
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .commit_workspace(upstream)
                .await?
                .into_inner();
        if received != reference {
            return Err(Status::data_loss(
                "Control Plane returned a different workspace receipt",
            ));
        }
        Ok(received)
    }

    /// The Session's approved continuation, if any: its receipt and, unless `held` says this host
    /// already has it, its bundle.
    /// The Session's last delivery this Attempt continues, and the Worker Host holding it.
    async fn workspace_continuation(
        &self,
        attempt: &Attempt,
    ) -> Result<Option<(WorkspaceDeliveryReference, BlobHolder)>, Status> {
        let mut upstream = request(attempt.inspect(), self.secret()?).map_err(|error| {
            crate::failures::noted(
                Status::internal("cannot authenticate the continuation lookup"),
                &error,
            )
        })?;
        upstream.set_timeout(Duration::from_secs(30));
        let continuation =
            TransfersClient::with_interceptor(self.channel.clone(), self.headers.clone())
                .get_workspace_continuation(upstream)
                .await?
                .into_inner();
        let (Some(reference), Some(holder)) = (continuation.delivery, continuation.holder) else {
            return Ok(None);
        };
        validate_workspace_delivery(&reference).map_err(|error| {
            crate::failures::noted(
                Status::data_loss("workspace continuation receipt is invalid"),
                &error,
            )
        })?;
        Ok(Some((reference, holder)))
    }

    /// The Workspace state directory another lane of this host delivered `attempt` from, when
    /// this host's artifact storage records one.
    fn held_workspace(&self, attempt: &str) -> Option<PathBuf> {
        self.storage.as_ref()?.workspace_of(attempt).ok()
    }
}

/// What a Worker Host decides after resolving the branch a Tag follows.
#[derive(Debug, PartialEq, Eq)]
pub enum BranchResolution {
    /// The branch names this commit now.
    Commit(String),
    /// The Worker Host stopped during the lookup; the Attempt stays for recovery.
    Interrupted,
    /// The Run cannot start from this branch on this host; the text says why.
    Failed(String),
}

fn branch_resolution(
    branch: &str,
    resolved: Result<Option<String>>,
    cancel: &CancellationToken,
) -> BranchResolution {
    match resolved {
        Ok(Some(commit)) => BranchResolution::Commit(commit),
        Ok(None) => BranchResolution::Failed(format!(
            "Workspace branch {branch} does not name a commit on this Worker Host"
        )),
        Err(_) if cancel.is_cancelled() => BranchResolution::Interrupted,
        Err(error) => {
            supertag_protocol::terminal_text::warn(&format!(
                "Workspace branch {branch} could not be resolved: {error:#}"
            ));
            BranchResolution::Failed(crate::failures::shown(
                &format!("Workspace branch {branch} could not be resolved on this Worker Host"),
                &error,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worklet::journal::{Entry, Journal};
    use std::process::Command;

    #[tokio::test]
    async fn a_checkout_is_attached_to_the_mascc_its_local_workspace_names() -> Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        let executable = root.join("mascc");
        let log = root.join("log");
        fs::write(
            &executable,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$*\" in *broken*) exit 1;; esac\nprintf '{{\"id\": \"ws-1\"}}'\n",
                log.display()
            ),
        )?;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
        let mapping = |source: WorkspaceSource, mascc: Option<&Path>| WorkspaceMapping {
            workspace_id: "project".into(),
            source,
            setup: None,
            session_branches: true,
            mascc: mascc.map(Path::to_owned),
            mascc_target: Some("agents".into()),
        };
        let run = |session: &str, author: &str| Run {
            tag_id: "builder".into(),
            session_id: session.into(),
            workspace: Some(WorkspaceSpec {
                workspace_id: "project".into(),
                author_name: author.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let checkout = Checkout {
            path: root.join("checkout"),
            run_id: "run".into(),
            attempt_id: "attempt".into(),
            session_id: "work/1".into(),
            base_commit: "base".into(),
            start_commit: "start".into(),
        };
        fs::create_dir(&checkout.path)?;
        let local = || WorkspaceSource::Local(root.clone());
        let attached = attach_to_mascc(
            &mapping(local(), Some(&executable)),
            &run("work/1", "Builder"),
            &checkout,
            None,
        )
        .await
        .context("not attached")?;
        assert_eq!(
            attached,
            MasccAttachment {
                executable: executable.clone(),
                repository: root.clone(),
                workspace: "ws-1".into(),
                agent: "Builder".into(),
                task: "builder/work/1".into(),
                store: None,
            }
        );
        // The adapter is told with these variables.
        assert_eq!(
            attached.adapter_environment(),
            [
                ("SUPERTAG_MASCC", executable.as_os_str()),
                ("SUPERTAG_MASCC_REPO", root.as_os_str()),
                ("SUPERTAG_MASCC_WORKSPACE", "ws-1".as_ref()),
                ("SUPERTAG_MASCC_AGENT", "Builder".as_ref()),
                ("SUPERTAG_MASCC_TASK", "builder/work/1".as_ref()),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
        );
        // The adapter is told of the attachment when it runs in the checkout, whatever its
        // harness, and never beside a sandbox that holds the checkout. With it go this host's
        // own home and `PATH`, which mascc runs with: an adapter is started with `PATH`,
        // `TMPDIR` and `LANG` alone, and with a home only for the harnesses that sign in from
        // one, so its own environment cannot say where mascc keeps its state.
        let host = |name: &str| match name {
            "HOME" => Some(std::ffi::OsString::from("/home/operator")),
            "PATH" => Some(std::ffi::OsString::from("/opt/git/bin:/usr/bin")),
            _ => None,
        };
        let told = mascc_adapter_environment_on(Some(&attached), true, host);
        assert_eq!(told[..5], attached.adapter_environment());
        assert_eq!(
            told[5..],
            [
                ("SUPERTAG_MASCC_HOME", "/home/operator"),
                ("SUPERTAG_MASCC_PATH", "/opt/git/bin:/usr/bin"),
            ]
            .map(|(name, value)| (name.to_owned(), std::ffi::OsString::from(value)))
        );
        // A host that has neither names neither.
        assert_eq!(
            mascc_adapter_environment_on(Some(&attached), true, |_| None),
            attached.adapter_environment()
        );
        // The Worker reads its own.
        assert_eq!(
            mascc_adapter_environment(Some(&attached), true),
            mascc_adapter_environment_on(Some(&attached), true, |name| std::env::var_os(name))
        );
        assert!(mascc_adapter_environment(None, true).is_empty());
        assert!(mascc_adapter_environment(Some(&attached), false).is_empty());
        // A merge follow-up's base is the target commit merged into its checkout; a Work
        // Session's first Run names its title; and a Run someone asked for names them, without
        // their address.
        let mut merging = run("work/5", "Builder");
        merging.prompt = "Work Session: Add a glossary\nDefine each term.".into();
        let spec = merging.workspace.as_mut().context("Workspace")?;
        spec.merge_commit = "target".into();
        spec.co_author = "Ada Lovelace <ada@example.invalid>".into();
        // Its checkout starts from a commit the mapped repository holds, which is named too:
        // but only for a Workspace that merges into a branch.
        git(&root, &["init", "--quiet", "--initial-branch=main"])?;
        git(
            &root,
            &["commit", "--quiet", "--allow-empty", "-m", "delivery"],
        )?;
        let held = Checkout {
            start_commit: git(&root, &["rev-parse", "HEAD"])?,
            ..checkout.clone()
        };
        attach_to_mascc(&mapping(local(), Some(&executable)), &merging, &held, None)
            .await
            .context("not attached")?;
        let mut unmerged = mapping(local(), Some(&executable));
        unmerged.mascc_target = None;
        attach_to_mascc(&unmerged, &run("work/6", "Builder"), &held, None)
            .await
            .context("not attached")?;
        // A Tag without a name is its ID; a mascc that fails attaches nothing, and neither does a
        // Workspace that names none or is remote.
        // An address alone names no one.
        let mut unnamed = run("work/2", "");
        unnamed.workspace.as_mut().context("Workspace")?.co_author = "<ada@example.invalid>".into();
        let unnamed = attach_to_mascc(
            &mapping(local(), Some(&executable)),
            &unnamed,
            &checkout,
            None,
        )
        .await
        .context("not attached")?;
        assert_eq!(unnamed.agent, "builder");
        for (mapping, session) in [
            (mapping(local(), Some(&executable)), "broken"),
            (mapping(local(), None), "work/3"),
            (
                mapping(WorkspaceSource::ControlPlane, Some(&executable)),
                "work/4",
            ),
        ] {
            assert_eq!(
                attach_to_mascc(&mapping, &run(session, "Builder"), &checkout, None).await,
                None
            );
        }
        // A Session that is no Work Session is named after its first Run's prompt, and the
        // machine's own operator is nobody to name. Its later Run, whose checkout starts from
        // its own delivery, names no title, so mascc keeps the first.
        let fresh = Checkout {
            start_commit: "base".into(),
            ..checkout.clone()
        };
        let mut asked = run("conversation/7", "Builder");
        asked.prompt =
            "\n  Fix the   billing rounding bug in invoices\nIt is off by a cent.".into();
        asked.workspace.as_mut().context("Workspace")?.co_author =
            supertag_protocol::git_remote::requester_co_author("operator:local");
        for checkout in [&fresh, &checkout] {
            attach_to_mascc(&mapping(local(), Some(&executable)), &asked, checkout, None)
                .await
                .context("not attached")?;
        }
        assert_eq!(
            fs::read_to_string(&log)?,
            format!(
                "workspace attach {checkout} --repo {root} --base base --target agents --task builder/work/1 --agent Builder --json\n\
                 workspace attach {checkout} --repo {root} --base target --target agents --start {start} --task builder/work/5 --agent Builder --title Add a glossary --for Ada Lovelace --json\n\
                 workspace attach {checkout} --repo {root} --base base --task builder/work/6 --agent Builder --json\n\
                 workspace attach {checkout} --repo {root} --base base --target agents --task builder/work/2 --agent builder --json\n\
                 workspace attach {checkout} --repo {root} --base base --target agents --task builder/broken --agent Builder --json\n\
                 workspace attach {checkout} --repo {root} --base base --target agents --task builder/conversation/7 --agent Builder --title Fix the billing rounding bug in invoices --json\n\
                 workspace attach {checkout} --repo {root} --base base --target agents --task builder/conversation/7 --agent Builder --json\n",
                start = held.start_commit,
                checkout = checkout.path.display(),
                root = root.display()
            )
        );
        assert_eq!(fs::read_dir(&checkout.path)?.count(), 0);

        // A remote Workspace's checkout attaches with its state repository, the remote's merge
        // target, and this host's store, which every call names, as the adapter is told.
        let remote_log = root.join("remote-log");
        let remote_mascc = root.join("remote-mascc");
        fs::write(
            &remote_mascc,
            format!(
                "#!/bin/sh\nprintf '%s store=%s machine=%s remote=%s content=%s\\n' \"$*\" \"$MASCC_STORE\" \"$MASCC_MACHINE\" \"$MASCC_REMOTE_ID\" \"$MASCC_SYNC_CONTENT\" >> '{}'\nprintf '{{\"id\": \"ws-2\"}}'\n",
                remote_log.display()
            ),
        )?;
        fs::set_permissions(&remote_mascc, fs::Permissions::from_mode(0o755))?;
        let store = supertag_workspaces::mascc::Store {
            directory: root.join("mascc/0123456789abcdef/store"),
            machine: "st-0123abcd.0123456789abcdef".into(),
            remote_id: "git.example.com/acme/project".into(),
            content: supertag_workspaces::mascc::Content::Metadata,
        };
        let remote = attach_to_mascc(
            &mapping(WorkspaceSource::ControlPlane, Some(&remote_mascc)),
            &run("work/8", "Builder"),
            &held,
            Some(RemoteAttach {
                store: &store,
                repository: &root,
                target: Some("main"),
            }),
        )
        .await
        .context("not attached")?;
        assert_eq!(remote.store.as_ref(), Some(&store));
        assert_eq!(remote.repository, root);
        assert_eq!(
            fs::read_to_string(&remote_log)?,
            format!(
                "workspace attach {checkout} --repo {root} --base base --target main --start {start} --task builder/work/8 --agent Builder --json store={store} machine=st-0123abcd.0123456789abcdef remote=git.example.com/acme/project content=metadata\n",
                checkout = checkout.path.display(),
                root = root.display(),
                start = held.start_commit,
                store = store.directory.display(),
            )
        );
        let told = remote.adapter_environment();
        assert_eq!(
            told[..5]
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            [
                "SUPERTAG_MASCC",
                "SUPERTAG_MASCC_REPO",
                "SUPERTAG_MASCC_WORKSPACE",
                "SUPERTAG_MASCC_AGENT",
                "SUPERTAG_MASCC_TASK"
            ]
        );
        assert_eq!(
            told[5..],
            [
                ("SUPERTAG_MASCC_STORE", store.directory.as_os_str()),
                (
                    "SUPERTAG_MASCC_MACHINE",
                    "st-0123abcd.0123456789abcdef".as_ref()
                ),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
        );
        // A journal written before the store field reads as a local attachment.
        let recorded: MasccAttachment = serde_json::from_value(serde_json::json!({
            "executable": "/opt/mascc", "repository": "/repo", "workspace": "ws-1",
            "agent": "Builder", "task": "builder/work/1"
        }))?;
        assert_eq!(recorded.store, None);
        Ok(())
    }

    #[tokio::test]
    async fn only_a_missing_branch_fails_the_run_and_shutdown_leaves_it_for_recovery() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        fs::create_dir(&source)?;
        git(&source, &["init", "--quiet", "--initial-branch=main"])?;
        fs::write(source.join("readme"), "original\n")?;
        git(&source, &["add", "readme"])?;
        git(&source, &["commit", "--quiet", "-m", "base"])?;
        let head = git(&source, &["rev-parse", "HEAD"])?;
        let workspaces = Workspaces::new(
            &root.path().join("host"),
            vec![WorkspaceMapping {
                workspace_id: "project".into(),
                source: WorkspaceSource::Local(source),
                setup: None,
                session_branches: false,
                mascc: None,
                mascc_target: None,
            }],
        )?;
        let live = CancellationToken::new();
        assert_eq!(
            workspaces.resolve_ref("project", "main", &live).await,
            BranchResolution::Commit(head)
        );
        assert_eq!(
            workspaces.resolve_ref("project", "missing", &live).await,
            BranchResolution::Failed(
                "Workspace branch missing does not name a commit on this Worker Host".into()
            )
        );
        let stopping = CancellationToken::new();
        stopping.cancel();
        assert_eq!(
            workspaces.resolve_ref("project", "main", &stopping).await,
            BranchResolution::Interrupted
        );
        assert_eq!(
            branch_resolution(
                "main",
                Err(anyhow::anyhow!("Git command exceeded its deadline")),
                &live
            ),
            BranchResolution::Failed(
                "Workspace branch main could not be resolved on this Worker Host: Git command exceeded its deadline. Run `supertag logs` on its Worker Host for the full detail.".into()
            )
        );
        Ok(())
    }

    /// A local Workspace reference is checked out read-only beside the checkout at the commit
    /// its branch names on this host, and an Attempt's references go when it ends.
    #[tokio::test]
    async fn local_references_are_checked_out_read_only_beside_the_checkout() -> Result<()> {
        let root = tempfile::tempdir()?;
        let api = root.path().join("api");
        fs::create_dir(&api)?;
        git(&api, &["init", "--quiet", "--initial-branch=main"])?;
        fs::write(api.join("handler.rs"), "fn handle() {}\n")?;
        git(&api, &["add", "handler.rs"])?;
        git(&api, &["commit", "--quiet", "-m", "base"])?;
        let head = git(&api, &["rev-parse", "HEAD"])?;
        let local = |id: &str, source: &Path| WorkspaceMapping {
            workspace_id: id.into(),
            source: WorkspaceSource::Local(source.to_owned()),
            setup: None,
            session_branches: false,
            mascc: None,
            mascc_target: None,
        };
        let workspaces = Workspaces::new(
            &root.path().join("host"),
            vec![local("api", &api), local("web", &api)],
        )?;
        let spec = WorkspaceSpec {
            workspace_id: "web".into(),
            references: vec![WorkspaceReference {
                workspace_id: "api".into(),
                path: "server".into(),
                base_ref: "main".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let cancel = CancellationToken::new();
        let referenced = workspaces
            .check_out_references(&spec, "attempt-1", None, &cancel)
            .await?;
        let [reference] = referenced.as_slice() else {
            panic!("one reference: {referenced:?}");
        };
        assert_eq!(reference.workspace_id, "api");
        assert_eq!(reference.name, "server");
        assert_eq!(reference.commit, head);
        assert!(reference.directory.ends_with("server"));
        assert_eq!(
            fs::read_to_string(reference.directory.join("handler.rs"))?,
            "fn handle() {}\n"
        );
        assert!(fs::write(reference.directory.join("new.rs"), "x").is_err());
        let instructions = referenced_instructions(&referenced)?;
        assert!(instructions.contains("\"server\""), "{instructions}");
        assert!(
            instructions.contains(&reference.directory.to_string_lossy().into_owned()),
            "{instructions}"
        );

        // A branch the repository does not have fails the preparation, and leaves nothing.
        let missing = WorkspaceSpec {
            references: vec![WorkspaceReference {
                base_ref: "elsewhere".into(),
                ..spec.references[0].clone()
            }],
            ..spec.clone()
        };
        assert!(
            workspaces
                .check_out_references(&missing, "attempt-2", None, &cancel)
                .await
                .is_err()
        );

        workspaces.remove_referenced("attempt-1");
        workspaces.remove_referenced("attempt-2");
        assert!(!reference.directory.exists());
        assert!(!workspaces.referenced_root("attempt-1").exists());
        Ok(())
    }

    fn prepare_request(session: &str, run: &str, expected_head: &str) -> PrepareRequest {
        PrepareRequest {
            run_id: run.into(),
            attempt_id: format!("{run}-attempt"),
            session_id: session.into(),
            expected_head: Some(expected_head.into()),
            setup: None,
            merge_commit: None,
            author: None,
            title: None,
        }
    }

    #[tokio::test]
    async fn a_root_checkout_reads_main_and_its_work_sessions_branches_with_git() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        fs::create_dir(&source)?;
        git(&source, &["init", "--quiet", "--initial-branch=main"])?;
        fs::write(source.join("readme"), "original\n")?;
        git(&source, &["add", "readme"])?;
        git(&source, &["commit", "--quiet", "-m", "base"])?;
        let base = git(&source, &["rev-parse", "HEAD"])?;
        // A Work Session delivered a branch, and main moved on since the root Session began.
        git(
            &source,
            &["checkout", "--quiet", "-b", "supertag/session/abc"],
        )?;
        fs::write(source.join("feature"), "work\n")?;
        git(&source, &["add", "feature"])?;
        git(&source, &["commit", "--quiet", "-m", "Build the feature"])?;
        let delivered = git(&source, &["rev-parse", "HEAD"])?;
        git(&source, &["checkout", "--quiet", "main"])?;
        fs::write(source.join("other"), "landed\n")?;
        git(&source, &["add", "other"])?;
        git(&source, &["commit", "--quiet", "-m", "Land other work"])?;
        let main = git(&source, &["rev-parse", "HEAD"])?;
        let workspaces = Workspaces::new(
            &root.path().join("host"),
            vec![WorkspaceMapping {
                workspace_id: "project".into(),
                source: WorkspaceSource::Local(source.clone()),
                setup: None,
                session_branches: true,
                mascc: None,
                mascc_target: None,
            }],
        )?;
        let workspace = workspaces.open("project", &base)?;
        let cancel = CancellationToken::new();
        let checkout = workspace
            .prepare(prepare_request("project/1", "run", &base), &cancel)
            .await?;
        fs::write(checkout.path.join("readme"), "edited by the owner\n")?;
        add_references(
            &workspace,
            &checkout,
            vec![
                ("main".into(), main.clone()),
                ("supertag/session/abc".into(), delivered.clone()),
                // Delivered on another host: not in this source, so left out.
                ("supertag/session/gone".into(), "1".repeat(base.len())),
            ],
            &cancel,
        )
        .await?;
        let path = checkout.path.as_path();
        assert_eq!(git(path, &["rev-parse", "HEAD"])?, base);
        assert_eq!(git(path, &["rev-parse", "origin/main"])?, main);
        assert_eq!(
            git(
                path,
                &["diff", "--name-only", "HEAD", "origin/supertag/session/abc"]
            )?,
            "feature"
        );
        assert_eq!(
            git(path, &["log", "--format=%s", "HEAD..origin/main"])?,
            "Land other work"
        );
        assert_eq!(
            git(
                path,
                &["for-each-ref", "--format=%(refname)", "refs/remotes"]
            )?,
            "refs/remotes/origin/main\nrefs/remotes/origin/supertag/session/abc"
        );
        // The owner's own change stays, and the checkout still delivers it from its base.
        assert_eq!(
            fs::read_to_string(path.join("readme"))?,
            "edited by the owner\n"
        );
        assert_eq!(git(path, &["diff", "--name-only"])?, "readme");
        git(path, &["fsck", "--connectivity-only", "--no-dangling"])?;
        Ok(())
    }

    #[test]
    fn a_session_is_named_to_mascc_by_what_it_is_for_and_never_by_its_id() {
        let checkout = |start: &str| Checkout {
            path: PathBuf::from("/checkout"),
            run_id: "run".into(),
            attempt_id: "attempt".into(),
            session_id: "session".into(),
            base_commit: "base".into(),
            start_commit: start.into(),
        };
        let run = |session: &str, prompt: &str| Run {
            tag_id: "builder".into(),
            session_id: session.into(),
            prompt: prompt.into(),
            workspace: Some(Default::default()),
            ..Default::default()
        };
        let title = |session: &str, prompt: &str, start: &str| {
            mascc_title(&run(session, prompt), &checkout(start))
        };
        // A Work Session's title, on its first Run alone; its later prompts name nothing.
        assert_eq!(
            title(
                "work/1",
                "Work Session: Add a glossary\n\nDefine terms",
                "base"
            )
            .as_deref(),
            Some("Add a glossary")
        );
        assert_eq!(
            title("work/1", "Continue Work Session \"work/1\"", "base"),
            None
        );
        assert_eq!(title("work/1", "Fix the failing check", "start"), None);
        // An inbox Session, whose prompts SuperTag writes.
        assert_eq!(
            title(
                "inbox:builder",
                "Messages are waiting in this Tag's inbox.",
                "base"
            )
            .as_deref(),
            Some("inbox")
        );
        // Any other Session: the start of its first Run's prompt, cut at a word.
        assert_eq!(
            title("live-a", "Rename the ledger module", "base").as_deref(),
            Some("Rename the ledger module")
        );
        let long = "Move every billing calculation to the new ledger and delete the old one";
        let cut = title("live-a", long, "base").expect("a title");
        assert_eq!(
            cut,
            "Move every billing calculation to the new ledger and delete…"
        );
        assert!(cut.chars().count() <= MASCC_TITLE_CHARACTERS);
        let word = "x".repeat(200);
        let cut = title("live-a", &word, "base").expect("a title");
        assert_eq!(cut.chars().count(), MASCC_TITLE_CHARACTERS);
        assert!(cut.ends_with('…'));
        assert_eq!(
            title("live-a", " \n\t\nSecond\u{7}  line  here\nthird", "base").as_deref(),
            Some("Second line here")
        );
        assert_eq!(title("live-a", " \n ", "base"), None);
        // A later Run of the Session, after a delivery or in a merge follow-up, names none.
        assert_eq!(title("live-a", "And now the tests", "delivered"), None);
        let mut merging = run("live-a", "Merge it");
        merging.workspace.as_mut().expect("Workspace").merge_commit = "target".into();
        assert_eq!(mascc_title(&merging, &checkout("base")), None);
        // The Session's ID is never its title.
        for (session, prompt) in [("live-a", ""), ("work/9", ""), ("conversation/3", "\n")] {
            assert_eq!(title(session, prompt, "base"), None);
        }

        // A Run names who asked for it, never an address, and never the machine's own operator.
        let asked_by = |co_author: String| {
            let mut run = run("live-a", "Go");
            run.workspace.as_mut().expect("Workspace").co_author = co_author;
            mascc_requester(&run).map(str::to_owned)
        };
        let co_author = supertag_protocol::git_remote::requester_co_author;
        assert_eq!(asked_by(co_author("operator:ada")).as_deref(), Some("ada"));
        assert_eq!(
            asked_by(co_author("user:Ada Lovelace")).as_deref(),
            Some("Ada Lovelace")
        );
        assert_eq!(asked_by(co_author("operator:local")), None);
        assert_eq!(
            asked_by(co_author("operator:localhost")).as_deref(),
            Some("localhost")
        );
        assert_eq!(asked_by("<ada@example.invalid>".into()), None);
        assert_eq!(asked_by("ada@example.invalid".into()), None);
        assert_eq!(asked_by(String::new()), None);
    }

    #[tokio::test]
    async fn work_session_commits_are_titled_after_the_work_session() -> Result<()> {
        let run = |session: &str, prompt: &str| Run {
            session_id: session.into(),
            prompt: prompt.into(),
            ..Default::default()
        };
        assert_eq!(
            commit_title(&run("project/1", "Work Session: Fix it\n\nGo")),
            None
        );
        let first = commit_title(&run(
            "work/1",
            "Work Session:  Fix the parser \n\nMake the parser accept tabs.",
        ));
        assert_eq!(
            first,
            Some(supertag_workspaces::CommitTitle::Given(
                "Fix the parser".into()
            ))
        );
        let later = commit_title(&run("work/1", "Continue Work Session \"work/1\" ..."));
        assert_eq!(later, Some(supertag_workspaces::CommitTitle::FirstCommit));

        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        fs::create_dir(&source)?;
        git(&source, &["init", "--quiet"])?;
        fs::write(source.join("parser"), "spaces\n")?;
        git(&source, &["add", "parser"])?;
        git(&source, &["commit", "--quiet", "-m", "base"])?;
        let base = git(&source, &["rev-parse", "HEAD"])?;
        let workspace = Workspace::open(WorkspaceConfig {
            state_dir: root.path().join("state"),
            source,
            base_commit: base.clone(),
        })?;
        let cancel = CancellationToken::new();
        let mut head = base;
        for (turn, (title, summary)) in [
            (first, "I stopped where you asked."),
            (later, "Done: tabs now parse.\nTests pass."),
        ]
        .into_iter()
        .enumerate()
        {
            let mut request = prepare_request("work/1", &format!("run{turn}"), &head);
            request.title = title;
            let checkout = workspace.prepare(request, &cancel).await?;
            fs::write(checkout.path.join("parser"), format!("tabs {turn}\n"))?;
            let delivery = workspace
                .finalize(
                    &checkout,
                    FinalizeRequest {
                        summary: summary.into(),
                        outcome: Outcome::Completed,
                        output_directory: None,
                        file_scope: None,
                    },
                    &cancel,
                )
                .await?;
            let repository = root.path().join("state/repository.git");
            assert_eq!(
                git(
                    &repository,
                    &["log", "-1", "--format=%B", &delivery.head_commit]
                )?,
                format!("Fix the parser\n\n{summary}\n\nSuperTag-Run: run{turn}")
            );
            head = delivery.head_commit;
        }
        Ok(())
    }

    fn git(source: &Path, arguments: &[&str]) -> Result<String> {
        let output = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(source)
            .args(arguments)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()?;
        ensure!(output.status.success(), "fixture Git failed");
        Ok(String::from_utf8(output.stdout)?.trim().into())
    }

    #[tokio::test]
    async fn stopped_execution_resumes_finalization_and_preserves_verified_receipt_after_cleanup()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        fs::create_dir(&source)?;
        git(&source, &["init", "--quiet"])?;
        fs::write(source.join("readme"), "original\n")?;
        git(&source, &["add", "readme"])?;
        git(&source, &["commit", "--quiet", "-m", "base"])?;
        let base_commit = git(&source, &["rev-parse", "HEAD"])?;
        let state = root.path().join("host");
        let mapping = WorkspaceMapping {
            workspace_id: "project".into(),
            source: WorkspaceSource::Local(source.clone()),
            setup: None,
            session_branches: false,
            mascc: None,
            mascc_target: None,
        };
        let workspaces = Workspaces::new(&state, vec![mapping.clone()])?;
        assert_eq!(workspaces.ids(), ["project"]);
        assert!(workspaces.open("other", &base_commit).is_err());
        let private = workspaces.open("project", &base_commit)?;
        let checkout = private
            .prepare(
                PrepareRequest {
                    run_id: "run".into(),
                    attempt_id: "attempt".into(),
                    session_id: "session".into(),
                    expected_head: Some(base_commit.clone()),
                    setup: None,
                    merge_commit: None,
                    author: None,
                    title: None,
                },
                &CancellationToken::new(),
            )
            .await?;
        fs::write(checkout.path.join("readme"), "changed\n")?;
        drop(private);
        let journal = Journal::open(&state)?;
        journal.save(&Entry::Finalizing {
            attempt: Attempt {
                trace_store: None,
                trace_search_index: false,
                attempt_credential: String::new(),
                native_memory: None,
                run_id: "run".into(),
                attempt_id: "attempt".into(),
                lease_token: "lease".into(),
                execution_selection: None,
                requires_unsandboxed_commands: false,
                joined: vec![],
                redelivery: None,
                volume: None,
            },
            result: "Capture a checked result".into(),
            succeeded: true,
            project_signal: 0,
            waiting_approval_ids: vec!["test-approval".into()],
            quiet: false,
            checkpoint: None,
            workspace: Box::new(PreparedWorkspace {
                workspace_id: "project".into(),
                checkout,
                referenced: Vec::new(),
                mascc: None,
            }),
            remote_tree: None,
            outputs: None,
            file_scope: None,
            failure_detail: vec![],
            captured: true,
            reply_reported: false,
        })?;
        drop(journal);
        drop(workspaces);
        let journal = Journal::open(&state)?;
        let workspaces = Workspaces::new(&state, vec![mapping])?;
        let Some(Entry::Finalizing {
            attempt,
            result,
            succeeded,
            project_signal,
            waiting_approval_ids,
            quiet,
            checkpoint,
            workspace,
            ..
        }) = journal.load()?
        else {
            anyhow::bail!("missing finalization intent")
        };
        let first = workspaces
            .finalize(
                &workspace,
                &result,
                (succeeded, None),
                None,
                &CancellationToken::new(),
            )
            .await?;
        let repeat = workspaces
            .finalize(
                &workspace,
                &result,
                (succeeded, None),
                None,
                &CancellationToken::new(),
            )
            .await?;
        assert_eq!(first.delivery, repeat.delivery);
        let receipt = workspaces.verify(&first)?;
        assert!(receipt.committed);
        assert_eq!(receipt.start_commit, base_commit);
        journal.save(&Entry::Finish {
            attempt,
            result,
            succeeded,
            project_signal,
            waiting_approval_ids,
            quiet,
            checkpoint,
            workspace: Some(Box::new(first)),
            prepared: Some(workspace),
            outputs: None,
            failure_detail: vec![],
            reply_reported: false,
        })?;
        drop(journal);
        let journal = Journal::open(&state)?;
        let Some(Entry::Finish {
            attempt,
            workspace: Some(pending),
            waiting_approval_ids,
            ..
        }) = journal.load()?
        else {
            anyhow::bail!("missing delivery intent")
        };
        assert!(!pending.uploaded);
        assert_eq!(waiting_approval_ids, ["test-approval"]);
        assert_eq!(workspaces.verify(&pending)?, receipt);
        crate::worklet::finish::save_finish(
            &journal,
            attempt.clone(),
            crate::worker::adapter::failed("upload failed"),
        )?;
        let Some(Entry::Finish {
            prepared: Some(prepared),
            workspace: None,
            ..
        }) = journal.load()?
        else {
            anyhow::bail!("failure fallback lost checkout ownership")
        };
        assert!(prepared.checkout.path.exists());
        assert_eq!(fs::read_to_string(source.join("readme"))?, "original\n");
        // Unresolved execution retains its checkout; only the later terminal
        // receipt permits discard, even if the source and mapping disappear.
        journal.save(&Entry::Executing {
            attempt: attempt.clone(),
            prepared: Some(prepared.clone()),
        })?;
        drop(journal);
        fs::remove_dir_all(&source)?;
        let journal = Journal::open(&state)?;
        assert!(matches!(journal.load()?, Some(Entry::Executing { .. })));
        assert!(prepared.checkout.path.exists());
        journal.save(&Entry::Terminal {
            attempt,
            prepared: Some(prepared.clone()),
        })?;
        let recovered = Workspaces::new(&state, vec![])?;
        recovered.discard(&prepared)?;
        // Simulate a crash after deletion but before clearing the Terminal record.
        drop(journal);
        let journal = Journal::open(&state)?;
        let Some(Entry::Terminal { prepared, attempt }) = journal.load()? else {
            anyhow::bail!("terminal receipt lost")
        };
        crate::worklet::recovery::cleanup_terminal(
            &journal,
            &recovered,
            &state,
            &attempt,
            prepared.as_deref(),
        )?;
        assert!(!pending.checkout.path.exists());
        assert!(pending.delivery.bundle_path.exists());
        assert!(pending.delivery.patch_path.exists());
        assert!(journal.load()?.is_none());
        Ok(())
    }
}
