//! `supertag worklet` runs a Worker Host's Worklet; the hidden `supertag __worker` is the
//! process the Worklet starts for each Attempt. Both read the same arguments for a harness,
//! so a Worker runs exactly what its Worklet claimed for.

use std::{collections::BTreeMap, ffi::OsString, net::SocketAddr, path::PathBuf, time::Duration};

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser};
use supertag_protocol::v2::HarnessKind;
use supertag_worker_host::{HarnessService, WorkerLaunch, WorkerOptions, WorkletOptions};
use tokio_util::sync::CancellationToken;

use crate::{
    SKILL_CATALOG_HELP,
    harness::{self, AdapterOptions},
    local_config, network, termination_signal, volumes,
};

/// The file in a Worker Host's state directory that holds its pool size, which its supervisor
/// rewrites and signals with SIGUSR1 to resize the pool without a restart.
pub(crate) const CONCURRENCY_FILE: &str = "concurrency";

#[derive(Args)]
pub(crate) struct WorkerHostArgs {
    /// Control Plane URL this Worker Host connects to.
    #[arg(long)]
    pub(crate) control_plane: String,
    /// Private directory for this Worker Host's enrollment and execution journal.
    #[arg(long)]
    pub(crate) state_directory: PathBuf,
    /// Placement label for this host, such as gpu. Repeat for more labels.
    #[arg(long = "label")]
    pub(crate) labels: Vec<String>,
    #[command(flatten)]
    pub(crate) adapter: Box<AdapterOptions>,
    /// Owner-controlled JSON mappings for Workspace Volume copies: each maps a Volume to a
    /// destination root, and an S3 Volume's credential name to an endpoint, region, and key
    /// variables.
    #[arg(long)]
    pub(crate) workspace_mount_mappings: Option<PathBuf>,
    /// A file Volume this host maps, as VOLUME_ID=/absolute/private/directory. A Tag that
    /// keeps its work on it runs only on hosts that map it, and they write there directly.
    #[arg(long = "volume", value_name = "VOLUME_ID=DIRECTORY")]
    pub(crate) host_volumes: Vec<String>,
    /// Listen for authorized artifact reads from other Worker Hosts.
    #[arg(long)]
    pub(crate) artifact_transfer_listen: Option<SocketAddr>,
    /// Owner-only absolute directory holding the artifacts and Workspace deliveries this
    /// host produces (default: STATE_DIRECTORY/artifacts). The Control Plane stores neither.
    #[arg(long)]
    pub(crate) artifact_directory: Option<PathBuf>,
    /// TLS certificate for the artifact transfer listener.
    #[arg(long, requires_all = ["artifact_transfer_listen", "artifact_transfer_tls_key"])]
    pub(crate) artifact_transfer_tls_cert: Option<PathBuf>,
    /// TLS private key for the artifact transfer listener.
    #[arg(long, requires_all = ["artifact_transfer_listen", "artifact_transfer_tls_cert"])]
    pub(crate) artifact_transfer_tls_key: Option<PathBuf>,
    /// Pin a producing Worker Host to an HTTPS origin or literal loopback HTTP.
    #[arg(long = "artifact-peer", value_name = "HOST_ID=ORIGIN")]
    pub(crate) artifact_peers: Vec<String>,
    /// CA certificate for the configured artifact peer endpoints.
    #[arg(long, requires = "artifact_peers")]
    pub(crate) artifact_peer_ca_file: Option<PathBuf>,
    /// Private JSON file of the harness's provider keys and tokens, read and deleted at
    /// start, so they stay out of this process's environment. `supertag up` writes it.
    #[arg(long, value_name = "PATH")]
    pub(crate) provider_credentials_file: Option<PathBuf>,
    /// Executable for a private Modal Workspace provider used by Cursor.
    #[arg(long)]
    pub(crate) modal_workspace_provider: Option<PathBuf>,
    /// Argument to the Modal provider, such as the compiled helper entrypoint.
    #[arg(
        long,
        requires = "modal_workspace_provider",
        allow_hyphen_values = true
    )]
    pub(crate) modal_workspace_provider_arg: Vec<std::ffi::OsString>,
    /// Executable for your own sandbox provider, which must pass the conformance suite in docs/reference/sandbox-providers.md.
    #[arg(long, conflicts_with = "modal_workspace_provider")]
    pub(crate) workspace_provider: Option<PathBuf>,
    /// Argument to your own sandbox provider, such as its entrypoint.
    #[arg(long, requires = "workspace_provider", allow_hyphen_values = true)]
    pub(crate) workspace_provider_arg: Vec<std::ffi::OsString>,
    /// A Worker Host variable passed to your own sandbox provider, such as its API key. Repeat for more; no other variable reaches it.
    #[arg(long, requires = "workspace_provider", value_name = "NAME")]
    pub(crate) workspace_provider_env: Vec<String>,
    /// Run each Run's commands and file tools in a container on this machine's Docker, through the installed local-vm provider.
    #[arg(
        long,
        conflicts_with_all = ["modal_workspace_provider", "workspace_provider"]
    )]
    pub(crate) local_vm: bool,
    /// Executable for the local-vm provider instead of the installed one, such as Node from a source checkout.
    #[arg(
        long,
        conflicts_with_all = ["modal_workspace_provider", "workspace_provider", "local_vm"]
    )]
    pub(crate) local_vm_workspace_provider: Option<PathBuf>,
    /// Argument to the local-vm provider executable, such as its entrypoint.
    #[arg(
        long,
        requires = "local_vm_workspace_provider",
        allow_hyphen_values = true
    )]
    pub(crate) local_vm_workspace_provider_arg: Vec<std::ffi::OsString>,
    /// Owner-only JSON catalog of HTTP and stdio MCP tools for Claude Code Runs.
    #[arg(
        long,
        conflicts_with_all = ["modal_workspace_provider", "workspace_provider", "local_vm", "local_vm_workspace_provider"],
        long_help = r#"Owner-only JSON catalog of HTTP and stdio MCP tools for Claude Code Runs.

Use {"version":1,"servers":[{"name":"catalog","url":"https://example.com/mcp","headerEnv":{"Authorization":"CATALOG_AUTH"}}]}. Set CATALOG_AUTH to the full header value in the Worker Host environment, or use "headerFile":{"Authorization":"/PATH"} to read it from a file. An HTTP server with "oauth":true instead uses the login `supertag mcp login NAME --mcp-catalog PATH` stores on this host.

An HTTP server may instead mint its credentials for each Attempt, with exactly one of: "oauth":{"refreshTokenEnv":"VAR"} (a refresh token, or the JSON `supertag mcp login NAME --export` prints); "clientCredentials":{"clientId":"ID","clientSecretEnv":"VAR"} or {"clientId":"ID","assertionKeyEnv":"VAR"} (a client secret, or an RSA or EC private key for a signed JWT client assertion; also "clientIdEnv", "scope", and "tokenUrl"); "githubApp":{"appId":1,"installationId":2,"privateKeyEnv":"VAR"} (a GitHub App installation token); or "helper":["/path/to/command","arg"] (a host command that prints a JSON object of header names to values). Each VAR names a Worker Host variable; each *Env field may instead be the matching *File field naming a file, such as "clientSecretFile" or "privateKeyFile". Without "tokenUrl", the token endpoint comes from the server's OAuth metadata and must share the server's origin.

A stdio server has a command instead of a url, such as {"name":"db","command":["npx","-y","@acme/db-mcp"],"env":{"DB_TOKEN":"ACME_DB_TOKEN"}}. The Worker Host launches it once, when it starts, with only its env, each value read from the named Worker Host variable or, for {"file":"/PATH"}, from that file, plus HOME, PATH, and a few locale variables. It keeps it running for every Tag on the host, starts it again when it stops answering or one of its files changes, and stops its process group when the host stops.

The optional resources.tools object maps each tool name to a list of rules, for example [{"prefix":"repository:","separator":"/","components":[{"arguments":["owner"]},{"arguments":["repo"]}]}].

A preset names an official HTTP server instead of a url, with its URL and resource mapping: {"name":"github","preset":"github","headerEnv":{"Authorization":"GITHUB_MCP_AUTH"}}. Presets are github, slack, linear, and teams; teams also needs "tenantId", the Microsoft Entra tenant ID or domain. The lark preset is a stdio server that runs lark-mcp, from the @larksuiteoapi/lark-mcp npm package, on the Worker Host's PATH: {"name":"lark","preset":"lark","env":{"APP_ID":"LARK_APP_ID","APP_SECRET":"LARK_APP_SECRET"}}.

A file path is absolute or starts with ~/. The file must be a regular file, not a symbolic link, owned by the Worker Host's user and not readable or writable by group or others, holding one value (a private key or refresh token JSON may span lines). The Worklet reads it at start, so a missing file leaves its server out, and the Worker reads it again at each use, so a replaced file takes effect without a restart.

Edits take effect without a restart: the Worklet reads the catalog again when it changes, and SIGHUP forces a reload. It starts added servers, stops removed ones, starts changed ones again, and uses the catalog for the Attempts that start afterwards.

A server that fails its checks, such as one that names a SUPERTAG_* variable, is left out, at start and at each reload, and the Worklet prints a warning naming it and why; the other servers are offered. A file that cannot be read as a catalog starts the host without MCP servers, and at a reload leaves the servers in use.

Catalog entries expose tools only when the Run's accepted Permission Sets grant them. Calls requiring approval appear in the operator Inbox. Endpoints must use HTTPS or literal loopback HTTP."#
    )]
    pub(crate) mcp_catalog: Option<PathBuf>,
    /// Private host allowlist of Skill packages.
    #[arg(long, long_help = SKILL_CATALOG_HELP)]
    pub(crate) skill_catalog: Option<PathBuf>,
    /// Seconds an Attempt may run before this host stops it, from 1 through 86400.
    #[arg(long, default_value_t = local_config::DEFAULT_ATTEMPT_TIMEOUT_SECONDS, value_parser = clap::value_parser!(u64).range(1..=local_config::MAX_ATTEMPT_TIMEOUT_SECONDS))]
    pub(crate) attempt_timeout_seconds: u64,
    /// Attempts this host runs at once across all its harnesses: the slots of its Worker
    /// pool, from 1 through 16.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=16))]
    pub(crate) concurrency: u32,
    /// At most this many of this harness's Attempts at once, within --concurrency, from 1
    /// through 16. Without it, the harness may use every slot.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=16))]
    pub(crate) harness_limit: Option<u32>,
    /// A private JSON file naming each harness this host runs, as `supertag worklet`
    /// arguments of its own: `{"harnesses": [[ARG, ...], ...]}`. `supertag up` writes it for a
    /// host service with several harnesses.
    #[arg(long, hide = true, value_name = "PATH")]
    pub(crate) harness_set: Option<PathBuf>,
    /// Exit after running one Attempt.
    #[arg(long)]
    pub(crate) once: bool,
    /// Stay connected while an interrupted Attempt waits for an operator decision, instead of exiting.
    #[arg(long)]
    pub(crate) wait_for_recovery: bool,
}

/// One harness's arguments, as a host service's harness set names them.
#[derive(Parser)]
#[command(no_binary_name = true)]
struct HarnessArgs {
    #[command(flatten)]
    args: WorkerHostArgs,
}

#[derive(serde::Deserialize)]
struct HarnessSet {
    harnesses: Vec<Vec<String>>,
}

/// One harness, built from its arguments, and what its Worklet shares with its Workers.
struct Built {
    worker: WorkerOptions,
    /// The Worklet variables this harness's Workers inherit besides the basics.
    environment: Vec<String>,
    provider_credentials: BTreeMap<String, String>,
    credential_profiles: supertag_worker_host::CredentialProfiles,
    network_credentials: Vec<supertag_worker_host::egress::HostCredential>,
    workspaces: Vec<supertag_worker_host::WorkspaceMapping>,
    artifact_source: supertag_worker_host::ArtifactSourceConfig,
    artifact_directory: PathBuf,
    artifact_peers: supertag_worker_host::ArtifactPeers,
    volumes: BTreeMap<String, supertag_workspaces::artifact_volumes::FileVolume>,
    workspace_mounts: supertag_worker_host::WorkspaceMounts,
    catalogs: CatalogFiles,
}

/// Where one harness's catalogs come from, which its Worklet reads at start and on SIGHUP.
#[derive(Clone)]
struct CatalogFiles {
    harness: HarnessKind,
    skills: Option<PathBuf>,
    mcp: Option<PathBuf>,
}

impl CatalogFiles {
    /// The harness's Skill catalog, read and checked now.
    fn load_skills(&self) -> Result<supertag_worker_host::context::ContextCatalog> {
        use supertag_worker_host::context::{ContextCatalog, harness_loads_skills};
        // A harness that loads Skills gets the configured catalog, the Run's repository Skills,
        // and those of the user this host runs as.
        Ok(if harness_loads_skills(self.harness) {
            ContextCatalog::load(
                self.skills.as_deref(),
                std::env::var_os("HOME")
                    .filter(|home| !home.is_empty())
                    .map(PathBuf::from)
                    .as_deref(),
            )?
        } else {
            ContextCatalog::without_skills()
        })
    }
}

/// Reads the MCP catalog at `path`, at start and at each reload alike. A server that fails its
/// checks is left out and the others are offered. A file that cannot be read as a catalog leaves
/// `running` in use: the servers of the catalog read before, or none at start. Each returned
/// warning says what was left out and why.
fn load_mcp_catalog(
    path: Option<&std::path::Path>,
    running: Option<&supertag_worker_host::McpCatalog>,
) -> (supertag_worker_host::McpCatalog, Vec<String>) {
    let logins = supertag_worker_host::McpLoginStore::default_location().ok();
    match supertag_worker_host::McpCatalog::load(path, logins) {
        Ok(catalog) => {
            let warnings = catalog
                .skipped()
                .iter()
                .map(|server| {
                    format!(
                        "The Worker Host does not offer MCP server {}: {}",
                        server.name, server.reason
                    )
                })
                .collect();
            (catalog, warnings)
        }
        Err(error) => {
            let (catalog, keeps) = match running {
                Some(running) => (running.clone(), "keeps the MCP servers it runs"),
                None => (Default::default(), "offers no MCP servers"),
            };
            (
                catalog,
                vec![format!(
                    "The MCP catalog could not be read, and the Worker Host {keeps}: {error:#}"
                )],
            )
        }
    }
}

/// Reads every harness's catalogs: one Skill catalog each, and the one MCP catalog the host's
/// Claude Code harness takes, with [`load_mcp_catalog`]'s warnings. A Skill catalog that fails
/// its checks is an error.
fn load_catalogs(
    files: &[CatalogFiles],
    running: Option<&supertag_worker_host::McpCatalog>,
) -> Result<(supertag_worker_host::HostCatalogs, Vec<String>)> {
    let mut catalogs = supertag_worker_host::HostCatalogs::default();
    for harness in files {
        catalogs.skills.push(harness.load_skills()?);
    }
    let (mcp, warnings) = match files.iter().find_map(|harness| harness.mcp.as_deref()) {
        Some(path) => load_mcp_catalog(Some(path), running),
        None => (Default::default(), vec![]),
    };
    catalogs.mcp = mcp;
    Ok((catalogs, warnings))
}

/// Reads the catalogs again and hands them to the Worklet, unless a Skill catalog fails its
/// checks. Returns the MCP catalog's warnings.
fn reload_catalogs(
    files: &[CatalogFiles],
    worklet: &tokio::sync::watch::Sender<supertag_worker_host::HostCatalogs>,
) -> Result<Vec<String>> {
    let running = worklet.borrow().mcp.clone();
    let (catalogs, warnings) = load_catalogs(files, Some(&running))?;
    worklet.send_replace(catalogs);
    Ok(warnings)
}

/// How often the Worklet looks for an edited catalog.
const CATALOG_CHECK: Duration = Duration::from_secs(1);

/// What the catalog files and directories looked like: it changes when one is edited, replaced,
/// or removed, and when a Skill directory is added to or removed from a directory catalog.
type CatalogStamp = Vec<Option<(u64, u64, i64, i64, i64, i64, u64)>>;

fn catalog_stamp(files: &[CatalogFiles]) -> CatalogStamp {
    use std::os::unix::fs::MetadataExt;
    files
        .iter()
        .flat_map(|harness| [&harness.skills, &harness.mcp])
        .flatten()
        .map(|path| {
            std::fs::symlink_metadata(path).ok().map(|metadata| {
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.mtime(),
                    metadata.mtime_nsec(),
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                    metadata.size(),
                )
            })
        })
        .collect()
}

/// Reloads the catalogs when asked to, or when a file changed since the last look. Each change
/// is tried once: a catalog that fails its checks is reported once, until it changes again.
struct CatalogWatch {
    files: Vec<CatalogFiles>,
    seen: CatalogStamp,
}

impl CatalogWatch {
    /// Watches `files`, as they are now.
    fn new(files: Vec<CatalogFiles>) -> Self {
        let seen = catalog_stamp(&files);
        Self { files, seen }
    }

    /// Hands the Worklet the catalogs again if `forced` or a file changed: `None` when nothing
    /// was tried.
    fn check(
        &mut self,
        forced: bool,
        worklet: &tokio::sync::watch::Sender<supertag_worker_host::HostCatalogs>,
    ) -> Option<Result<Vec<String>>> {
        let now = catalog_stamp(&self.files);
        if !forced && now == self.seen {
            return None;
        }
        self.seen = now;
        Some(reload_catalogs(&self.files, worklet))
    }
}

/// Builds one harness from its arguments. A Worker (`worker`) reads no credential file and no
/// network credential: its Worklet assigns it the ones its Attempt may use.
async fn build(args: WorkerHostArgs, worker: bool) -> Result<Built> {
    let WorkerHostArgs {
        state_directory,
        adapter,
        workspace_mount_mappings,
        host_volumes,
        artifact_transfer_listen,
        artifact_directory,
        artifact_transfer_tls_cert,
        artifact_transfer_tls_key,
        artifact_peers,
        artifact_peer_ca_file,
        provider_credentials_file,
        modal_workspace_provider,
        modal_workspace_provider_arg,
        workspace_provider,
        workspace_provider_arg,
        workspace_provider_env,
        local_vm,
        local_vm_workspace_provider,
        local_vm_workspace_provider_arg,
        mcp_catalog,
        skill_catalog,
        attempt_timeout_seconds,
        ..
    } = args;
    // Keep provider keys out of the process environment: the Worklet reads them from a file, or
    // from its own environment when no file names them, and hands each Worker its own
    // harness's in its Assign. A Worker inherits none of them.
    let mut provider_credentials = match &provider_credentials_file {
        Some(path) if !worker => supertag_worker_host::read_provider_credentials(path)?,
        _ => Default::default(),
    };
    let provider_variables = adapter.provider_environment()?;
    if !worker {
        for &name in provider_variables {
            if supertag_worker_host::is_provider_secret(name)
                && !provider_credentials.contains_key(name)
                && let Some(value) = std::env::var(name).ok().filter(|value| !value.is_empty())
            {
                provider_credentials.insert(name.to_owned(), value);
            }
        }
    }
    let harness = adapter.harness_kind();
    ensure!(
        skill_catalog.is_none() || supertag_worker_host::context::harness_loads_skills(harness),
        "this Worker Host's selected harness does not load Skills"
    );
    let provider_model = adapter.provider_model();
    let mut execution_profile = adapter.execution_profile()?;
    // A Worker is assigned the one credential its Attempt runs with, never the profiles.
    let (credential_profiles, warnings) = supertag_worker_host::CredentialProfiles::load(
        adapter
            .credential_profiles()
            .filter(|_| !worker)
            .map(std::path::Path::to_path_buf),
        harness,
    )?;
    for warning in warnings {
        supertag_protocol::terminal_text::warn(&warning);
    }
    execution_profile.credential_profiles = credential_profiles.names().to_vec();
    // A Worker gets the values from its Worklet, for its Attempt only.
    let network_names = adapter.network_credentials()?;
    let network_credentials = network_names
        .clone()
        .into_iter()
        .filter(|_| !worker)
        .map(|(name, variable)| {
            let source = supertag_worker_host::egress::credential_source_variable(&name);
            let value = std::env::var(&source).with_context(|| {
                format!("set {source} to the value of network credential {name}")
            })?;
            supertag_worker_host::egress::HostCredential::new(&name, &variable, value)
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        network_names.is_empty()
            || harness == HarnessKind::Codex
            || modal_workspace_provider.is_some()
            || local_vm
            || local_vm_workspace_provider.is_some(),
        "network credentials are injected only for Codex, or through a Modal or local-vm Workspace's egress relay, in this release"
    );
    let workspaces = adapter.workspace_mappings()?;
    use supertag_worker_host::{ProviderAuthority, ProviderConfig};
    let mut remote_provider = if let Some(executable) = modal_workspace_provider {
        let required = |name| {
            let value = std::env::var(name)
                .with_context(|| format!("set {name} for the Modal Workspace provider"))?;
            ensure!(
                !value.trim().is_empty(),
                "set {name} for the Modal Workspace provider"
            );
            Ok::<_, anyhow::Error>(value)
        };
        Some(ProviderConfig {
            executable,
            arguments: modal_workspace_provider_arg,
            authority: ProviderAuthority::Modal {
                token_id: required("MODAL_TOKEN_ID")?,
                token_secret: required("MODAL_TOKEN_SECRET")?,
                app: required("SUPERTAG_MODAL_WORKSPACE_APP")?,
                endpoint: std::env::var("MODAL_SERVER_URL")
                    .unwrap_or_else(|_| "https://api.modal.com:443".into()),
                environment: std::env::var("SUPERTAG_MODAL_WORKSPACE_ENVIRONMENT")
                    .unwrap_or_else(|_| "main".into()),
                image: std::env::var("SUPERTAG_MODAL_WORKSPACE_IMAGE").ok(),
            },
            codex_version: None,
        })
    } else if let Some(executable) = workspace_provider {
        Some(ProviderConfig {
            executable,
            arguments: workspace_provider_arg,
            authority: ProviderAuthority::generic(&workspace_provider_env)?,
            codex_version: None,
        })
    } else if let Some(executable) = local_vm_workspace_provider {
        Some(ProviderConfig {
            executable,
            arguments: local_vm_workspace_provider_arg,
            authority: ProviderAuthority::local_vm(),
            codex_version: None,
        })
    } else if local_vm {
        let (executable, entry) = harness::local_vm_bridge()?;
        Some(ProviderConfig {
            executable,
            arguments: vec![entry.into_os_string()],
            authority: ProviderAuthority::local_vm(),
            codex_version: None,
        })
    } else {
        None
    };
    ensure!(
        remote_provider.is_none() || workspaces.iter().all(|mapping| mapping.setup.is_none()),
        "Workspace setup prepares local checkouts; remote Workspaces cannot use it"
    );
    if let Some(config) = remote_provider.as_mut() {
        ensure!(
            supertag_protocol::harness::has_anywhere(
                harness,
                supertag_protocol::harness::REMOTE_WORKSPACE
            ) && !workspaces.is_empty()
                && !execution_profile.allow_unsandboxed_commands,
            "remote Workspace placement requires Cursor, Claude Code, OpenCode, or Codex and a named Workspace without unsandboxed commands"
        );
        // Codex's exec-server in each sandbox must be exactly this host's Codex.
        if harness == HarnessKind::Codex {
            let version = adapter.codex_version()?;
            // local-vm builds its images itself, so it installs that Codex in each.
            if let ProviderAuthority::LocalVm { settings, .. } = &mut config.authority {
                settings.retain(|(name, _)| name != "SUPERTAG_LOCAL_VM_CODEX_VERSION");
                settings.push(("SUPERTAG_LOCAL_VM_CODEX_VERSION".into(), version.clone()));
            }
            config.codex_version = Some(version);
        }
        execution_profile.remote_file_workspace = true;
        execution_profile.declared_run_outputs = true;
        execution_profile.unverified_workspace_provider = remote_provider
            .as_ref()
            .is_some_and(|provider| !provider.verified());
        // Modal and local-vm carry the egress relay over their exec stream while the sandbox
        // has no network, DNS included (verified live 2026-11-17).
        execution_profile.remote_egress_relay = matches!(
            remote_provider.as_ref().map(|config| &config.authority),
            Some(ProviderAuthority::Modal { .. } | ProviderAuthority::LocalVm { .. })
        );
    }
    let (adapter, adapter_args) = adapter.launch(attempt_timeout_seconds)?;
    // MCP catalog tools serve Claude Code Runs execute on this host. Another harness on the same
    // Worker Host (a harness set) runs without the catalog rather than refusing it.
    ensure!(
        mcp_catalog.is_none() || (harness == HarnessKind::ClaudeCode && remote_provider.is_none()),
        "an MCP catalog serves local Claude Code Runs; give --mcp-catalog to the Claude Code harness only"
    );
    execution_profile.run_artifact_inputs =
        !workspaces.is_empty() && supertag_protocol::run_artifact_inputs::supports_harness(harness);
    let tls = match artifact_transfer_tls_cert.zip(artifact_transfer_tls_key) {
        Some((cert, key)) => Some(tonic::transport::Identity::from_pem(
            tokio::fs::read(cert)
                .await
                .context("read artifact listener certificate")?,
            tokio::fs::read(key)
                .await
                .context("read artifact listener private key")?,
        )),
        None => None,
    };
    let artifact_directory_root =
        artifact_directory.unwrap_or_else(|| state_directory.join("artifacts"));
    let artifact_source = Some(supertag_worker_host::ArtifactSourceConfig {
        directory: artifact_directory_root.clone(),
        listen: artifact_transfer_listen,
        tls,
    });
    let artifact_peer_ca = match artifact_peer_ca_file {
        Some(path) => Some(
            tokio::fs::read(path)
                .await
                .context("read artifact peer CA")?,
        ),
        None => None,
    };
    let artifact_peers =
        supertag_worker_host::ArtifactPeers::configure(artifact_peers, artifact_peer_ca)?;
    let workspace_mounts = workspace_mount_mappings
        .as_deref()
        .map(supertag_worker_host::WorkspaceMounts::load)
        .transpose()?
        .unwrap_or_default();
    execution_profile.workspace_mounts = workspace_mounts.capabilities();
    let host_volumes = volumes::host_mappings(
        host_volumes,
        &[state_directory.as_path(), artifact_directory_root.as_path()],
    )?;
    execution_profile.volumes = host_volumes
        .iter()
        .map(
            |(volume_id, mapping)| supertag_protocol::v2::VolumeMapping {
                volume_id: volume_id.clone(),
                source: mapping.source.clone(),
            },
        )
        .collect();
    // The Worklet variables this harness's Workers inherit: what its own configuration reads.
    let mut environment: Vec<String> = provider_variables
        .iter()
        .filter(|name| !supertag_worker_host::is_provider_secret(name))
        .map(|&name| name.to_owned())
        .collect();
    if let Some(provider) = &remote_provider {
        environment.extend(provider.authority.variables());
    }
    // A GitHub-hosted Skill catalog is fetched with the host's GitHub token, or else the
    // operator's own Git configuration.
    if skill_catalog.is_some() {
        environment.extend(["GITHUB_TOKEN".into(), "GIT_CONFIG_GLOBAL".into()]);
    }
    // A Workspace's own `.mcp.json` reads only `SUPERTAG_MCP_*` variables, and only the harnesses
    // that run MCP servers read it.
    if supertag_protocol::harness::has_anywhere(harness, supertag_protocol::harness::MCP_RUN) {
        environment.extend(
            std::env::vars_os()
                .filter_map(|(name, _)| name.into_string().ok())
                .filter(|name| name.starts_with(supertag_worker_host::MCP_VARIABLE_PREFIX)),
        );
    }
    environment.extend(workspace_mounts.variables().iter().cloned());
    environment.sort_unstable();
    environment.dedup();
    // What this lane supports here: the built-in harness's table narrowed by the lane's facts.
    // A custom adapter keeps what its operator declared.
    if harness != HarnessKind::Unspecified {
        execution_profile.capabilities = supertag_protocol::harness::lane_capabilities(
            harness,
            supertag_protocol::harness::Lane::of(&execution_profile),
        );
    }
    let worker = WorkerOptions {
        adapter_guardian: std::env::current_exe()?,
        adapter,
        adapter_args,
        harness,
        provider_model,
        execution_profile,
        attempt_timeout: Duration::from_secs(attempt_timeout_seconds),
        remote_provider,
    };
    Ok(Built {
        worker,
        environment,
        provider_credentials,
        credential_profiles,
        network_credentials,
        workspaces,
        artifact_source: artifact_source.context("artifact storage is unset")?,
        artifact_directory: artifact_directory_root,
        artifact_peers,
        volumes: host_volumes,
        workspace_mounts,
        catalogs: CatalogFiles {
            harness,
            skills: skill_catalog,
            mcp: mcp_catalog,
        },
    })
}

/// Keeps other processes of the same user from reading this process's memory or environment
/// through /proc or ptrace, on Linux. It closes accidental leaks; it is not a boundary against
/// commands run without a sandbox.
fn not_dumpable() -> Result<()> {
    #[cfg(target_os = "linux")]
    // SAFETY: prctl(PR_SET_DUMPABLE) takes integer arguments and changes only this
    // process's dumpable flag.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error()).context("mark this process non-dumpable");
    }
    Ok(())
}

/// This process's own arguments after its `worklet` command, which its Workers read too.
fn own_arguments() -> Vec<OsString> {
    let mut args = std::env::args_os().skip(1);
    for arg in args.by_ref() {
        if arg == "worklet" {
            break;
        }
    }
    args.collect()
}

/// The pool size a supervisor last wrote for this host, if any.
fn configured_concurrency(state: &std::path::Path) -> Option<u32> {
    let text = supertag_local_state::read_private(&state.join(CONCURRENCY_FILE)).ok()?;
    text.trim()
        .parse()
        .ok()
        .filter(|size| (1..=local_config::MAX_CONCURRENCY).contains(size))
}

/// `supertag worklet`: this Worker Host's Worklet, until a termination signal.
pub(crate) async fn run_worklet(args: WorkerHostArgs) -> Result<()> {
    not_dumpable()?;
    let control_plane = network::endpoint(args.control_plane.clone()).await?;
    let state_directory = args.state_directory.clone();
    let (labels, once, wait_for_recovery, concurrency) = (
        args.labels.clone(),
        args.once,
        args.wait_for_recovery,
        args.concurrency,
    );
    let program = std::env::current_exe()?;
    let mut sets = Vec::new();
    match args.harness_set.clone() {
        None => sets.push((own_arguments(), args)),
        Some(path) => {
            ensure!(
                !args.adapter.is_selected() && args.harness_limit.is_none(),
                "a Worker Host with a harness set takes its harnesses, and their limits, from that file"
            );
            let set: HarnessSet = serde_json::from_slice(
                &supertag_local_state::read_private(&path)
                    .context("read the Worker Host's harness set")?
                    .into_bytes(),
            )
            .context("parse the Worker Host's harness set")?;
            ensure!(
                !set.harnesses.is_empty(),
                "the harness set names no harness"
            );
            for arguments in set.harnesses {
                let arguments: Vec<OsString> = arguments.into_iter().map(OsString::from).collect();
                let parsed = HarnessArgs::try_parse_from(&arguments)
                    .map_err(|error| anyhow::anyhow!("{}", error.render()))?
                    .args;
                ensure!(
                    parsed.state_directory == state_directory
                        && parsed.control_plane == args.control_plane,
                    "every harness of a Worker Host runs under its state directory and Control Plane"
                );
                sets.push((arguments, parsed));
            }
        }
    }
    let mut harnesses = Vec::new();
    #[allow(clippy::type_complexity)]
    let mut shared: Option<(
        Vec<supertag_worker_host::WorkspaceMapping>,
        supertag_worker_host::ArtifactSourceConfig,
        supertag_worker_host::ArtifactPeers,
        BTreeMap<String, supertag_workspaces::artifact_volumes::FileVolume>,
        supertag_worker_host::WorkspaceMounts,
    )> = None;
    let mut catalog_files = Vec::new();
    for (arguments, args) in sets {
        let limit = args.harness_limit;
        let built = build(args, false).await?;
        ensure!(
            built.catalogs.mcp.is_none()
                || catalog_files
                    .iter()
                    .all(|files: &CatalogFiles| files.mcp.is_none()),
            "only one harness of a Worker Host takes --mcp-catalog"
        );
        catalog_files.push(built.catalogs.clone());
        let mut worker_args = vec![OsString::from("__worker")];
        worker_args.extend(arguments);
        harnesses.push(HarnessService {
            worker: built.worker,
            launch: WorkerLaunch {
                program: program.clone(),
                args: worker_args,
                environment: built.environment,
            },
            provider_credentials: built.provider_credentials,
            credential_profiles: built.credential_profiles,
            network_credentials: built.network_credentials,
            limit,
        });
        match &mut shared {
            None => {
                shared = Some((
                    built.workspaces,
                    built.artifact_source,
                    built.artifact_peers,
                    built.volumes,
                    built.workspace_mounts,
                ))
            }
            Some((workspaces, ..)) => {
                ensure!(
                    format!("{workspaces:?}") == format!("{:?}", built.workspaces),
                    "every harness of a Worker Host maps the same Workspaces"
                );
            }
        }
    }
    let (workspaces, artifact_source, artifact_peers, volumes, workspace_mounts) =
        shared.context("a Worker Host runs at least one harness")?;
    // Stamped before the first read, so an edit made while it reads is read again.
    let mut watch = CatalogWatch::new(catalog_files);
    // An MCP server that fails its checks is left out, and a catalog file that cannot be read
    // starts the host without MCP servers: neither stops the Worklet.
    let (loaded, warnings) = load_catalogs(&watch.files, None)?;
    for warning in warnings {
        supertag_protocol::terminal_text::warn(&warning);
    }
    let (reload, catalogs) = tokio::sync::watch::channel(loaded);
    let disk_space =
        supertag_worker_host::environment::DiskSpaceSource::Directory(state_directory.clone());
    // Test builds never hold a real sleep assertion unless a test supplies a fake one.
    #[cfg(not(feature = "test-fixtures"))]
    let keep_awake = supertag_worker_host::environment::KeepAwakeCommand::for_platform(
        std::env::consts::OS,
        std::process::id(),
    );
    #[cfg(feature = "test-fixtures")]
    let (keep_awake, disk_space) = crate::test_host_environment(disk_space)?;
    let (resize, pool_size) = tokio::sync::watch::channel(
        configured_concurrency(&state_directory).unwrap_or(concurrency),
    );
    let worklet = WorkletOptions {
        control_plane,
        token: std::env::var("SUPERTAG_HOST_TOKEN").ok(),
        state_directory: state_directory.clone(),
        wait_for_recovery,
        once,
        workspaces,
        artifact_source: Some(artifact_source),
        artifact_peers,
        volumes,
        workspace_mounts,
        catalogs,
        disk_space,
        keep_awake,
        labels,
        harnesses,
        concurrency: pool_size,
    };
    let token = CancellationToken::new();
    let shutdown = token.clone();
    let signal = tokio::spawn(async move {
        termination_signal().await;
        shutdown.cancel();
    });
    // A supervisor changing the host's `concurrency` writes the new size and sends SIGUSR1.
    let mut resizing =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())?;
    let resizer = tokio::spawn(async move {
        while resizing.recv().await.is_some() {
            if let Some(size) = configured_concurrency(&state_directory) {
                resize.send_replace(size);
            }
        }
    });
    // An edited catalog file is read again within a second, and SIGHUP reads them all again
    // at once. The Worklet runs the new catalogs for the Attempts that start from then on,
    // leaving out MCP servers that fail their checks as it does at start. A Skill catalog that
    // fails its checks, or an MCP catalog file that cannot be read, leaves the ones it runs.
    let mut reloading = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    let reloader = tokio::spawn(async move {
        let mut tick = tokio::time::interval(CATALOG_CHECK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let forced = tokio::select! {
                signal = reloading.recv() => match signal {
                    Some(()) => true,
                    None => return,
                },
                _ = tick.tick() => false,
            };
            match watch.check(forced, &reload) {
                None => {}
                Some(Ok(warnings)) => {
                    for warning in warnings {
                        supertag_protocol::terminal_text::warn(&warning);
                    }
                    outln!("Reloaded the host catalogs.");
                }
                Some(Err(error)) => supertag_protocol::terminal_text::warn(&format!(
                    "The host catalogs were not reloaded, and the Worker Host keeps the ones it runs: {error:#}"
                )),
            }
        }
    });
    let result = supertag_worker_host::run(worklet, token, || outln!("ready")).await;
    signal.abort();
    resizer.abort();
    reloader.abort();
    result
}

/// `supertag __worker`: one Attempt its Worklet assigns, read from descriptor 3.
pub(crate) async fn run_worker(args: WorkerHostArgs) -> Result<()> {
    // Before anything that can start a process, such as `codex --version` below.
    supertag_worker_host::protect_worker_channel()?;
    not_dumpable()?;
    let built = build(args, true).await?;
    supertag_worker_host::run_worker(supertag_worker_host::WorkerProcessOptions {
        worker: built.worker,
        // The data endpoint its Assign names, dialed as the Worklet dials its Control Plane.
        data_dialer: std::sync::Arc::new(|url| Box::pin(network::endpoint(url))),
        workspaces: built.workspaces,
        artifact_directory: built.artifact_directory,
        artifact_peers: built.artifact_peers,
        volumes: built.volumes,
        workspace_mounts: built.workspace_mounts,
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn write_private(path: &std::path::Path, text: &str) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn servers(
        catalogs: &tokio::sync::watch::Sender<supertag_worker_host::HostCatalogs>,
    ) -> Vec<String> {
        catalogs
            .borrow()
            .mcp
            .capabilities()
            .into_iter()
            .map(|server| server.name)
            .collect()
    }

    /// A reload hands the Worklet the catalogs it read, leaving out MCP servers that fail their
    /// checks. An MCP catalog file that cannot be read keeps the MCP servers it runs; a Skill
    /// catalog that fails its checks keeps both catalogs.
    #[test]
    fn a_reload_swaps_valid_catalogs_and_keeps_the_running_ones_otherwise() {
        let directory = tempfile::tempdir().unwrap();
        let skills = directory.path().join("skills");
        std::fs::create_dir_all(skills.join("release")).unwrap();
        let mcp = directory.path().join("mcp.json");
        let catalog = |names: &[&str]| {
            let servers: Vec<_> = names
                .iter()
                .map(|name| serde_json::json!({"name": name, "command": ["/bin/cat"]}))
                .collect();
            serde_json::json!({"version": 1, "servers": servers}).to_string()
        };
        write_private(&mcp, &catalog(&["one"]));
        let files = [CatalogFiles {
            harness: HarnessKind::ClaudeCode,
            skills: Some(skills.clone()),
            mcp: Some(mcp.clone()),
        }];
        let (loaded, warnings) = load_catalogs(&files, None).unwrap();
        assert!(warnings.is_empty());
        let (worklet, _) = tokio::sync::watch::channel(loaded);
        assert_eq!(servers(&worklet), ["one"]);
        assert_eq!(worklet.borrow().skills.len(), 1);

        write_private(&mcp, &catalog(&["one", "two"]));
        assert!(reload_catalogs(&files, &worklet).unwrap().is_empty());
        assert_eq!(servers(&worklet), ["one", "two"]);

        write_private(&mcp, "{\"version\": 1, \"servers\": [");
        let warnings = reload_catalogs(&files, &worklet).unwrap();
        assert!(
            warnings[0].contains("keeps the MCP servers it runs"),
            "{warnings:?}"
        );
        assert_eq!(servers(&worklet), ["one", "two"]);

        // A Skill catalog that fails its checks keeps both catalogs, even a valid MCP one.
        write_private(&mcp, &catalog(&["three"]));
        std::os::unix::fs::symlink(directory.path(), skills.join("link")).unwrap();
        assert!(reload_catalogs(&files, &worklet).is_err());
        assert_eq!(servers(&worklet), ["one", "two"]);

        std::fs::remove_file(skills.join("link")).unwrap();
        reload_catalogs(&files, &worklet).unwrap();
        assert_eq!(servers(&worklet), ["three"]);
    }

    /// Without SIGHUP, the Worklet reloads the catalogs when a file changes: an edited MCP
    /// catalog, or a Skill added to a directory catalog. A file that fails its checks is tried,
    /// and reported, once until it changes again.
    #[test]
    fn an_edited_catalog_is_reloaded_without_a_signal() {
        let directory = tempfile::tempdir().unwrap();
        let skills = directory.path().join("skills");
        std::fs::create_dir_all(skills.join("release")).unwrap();
        let mcp = directory.path().join("mcp.json");
        let catalog = |name: &str| {
            serde_json::json!({"version": 1, "servers": [{"name": name, "command": ["/bin/cat"]}]})
                .to_string()
        };
        write_private(&mcp, &catalog("one"));
        let mut watch = CatalogWatch::new(vec![CatalogFiles {
            harness: HarnessKind::ClaudeCode,
            skills: Some(skills.clone()),
            mcp: Some(mcp.clone()),
        }]);
        let (worklet, _) =
            tokio::sync::watch::channel(load_catalogs(&watch.files, None).unwrap().0);
        assert!(watch.check(false, &worklet).is_none());
        let warned = |checked: Option<Result<Vec<String>>>| match checked {
            Some(Ok(warnings)) => !warnings.is_empty(),
            other => panic!("expected a reload, got {:?}", other.map(|r| r.is_ok())),
        };

        write_private(&mcp, &catalog("second"));
        assert!(!warned(watch.check(false, &worklet)));
        assert_eq!(servers(&worklet), ["second"]);
        assert!(watch.check(false, &worklet).is_none());

        write_private(&mcp, "{\"version\": 1, \"servers\": [");
        assert!(warned(watch.check(false, &worklet)));
        assert!(watch.check(false, &worklet).is_none());
        assert_eq!(servers(&worklet), ["second"]);
        // SIGHUP tries it again even though nothing changed.
        assert!(warned(watch.check(true, &worklet)));

        write_private(&mcp, &catalog("third"));
        assert!(!warned(watch.check(false, &worklet)));
        assert_eq!(servers(&worklet), ["third"]);

        // A new Skill in the directory catalog is noticed too.
        std::fs::create_dir(skills.join("review")).unwrap();
        assert!(!warned(watch.check(false, &worklet)));
        assert!(watch.check(false, &worklet).is_none());
    }

    /// One MCP server that fails its checks, such as one that reads a reserved SUPERTAG_*
    /// variable, is left out with a warning naming it, at start and at a reload alike; the other
    /// servers are offered. A catalog file that cannot be read at start offers none, and the
    /// Worklet still starts.
    #[test]
    fn an_invalid_mcp_server_is_skipped_at_start_and_at_reload() {
        let directory = tempfile::tempdir().unwrap();
        let mcp = directory.path().join("mcp.json");
        let catalog = serde_json::json!({"version": 1, "servers": [
            {"name": "slack", "command": ["slack-mcp"],
                "env": {"SLACK_TOKEN": "SUPERTAG_MCP_SLACK_TOKEN"}},
            {"name": "db", "command": ["/bin/cat"]}
        ]})
        .to_string();
        let files = [CatalogFiles {
            harness: HarnessKind::ClaudeCode,
            skills: None,
            mcp: Some(mcp.clone()),
        }];

        write_private(&mcp, "not a catalog");
        let (loaded, warnings) = load_catalogs(&files, None).unwrap();
        assert!(loaded.mcp.capabilities().is_empty());
        assert!(
            warnings[0].contains("offers no MCP servers"),
            "{warnings:?}"
        );
        let (worklet, _) = tokio::sync::watch::channel(loaded);

        write_private(&mcp, &catalog);
        let (started, at_start) = load_catalogs(&files, None).unwrap();
        let at_reload = reload_catalogs(&files, &worklet).unwrap();
        assert_eq!(at_start, at_reload);
        assert_eq!(at_start.len(), 1);
        assert!(
            at_start[0].starts_with("The Worker Host does not offer MCP server slack: ")
                && at_start[0].contains("SUPERTAG_*"),
            "{at_start:?}"
        );
        assert_eq!(servers(&worklet), ["db"]);
        assert_eq!(
            started
                .mcp
                .capabilities()
                .into_iter()
                .map(|server| server.name)
                .collect::<Vec<_>>(),
            ["db"]
        );
    }
}
