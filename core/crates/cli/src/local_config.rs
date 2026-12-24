//! Bounded local process configuration. Credentials are references, never rendered values.
mod environment;
pub mod surfaces;

use crate::harness::AdapterOptions;
use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
pub use environment::{Environment, UNIT_VARIABLES};
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::OpenOptions,
    io::Read,
    net::SocketAddr,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_PROVISION_SOURCES: usize = 256;
#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    #[default]
    No,
    UnlessStopped,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(default = "version")]
    version: u32,
    #[serde(default = "instance")]
    name: String,
    services: BTreeMap<String, Service>,
    #[serde(default)]
    secrets: BTreeMap<String, Secret>,
    #[serde(default)]
    surfaces: BTreeMap<String, surfaces::Surface>,
    /// Install new releases on their own; see [`Updates`].
    #[serde(default)]
    updates: Option<UpdatesSpec>,
}
/// `updates: { verify: COMMAND }`: the supervisor installs each new release once COMMAND passes
/// on it, when no Attempt is running.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatesSpec {
    verify: String,
}
fn version() -> u32 {
    1
}
fn instance() -> String {
    "supertag".into()
}
// Parsed once from the file and taken apart at once, so the larger host variant costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
enum Service {
    ControlPlane {
        #[serde(default)]
        ports: Vec<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        credentials: Option<String>,
        #[serde(default)]
        restart: Restart,
        #[serde(default)]
        provision: Vec<ProvisionEntry>,
        /// Where the operator hears about Inbox items; `desktop` when unset.
        #[serde(default)]
        notify: Option<Notify>,
        /// A PostgreSQL database for the Control Plane instead of the state directory's SQLite file.
        #[serde(default)]
        database: Option<DatabaseSection>,
        /// Service logging; only `audit` is configurable.
        #[serde(default)]
        logging: Option<Logging>,
        /// Where the organization keeps Attempt traces: `database`, `host`, or
        /// `{volume: NAME}`.
        #[serde(default)]
        traces: Option<Traces>,
        /// The IANA time zone Schedules read times in when they name none, such as
        /// `Europe/Berlin`; the machine's zone when unset.
        #[serde(default, rename = "time-zone")]
        time_zone: Option<String>,
        /// How many seconds a running Attempt's Worker Host may be out of touch, beyond the
        /// 30 second lease, before the Attempt counts as lost; 300 when unset.
        #[serde(default, rename = "partition-grace-seconds")]
        partition_grace_seconds: Option<u64>,
    },
    Host {
        #[serde(default, rename = "control-plane")]
        control_plane: Option<String>,
        #[serde(default, rename = "auth-key")]
        auth_key: Option<String>,
        /// The secret holding an Operator Token for the remote Control Plane: with it, this
        /// machine merges and checks the host's Sessions into its Workspaces' `land` branches.
        #[serde(default, rename = "operator-token")]
        operator_token: Option<String>,
        #[serde(default)]
        harnesses: Vec<String>,
        #[serde(default)]
        adapter: Option<PathBuf>,
        #[serde(default, rename = "adapter-args")]
        adapter_args: Vec<String>,
        /// The function and convenience capabilities the adapter supports, such as `live-input`.
        #[serde(default, rename = "adapter-capabilities")]
        adapter_capabilities: Vec<String>,
        #[serde(default)]
        models: BTreeMap<String, Models>,
        #[serde(default)]
        workspaces: BTreeMap<String, WorkspaceMapping>,
        #[serde(default)]
        skills: Option<PathBuf>,
        /// A PEM file of the certificate authority this host trusts for its Control Plane.
        #[serde(default, rename = "control-plane-ca")]
        control_plane_ca: Option<PathBuf>,
        #[serde(default, rename = "allow-unsandboxed-commands")]
        unsandboxed: Vec<String>,
        #[serde(default, rename = "sandbox-commands")]
        sandboxed: Vec<String>,
        /// OpenCode's auth file, by path: the host's OpenCode Runs read their provider's API key
        /// from it. Only the path is configured; the file stays where it is.
        #[serde(default, rename = "opencode-auth-file")]
        opencode_auth_file: Option<PathBuf>,
        /// The file of credential profiles the host's Claude Code lane offers, by path: names of
        /// other provider accounts, the private files holding their credentials, and the Tags each
        /// may serve.
        #[serde(default, rename = "credential-profiles")]
        credential_profiles: Option<PathBuf>,
        #[serde(default)]
        restart: Restart,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default)]
        concurrency: Option<u32>,
        /// At most this many Attempts of a harness at once, by harness, within
        /// `concurrency`. A harness it doesn't name may use the whole pool.
        #[serde(default, rename = "harness-limits")]
        harness_limits: BTreeMap<String, u32>,
        #[serde(default, rename = "attempt-timeout-seconds")]
        attempt_timeout_seconds: Option<u64>,
        /// Placement labels a Tag's `runsOn` can select, such as `gpu`.
        #[serde(default)]
        labels: Vec<String>,
        /// Credentials the Codex egress proxy injects for Runs whose network scope names them.
        #[serde(default, rename = "network-credentials")]
        network_credentials: BTreeMap<String, NetworkCredential>,
        /// File Volumes this host maps, by Volume ID. The host writes the work of Tags that keep
        /// it there directly.
        #[serde(default)]
        volumes: BTreeMap<String, PathBuf>,
        /// Where Runs' commands and file tools run: `local-vm` runs them in a container on this
        /// machine's Docker; unset runs them on the host itself.
        #[serde(default)]
        environment: Option<String>,
    },
}
/// `network-credentials.NAME`: the named secret holding the value, and the variable the sandbox
/// sees holding a placeholder.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NetworkCredential {
    secret: String,
    environment: String,
}
/// `logging.audit`: where audit entries also go, besides the database: `stderr` or a JSON-lines
/// file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Logging {
    #[serde(default)]
    audit: Option<String>,
}
/// `traces`: `database` or `host`, or `{volume: NAME}` for a registered Volume.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Traces {
    Named(String),
    Volume { volume: String },
}
impl Traces {
    /// The Control Plane's `--traces` value.
    fn setting(&self) -> Result<String> {
        let setting = match self {
            Self::Named(name) if name == "database" || name == "host" => name.clone(),
            Self::Named(name) => {
                bail!("traces must be database, host, or {{volume: NAME}}, not {name:?}")
            }
            Self::Volume { volume } => format!("volume={volume}"),
        };
        supertag_protocol::traces::parse_store(&setting).map_err(anyhow::Error::msg)?;
        Ok(setting)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DatabaseSection {
    url: String,
    /// A named secret holding the password, so the URL carries none.
    #[serde(default)]
    password: Option<String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum ProvisionEntry {
    File(PathBuf),
    Inline(serde_json::Value),
}
/// A Workspace's local repository: a path, or a path and where Session changes land; or
/// `{remote: true}`, a remote Workspace the host reads from and pushes to its git server.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum WorkspaceMapping {
    Path(PathBuf),
    Detailed {
        path: PathBuf,
        #[serde(default)]
        land: Option<Land>,
        /// Shell command that prepares each new Run checkout; see `--workspace-setup`.
        #[serde(default)]
        setup: Option<String>,
        /// Command that must pass on a Session's merge before `land.merge`'s branch moves to it.
        #[serde(default)]
        check: Option<WorkspaceCheck>,
        /// The mascc that is told of each Run checkout, of Claude Code's tool calls in it, and
        /// of each Session this machine merges.
        #[serde(default)]
        mascc: Option<MasccSetting>,
    },
    Remote {
        remote: bool,
        /// The mascc this host attaches each Run checkout to and, with the Workspace resource's
        /// `mascc`, exchanges its records with the other Worker Hosts through the remote.
        #[serde(default)]
        mascc: Option<MasccSetting>,
    },
}
/// A Workspace mapping's `mascc`: `true` for the mascc released beside this supertag, `false`
/// for none, or the absolute path of another mascc executable.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum MasccSetting {
    Bundled(bool),
    Path(PathBuf),
}
impl MasccSetting {
    /// The checked executable this setting names, for the running supertag; none for `false`.
    fn executable(&self) -> Result<Option<PathBuf>> {
        self.executable_beside(|| {
            std::env::current_exe()?
                .canonicalize()
                .context("resolve the running supertag")
        })
    }
    /// As [`Self::executable`], with `supertag` locating the running supertag executable.
    fn executable_beside(
        &self,
        supertag: impl FnOnce() -> Result<PathBuf>,
    ) -> Result<Option<PathBuf>> {
        match self {
            Self::Bundled(false) => Ok(None),
            Self::Bundled(true) => {
                // A release keeps mascc beside supertag, where its installer unpacks both.
                let bundled = supertag()?.with_file_name("mascc");
                supertag_workspaces::mascc::validate(&bundled).with_context(|| {
                    format!(
                        "mascc: true uses the mascc beside supertag, {}; install SuperTag from a release, or give mascc an absolute path",
                        bundled.display()
                    )
                })?;
                Ok(Some(bundled))
            }
            Self::Path(path) => {
                supertag_workspaces::mascc::validate(path)?;
                Ok(Some(path.clone()))
            }
        }
    }
}
/// A local Workspace's landing check: `{command, timeout-seconds}`.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceCheck {
    command: String,
    #[serde(default, rename = "timeout-seconds")]
    timeout_seconds: Option<u64>,
}
/// Where a local Workspace's Session changes land: `local` (the default) imports each
/// delivered Run into the repository as its Session branch; `patch` leaves the repository
/// alone, and the patch and bundle stay downloadable; `{push: REMOTE}` also pushes each
/// Session branch to that remote; `{merge: BRANCH}` merges a Session into that local branch
/// once its work is reported done, and with `push` pushes it.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Land {
    Mode(LandMode),
    Remote {
        #[serde(default)]
        merge: Option<String>,
        #[serde(default)]
        push: Option<String>,
    },
}
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum LandMode {
    Local,
    Patch,
}
impl WorkspaceMapping {
    /// A local Workspace's path, `land`, setup, check, and mascc; `None` for a remote Workspace.
    #[allow(clippy::type_complexity)]
    fn parts(
        &self,
    ) -> Option<(
        &Path,
        Option<&Land>,
        Option<&str>,
        Option<&WorkspaceCheck>,
        Option<&MasccSetting>,
    )> {
        match self {
            Self::Path(path) => Some((path, None, None, None, None)),
            Self::Detailed {
                path,
                land,
                setup,
                check,
                mascc,
            } => Some((
                path,
                land.as_ref(),
                setup.as_deref(),
                check.as_ref(),
                mascc.as_ref(),
            )),
            Self::Remote { .. } => None,
        }
    }
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Notify {
    One(String),
    Many(Vec<String>),
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Models {
    One(String),
    Many(Vec<String>),
}
#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub enum Secret {
    Environment(EnvironmentSecret),
    File(FileSecret),
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentSecret {
    environment: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSecret {
    file: PathBuf,
}

pub struct Config {
    /// The file's `name`, which labels its service unit.
    pub name: String,
    /// The file this configuration came from.
    pub path: PathBuf,
    /// SHA-256 of the file, so `supertag up` can leave an unchanged supervisor alone.
    pub digest: String,
    /// SHA-256 of the resolved configuration without its hosts: the Control Plane, the Gateway
    /// and the file-wide settings. When it is unchanged, `supertag up` starts, stops and restarts
    /// single hosts instead of restarting everything.
    pub plane_digest: String,
    /// SHA-256 of each host's resolved settings without its `concurrency`, by name: `supertag up`
    /// restarts only a host whose digest changed, and resizes one whose `concurrency` did.
    pub host_digests: BTreeMap<String, String>,
    /// Some service sets `restart: unless-stopped`, so `up` installs a per-user service unit.
    pub service_unit: bool,
    pub plane: Option<Plane>,
    pub hosts: Vec<Host>,
    /// `env_file` values behind the process environment, read only by the supervisor.
    pub environment: Environment,
    /// `${VAR}` references this shell's environment resolved.
    pub shell_variables: BTreeSet<String>,
    /// Surface Accounts the local Gateway connects; see `supertag setup surface`.
    pub surfaces: BTreeMap<String, surfaces::Surface>,
    /// Automatic updates, when the file asks for them.
    pub updates: Option<Updates>,
}
/// The supervisor installs each new release with `supertag update --wait --verify COMMAND`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Updates {
    /// Must pass on a new release before the services switch to it.
    pub verify: String,
}
pub struct Plane {
    pub listen: SocketAddr,
    pub provision: Vec<crate::manifests::ProvisionSource>,
    pub notify: Notifications,
    /// The Control Plane's `--audit-log`: `stderr` or an absolute file path.
    pub audit_log: Option<String>,
    /// The Control Plane's `--traces`, when set: `database`, `host`, or `volume=NAME`.
    pub traces: Option<String>,
    pub database: Option<Database>,
    /// The Control Plane's time zone for Schedules, when set.
    pub time_zone: Option<String>,
    /// The Control Plane's partition grace in seconds, when set.
    pub partition_grace_seconds: Option<u64>,
}
/// The control-plane service's `database`: a PostgreSQL URL without a password, and the
/// named secret that holds the password.
pub struct Database {
    pub url: String,
    pub password: Option<Secret>,
}
/// Why a local Control Plane database URL is unusable, without echoing it.
pub fn check_database_url(url: &str) -> Result<()> {
    let parsed = url::Url::parse(url).map_err(|_| anyhow::anyhow!("database URL is invalid"))?;
    ensure!(
        matches!(parsed.scheme(), "postgres" | "postgresql") && parsed.host().is_some(),
        "database URL must be a postgresql:// URL"
    );
    ensure!(
        parsed.password().is_none(),
        "database URL must not contain a password; name a secret in database.password instead"
    );
    Ok(())
}
/// The Gateway's `--notify` destinations and the named secrets their webhooks send.
#[derive(Clone, Default)]
pub struct Notifications {
    pub destinations: Vec<String>,
    pub secrets: BTreeMap<String, Secret>,
}
impl Notifications {
    /// The Gateway's `--notify` values and `SUPERTAG_NOTIFY_SECRET_<NAME>` environment. A
    /// missing secret fails only its own destination when it sends.
    pub fn resolve(&self, environment: &Environment) -> (Vec<String>, Vec<(String, String)>) {
        let secrets = self
            .secrets
            .iter()
            .filter_map(|(name, secret)| {
                let value = secret.read(environment).ok()?;
                Some((crate::notify_secret_variable(name), value))
            })
            .collect();
        (self.destinations.clone(), secrets)
    }
}
#[derive(Clone)]
pub struct Host {
    pub name: String,
    pub control_plane: Option<String>,
    pub key: Option<Secret>,
    /// A remote host's Operator Token, with which this machine lands its Sessions.
    pub operator_token: Option<Secret>,
    /// One entry per configured harness, or the single protocol adapter.
    pub harnesses: Vec<AdapterOptions>,
    /// Each harness's own limit within `concurrency`, in the order of `harnesses`.
    pub harness_limits: Vec<Option<u32>>,
    /// Attempts the host runs at once across its harnesses: the size of its Worker pool.
    pub concurrency: u32,
    /// Seconds each Attempt may run before the host stops it.
    pub attempt_timeout_seconds: u64,
    /// Declared placement labels, as written; the Host reports them with its presence.
    pub labels: Vec<String>,
    pub skills: Option<PathBuf>,
    /// `control-plane-ca`: the CA this host trusts for its Control Plane, in place of
    /// `SUPERTAG_SERVER_CA_FILE`.
    pub control_plane_ca: Option<PathBuf>,
    pub restart: Restart,
    /// Network credentials by name, with the secret holding each value. Only Codex lanes get them.
    pub network_credentials: Vec<(String, Secret)>,
    /// File Volumes this host maps, by Volume ID.
    pub volumes: BTreeMap<String, PathBuf>,
    /// Repositories, by Workspace ID, that receive each delivered Run as its Session branch.
    /// A Host of this file's own Control Plane has them, and the supervisor imports with the local
    /// operator credential; a remote Host has them with its `operator-token`.
    pub session_branches: crate::delivery_branches::Repositories,
    /// Remote Workspaces this Host of the file's own Control Plane serves, which `supertag up`
    /// checks exist there.
    pub remote_workspaces: Vec<String>,
    /// `environment: local-vm`: every lane runs Runs in a container on this machine.
    pub local_vm: bool,
}
/// The largest concurrency a Worker Host may declare: Attempts at once across its harnesses.
pub const MAX_CONCURRENCY: u32 = 16;
/// An Attempt may run for 60 minutes unless its host service says otherwise.
pub const DEFAULT_ATTEMPT_TIMEOUT_SECONDS: u64 = 60 * 60;
/// The longest Attempt time limit a host service may declare: one day.
pub const MAX_ATTEMPT_TIMEOUT_SECONDS: u64 = 24 * 60 * 60;
/// Distinct built-in harnesses one named Host may serve.
const MAX_HARNESSES: usize = 5;
#[derive(Parser)]
struct AdapterArguments {
    #[command(flatten)]
    adapter: AdapterOptions,
}

pub use supertag_local_state::state_directory;

pub fn load(file: Option<PathBuf>, state: &Path) -> Result<Option<Config>> {
    let explicit = file.is_some();
    let mut path = file.unwrap_or_else(|| state.join("supertag.yaml"));
    if path.is_dir() {
        path = path.join("supertag.yaml");
    }
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if !explicit && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("read local services file"),
    };
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file(),
        "local services configuration must be a regular file"
    );
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "local services file exceeds 1 MiB"
    );
    let base = path
        .canonicalize()?
        .parent()
        .context("configuration directory missing")?
        .to_owned();
    let shell = RefCell::new(BTreeSet::new());
    let mut config = parse(&bytes, &base, |name| {
        let value = std::env::var(name).ok();
        if value.is_some() {
            shell.borrow_mut().insert(name.to_owned());
        }
        value
    })?;
    config.shell_variables = shell.into_inner();
    config.path = path.canonicalize()?;
    config.digest = crate::lifecycle::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    if config
        .plane
        .as_ref()
        .is_some_and(|plane| !plane.provision.is_empty())
    {
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o022 == 0,
            "provisioning configuration must be owned by this user and not writable by others"
        );
    }
    Ok(Some(config))
}
/// The environment a configuration in `state` without an `env_file` would read: `state/.env`.
pub fn default_environment(state: &Path) -> Result<Environment> {
    environment::resolve(&mut serde_json::json!({}), state, |_| None)
}
/// The document after `env_file` loading and interpolation, without `x-` keys.
fn resolved(
    bytes: &[u8],
    base: &Path,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<(serde_json::Value, Environment)> {
    let options = serde_saphyr::options! {budget:serde_saphyr::budget!{max_documents:1,max_depth:24,max_nodes:10000,max_total_scalar_bytes:MAX_BYTES}};
    // Do not echo YAML parse input: a mistaken inline secret must not reach logs.
    let mut value: serde_json::Value = serde_saphyr::from_slice_with_options(bytes, options)
        .map_err(|_| anyhow::anyhow!("invalid or unsupported local service configuration"))?;
    let environment = environment::resolve(&mut value, base, lookup)?;
    if let Some(object) = value.as_object_mut() {
        // Top-level x-* keys hold YAML anchors and are otherwise ignored.
        object.retain(|key, _| !key.starts_with("x-"));
    }
    Ok((value, environment))
}
fn digest_of(value: &serde_json::Value) -> String {
    crate::lifecycle::hex(&<sha2::Sha256 as sha2::Digest>::digest(
        value.to_string().as_bytes(),
    ))
}

/// The digest of a resolved configuration without its hosts, and each host's digest without its
/// `concurrency`. Only digests are kept, never the resolved values, which may hold secrets.
fn settings_digests(value: &serde_json::Value) -> (String, BTreeMap<String, String>) {
    let mut plane = value.clone();
    let mut hosts = BTreeMap::new();
    if let Some(services) = plane
        .get_mut("services")
        .and_then(serde_json::Value::as_object_mut)
    {
        services.retain(|name, service| {
            if service.get("type").and_then(serde_json::Value::as_str) != Some("host") {
                return true;
            }
            let mut service = service.clone();
            if let Some(object) = service.as_object_mut() {
                object.remove("concurrency");
            }
            hosts.insert(name.clone(), digest_of(&service));
            false
        });
    }
    (digest_of(&plane), hosts)
}

pub(crate) fn parse(
    bytes: &[u8],
    base: &Path,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<Config> {
    let invalid = || anyhow::anyhow!("invalid or unsupported local service configuration");
    let (value, environment) = resolved(bytes, base, lookup)?;
    let (plane_digest, host_digests) = settings_digests(&value);
    // Interpolated values may be secrets, so deserialization errors stay generic too.
    let document: Document = serde_json::from_value(value).map_err(|_| invalid())?;
    ensure!(
        document.version == 1,
        "local configuration version must be 1"
    );
    identifier(&document.name)?;
    ensure!(
        !document.services.is_empty() && document.services.len() <= 33,
        "configure one to 33 services"
    );
    let mut plane = None;
    let mut plane_name = None;
    for (name, service) in &document.services {
        resource_name(name)?;
        if let Service::ControlPlane {
            ports,
            url,
            credentials,
            restart,
            provision,
            notify,
            database,
            logging,
            traces,
            time_zone,
            partition_grace_seconds,
        } = service
        {
            ensure!(plane.is_none(), "configure at most one local Control Plane");
            ensure!(
                credentials.as_deref().is_none_or(|s| s == "file"),
                "local supervisor supports file credentials only"
            );
            // The supervisor stops when its Control Plane exits; `unless-stopped` asks for a
            // per-user service unit that starts the supervisor again.
            let _ = restart;
            ensure!(
                ports.len() <= 1,
                "configure one public Control Plane listener"
            );
            let port = ports
                .first()
                .map(String::as_str)
                .unwrap_or("127.0.0.1:3434");
            let listen = if let Ok(port) = port.parse::<u16>() {
                SocketAddr::from(([127, 0, 0, 1], port))
            } else {
                port.parse::<SocketAddr>()
                    .context("invalid Control Plane listener")?
            };
            ensure!(
                listen.ip().is_loopback(),
                "local Control Plane listener must be loopback"
            );
            if let Some(url) = url {
                ensure!(
                    url.trim_end_matches('/') == format!("http://{listen}"),
                    "local Control Plane URL must match its listener"
                );
            }
            ensure!(
                provision.len() <= MAX_PROVISION_SOURCES,
                "configure at most 256 provisioning sources"
            );
            let mut sources = Vec::new();
            for source in provision {
                match source {
                    ProvisionEntry::File(path) => {
                        sources.extend(provision_files(base, path)?);
                    }
                    ProvisionEntry::Inline(value) => {
                        ensure!(
                            value.is_object(),
                            "inline provision entries must be resource objects"
                        );
                        sources.push(crate::manifests::ProvisionSource::Inline(value.clone()));
                    }
                }
                ensure!(
                    sources.len() <= MAX_PROVISION_SOURCES,
                    "configure at most 256 provisioning sources"
                );
            }
            let destinations = match notify {
                None => vec![],
                Some(Notify::One(value)) => vec![value.clone()],
                Some(Notify::Many(values)) => values.clone(),
            };
            // Refuse an invalid destination now; errors never echo a webhook URL.
            let parsed = supertag_gateway::notifications::parse_destinations(
                &destinations,
                crate::notify_loopback_http(),
            )?;
            let mut secrets = BTreeMap::new();
            for name in parsed.iter().filter_map(|d| d.secret_name.as_ref()) {
                let secret = document.secrets.get(name).with_context(|| {
                    format!("notify webhook secret {name} is not a named secret")
                })?;
                let mut secret = secret.clone();
                if let Secret::File(source) = &mut secret {
                    source.file = resolve_path(base, &source.file)?;
                }
                secrets.insert(name.clone(), secret);
            }
            let database = match database {
                None => None,
                Some(section) => {
                    let url = section.url.trim().to_owned();
                    check_database_url(&url)?;
                    let password = match &section.password {
                        None => None,
                        Some(name) => {
                            let mut secret = document
                                .secrets
                                .get(name)
                                .with_context(|| {
                                    format!("database password {name} is not a named secret")
                                })?
                                .clone();
                            if let Secret::File(source) = &mut secret {
                                source.file = resolve_path(base, &source.file)?;
                            }
                            Some(secret)
                        }
                    };
                    Some(Database { url, password })
                }
            };
            let audit_log = logging
                .as_ref()
                .and_then(|logging| logging.audit.as_ref())
                .map(|value| {
                    anyhow::Ok(if value == "stderr" {
                        value.clone()
                    } else {
                        resolve_path(base, Path::new(value))?
                            .to_str()
                            .context("logging.audit path must be UTF-8")?
                            .to_owned()
                    })
                })
                .transpose()?;
            plane = Some(Plane {
                listen,
                audit_log,
                traces: traces.as_ref().map(Traces::setting).transpose()?,
                provision: sources,
                notify: Notifications {
                    destinations,
                    secrets,
                },
                database,
                time_zone: time_zone.clone(),
                partition_grace_seconds: *partition_grace_seconds,
            });
            plane_name = Some(name.clone());
        }
    }
    let service_unit = document.services.values().any(|service| {
        matches!(
            service,
            Service::ControlPlane {
                restart: Restart::UnlessStopped,
                ..
            } | Service::Host {
                restart: Restart::UnlessStopped,
                ..
            }
        )
    });
    surfaces::validate(&document.surfaces)?;
    ensure!(
        plane.is_some() || document.surfaces.is_empty(),
        "surfaces require a control-plane service"
    );
    let instance = document.name.clone();
    let mut secrets = document.secrets;
    for (name, secret) in &mut secrets {
        identifier(name)?;
        match secret {
            Secret::Environment(source) => ensure!(
                valid_environment(&source.environment),
                "invalid secret environment variable name"
            ),
            Secret::File(source) => source.file = resolve_path(base, &source.file)?,
        }
    }
    let mut hosts = Vec::new();
    for (name, service) in document.services {
        let Service::Host {
            control_plane,
            auth_key,
            operator_token,
            harnesses,
            adapter,
            adapter_args,
            adapter_capabilities,
            models,
            workspaces,
            skills,
            control_plane_ca,
            unsandboxed,
            sandboxed,
            opencode_auth_file,
            credential_profiles,
            restart,
            depends_on,
            concurrency,
            harness_limits,
            attempt_timeout_seconds,
            labels,
            network_credentials,
            volumes,
            environment: execution_environment,
        } = service
        else {
            continue;
        };
        let local_vm = match execution_environment.as_deref() {
            None => false,
            Some("local-vm") => true,
            Some(other) => anyhow::bail!(
                "host {name}: environment {other:?} is unknown; use local-vm, or leave it unset to run Runs on the host"
            ),
        };
        if local_vm {
            ensure!(
                adapter.is_none()
                    && !harnesses.is_empty()
                    && harnesses.iter().all(|harness| {
                        matches!(
                            harness.as_str(),
                            "claude-code" | "cursor" | "opencode" | "codex"
                        )
                    }),
                "host {name}: environment local-vm runs Claude Code, Cursor, OpenCode, and Codex"
            );
            ensure!(
                unsandboxed.is_empty() && sandboxed.is_empty(),
                "host {name}: environment local-vm runs commands in a container; remove allow-unsandboxed-commands and sandbox-commands"
            );
            ensure!(
                !workspaces.is_empty(),
                "host {name}: environment local-vm needs a Workspace to copy into the container"
            );
        }
        ensure!(hosts.len() < 32, "configure at most 32 named Worker Hosts");
        // These name the supervisor's own logs and `ps` rows.
        ensure!(
            ![
                crate::lifecycle::SUPERVISOR,
                crate::lifecycle::CONTROL_PLANE,
                crate::lifecycle::GATEWAY,
            ]
            .contains(&name.as_str()),
            "a host cannot be named {name}; that name belongs to a fixed local service"
        );
        let concurrency = match concurrency {
            Some(n) => {
                ensure!(
                    (1..=MAX_CONCURRENCY).contains(&n),
                    "concurrency must be a whole number from 1 through {MAX_CONCURRENCY}"
                );
                n
            }
            // Each free slot of the pool holds a claim, so extra slots cost Control Plane
            // polling even when idle. More than one Attempt at once is opt-in.
            None => 1,
        };
        ensure!(
            harness_limits.keys().all(|name| harnesses.contains(name)),
            "host {name}: harness-limits must name a selected harness"
        );
        ensure!(
            harness_limits
                .values()
                .all(|limit| (1..=MAX_CONCURRENCY).contains(limit)),
            "host {name}: each harness limit must be a whole number from 1 through {MAX_CONCURRENCY}"
        );
        let attempt_timeout_seconds =
            attempt_timeout_seconds.unwrap_or(DEFAULT_ATTEMPT_TIMEOUT_SECONDS);
        ensure!(
            (1..=MAX_ATTEMPT_TIMEOUT_SECONDS).contains(&attempt_timeout_seconds),
            "attempt-timeout-seconds must be a whole number from 1 through {MAX_ATTEMPT_TIMEOUT_SECONDS}"
        );
        // Refuse invalid, reserved, or too many labels before any service starts.
        supertag_worker_host::host_labels(&labels).with_context(|| format!("host {name}"))?;
        let target = control_plane
            .as_deref()
            .or(plane_name.as_deref())
            .context("host requires a control-plane service or Control Plane URL")?;
        let remote = if Some(target) == plane_name.as_deref() {
            None
        } else {
            validate_endpoint(target)?;
            // A path routes the tunnel upgrade, so only an origin loses its trailing slash.
            if url::Url::parse(target).is_ok_and(|url| url.path() != "/") {
                Some(target.to_owned())
            } else {
                Some(target.trim_end_matches('/').to_owned())
            }
        };
        ensure!(
            depends_on
                .iter()
                .all(|d| Some(d.as_str()) == plane_name.as_deref() && remote.is_none()),
            "depends_on supports only this host's local Control Plane"
        );
        let key = auth_key
            .as_ref()
            .map(|name| {
                secrets
                    .get(name)
                    .cloned()
                    .context("Auth Key must reference a named environment or file secret")
            })
            .transpose()?;
        ensure!(
            remote.is_some() || key.is_none(),
            "local hosts enroll using the local operator credential"
        );
        let operator_token = operator_token
            .as_ref()
            .map(|secret| {
                secrets.get(secret).cloned().with_context(|| {
                    format!("host {name}: operator-token must reference a named environment or file secret")
                })
            })
            .transpose()?;
        ensure!(
            remote.is_some() || operator_token.is_none(),
            "host {name}: operator-token is for a host of a remote Control Plane; local hosts land with the local operator credential"
        );
        ensure!(
            (adapter.is_some() && harnesses.is_empty())
                || (adapter.is_none() && (1..=MAX_HARNESSES).contains(&harnesses.len())),
            "configure one to {MAX_HARNESSES} harnesses or one protocol adapter per named host"
        );
        let mut distinct = harnesses.clone();
        distinct.sort_unstable();
        distinct.dedup();
        ensure!(
            distinct.len() == harnesses.len(),
            "each harness may be listed once per named host"
        );
        ensure!(
            workspaces.len() <= 128,
            "a named Worker Host maps at most 128 Workspaces"
        );
        let mut mapping = Vec::new();
        let mut setups = Vec::new();
        let mut session_branches = BTreeMap::new();
        let mut remote_workspaces = Vec::new();
        for (id, workspace) in &workspaces {
            resource_name(id)?;
            let Some((path, land, setup, check, mascc)) = workspace.parts() else {
                // Its landing is the Workspace resource's own `land`.
                let WorkspaceMapping::Remote {
                    remote: true,
                    mascc,
                } = workspace
                else {
                    anyhow::bail!(
                        "Workspace {id}: give a path, or remote: true for a remote Workspace"
                    );
                };
                setups.push(OsString::from(format!("--remote-workspace={id}")));
                let mascc = mascc
                    .as_ref()
                    .map(MasccSetting::executable)
                    .transpose()
                    .with_context(|| format!("Workspace {id}"))?
                    .flatten();
                if let Some(mascc) = mascc {
                    let mut flag = OsString::from(format!("--workspace-mascc={id}="));
                    flag.push(mascc);
                    setups.push(flag);
                }
                if remote.is_none() {
                    remote_workspaces.push(id.clone());
                }
                continue;
            };
            let path = resolve_path(base, path)?;
            let mascc = mascc
                .map(MasccSetting::executable)
                .transpose()
                .with_context(|| format!("Workspace {id}"))?
                .flatten();
            let mascc = mascc.as_deref();
            let check = match check {
                None => None,
                Some(check) => {
                    ensure!(
                        matches!(land, Some(Land::Remote { merge: Some(_), .. })),
                        "Workspace {id}: check needs land.merge; it runs on a Session's merge before the branch moves"
                    );
                    Some(
                        supertag_workspaces::check::Check::new(
                            &check.command,
                            check.timeout_seconds.map(std::time::Duration::from_secs),
                        )
                        .with_context(|| format!("Workspace {id}"))?,
                    )
                }
            };
            let landing = match land {
                None | Some(Land::Mode(LandMode::Local)) => {
                    Some(crate::delivery_branches::LocalLanding {
                        mascc: mascc.map(Path::to_owned),
                        ..crate::delivery_branches::LocalLanding::new(path.clone())
                    })
                }
                Some(Land::Mode(LandMode::Patch)) => None,
                Some(Land::Remote { merge, push }) => {
                    ensure!(
                        merge.is_some() || push.is_some(),
                        "Workspace {id}: land names merge, push, or both"
                    );
                    if let Some(target) = merge {
                        ensure!(
                            supertag_protocol::git_remote::valid_merge_target(target),
                            "Workspace {id}: land.merge is a branch name outside supertag/"
                        );
                    }
                    if let Some(remote) = push {
                        ensure!(
                            !remote.is_empty()
                                && !remote.starts_with('-')
                                && !remote.chars().any(|c| c.is_whitespace() || c.is_control()),
                            "Workspace {id}: land.push names a git remote of the repository, such as origin"
                        );
                    }
                    Some(crate::delivery_branches::LocalLanding {
                        path: path.clone(),
                        merge: merge.clone(),
                        push: push.clone(),
                        setup: setup.map(str::to_owned),
                        check,
                        mascc: mascc.map(Path::to_owned),
                    })
                }
            };
            match landing {
                Some(landing) if remote.is_none() || operator_token.is_some() => {
                    session_branches.insert(id.clone(), landing);
                }
                // A remote host writes its Session branches; merging or pushing them needs an
                // Operator Token for its Control Plane.
                Some(landing) => ensure!(
                    landing.merge.is_none() && landing.push.is_none(),
                    "Workspace {id}: a host of a remote Control Plane merges or pushes Sessions only with an operator-token secret"
                ),
                // `land: patch`: the host writes no Session branch into the repository.
                None => {
                    setups.push(OsString::from(format!("--workspace-patch={id}")));
                }
            }
            mapping.extend([
                OsString::from("--workspace-id"),
                id.into(),
                "--workspace-source".into(),
                path.into_os_string(),
            ]);
            if let Some(mascc) = mascc {
                let mut flag = OsString::from(format!("--workspace-mascc={id}="));
                flag.push(mascc);
                setups.push(flag);
                // mascc is told where this machine merges the Workspace's Sessions.
                if let Some(Land::Remote {
                    merge: Some(target),
                    ..
                }) = land
                {
                    setups.push(OsString::from(format!(
                        "--workspace-mascc-target={id}={target}"
                    )));
                }
            }
            if let Some(setup) = setup {
                supertag_workspaces::setup::validate_command(setup)?;
                setups.push(OsString::from(format!("--workspace-setup={id}={setup}")));
            }
        }
        mapping.extend(setups);
        let mut selections = Vec::new();
        if let Some(adapter) = adapter {
            ensure!(
                models.is_empty()
                    && unsandboxed.is_empty()
                    && sandboxed.is_empty()
                    && opencode_auth_file.is_none()
                    && credential_profiles.is_none(),
                "protocol adapters cannot configure native models, unsandboxed commands, an OpenCode auth file, or credential profiles"
            );
            let mut args = vec![
                OsString::from("host"),
                "--adapter".into(),
                resolve_path(base, &adapter)?.into_os_string(),
            ];
            for arg in adapter_args {
                args.push(format!("--adapter-arg={arg}").into());
            }
            for name in adapter_capabilities {
                args.push(format!("--adapter-capability={name}").into());
            }
            selections.push(args);
        } else {
            ensure!(
                adapter_args.is_empty() && adapter_capabilities.is_empty(),
                "adapter-args and adapter-capabilities require a protocol adapter"
            );
            ensure!(
                models.keys().all(|name| harnesses.contains(name)),
                "model settings must name a selected harness"
            );
            ensure!(
                unsandboxed.iter().all(|h| harnesses.contains(h)),
                "unsandboxed command consent must name a selected harness"
            );
            ensure!(
                sandboxed.iter().all(|h| harnesses.contains(h)),
                "sandbox-commands must name a selected harness"
            );
            ensure!(
                opencode_auth_file.is_none() || harnesses.iter().any(|h| h == "opencode"),
                "host {name}: opencode-auth-file requires the opencode harness"
            );
            ensure!(
                credential_profiles.is_none() || harnesses.iter().any(|h| h == "claude-code"),
                "host {name}: credential-profiles requires the claude-code harness"
            );
            let credential_profiles = credential_profiles
                .map(|path| resolve_path(base, &path))
                .transpose()?;
            let opencode_auth_file = opencode_auth_file
                .map(|path| resolve_path(base, &path))
                .transpose()?;
            for harness in &harnesses {
                let mut args = vec![OsString::from("host"), "--harness".into(), harness.into()];
                if let Some(models) = models.get(harness) {
                    let values = match models {
                        Models::One(s) => vec![s.clone()],
                        Models::Many(v) => v.clone(),
                    };
                    ensure!(!values.is_empty(), "model list must not be empty");
                    args.extend(["--harness-model".into(), values[0].clone().into()]);
                    for model in values {
                        args.extend(["--harness-models".into(), model.into()]);
                    }
                }
                if unsandboxed.contains(harness) {
                    ensure!(
                        matches!(harness.as_str(), "claude-code" | "opencode" | "cursor"),
                        "only Claude Code, OpenCode, and Cursor accept unsandboxed command consent"
                    );
                    args.push("--allow-unsandboxed-commands".into());
                }
                if sandboxed.contains(harness) {
                    ensure!(
                        harness == "claude-code",
                        "only Claude Code accepts sandbox-commands"
                    );
                    ensure!(
                        !unsandboxed.contains(harness),
                        "host {name}: name {harness} in sandbox-commands or allow-unsandboxed-commands, not both"
                    );
                    args.push("--sandbox-commands".into());
                }
                if let Some(path) = opencode_auth_file
                    .as_ref()
                    .filter(|_| harness == "opencode")
                {
                    args.extend(["--opencode-auth-file".into(), path.clone().into_os_string()]);
                }
                if let Some(path) = credential_profiles
                    .as_ref()
                    .filter(|_| harness == "claude-code")
                {
                    args.extend([
                        "--credential-profiles".into(),
                        path.clone().into_os_string(),
                    ]);
                }
                selections.push(args);
            }
        }
        // A local-vm host's egress relay carries every lane's scoped traffic through the proxy.
        ensure!(
            network_credentials.is_empty() || local_vm || harnesses.iter().any(|h| h == "codex"),
            "network-credentials are injected only for the codex harness, or on a local-vm host"
        );
        let mut credential_secrets = Vec::new();
        let mut credential_args = Vec::new();
        for (credential, entry) in &network_credentials {
            let secret = secrets.get(&entry.secret).cloned().with_context(|| {
                format!(
                    "network credential {credential} names no secret {}",
                    entry.secret
                )
            })?;
            credential_args.extend([
                OsString::from("--network-credential"),
                format!("{credential}={}", entry.environment).into(),
            ]);
            credential_secrets.push((credential.clone(), secret));
        }
        for args in &mut selections {
            if args.get(1).is_some_and(|flag| flag == "--harness")
                && (local_vm || args.get(2).is_some_and(|harness| harness == "codex"))
            {
                args.extend(credential_args.iter().cloned());
            }
        }
        let mut selected = Vec::new();
        for mut args in selections {
            args.extend(mapping.iter().cloned());
            let adapter = AdapterArguments::try_parse_from(args)
                .map_err(|_| anyhow::anyhow!("invalid configured harness or adapter options"))?
                .adapter;
            adapter
                .execution_profile()
                .with_context(|| format!("host {name}"))?;
            adapter.provider_environment()?;
            selected.push(adapter);
        }
        let skills = skills.map(|p| resolve_path(base, &p)).transpose()?;
        hosts.push(Host {
            // A protocol adapter is the host's one harness, without a limit of its own.
            harness_limits: (0..selected.len())
                .map(|index| {
                    harnesses
                        .get(index)
                        .and_then(|harness| harness_limits.get(harness).copied())
                })
                .collect(),
            name,
            control_plane: remote,
            key,
            operator_token,
            harnesses: selected,
            concurrency,
            attempt_timeout_seconds,
            labels,
            skills,
            control_plane_ca: control_plane_ca
                .map(|p| resolve_path(base, &p))
                .transpose()?,
            restart,
            network_credentials: credential_secrets,
            session_branches,
            remote_workspaces,
            volumes: volumes
                .into_iter()
                .map(|(id, path)| Ok((id, resolve_path(base, &path)?)))
                .collect::<Result<_>>()?,
            local_vm,
        });
    }
    ensure!(
        plane.is_some() || !hosts.is_empty(),
        "configuration has no runnable services"
    );
    // One repository has one landing: hosts that map the same Workspace must agree on where its
    // Sessions land, or one host's merge and check would silently replace another's.
    let mut landings: BTreeMap<&str, (&str, &crate::delivery_branches::LocalLanding)> =
        BTreeMap::new();
    for host in &hosts {
        for (workspace, landing) in &host.session_branches {
            if let Some((first, other)) = landings.insert(workspace, (&host.name, landing))
                && other != landing
            {
                bail!(
                    "Workspace {workspace}: hosts {first} and {} give it different land, setup, or check settings; one repository lands one way, so give both the same",
                    host.name
                );
            }
        }
    }
    Ok(Config {
        name: instance,
        path: PathBuf::new(),
        digest: String::new(),
        plane_digest,
        host_digests,
        service_unit,
        plane,
        hosts,
        environment,
        shell_variables: BTreeSet::new(),
        surfaces: document.surfaces,
        updates: document
            .updates
            .map(|updates| -> Result<Updates> {
                ensure!(
                    !updates.verify.trim().is_empty()
                        && updates.verify.len() <= 4096
                        && !updates.verify.contains('\0'),
                    "updates.verify must be a command of 1 to 4096 bytes"
                );
                Ok(Updates {
                    verify: updates.verify,
                })
            })
            .transpose()?,
    })
}

/// Checks a rewritten services file before it replaces `before`: it must load, and differ only
/// in its `surfaces` section. Returns the new surfaces.
pub fn check_surface_edit(
    before: &[u8],
    after: &[u8],
    base: &Path,
) -> Result<BTreeMap<String, surfaces::Surface>> {
    let lookup = |name: &str| std::env::var(name).ok();
    let config = parse(after, base, lookup)?;
    let strip = |bytes| -> Result<serde_json::Value> {
        let (mut value, _) = resolved(bytes, base, lookup)?;
        if let Some(object) = value.as_object_mut() {
            object.remove("surfaces");
        }
        Ok(value)
    };
    ensure!(
        strip(before)? == strip(after)?,
        "the surfaces section could not be edited without changing the rest of the file; edit it by hand"
    );
    Ok(config.surfaces)
}

/// Check that a per-user service unit, which sees only `unit` and `env_file`, can run this
/// configuration. Fails when the unit could not load the file at all, which would otherwise
/// restart it in a loop; returns a warning naming variables the unit resolves differently or
/// cannot see.
pub fn unit_check(config: &Config, unit: &[(String, String)]) -> Result<Vec<String>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&config.path)
        .context("read local services file")?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(
        crate::lifecycle::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes)) == config.digest,
        "{} changed while supertag up read it; run supertag up again",
        config.path.display()
    );
    let base = config
        .path
        .parent()
        .context("configuration directory missing")?;
    let in_unit = |name: &str| {
        unit.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    if let Err(error) = parse(&bytes, base, in_unit) {
        bail!(
            "the service unit for {} cannot load it: {error:#}. A service unit does not inherit this shell's environment; put the variables it needs in env_file or a secret file",
            config.path.display()
        );
    }
    let shell = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let unit_has = |name: &str| in_unit(name).is_some_and(|value| !value.trim().is_empty());
    let mut unseen = BTreeSet::new();
    // An interpolation the unit resolves from env_file to another value, or from a default.
    for name in &config.shell_variables {
        if !unit_has(name) && config.environment.file_value(name).map(str::to_owned) != shell(name)
        {
            unseen.insert(name.clone());
        }
    }
    // What the Control Plane reads when it starts: its database URL and password.
    let mut plane_names = vec!["SUPERTAG_DATABASE_URL", "PGPASSWORD"];
    if let Some(Secret::Environment(secret)) = config
        .plane
        .as_ref()
        .and_then(|plane| plane.database.as_ref())
        .and_then(|database| database.password.as_ref())
    {
        plane_names.push(&secret.environment);
    }
    for name in plane_names {
        if shell(name).is_some() && !unit_has(name) && config.environment.file_value(name).is_none()
        {
            unseen.insert(name.to_owned());
        }
    }
    // The HTTP proxy every service reaches a remote service through.
    for name in ["HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy"] {
        if shell(name).is_some() && !unit_has(name) && config.environment.file_value(name).is_none()
        {
            unseen.insert(name.to_owned());
        }
    }
    // What hosts read when they start: an environment Auth Key and their harness credentials.
    for host in &config.hosts {
        let mut names: Vec<&str> = Vec::new();
        for adapter in &host.harnesses {
            names.extend(adapter.provider_environment()?);
        }
        if let Some(Secret::Environment(secret)) = &host.key {
            names.push(&secret.environment);
        }
        if host.local_vm {
            for name in supertag_worker_host::ProviderAuthority::local_vm_variables() {
                names.push(name);
            }
        }
        for name in names {
            if shell(name).is_some()
                && !unit_has(name)
                && config.environment.file_value(name).is_none()
            {
                unseen.insert(name.to_owned());
            }
        }
    }
    if unseen.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![format!(
        "Warning: the service unit for {} does not inherit this shell's environment, so it cannot see {}. Put them in env_file or a secret file, or unset them in this shell. supertag up does not restart the service for them.",
        config.path.display(),
        unseen.into_iter().collect::<Vec<_>>().join(", ")
    )])
}
/// `supertag config`: the file `up` would run, validated, with `env_file` values and `${VAR}`
/// references resolved and defaults filled in. Secrets stay references; `env_file` values that
/// no field references are never printed.
pub fn render(file: Option<PathBuf>, state: &Path, services_only: bool) -> Result<String> {
    let config = load(file, state)?.with_context(|| {
        format!(
            "no {} exists; supertag init writes one",
            state.join("supertag.yaml").display()
        )
    })?;
    let bytes = std::fs::read(&config.path)?;
    let base = config
        .path
        .parent()
        .context("configuration directory missing")?;
    let (mut value, _) = resolved(&bytes, base, |name| std::env::var(name).ok())?;
    let object = value
        .as_object_mut()
        .context("local configuration must be a map")?;
    object.entry("version").or_insert(1.into());
    object.entry("name").or_insert(instance().into());
    if let Some(services) = object.get_mut("services").and_then(|s| s.as_object_mut()) {
        for service in services.values_mut() {
            let Some(service) = service.as_object_mut() else {
                continue;
            };
            service.entry("restart").or_insert("no".into());
            if service.get("type").and_then(|t| t.as_str()) == Some("control-plane") {
                service
                    .entry("ports")
                    .or_insert(serde_json::json!(["127.0.0.1:3434"]));
            }
        }
    }
    if services_only {
        let names = object
            .get("services")
            .and_then(|services| services.as_object())
            .map(|services| services.keys().map(|name| format!("{name}\n")).collect())
            .unwrap_or_default();
        return Ok(names);
    }
    Ok(format!("# {}\n{}", config.path.display(), to_yaml(&value)))
}
/// Block-style YAML for a JSON value; strings are quoted unless plainly safe.
pub fn to_yaml(value: &serde_json::Value) -> String {
    let mut out = String::new();
    yaml(&mut out, value, 0);
    out
}
fn yaml(out: &mut String, value: &serde_json::Value, indent: usize) {
    use serde_json::Value;
    let pad = " ".repeat(indent);
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let key = scalar(&Value::String(key.clone()));
                match value {
                    Value::Object(inner) if !inner.is_empty() => {
                        out.push_str(&format!("{pad}{key}:\n"));
                        yaml(out, value, indent + 2);
                    }
                    Value::Array(items) if !items.is_empty() => {
                        out.push_str(&format!("{pad}{key}:\n"));
                        yaml(out, value, indent + 2);
                    }
                    _ => out.push_str(&format!("{pad}{key}: {}\n", scalar(value))),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::Object(inner) if !inner.is_empty() => {
                        let mut nested = String::new();
                        yaml(&mut nested, item, indent + 2);
                        out.push_str(&format!("{pad}- {}", &nested[indent + 2..]));
                    }
                    Value::Array(inner) if !inner.is_empty() => {
                        out.push_str(&format!("{pad}-\n"));
                        yaml(out, item, indent + 2);
                    }
                    _ => out.push_str(&format!("{pad}- {}\n", scalar(item))),
                }
            }
        }
        scalar_value => out.push_str(&format!("{pad}{}\n", scalar(scalar_value))),
    }
}
fn scalar(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::String(text)
            if !text.is_empty()
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./:@".contains(&b))
                && !matches!(
                    text.as_str(),
                    "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
                )
                && text.parse::<f64>().is_err() =>
        {
            text.clone()
        }
        Value::Object(_) => "{}".into(),
        Value::Array(_) => "[]".into(),
        // JSON strings and numbers are valid YAML flow scalars.
        other => other.to_string(),
    }
}
/// A service, surface, or Workspace mapping name: a resource ID, since each names a Worker Host,
/// Gateway, Surface Account, or Workspace.
fn resource_name(value: &str) -> Result<()> {
    ensure!(
        supertag_protocol::valid_resource_id(value),
        supertag_protocol::resource_id_error("a service, surface, or Workspace name")
    );
    Ok(())
}
/// An instance or secret name.
fn identifier(value: &str) -> Result<()> {
    ensure!(
        (1..=63).contains(&value.len())
            && value.as_bytes()[0].is_ascii_alphanumeric()
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
        "instance and secret names must use lowercase letters, numbers, hyphens or underscores"
    );
    Ok(())
}
fn valid_environment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
}
fn resolve_path(base: &Path, path: &Path) -> Result<PathBuf> {
    if let Some(tail) = path.to_str().and_then(|p| p.strip_prefix("~/")) {
        return Ok(PathBuf::from(
            std::env::var_os("HOME").context("HOME is required for ~/ paths")?,
        )
        .join(tail));
    }
    ensure!(
        !path.as_os_str().is_empty(),
        "configuration path must not be empty"
    );
    Ok(if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    })
}
fn provision_files(base: &Path, path: &Path) -> Result<Vec<crate::manifests::ProvisionSource>> {
    let path = resolve_path(base, path)?;
    let metadata = std::fs::symlink_metadata(&path).context("inspect provisioning source")?;
    if !metadata.is_dir() {
        // The shared manifest loader validates every selected leaf with O_NOFOLLOW.
        return Ok(vec![crate::manifests::ProvisionSource::File(path)]);
    }
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(&path)
        .context("open provisioning directory")?;
    let opened = directory.metadata()?;
    ensure!(
        opened.uid() == unsafe { libc::geteuid() }
            && opened.mode() & 0o022 == 0
            && opened.dev() == metadata.dev()
            && opened.ino() == metadata.ino(),
        "provisioning directories must be owned by this user and not writable by others"
    );
    let mut paths = Vec::new();
    for (index, entry) in std::fs::read_dir(&path)
        .context("read provisioning directory")?
        .enumerate()
    {
        ensure!(index < 4096, "provisioning directory has too many entries");
        let path = entry?.path();
        if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yaml" | "yml" | "json")
        ) {
            // Include selected symlinks and nonregular files so the shared loader
            // rejects them instead of silently omitting intended configuration.
            paths.push(path);
            ensure!(
                paths.len() <= MAX_PROVISION_SOURCES,
                "configure at most 256 provisioning sources"
            );
        }
    }
    let after = std::fs::symlink_metadata(&path)?;
    ensure!(
        after.is_dir() && after.dev() == opened.dev() && after.ino() == opened.ino(),
        "provisioning directory changed during selection"
    );
    paths.sort();
    Ok(paths
        .into_iter()
        .map(crate::manifests::ProvisionSource::File)
        .collect())
}
/// An `https://` URL, or the loopback cleartext `http://` form. It may carry a path for a
/// tunnel behind a platform edge, but no credentials, query, or fragment.
fn validate_endpoint(value: &str) -> Result<()> {
    let uri: tonic::transport::Uri = value.parse().context("invalid Control Plane endpoint")?;
    ensure!(
        uri.authority().is_some_and(|a| !a.as_str().contains('@'))
            && uri.query().is_none()
            && !value.contains('#'),
        "Control Plane endpoint must be a URL without credentials, query, or fragment"
    );
    match uri.scheme_str() {
        Some("https") => {}
        Some("http") => ensure!(
            uri.host().is_some_and(|h| h
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())),
            "cleartext Control Plane must use a literal loopback address"
        ),
        _ => bail!("Control Plane must use HTTPS, or HTTP on a loopback address"),
    };
    Ok(())
}
impl Secret {
    /// Read the secret when a service starts: an `environment` secret falls back to `env_file`.
    pub fn read(&self, environment: &Environment) -> Result<String> {
        let value = match self {
            Self::Environment(source) => environment
                .variable(&source.environment)
                .and_then(|value| value.into_string().ok())
                .context("secret environment variable is unavailable")?,
            Self::File(source) => {
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&source.file)
                    .context("read secret file")?;
                let metadata = file.metadata()?;
                ensure!(
                    metadata.is_file()
                        && metadata.nlink() == 1
                        && metadata.uid() == unsafe { libc::geteuid() }
                        && metadata.mode() & 0o077 == 0,
                    "secret file must be a private regular file owned by this user"
                );
                let mut value = String::new();
                file.take(4097).read_to_string(&mut value)?;
                value
            }
        };
        let value = value.trim();
        ensure!(
            !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control),
            "invalid secret value"
        );
        Ok(value.into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn local_and_remote_named_services_preserve_selection() {
        let c=parse(br#"version: 1
name: fixture
services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  reviewer: {type: host, harnesses: [codex], models: {codex: [model-a, model-b]}, workspaces: {repo: ./source}}
  writer: {type: host, harnesses: [claude-code], skills: ./skills, restart: unless-stopped}
"#,Path::new("/trusted"), |_| None).unwrap();
        assert_eq!(c.hosts.len(), 2);
        assert_eq!(c.plane.unwrap().listen.port(), 0);
        assert_eq!(
            c.hosts[0].harnesses[0]
                .execution_profile()
                .unwrap()
                .model_ids,
            ["model-a", "model-b"]
        );
        assert!(
            c.hosts[0].harnesses[0]
                .worker_args()
                .iter()
                .any(|v| v == "/trusted/./source")
        );
        let c = parse(
            br#"services:
  laptop: {type: host, control-plane: https://control-plane.example, auth-key: key, harnesses: [cursor]}
secrets:
  key: {environment: JOIN_KEY}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        assert!(c.plane.is_none());
        assert!(c.hosts[0].key.is_some());
    }
    #[test]
    fn control_plane_ca_resolves_from_the_configuration_directory() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane}
  relative: {type: host, harnesses: [codex], control-plane-ca: ./ca.pem}
  absolute: {type: host, harnesses: [codex], control-plane-ca: /etc/ca.pem}
  unset: {type: host, harnesses: [codex]}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let ca = |name: &str| {
            c.hosts
                .iter()
                .find(|host| host.name == name)
                .unwrap()
                .control_plane_ca
                .clone()
        };
        assert_eq!(ca("relative"), Some(PathBuf::from("/trusted/./ca.pem")));
        assert_eq!(ca("absolute"), Some(PathBuf::from("/etc/ca.pem")));
        assert_eq!(ca("unset"), None);
    }
    #[test]
    fn credential_profiles_reach_only_the_claude_code_lane_by_path() {
        let host = |lines: &str| {
            parse(
                format!("services:\n  control-plane: {{type: control-plane}}\n  laptop:\n    type: host\n{lines}").as_bytes(),
                Path::new("/trusted"),
                |_| None,
            )
        };
        let config =
            host("    harnesses: [codex, claude-code]\n    credential-profiles: ./profiles.json\n")
                .unwrap();
        let [codex, claude] = &config.hosts[0].harnesses[..] else {
            panic!("two lanes");
        };
        assert_eq!(codex.credential_profiles(), None);
        let path = Path::new("/trusted/profiles.json");
        assert_eq!(claude.credential_profiles(), Some(path));
        // The Worklet gets the path; the profile's names come only from the file it reads.
        let args = claude.worker_args();
        let flag = args
            .iter()
            .position(|arg| arg == "--credential-profiles")
            .unwrap();
        assert_eq!(Path::new(&args[flag + 1]), path);
        assert!(
            claude
                .execution_profile()
                .unwrap()
                .credential_profiles
                .is_empty()
        );
        let error = host("    harnesses: [codex]\n    credential-profiles: ./profiles.json\n")
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("requires the claude-code harness"),
            "{error}"
        );
    }

    #[test]
    fn network_credentials_reach_only_codex_lanes_by_name() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane}
  laptop:
    type: host
    harnesses: [codex, claude-code]
    allow-unsandboxed-commands: [claude-code]
    network-credentials:
      github: {secret: github-token, environment: GITHUB_TOKEN}
secrets:
  github-token: {environment: GITHUB_PAT}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let host = &c.hosts[0];
        assert_eq!(host.network_credentials.len(), 1);
        assert_eq!(host.network_credentials[0].0, "github");
        let codex = &host.harnesses[0];
        assert_eq!(
            codex.network_credentials().unwrap(),
            [("github".to_owned(), "GITHUB_TOKEN".to_owned())]
        );
        assert_eq!(
            codex.execution_profile().unwrap().network_credentials,
            ["github"]
        );
        assert!(host.harnesses[1].network_credentials().unwrap().is_empty());
        for (yaml, needle) in [
            (
                "harnesses: [claude-code]\n    network-credentials: {github: {secret: t, environment: GITHUB_TOKEN}}",
                "only for the codex harness",
            ),
            (
                "harnesses: [codex]\n    network-credentials: {github: {secret: missing, environment: GITHUB_TOKEN}}",
                "names no secret",
            ),
            (
                "harnesses: [codex]\n    network-credentials: {github: {secret: t, environment: HTTPS_PROXY}}",
                "",
            ),
            (
                "harnesses: [codex]\n    network-credentials: {GitHub: {secret: t, environment: GITHUB_TOKEN}}",
                "",
            ),
        ] {
            let error = parse(
                format!(
                    "services:\n  control-plane: {{type: control-plane}}\n  laptop:\n    type: host\n    {yaml}\nsecrets:\n  t: {{environment: T}}\n"
                )
                .as_bytes(),
                Path::new("/trusted"),
                |_| None,
            )
            .err()
            .unwrap_or_else(|| panic!("accepted {yaml}"));
            assert!(format!("{error:#}").contains(needle), "{error:#}");
        }
    }
    #[test]
    fn audit_log_is_stderr_or_a_path_resolved_from_the_file() {
        let audit_log = |value: &str| {
            parse(
                format!(
                    "services:\n  control-plane: {{type: control-plane, logging: {{audit: {value}}}}}\n"
                )
                .as_bytes(),
                Path::new("/trusted"),
                |_| None,
            )
            .unwrap()
            .plane
            .unwrap()
            .audit_log
        };
        assert_eq!(audit_log("stderr").as_deref(), Some("stderr"));
        assert_eq!(
            audit_log("logs/audit.jsonl").as_deref(),
            Some("/trusted/logs/audit.jsonl")
        );
        assert_eq!(
            audit_log("/var/log/audit.jsonl").as_deref(),
            Some("/var/log/audit.jsonl")
        );
    }
    #[test]
    fn traces_go_to_the_database_a_host_or_a_named_volume() {
        let traces = |value: &str| {
            parse(
                format!("services:\n  control-plane: {{type: control-plane, traces: {value}}}\n")
                    .as_bytes(),
                Path::new("/trusted"),
                |_| None,
            )
            .map(|config| config.plane.unwrap().traces)
        };
        assert_eq!(traces("database").unwrap().as_deref(), Some("database"));
        assert_eq!(traces("host").unwrap().as_deref(), Some("host"));
        assert_eq!(
            traces("{volume: vault}").unwrap().as_deref(),
            Some("volume=vault")
        );
        for invalid in ["s3", "{volume: Not Valid}", "{bucket: x}", "volume=vault"] {
            assert!(traces(invalid).is_err(), "{invalid}");
        }
        // Unset, the Control Plane's own default applies: its database.
        let unset = parse(
            b"services:\n  control-plane: {type: control-plane}\n",
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        assert_eq!(unset.plane.unwrap().traces, None);
    }
    #[test]
    fn one_host_serves_several_harnesses_with_per_harness_settings() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  shared:
    type: host
    harnesses: [codex, cursor, openai-agents]
    concurrency: 3
    harness-limits: {cursor: 1}
    attempt-timeout-seconds: 5400
    models: {codex: [model-a], cursor: cursor-model}
    allow-unsandboxed-commands: [cursor]
    workspaces: {repo: ./source}
  default: {type: host, adapter: ./adapter}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let shared = c.hosts.iter().find(|h| h.name == "shared").unwrap();
        // Three Attempts at once across the harnesses, at most one of them Cursor's.
        assert_eq!(shared.concurrency, 3);
        assert_eq!(shared.harness_limits, [None, Some(1), None]);
        let kinds = shared
            .harnesses
            .iter()
            .map(AdapterOptions::harness_kind)
            .collect::<Vec<_>>();
        use supertag_protocol::v2::HarnessKind;
        assert_eq!(
            kinds,
            [
                HarnessKind::Codex,
                HarnessKind::Cursor,
                HarnessKind::OpenaiAgents
            ]
        );
        let profiles = shared
            .harnesses
            .iter()
            .map(|h| h.execution_profile().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(profiles[0].model_ids, ["model-a"]);
        assert_eq!(profiles[1].model_ids, ["cursor-model"]);
        assert!(profiles[2].model_ids.is_empty());
        assert!(!profiles[0].allow_unsandboxed_commands && profiles[1].allow_unsandboxed_commands);
        // Every harness shares the Host's Workspace mappings.
        assert!(
            shared
                .harnesses
                .iter()
                .all(|h| h.worker_args().iter().any(|v| v == "/trusted/./source"))
        );
        // An unset concurrency runs one Attempt at a time, for up to 60 minutes.
        let default = c.hosts.iter().find(|h| h.name == "default").unwrap();
        assert_eq!(default.concurrency, 1);
        assert_eq!(default.attempt_timeout_seconds, 3600);
        assert_eq!(shared.attempt_timeout_seconds, 5400);
        assert_eq!(default.harnesses.len(), 1);
        assert_eq!(default.harness_limits, [None]);
    }
    #[test]
    fn host_labels_are_declared_per_host_and_validated_at_load() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  trainer: {type: host, adapter: ./adapter, labels: [gpu, "team:infra"]}
  plain: {type: host, adapter: ./adapter}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let labels = |name: &str| {
            c.hosts
                .iter()
                .find(|h| h.name == name)
                .unwrap()
                .labels
                .clone()
        };
        assert_eq!(labels("trainer"), ["gpu", "team:infra"]);
        assert!(labels("plain").is_empty());
        for (label, message) in [
            ("-gpu", "is invalid"),
            ("mcp:notes", "is reserved"),
            ("volume:shared", "is reserved"),
        ] {
            let input = format!(
                "services: {{control-plane: {{type: control-plane}}, trainer: {{type: host, adapter: ./adapter, labels: [\"{label}\"]}}}}"
            );
            let error = format!(
                "{:#}",
                parse(input.as_bytes(), Path::new("/trusted"), |_| None)
                    .err()
                    .expect("must reject")
            );
            assert!(
                error.contains("host trainer") && error.contains(message),
                "{error}"
            );
        }
        let many = (0..64)
            .map(|n| format!("l{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        let input = format!(
            "services: {{control-plane: {{type: control-plane}}, trainer: {{type: host, adapter: ./adapter, labels: [{many}]}}}}"
        );
        assert!(parse(input.as_bytes(), Path::new("/trusted"), |_| None).is_err());
    }
    #[test]
    fn mapped_workspaces_deliver_session_branches_unless_patch_or_remote() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  branch: {type: host, adapter: ./adapter, workspaces: {app: ./app}}
  explicit: {type: host, adapter: ./adapter, workspaces: {web: {path: ./web, land: local, setup: npm ci}}}
  patch: {type: host, adapter: ./adapter, workspaces: {docs: {path: ./docs, land: patch}}}
  merging: {type: host, adapter: ./adapter, workspaces: {notes: {path: ./notes, land: {merge: agents, push: origin}}}}
  remote: {type: host, control-plane: "https://plane.example", adapter: ./adapter, workspaces: {api: ./api}}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let branches = |name: &str| {
            c.hosts
                .iter()
                .find(|h| h.name == name)
                .unwrap()
                .session_branches
                .clone()
        };
        let local = |path: &str| crate::delivery_branches::LocalLanding::new(PathBuf::from(path));
        assert_eq!(
            branches("branch"),
            [("app".to_owned(), local("/trusted/./app"))].into()
        );
        assert_eq!(
            branches("explicit"),
            [("web".to_owned(), local("/trusted/./web"))].into()
        );
        assert_eq!(
            branches("merging"),
            [(
                "notes".to_owned(),
                crate::delivery_branches::LocalLanding {
                    path: PathBuf::from("/trusted/./notes"),
                    merge: Some("agents".into()),
                    push: Some("origin".into()),
                    setup: None,
                    check: None,
                    mascc: None,
                }
            )]
            .into()
        );
        // A Workspace's setup command reaches its host's Workers.
        let explicit = c.hosts.iter().find(|h| h.name == "explicit").unwrap();
        let mappings = explicit.harnesses[0].workspace_mappings().unwrap();
        assert_eq!(mappings[0].setup.as_deref(), Some("npm ci"));
        assert!(
            explicit.harnesses[0]
                .worker_args()
                .iter()
                .any(|v| v == "web=npm ci")
        );
        // The repository is still the host's source; only the import is off.
        assert!(branches("patch").is_empty());
        let patch = c.hosts.iter().find(|h| h.name == "patch").unwrap();
        assert!(
            patch.harnesses[0]
                .worker_args()
                .iter()
                .any(|v| v == "/trusted/./docs")
        );
        // Another Control Plane's host: this file has no operator credential for it.
        assert!(branches("remote").is_empty());
        let valid = br#"services: {h: {type: host, adapter: ./a, control-plane: "https://p.example", workspaces: {app: {path: ./app, land: patch}}}}"#;
        assert!(parse(valid, Path::new("/trusted"), |_| None).is_ok());
        for invalid in [
            &br#"services: {h: {type: host, adapter: ./a, control-plane: "https://p.example", workspaces: {app: {path: ./app, land: pull-request}}}}"#[..],
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {merge: supertag/x}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, delivery: patch}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, control-plane: "https://p.example", workspaces: {app: {path: ./app, typo: 1}}}}"#,
            // Two hosts that map one repository land it the same way.
            br#"services: {control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}, a: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {merge: main}}}}, b: {type: host, adapter: ./a, workspaces: {app: ./app}}}"#,
            // A check runs on a merge, so it needs one, and its command and limit are bounded.
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, check: {command: make check}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {push: origin}, check: {command: make check}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {merge: main}, check: {command: " "}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {merge: main}, check: {command: make, timeout-seconds: 0}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {merge: main}, check: {command: make, timeout-seconds: 14401}}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, land: {merge: main}, check: {command: make, timeout: 60}}}}}"#,
        ] {
            assert!(parse(invalid, Path::new("/trusted"), |_| None).is_err());
        }
        // Automatic updates name the command a new release must pass first.
        let updating = parse(
            br#"{services: {control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}}, updates: {verify: ./verify.sh}}"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        assert_eq!(
            updating.updates,
            Some(Updates {
                verify: "./verify.sh".into()
            })
        );
        for invalid in [
            &br#"{services: {control-plane: {type: control-plane}}, updates: {verify: " "}}"#[..],
            br#"{services: {control-plane: {type: control-plane}}, updates: {verify: x, every: 1h}}"#,
            br#"{services: {control-plane: {type: control-plane}}, updates: {}}"#,
        ] {
            assert!(parse(invalid, Path::new("/trusted"), |_| None).is_err());
        }
        // A merge's check, with the setup that runs before it, reaches the supervisor's landing.
        let checked = parse(
            br#"services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  h: {type: host, adapter: ./a, workspaces: {app: {path: ./app, setup: npm ci, land: {merge: main}, check: {command: make check, timeout-seconds: 900}}}}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let landing = &checked
            .hosts
            .iter()
            .find(|h| h.name == "h")
            .unwrap()
            .session_branches["app"];
        assert_eq!(landing.setup.as_deref(), Some("npm ci"));
        assert_eq!(
            landing.check,
            Some(
                supertag_workspaces::check::Check::new(
                    "make check",
                    Some(std::time::Duration::from_secs(900))
                )
                .unwrap()
            )
        );
    }
    #[test]
    fn a_local_workspace_names_an_absolute_executable_mascc() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let mascc = directory.path().join("mascc");
        std::fs::write(&mascc, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&mascc, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plain = directory.path().join("plain");
        std::fs::write(&plain, "").unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();
        let config = |workspace: String| {
            parse(
                format!(
                    r#"services:
  control-plane: {{type: control-plane, ports: ["127.0.0.1:0"]}}
  h: {{type: host, harnesses: [claude-code], workspaces: {{app: {workspace}}}}}
"#
                )
                .as_bytes(),
                Path::new("/trusted"),
                |_| None,
            )
        };
        // The host's Workers attach checkouts to it, and the supervisor's landing tells it.
        let configured = config(format!(
            "{{path: ./app, land: {{merge: main}}, mascc: {}}}",
            mascc.display()
        ))
        .unwrap();
        let host = &configured.hosts[0];
        assert_eq!(host.session_branches["app"].mascc.as_deref(), Some(&*mascc));
        let mappings = host.harnesses[0].workspace_mappings().unwrap();
        let mapped = &mappings[0];
        assert_eq!(mapped.mascc.as_deref(), Some(&*mascc));
        // It is told the branch this machine merges the Workspace's Sessions into.
        assert_eq!(mapped.mascc_target.as_deref(), Some("main"));
        // With `land: patch` only the checkouts are attached: this machine merges nothing.
        let patch = config(format!(
            "{{path: ./app, land: patch, mascc: {}}}",
            mascc.display()
        ))
        .unwrap();
        assert!(patch.hosts[0].session_branches.is_empty());
        assert_eq!(
            patch.hosts[0].harnesses[0].workspace_mappings().unwrap()[0].mascc_target,
            None
        );
        assert!(
            patch.hosts[0].harnesses[0].workspace_mappings().unwrap()[0]
                .mascc
                .is_some()
        );
        // Unset, nothing names mascc.
        let unset = config("{path: ./app, land: {merge: main}}".into()).unwrap();
        assert_eq!(unset.hosts[0].session_branches["app"].mascc, None);
        assert_eq!(
            unset.hosts[0].harnesses[0].workspace_mappings().unwrap()[0].mascc,
            None
        );
        assert!(
            !unset.hosts[0].harnesses[0]
                .worker_args()
                .iter()
                .any(|argument| argument.to_string_lossy().contains("mascc"))
        );
        let refused = |workspace: String| format!("{:#}", config(workspace).err().unwrap());
        assert_eq!(
            refused("{path: ./app, mascc: bin/mascc}".into()),
            "Workspace app: mascc must be an absolute path, not bin/mascc"
        );
        for path in [
            &plain,
            &directory.path().join("missing"),
            &directory.path().to_owned(),
        ] {
            assert_eq!(
                refused(format!("{{path: ./app, mascc: {}}}", path.display())),
                format!(
                    "Workspace app: mascc {} is not an executable file",
                    path.display()
                )
            );
        }
        // A remote Workspace names one too: its checkouts attach, and the host syncs mascc's
        // records through the remote when the Workspace resource opts in.
        let remote = config(format!("{{remote: true, mascc: {}}}", mascc.display())).unwrap();
        let mapped = &remote.hosts[0].harnesses[0].workspace_mappings().unwrap()[0];
        assert!(matches!(
            mapped.source,
            supertag_worker_host::WorkspaceSource::ControlPlane
        ));
        assert_eq!(mapped.mascc.as_deref(), Some(&*mascc));
        assert_eq!(mapped.mascc_target, None);
        assert!(remote.hosts[0].session_branches.is_empty());
        assert_eq!(
            refused("{remote: true, mascc: bin/mascc}".into()),
            "Workspace app: mascc must be an absolute path, not bin/mascc"
        );
        assert!(config("{remote: false}".into()).is_err());
        // `false` names none; `true` the mascc beside the running supertag, which a test
        // binary has none of.
        let off = config("{path: ./app, land: {merge: main}, mascc: false}".into()).unwrap();
        assert_eq!(off.hosts[0].session_branches["app"].mascc, None);
        let error = refused("{remote: true, mascc: true}".into());
        assert!(
            error.starts_with("Workspace app: mascc: true uses the mascc beside supertag, /")
                && error.contains("give mascc an absolute path"),
            "{error}"
        );
    }
    #[test]
    fn mascc_true_is_the_mascc_beside_the_running_supertag() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let supertag = directory.path().join("supertag");
        let beside = directory.path().join("mascc");
        let resolve = || MasccSetting::Bundled(true).executable_beside(|| Ok(supertag.clone()));
        assert!(format!("{:#}", resolve().unwrap_err()).contains(&format!(
            "mascc {} is not an executable file",
            beside.display()
        )));
        std::fs::write(&beside, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(resolve().unwrap(), Some(beside.clone()));
        // A path overrides it.
        assert_eq!(
            MasccSetting::Path(beside.clone())
                .executable_beside(|| unreachable!())
                .unwrap(),
            Some(beside)
        );
        assert_eq!(
            MasccSetting::Bundled(false)
                .executable_beside(|| unreachable!())
                .unwrap(),
            None
        );
    }
    #[test]
    fn one_host_maps_several_workspaces_each_with_its_own_source() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  shared:
    type: host
    harnesses: [codex, claude-code]
    workspaces: {docs: ./docs, app: ./app, alias: ./app}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        for adapter in &c.hosts[0].harnesses {
            let mappings = adapter.workspace_mappings().unwrap();
            let pairs: Vec<_> = mappings
                .iter()
                .map(|mapping| match &mapping.source {
                    supertag_worker_host::WorkspaceSource::Local(path) => {
                        (mapping.workspace_id.as_str(), path.to_str().unwrap())
                    }
                    supertag_worker_host::WorkspaceSource::ControlPlane => unreachable!(),
                })
                .collect();
            assert_eq!(
                pairs,
                [
                    ("alias", "/trusted/./app"),
                    ("app", "/trusted/./app"),
                    ("docs", "/trusted/./docs")
                ]
            );
            // Each lane receives every mapping, each ID followed by its source.
            let args = adapter.worker_args();
            let ids: Vec<_> = args
                .iter()
                .enumerate()
                .filter(|(_, arg)| *arg == "--workspace-id")
                .map(|(index, _)| (&args[index + 1], &args[index + 2], &args[index + 3]))
                .collect();
            assert_eq!(ids.len(), 3);
            assert!(ids.iter().all(|(_, flag, _)| *flag == "--workspace-source"));
        }
        let workspaces = (0..129)
            .map(|index| format!("w{index}: ./w{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let many = format!(
            "services:\n  control-plane: {{type: control-plane}}\n  big: {{type: host, harnesses: [codex], workspaces: {{{workspaces}}}}}\n"
        );
        assert!(parse(many.as_bytes(), Path::new("/trusted"), |_| None).is_err());
    }

    #[test]
    fn a_host_serves_remote_workspaces_beside_local_ones() {
        let c = parse(
            br#"services:
  control-plane: {type: control-plane, ports: ["127.0.0.1:0"]}
  shared:
    type: host
    harnesses: [codex]
    workspaces: {app: ./app, handbook: {remote: true}}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let host = &c.hosts[0];
        // `supertag up` checks the remote Workspace exists; only the local one gets a branch.
        assert_eq!(host.remote_workspaces, ["handbook"]);
        assert_eq!(host.session_branches.keys().collect::<Vec<_>>(), ["app"]);
        let adapter = &host.harnesses[0];
        let mappings: Vec<_> = adapter
            .workspace_mappings()
            .unwrap()
            .into_iter()
            .map(|mapping| {
                (
                    mapping.workspace_id,
                    matches!(
                        mapping.source,
                        supertag_worker_host::WorkspaceSource::ControlPlane
                    ),
                    mapping.session_branches,
                )
            })
            .collect();
        assert_eq!(
            mappings,
            [
                ("app".to_owned(), false, true),
                ("handbook".to_owned(), true, false)
            ]
        );
        let args = adapter.worker_args();
        let remote = args
            .iter()
            .position(|arg| arg == "--remote-workspace")
            .expect("remote Workspace flag");
        assert_eq!(args[remote + 1], "handbook");
        // A remote Workspace has no path, land, or setup, and `remote: false` names nothing.
        for invalid in [
            &br#"services: {h: {type: host, adapter: ./a, workspaces: {w: {remote: false}}}}"#[..],
            br#"services: {h: {type: host, adapter: ./a, workspaces: {w: {remote: true, path: ./w}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {w: {remote: true, land: patch}}}}"#,
            br#"services: {h: {type: host, adapter: ./a, workspaces: {w: {remote: true, setup: make}}}}"#,
        ] {
            assert!(
                parse(invalid, Path::new("/trusted"), |_| None).is_err(),
                "{}",
                String::from_utf8_lossy(invalid)
            );
        }
    }

    #[test]
    fn env_file_interpolates_services_and_backs_environment_secrets() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let env = temp.path().join("fixture.env");
        fs::write(
            &env,
            "CONTROL_PLANE=https://control-plane.example\nJOIN_KEY=file-join-key\nMODEL=from-file\n",
        )
        .unwrap();
        fs::set_permissions(&env, fs::Permissions::from_mode(0o600)).unwrap();
        let input = br#"env_file: fixture.env
x-defaults: &host {type: host, harnesses: [codex]}
services:
  laptop:
    <<: *host
    control-plane: ${CONTROL_PLANE}
    auth-key: key
    models: {codex: ["${MODEL}", "${SECOND:-fallback-model}"]}
secrets:
  key: {environment: JOIN_KEY}
"#;
        let config = parse(input, temp.path(), |name| {
            (name == "MODEL").then(|| "from-shell".to_owned())
        })
        .unwrap();
        let host = &config.hosts[0];
        assert_eq!(
            host.control_plane.as_deref(),
            Some("https://control-plane.example")
        );
        assert_eq!(
            host.harnesses[0].execution_profile().unwrap().model_ids,
            ["fallback-model", "from-shell"]
        );
        // The process environment wins over env_file, and the first listed model is the default.
        assert!(
            host.harnesses[0]
                .worker_args()
                .windows(2)
                .any(|pair| pair[0] == "--harness-model" && pair[1] == "from-shell")
        );
        // The environment secret falls back to env_file when the process lacks it.
        assert_eq!(
            host.key
                .as_ref()
                .unwrap()
                .read(&config.environment)
                .unwrap(),
            "file-join-key"
        );
        assert!(
            host.key
                .as_ref()
                .unwrap()
                .read(&Environment::default())
                .is_err()
        );
        // Missing variables and values that fail validation never echo resolved values.
        let missing = parse(
            b"services: {laptop: {type: host, control-plane: '${ABSENT}', harnesses: [codex]}}",
            temp.path(),
            |_| None,
        )
        .err()
        .unwrap();
        assert!(missing.to_string().contains("${ABSENT} is not set"));
        let invalid = parse(
            b"services: {laptop: {type: host, control-plane: https://control-plane.example, harnesses: [codex], concurrency: '${N}'}}",
            temp.path(),
            |_| Some("secret-looking-value".into()),
        )
        .err()
        .unwrap();
        assert!(!format!("{invalid:#}").contains("secret-looking-value"));
    }
    #[test]
    fn host_control_plane_tunnel_paths_are_kept_verbatim() {
        let c = parse(
            br#"services:
  tunnel: {type: host, control-plane: "https://plane.example/supertag/", adapter: ./adapter, workspaces: {app: ./app}}
  origin: {type: host, control-plane: "https://plane.example/", adapter: ./adapter, workspaces: {app: ./app}}
"#,
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        let control_plane = |name: &str| {
            c.hosts
                .iter()
                .find(|h| h.name == name)
                .unwrap()
                .control_plane
                .clone()
        };
        assert_eq!(
            control_plane("tunnel").as_deref(),
            Some("https://plane.example/supertag/")
        );
        assert_eq!(
            control_plane("origin").as_deref(),
            Some("https://plane.example")
        );
    }
    #[test]
    fn host_control_planes_are_https_urls_with_an_optional_path() {
        for value in [
            "https://plane.example",
            "https://plane.example:8443/supertag",
            "http://127.0.0.1:7001/tunnel",
            "http://[::1]:7001",
        ] {
            assert!(validate_endpoint(value).is_ok(), "{value}");
        }
        for value in [
            "wss://plane.example",
            "ws://127.0.0.1:7001",
            "http://plane.example",
            "http://localhost:7001",
            "https://user:secret@plane.example",
            "https://plane.example/?query",
            "https://plane.example/#fragment",
            "ftp://plane.example",
        ] {
            assert!(validate_endpoint(value).is_err(), "{value}");
        }
    }

    #[test]
    fn control_plane_partition_grace_is_read() {
        let temp = tempfile::tempdir().unwrap();
        let config = parse(
            b"services: {cp: {type: control-plane, partition-grace-seconds: 600}}",
            temp.path(),
            |_| None,
        )
        .unwrap();
        assert_eq!(config.plane.unwrap().partition_grace_seconds, Some(600));
    }

    #[test]
    fn control_plane_time_zone_is_read() {
        let temp = tempfile::tempdir().unwrap();
        let config = parse(
            b"services: {cp: {type: control-plane, time-zone: Europe/Berlin}}",
            temp.path(),
            |_| None,
        )
        .unwrap();
        assert_eq!(
            config.plane.unwrap().time_zone.as_deref(),
            Some("Europe/Berlin")
        );
    }

    #[test]
    fn control_plane_database_is_postgresql_with_a_named_password_secret() {
        let temp = tempfile::tempdir().unwrap();
        let config = parse(
            b"services: {cp: {type: control-plane, database: {url: 'postgresql://supertag@db.internal:5432/supertag', password: db}}}\nsecrets: {db: {file: db-password}}",
            temp.path(),
            |_| None,
        )
        .unwrap();
        let database = config.plane.unwrap().database.unwrap();
        assert_eq!(
            database.url,
            "postgresql://supertag@db.internal:5432/supertag"
        );
        assert!(matches!(
            database.password,
            Some(Secret::File(FileSecret { file })) if file == temp.path().join("db-password")
        ));
        for (input, message) in [
            (
                "services: {cp: {type: control-plane, database: {url: 'postgresql://supertag:hunter2@db/supertag'}}}",
                "must not contain a password",
            ),
            (
                "services: {cp: {type: control-plane, database: {url: 'sqlite:///tmp/state.db'}}}",
                "must be a postgresql:// URL",
            ),
            (
                "services: {cp: {type: control-plane, database: {url: 'postgresql://db/supertag', password: missing}}}",
                "database password missing is not a named secret",
            ),
        ] {
            let error = format!(
                "{:#}",
                parse(input.as_bytes(), temp.path(), |_| None)
                    .err()
                    .unwrap()
            );
            assert!(error.contains(message), "{input}: {error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
    }
    #[test]
    fn invalid_unsupported_and_credential_bearing_config_fails_closed() {
        for input in [
            "services: {host: {type: host, control-plane: http://example.com, harnesses: [codex]}}",
            "services: {host: {type: host, control-plane: https://user:secret@example.com, harnesses: [codex]}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex, codex]}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], concurrency: 0}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], concurrency: 17}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], harness-limits: {cursor: 1}}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], harness-limits: {codex: 0}}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], harness-limits: {codex: 17}}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], attempt-timeout-seconds: 0}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], attempt-timeout-seconds: 86401}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], models: {cursor: [m]}}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex, cursor], allow-unsandboxed-commands: [codex]}}",
            "services: {control-plane: {type: control-plane, ports: ['0.0.0.0:3434']}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], auth-key: literal-secret}}",
            "services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], environment: modal}}",
            "version: 2\nservices: {control-plane: {type: control-plane}}",
        ] {
            let error = parse(input.as_bytes(), Path::new("/trusted"), |_| None)
                .err()
                .expect("must reject");
            assert!(!error.to_string().contains("literal-secret"));
        }
    }
    #[test]
    fn remote_hosts_land_sessions_only_with_an_operator_token() {
        let parsed = |host: &str| {
            let input = format!(
                "services: {{laptop: {{type: host, control-plane: https://example.com, harnesses: [codex], workspaces: {{repo: {{path: /trusted/repo, land: {{merge: main}}}}}}{host}}}}}\nsecrets: {{token: {{environment: TOKEN}}}}"
            );
            parse(input.as_bytes(), Path::new("/trusted"), |_| None)
        };
        let error = parsed("").err().expect("land needs a token").to_string();
        assert!(
            error.contains("only with an operator-token secret"),
            "{error}"
        );
        let config = parsed(", operator-token: token").unwrap();
        let host = &config.hosts[0];
        assert!(host.operator_token.is_some());
        assert!(host.session_branches.contains_key("repo"));
        let error = parsed(", operator-token: missing")
            .err()
            .expect("an unknown secret")
            .to_string();
        assert!(error.contains("operator-token must reference"), "{error}");
        // A host of this file's own Control Plane lands with the local operator credential.
        let local = "services: {cp: {type: control-plane}, laptop: {type: host, harnesses: [codex], operator-token: token}}\nsecrets: {token: {environment: TOKEN}}";
        let error = parse(local.as_bytes(), Path::new("/trusted"), |_| None)
            .err()
            .expect("a local host refuses a token")
            .to_string();
        assert!(
            error.contains("for a host of a remote Control Plane"),
            "{error}"
        );
    }
    #[test]
    fn local_vm_hosts_run_claude_code_cursor_and_opencode_with_a_workspace() {
        let host = |fields: &str| {
            let input = format!(
                "services: {{vm: {{type: host, control-plane: https://example.com, environment: local-vm{fields}}}}}"
            );
            parse(input.as_bytes(), Path::new("/trusted"), |_| None)
        };
        let config = host(
            ", harnesses: [claude-code, cursor, opencode], models: {opencode: openai/test}, workspaces: {repo: ./source}",
        )
        .unwrap();
        assert!(config.hosts[0].local_vm);
        // Every lane's scoped traffic goes through the relay to the proxy, which injects these.
        let input = b"secrets: {token: {environment: PYPI_TOKEN}}
services: {vm: {type: host, control-plane: https://example.com, environment: local-vm, harnesses: [claude-code], workspaces: {repo: ./source}, network-credentials: {pypi: {secret: token, environment: PYPI_TOKEN}}}}";
        let config = parse(input, Path::new("/trusted"), |_| None).unwrap();
        assert_eq!(
            config.hosts[0].harnesses[0].network_credentials().unwrap(),
            [("pypi".to_owned(), "PYPI_TOKEN".to_owned())]
        );
        for (fields, reason) in [
            (", harnesses: [claude-code]", "needs a Workspace"),
            (
                ", harnesses: [openai-agents], workspaces: {repo: ./source}",
                "runs Claude Code, Cursor, OpenCode, and Codex",
            ),
            (
                ", harnesses: [claude-code], workspaces: {repo: ./source}, allow-unsandboxed-commands: [claude-code]",
                "remove allow-unsandboxed-commands",
            ),
        ] {
            let error = host(fields).err().expect("must reject");
            assert!(format!("{error:#}").contains(reason), "{error:#}");
        }
        let plain = parse(
            b"services: {laptop: {type: host, control-plane: https://example.com, harnesses: [codex]}}",
            Path::new("/trusted"),
            |_| None,
        )
        .unwrap();
        assert!(!plain.hosts[0].local_vm);
    }
    #[test]
    fn claude_code_accepts_unsandboxed_command_consent_only_when_named() {
        let profile = |consent: &str| {
            let input = format!(
                "services: {{host: {{type: host, control-plane: https://example.com, harnesses: [claude-code, openai-agents]{consent}}}}}"
            );
            let config = parse(input.as_bytes(), Path::new("/trusted"), |_| None)?;
            let host = &config.hosts[0];
            host.harnesses
                .iter()
                .map(|h| Ok(h.execution_profile()?.allow_unsandboxed_commands))
                .collect::<Result<Vec<_>>>()
        };
        assert_eq!(profile("").unwrap(), [false, false]);
        assert_eq!(
            profile(", allow-unsandboxed-commands: [claude-code]").unwrap(),
            [true, false]
        );
        let refused = profile(", allow-unsandboxed-commands: [openai-agents]").unwrap_err();
        assert!(
            format!("{refused:#}").contains("only Claude Code, OpenCode, and Cursor"),
            "{refused:#}"
        );
    }
    #[test]
    fn claude_code_alone_accepts_sandboxed_commands() {
        let profile = |consent: &str| {
            let input = format!(
                "services: {{host: {{type: host, control-plane: https://example.com, harnesses: [claude-code, cursor]{consent}}}}}"
            );
            let config = parse(input.as_bytes(), Path::new("/trusted"), |_| None)?;
            config.hosts[0]
                .harnesses
                .iter()
                .map(|h| {
                    let profile = h.execution_profile()?;
                    Ok((profile.command_sandbox, profile.allow_unsandboxed_commands))
                })
                .collect::<Result<Vec<_>>>()
        };
        // The Claude Code lane advertises its sandbox, never the unsandboxed opt-in.
        assert_eq!(
            profile(", sandbox-commands: [claude-code]").unwrap(),
            [(true, false), (false, false)]
        );
        for (consent, reason) in [
            (
                ", sandbox-commands: [cursor]",
                "only Claude Code accepts sandbox-commands",
            ),
            (
                ", sandbox-commands: [codex]",
                "must name a selected harness",
            ),
            (
                ", sandbox-commands: [claude-code], allow-unsandboxed-commands: [claude-code]",
                "not both",
            ),
        ] {
            let refused = profile(consent).unwrap_err();
            assert!(format!("{refused:#}").contains(reason), "{refused:#}");
        }
    }
    #[test]
    fn opencode_auth_file_reaches_only_the_opencode_lane() {
        let host = |fields: &str| {
            let input = format!(
                "services: {{host: {{type: host, control-plane: https://example.com, harnesses: [codex, opencode], models: {{opencode: [opencode-go/glm-5.3, opencode-go/kimi-k3]}}{fields}}}}}"
            );
            parse(input.as_bytes(), Path::new("/trusted"), |_| None)
        };
        let flag = |args: &[OsString]| {
            args.windows(2)
                .find(|pair| pair[0] == "--opencode-auth-file")
                .map(|pair| PathBuf::from(&pair[1]))
        };
        let config = host(", opencode-auth-file: keys/opencode-auth.json").unwrap();
        let lanes = &config.hosts[0].harnesses;
        assert_eq!(flag(&lanes[0].worker_args()), None);
        assert_eq!(
            flag(&lanes[1].worker_args()),
            Some(PathBuf::from("/trusted/keys/opencode-auth.json"))
        );
        // Without the setting, no lane names an auth file.
        let config = host("").unwrap();
        assert!(
            config.hosts[0]
                .harnesses
                .iter()
                .all(|lane| flag(&lane.worker_args()).is_none())
        );
        let refused = parse(
            b"services: {host: {type: host, control-plane: https://example.com, harnesses: [codex], opencode-auth-file: /keys/auth.json}}",
            Path::new("/trusted"),
            |_| None,
        )
        .err()
        .expect("must reject");
        assert!(
            format!("{refused:#}").contains("opencode-auth-file requires the opencode harness"),
            "{refused:#}"
        );
    }
    #[test]
    fn opencode_host_names_the_model_and_provider_it_cannot_serve() {
        let refused = parse(
            b"services: {spike: {type: host, control-plane: https://example.com, harnesses: [opencode], models: {opencode: [opencode-go/glm-5.3, opencode/deepseek-v4.1-flash-free]}}}",
            Path::new("/trusted"),
            |_| None,
        )
        .err()
        .expect("must reject");
        let message = format!("{refused:#}");
        assert!(
            message.contains("host spike")
                && message.contains(
                    "OpenCode model opencode/deepseek-v4.1-flash-free uses provider opencode"
                )
                && message.contains("default model opencode-go/glm-5.3 uses opencode-go"),
            "{message}"
        );
    }
    #[test]
    fn provisioning_configuration_requires_owner_control() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("supertag.yaml");
        fs::write(
            &path,
            r#"services:
  control-plane:
    type: control-plane
    provision:
      - apiVersion: supertag/v1
        kind: Tag
        metadata: {name: engineer}
        spec: {instructions: Work}
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(load(Some(path.clone()), temp.path()).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            load(Some(path), temp.path())
                .unwrap()
                .unwrap()
                .plane
                .unwrap()
                .provision
                .len(),
            1
        );
    }
    #[test]
    fn provisioning_directories_are_bounded_and_do_not_hide_unsafe_leaves() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let resources = temp.path().join("resources");
        fs::create_dir(&resources).unwrap();
        fs::set_permissions(&resources, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(resources.join("b.yaml"), "{}").unwrap();
        fs::write(resources.join("a.json"), "{}").unwrap();
        fs::write(resources.join("ignored.txt"), "not a manifest").unwrap();
        symlink(resources.join("a.json"), resources.join("c.yml")).unwrap();
        let sources = provision_files(temp.path(), Path::new("resources")).unwrap();
        let paths = sources
            .iter()
            .map(|source| match source {
                crate::manifests::ProvisionSource::File(path) => {
                    path.file_name().unwrap().to_str().unwrap()
                }
                _ => panic!("directory must expand to leaf paths"),
            })
            .collect::<Vec<_>>();
        assert_eq!(paths, ["a.json", "b.yaml", "c.yml"]);
        fs::set_permissions(&resources, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(provision_files(temp.path(), Path::new("resources")).is_err());
        fs::set_permissions(&resources, fs::Permissions::from_mode(0o755)).unwrap();
        for i in 0..254 {
            fs::write(resources.join(format!("{i}.yaml")), "{}").unwrap();
        }
        assert!(provision_files(temp.path(), Path::new("resources")).is_err());
    }
    #[test]
    fn private_file_secrets_are_bounded_and_no_follow() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("key");
        fs::write(&file, "fixture-key\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let source = Secret::File(FileSecret { file: file.clone() });
        assert!(source.read(&Environment::default()).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(source.read(&Environment::default()).unwrap(), "fixture-key");
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(file, &link).unwrap();
        assert!(
            Secret::File(FileSecret { file: link })
                .read(&Environment::default())
                .is_err()
        );
    }

    #[test]
    fn host_digests_ignore_concurrency_and_leave_the_plane_alone() {
        let digests = |text: &str| {
            let config = parse(text.as_bytes(), Path::new("/trusted"), |_| None).unwrap();
            (config.plane_digest, config.host_digests)
        };
        let two = digests(
            "services:\n  cp: {type: control-plane}\n  laptop: {type: host, harnesses: [codex], concurrency: 2}\n",
        );
        let six = digests(
            "services:\n  cp: {type: control-plane}\n  laptop: {type: host, harnesses: [codex], concurrency: 6}\n",
        );
        let unset = digests(
            "services:\n  cp: {type: control-plane}\n  laptop: {type: host, harnesses: [codex]}\n",
        );
        let other = digests(
            "services:\n  cp: {type: control-plane}\n  laptop: {type: host, harnesses: [claude-code], concurrency: 2}\n",
        );
        let added = digests(
            "services:\n  cp: {type: control-plane}\n  laptop: {type: host, harnesses: [codex], concurrency: 2}\n  spare: {type: host, harnesses: [codex]}\n",
        );
        let plane = digests(
            "services:\n  cp: {type: control-plane, ports: [\"7001\"]}\n  laptop: {type: host, harnesses: [codex], concurrency: 2}\n",
        );
        assert_eq!(two, six);
        assert_eq!(two, unset);
        assert_eq!(two.0, other.0);
        assert_ne!(two.1["laptop"], other.1["laptop"]);
        // Adding a host changes neither the plane nor the other hosts.
        assert_eq!(two.0, added.0);
        assert_eq!(two.1["laptop"], added.1["laptop"]);
        assert!(added.1.contains_key("spare"));
        assert_ne!(two.0, plane.0);
        assert_eq!(two.1, plane.1);
    }
}
