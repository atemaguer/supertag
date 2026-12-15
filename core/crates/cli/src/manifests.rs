//! Declarative organization configuration over the authenticated Control Plane API.
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::v2::*;

use crate::{
    Connection,
    policy::{ContextSpec, ExecutionSpec, PermissionSpec, ResourceSpec, RoleSpec},
    surface_policy::{AccountSpec, LocationSpec},
};

mod plan;

const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_MANIFESTS: usize = 256;
const MAX_REFERENCES: usize = 256;
/// The name `supertag init` gave its Role before resource IDs were DNS labels.
pub(crate) const INIT_ROLE_BEFORE_IDS: &str = "Lead";

#[derive(Args)]
pub struct ManifestArgs {
    #[command(flatten)]
    connection: Connection,
    /// YAML documents, a JSON array, a directory of manifests, or - for stdin.
    #[arg(short = 'f', long = "file", required = true)]
    files: Vec<PathBuf>,
    /// Apply as this apply set: it owns the Tag relationships it declares and
    /// the resources it creates.
    #[arg(long = "set")]
    manager: Option<String>,
    /// Remove the apply set's resources that the input no longer declares.
    #[arg(long, requires = "manager")]
    prune: bool,
    /// Take ownership of fields another apply set, or a change outside apply,
    /// set to a different value.
    #[arg(long)]
    force_conflicts: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    SurfaceAccount,
    Volume,
    Workspace,
    ContextSet,
    ResourceSet,
    PermissionSet,
    Role,
    Tag,
    Team,
    SurfaceLocation,
    Project,
    Schedule,
    Trigger,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    api_version: String,
    kind: Kind,
    metadata: Metadata,
    spec: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct VolumeSpec {
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WorkspaceCredentialsSpec {
    #[serde(default)]
    read: String,
    #[serde(default)]
    push: String,
}

/// `land: { merge: TARGET }` or `land: { review: { base: BRANCH } }`; any other value is refused.
#[derive(Deserialize)]
#[serde(untagged)]
enum LandSpec {
    Mode(String),
    Merge { merge: String },
    Review { review: ReviewSpec },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewSpec {
    base: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WorkspaceSpecInput {
    remote: String,
    #[serde(rename = "ref", default)]
    reference: String,
    /// One Workspace Credential for both reading and pushing.
    credential: Option<String>,
    credentials: Option<WorkspaceCredentialsSpec>,
    land: Option<LandSpec>,
    /// `github` for a self-hosted GitHub; a github.com remote is GitHub without it.
    forge: Option<String>,
    /// Coordinate this Workspace's Sessions across Worker Hosts through mascc's refs on the
    /// remote.
    mascc: Option<MasccSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MasccSpec {
    /// `full`, the default, or `metadata`.
    content: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WorkspaceBinding {
    id: String,
    /// A full commit every Session starts from.
    base_commit: Option<String>,
    /// A local Workspace branch whose current commit each new Session starts from.
    #[serde(rename = "ref")]
    base_ref: Option<String>,
    /// Servers the Workspace's `.mcp.json` declares that the Tag's Runs may use.
    #[serde(default)]
    mcp: Vec<String>,
    /// Other Workspaces the Tag's Runs read, checked out read-only beside this one.
    #[serde(default)]
    references: Vec<ReferenceBinding>,
}

/// A Workspace a Tag reads beside its own.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReferenceBinding {
    workspace: String,
    /// The directory name the Run sees it under; the Workspace ID by default.
    path: Option<String>,
    /// A local Workspace's branch; by default the branch its repository has checked out.
    #[serde(rename = "ref")]
    base_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TagSpec {
    instructions: Option<String>,
    allowed_actions: Option<Vec<String>>,
    workspace: Option<WorkspaceBinding>,
    execution: Option<ExecutionSpec>,
    #[serde(default)]
    roles: Vec<String>,
    /// The Permission Sets the Tag holds itself, outside any Role. Omitted keeps the current ones.
    permission_sets: Option<Vec<String>>,
    /// The Context Sets the Tag holds itself, outside any Role. Omitted keeps the current ones.
    context_sets: Option<Vec<String>>,
    resource_sets: Option<Vec<String>>,
    #[serde(default)]
    accepts_messages_from: Vec<String>,
    /// Labels a bound Worker Host must carry. Omitted keeps the current labels.
    runs_on: Option<Vec<String>>,
    /// Whether this is the Control Plane's lead Tag. Omitted keeps the current value.
    lead: Option<bool>,
    /// How many Work Sessions the Tag may have open at once. Omitted keeps the current value.
    max_work_sessions: Option<u32>,
    work_session_harness: Option<String>,
    /// Whether the Tag keeps memory: notes and a daily review. Omitted keeps the current value.
    memory: Option<bool>,
    /// At most how many Attempts start per period. Omitted keeps the current value;
    /// `starts: 0` removes it.
    start_rate: Option<StartRateSpec>,
    /// The Volume that keeps the Tag's work. Omitted keeps the current value; an empty string
    /// removes it.
    volume: Option<String>,
    /// The Tag's Sponsor: the User accountable for it. Omitted keeps the current value; an empty
    /// string removes it.
    sponsor: Option<String>,
    /// The name clients show. Omitted keeps the current value; a new Tag shows its ID.
    display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StartRateSpec {
    starts: u32,
    /// A period such as `90m`, `1h`, or `1d`; omitted with `starts: 0`.
    #[serde(default)]
    per: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TeamSpec {
    resource_sets: Option<Vec<String>>,
    name: Option<String>,
    /// The member Tags, by ID. Omitted keeps the current members.
    members: Option<Vec<String>>,
    /// The member Users, by name. Omitted keeps the current ones.
    member_users: Option<Vec<String>>,
    /// The lead: `user:NAME`, or `tag:ID` for one of the member Tags. Omitted keeps the current
    /// lead; an empty string removes it.
    lead: Option<String>,
    /// The ID of the Team above this one. Omitted keeps the current one; an empty string moves
    /// the Team to the top.
    parent: Option<String>,
    /// Declared limits replace all three; an omitted one keeps its default.
    wake_limits: Option<WakeLimitsSpec>,
}

/// How often Tags may wake each other: each 0–1,000.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WakeLimitsSpec {
    mutual_per_run: Option<u32>,
    per_tag_per_hour: Option<u32>,
    per_project_per_hour: Option<u32>,
}

/// A recurring Schedule that wakes a Tag in the applying operator's conversation with it, or
/// a Project in its own conversation. A Role duty can also receive it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ScheduleSpec {
    role: Option<String>,
    responsibility: Option<String>,
    tag: Option<String>,
    project: Option<String>,
    every: String,
    time_zone: Option<String>,
    note: String,
}

/// A Trigger: another system wakes a Tag, or a Project's conversation, by posting a signed
/// event to the Gateway. A Role duty can also receive it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TriggerSpec {
    role: Option<String>,
    responsibility: Option<String>,
    tag: Option<String>,
    /// The Project whose conversation every event continues, in place of `tag` and `session`.
    project: Option<String>,
    /// The Session every event continues; omitted, each event starts a new one.
    session: Option<String>,
    secret: TriggerSecretSpec,
    dedupe: Option<String>,
    prompt: String,
    filter: Option<String>,
    #[serde(default = "enabled")]
    enabled: bool,
}

fn enabled() -> bool {
    true
}

/// Where the Gateway reads the shared secret: `{file: PATH}`, a file on the Gateway's machine (a
/// relative path is read from the manifest's directory), or `{credential: NAME}`, the `secret`
/// field of a credential in the Gateway's credential store.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum TriggerSecretSpec {
    File(PathBuf),
    Credential(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ProjectSpec {
    owner_tag_id: String,
    outcome: String,
    #[serde(default)]
    ongoing: bool,
    deadline_ms: Option<i64>,
    deadline: Option<String>,
    budget_limit_minor: Option<u64>,
    budget_currency: Option<String>,
    runtime_actions: Option<Vec<String>>,
    /// Standing instructions for the Project's work. Omitted keeps the current ones; an empty
    /// string removes them.
    instructions: Option<String>,
    /// The Workspace the Project's work happens in, in place of its owner Tag's. Fixed once
    /// the Project exists.
    workspace: Option<ProjectWorkspaceBinding>,
}

/// A Project's own Workspace: a Tag's binding without `mcp`, which stays the Tag's to grant.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ProjectWorkspaceBinding {
    id: String,
    base_commit: Option<String>,
    #[serde(rename = "ref")]
    base_ref: Option<String>,
    #[serde(default)]
    references: Vec<ReferenceBinding>,
}

enum Resource {
    SurfaceAccount(SurfaceAccount),
    Volume(String),
    Workspace(supertag_protocol::v2::Workspace),
    ContextSet(ContextSet),
    ResourceSet(ResourceSet),
    PermissionSet(PermissionSet),
    Role(Role),
    // Boxed: a Tag's spec is far larger than any other kind's.
    Tag(Box<TagSpec>),
    Team(TeamSpec),
    SurfaceLocation(SurfaceLocation),
    Project(ProjectSpec),
    Schedule(ScheduleSpec),
    Trigger(TriggerSpec),
}

struct Manifest {
    kind: Kind,
    name: String,
    source: String,
    resource: Resource,
}

fn typed<T: DeserializeOwned>(value: Value, kind: Kind) -> Result<T> {
    // Serde's error for an unknown value can contain text from the manifest.
    serde_json::from_value(value).map_err(|error| {
        // Missing field names come from our schema. Never echo supplied values or field names.
        let message = error.to_string();
        if message.starts_with("missing field `") {
            anyhow::anyhow!("invalid {kind:?} spec: {message}")
        } else {
            anyhow::anyhow!("invalid {kind:?} spec")
        }
    })
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

/// An optional `spec.displayName`: the loose check display names keep.
fn display_name(value: Option<&str>) -> Result<()> {
    ensure!(
        value.is_none_or(valid_name),
        "spec.displayName must be 1–256 bytes without control characters or surrounding whitespace"
    );
    Ok(())
}

fn same_identity(identity: &str, name: &str) -> Result<()> {
    ensure!(
        identity.is_empty() || identity == name,
        "spec identity must match metadata.name"
    );
    Ok(())
}

/// One manifest. `directory` is where a relative path in it is read from: the manifest file's
/// directory, or the working directory for standard input and inline entries.
fn manifest(value: Value, source: &str, directory: Option<&Path>) -> Result<Manifest> {
    let Envelope {
        api_version,
        kind,
        metadata: Metadata { name },
        spec,
    } = serde_json::from_value(value).map_err(|_| anyhow::anyhow!("invalid manifest envelope"))?;
    ensure!(
        api_version == "supertag/v1",
        "unsupported manifest apiVersion"
    );
    if !supertag_protocol::valid_resource_id(&name) {
        // The name may hold anything, so it is quoted with its control characters escaped.
        let mut message = format!(
            "{kind:?} {name:?}: {}",
            supertag_protocol::resource_id_error("metadata.name")
        );
        if kind == Kind::Role && name == INIT_ROLE_BEFORE_IDS {
            message.push_str(
                ". supertag init named its Role Lead before IDs had this rule; run supertag init again to rename it lead",
            );
        }
        bail!(message);
    }
    let resource = match kind {
        Kind::SurfaceAccount => {
            let mut value: AccountSpec = typed(spec, kind)?;
            same_identity(&value.account_id, &name)?;
            value.account_id.clone_from(&name);
            Resource::SurfaceAccount(value.into())
        }
        Kind::Volume => Resource::Volume(typed::<VolumeSpec>(spec, kind)?.source),
        Kind::Workspace => {
            use supertag_protocol::v2::{
                Workspace, WorkspaceCredentialNames, WorkspaceForge, WorkspaceLand,
                WorkspaceLandMerge, WorkspaceLandReview, WorkspaceMascc, WorkspaceMasccContent,
                workspace_land,
            };
            let value: WorkspaceSpecInput = typed(spec, kind)?;
            ensure!(
                value.credential.is_none() || value.credentials.is_none(),
                "a Workspace names credential or credentials, not both"
            );
            let credentials = match (value.credential, value.credentials) {
                (Some(name), _) => WorkspaceCredentialNames {
                    read: name.clone(),
                    push: name,
                },
                (None, Some(names)) => WorkspaceCredentialNames {
                    read: names.read,
                    push: names.push,
                },
                (None, None) => WorkspaceCredentialNames::default(),
            };
            let land = match value.land {
                None => None,
                Some(LandSpec::Mode(mode)) => {
                    anyhow::bail!(
                        "land is {{merge: TARGET}} or {{review: {{base: BRANCH}}}}, not {mode}; every delivered Run already updates its Session's branch"
                    )
                }
                Some(LandSpec::Merge { merge }) => Some(WorkspaceLand {
                    mode: Some(workspace_land::Mode::Merge(WorkspaceLandMerge {
                        target: merge,
                    })),
                }),
                Some(LandSpec::Review { review }) => Some(WorkspaceLand {
                    mode: Some(workspace_land::Mode::Review(WorkspaceLandReview {
                        base: review.base,
                    })),
                }),
            };
            let forge = match value.forge.as_deref() {
                None => WorkspaceForge::Unspecified,
                Some("github") => WorkspaceForge::Github,
                Some(other) => anyhow::bail!("forge is github, not {other}"),
            };
            let mascc = value
                .mascc
                .map(|mascc| -> Result<_> {
                    let content = match mascc.content.as_deref() {
                        None => WorkspaceMasccContent::Unspecified,
                        Some("full") => WorkspaceMasccContent::Full,
                        Some("metadata") => WorkspaceMasccContent::Metadata,
                        Some(other) => {
                            anyhow::bail!("mascc content is full or metadata, not {other}")
                        }
                    };
                    Ok(WorkspaceMascc {
                        content: content as i32,
                    })
                })
                .transpose()?;
            Resource::Workspace(Workspace {
                workspace_id: name.clone(),
                remote: value.remote,
                r#ref: value.reference,
                credentials: Some(credentials),
                land,
                forge: forge as i32,
                mascc,
                ..Default::default()
            })
        }
        Kind::ContextSet => {
            let mut value: ContextSpec = typed(spec, kind)?;
            same_identity(&value.set_id, &name)?;
            value.set_id.clone_from(&name);
            display_name(value.display_name.as_deref())?;
            Resource::ContextSet(value.into())
        }
        Kind::ResourceSet => {
            let mut value: ResourceSpec = typed(spec, kind)?;
            same_identity(&value.set_id, &name)?;
            value.set_id.clone_from(&name);
            display_name(value.display_name.as_deref())?;
            Resource::ResourceSet(value.into())
        }
        Kind::PermissionSet => {
            let mut value: PermissionSpec = typed(spec, kind)?;
            same_identity(&value.set_id, &name)?;
            value.set_id.clone_from(&name);
            display_name(value.display_name.as_deref())?;
            Resource::PermissionSet(value.into())
        }
        Kind::Role => {
            let mut value: RoleSpec = typed(spec, kind)?;
            same_identity(&value.role_id, &name)?;
            value.role_id.clone_from(&name);
            display_name(value.display_name.as_deref())?;
            Resource::Role(value.into())
        }
        Kind::Tag => {
            let value: TagSpec = typed(spec, kind)?;
            display_name(value.display_name.as_deref())?;
            Resource::Tag(Box::new(value))
        }
        Kind::Team => Resource::Team(typed(spec, kind)?),
        Kind::SurfaceLocation => {
            let mut value: LocationSpec = typed(spec, kind)?;
            same_identity(&value.location_id, &name)?;
            value.location_id.clone_from(&name);
            Resource::SurfaceLocation(value.into())
        }
        Kind::Project => Resource::Project(typed(spec, kind)?),
        Kind::Schedule => {
            let value: ScheduleSpec = typed(spec, kind)?;
            ensure!(
                value.role.is_some() == value.responsibility.is_some()
                    && [
                        value.tag.is_some(),
                        value.project.is_some(),
                        value.role.is_some()
                    ]
                    .into_iter()
                    .filter(|v| *v)
                    .count()
                        == 1,
                "Schedule/{name} names exactly one of spec.tag and spec.project or a duty (spec.role with spec.responsibility)"
            );
            Resource::Schedule(value)
        }
        Kind::Trigger => {
            let mut value: TriggerSpec = typed(spec, kind)?;
            if value.role.is_some() || value.responsibility.is_some() {
                ensure!(
                    value.role.is_some()
                        && value.responsibility.is_some()
                        && value.tag.is_none()
                        && value.project.is_none()
                        && value.session.is_none()
                        && value.dedupe.is_some(),
                    "Trigger/{name} for a duty requires spec.role, spec.responsibility and spec.dedupe without a Tag, Project or Session"
                );
            } else {
                match (&value.tag, &value.project) {
                    (Some(_), None) => {}
                    (None, Some(_)) => ensure!(
                        value.session.is_none(),
                        "Trigger/{name} names a Project, whose conversation its events continue: remove spec.session"
                    ),
                    _ => bail!(
                        "Trigger/{name} names exactly one of spec.tag and spec.project or a duty (spec.role with spec.responsibility)"
                    ),
                }
            }
            if let TriggerSecretSpec::File(file) = &mut value.secret
                && file.is_relative()
            {
                let absolute = match directory {
                    Some(directory) => directory.join(&*file),
                    None => std::path::absolute(&*file)?,
                };
                // Without `.` steps, so the stored path reads as written.
                *file = absolute.components().collect();
            }
            Resource::Trigger(value)
        }
    };
    Ok(Manifest {
        kind,
        name,
        source: source.into(),
        resource,
    })
}

fn read_file(path: &Path, limit: usize, provision: bool) -> Result<Vec<u8>> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | if provision { libc::O_NOFOLLOW } else { 0 })
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "manifest input must be a regular file");
    if provision {
        // SAFETY: geteuid takes no arguments and has no memory preconditions.
        let owner = unsafe { libc::geteuid() };
        ensure!(
            metadata.uid() == owner && metadata.mode() & 0o022 == 0,
            "provision file must be owned by the current user and writable only by its owner"
        );
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn files(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let mut result = Vec::new();
    for path in paths {
        if path == Path::new("-") || !path.is_dir() {
            result.push(path);
        } else {
            let mut entries = Vec::new();
            for entry in fs::read_dir(&path).with_context(|| format!("read {}", path.display()))? {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && matches!(
                        entry.path().extension().and_then(|value| value.to_str()),
                        Some("yaml" | "yml" | "json")
                    )
                {
                    entries.push(entry.path());
                }
                ensure!(entries.len() <= MAX_MANIFESTS, "too many manifest files");
            }
            entries.sort();
            result.extend(entries);
        }
        ensure!(result.len() <= MAX_MANIFESTS, "too many manifest files");
    }
    ensure!(
        result.iter().filter(|path| *path == Path::new("-")).count() <= 1,
        "stdin may be read only once"
    );
    Ok(result)
}

fn read(path: &Path, remaining: usize, provision: bool) -> Result<Vec<u8>> {
    let bytes = if path == Path::new("-") {
        ensure!(!provision, "provision cannot read from stdin");
        let mut bytes = Vec::new();
        io::stdin()
            .lock()
            .take(remaining as u64 + 1)
            .read_to_end(&mut bytes)?;
        bytes
    } else {
        read_file(path, remaining, provision)?
    };
    ensure!(
        bytes.len() <= remaining,
        "manifest input exceeds the total size limit"
    );
    Ok(bytes)
}

#[derive(Clone)]
pub(crate) enum ProvisionSource {
    File(PathBuf),
    Inline(Value),
}

fn load(sources: Vec<ProvisionSource>, provision: bool) -> Result<Vec<Manifest>> {
    let mut manifests = Vec::new();
    let mut seen = BTreeSet::new();
    let mut remaining = MAX_INPUT_BYTES;
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_documents: MAX_MANIFESTS,
            max_depth: 40,
            max_nodes: 150_000,
            max_total_scalar_bytes: MAX_INPUT_BYTES,
        },
    };
    ensure!(sources.len() <= MAX_MANIFESTS, "too many manifest inputs");
    let mut add = |value, source: String, directory: Option<&Path>| -> Result<()> {
        let item = manifest(value, &source, directory).with_context(|| source)?;
        ensure!(
            seen.insert((item.kind, item.name.clone())),
            "duplicate {:?}/{} in {}",
            item.kind,
            item.name,
            item.source
        );
        manifests.push(item);
        ensure!(manifests.len() <= MAX_MANIFESTS, "too many manifests");
        Ok(())
    };
    for (index, source) in sources.into_iter().enumerate() {
        let path = match source {
            ProvisionSource::File(path) => path,
            ProvisionSource::Inline(value) => {
                let len = serde_json::to_vec(&value)?.len();
                ensure!(
                    len <= remaining,
                    "manifest input exceeds the total size limit"
                );
                remaining -= len;
                add(value, format!("provision entry {}", index + 1), None)?;
                continue;
            }
        };
        let directory = (path != Path::new("-"))
            .then(|| std::path::absolute(&path))
            .transpose()?
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let bytes = read(&path, remaining, provision)
            .with_context(|| format!("read {}", path.display()))?;
        remaining -= bytes.len();
        let documents: Vec<Value> =
            serde_saphyr::from_bytes_multiple_with_options(&bytes, options.clone())
                .map_err(|_| anyhow::anyhow!("invalid YAML or JSON in {}", path.display()))?;
        for (index, document) in documents.into_iter().enumerate() {
            let values = match document {
                Value::Array(values) => values,
                value => vec![value],
            };
            for (entry, value) in values.into_iter().enumerate() {
                add(
                    value,
                    format!(
                        "{} document {} entry {}",
                        path.display(),
                        index + 1,
                        entry + 1
                    ),
                    directory.as_deref(),
                )?;
            }
        }
    }
    if manifests.is_empty() {
        bail!("no resource manifests found");
    }
    // A Team is written after the Team it sits under.
    let parents: std::collections::BTreeMap<String, String> = manifests
        .iter()
        .filter_map(|manifest| match &manifest.resource {
            Resource::Team(TeamSpec {
                parent: Some(parent),
                ..
            }) if !parent.is_empty() => Some((manifest.name.clone(), parent.clone())),
            _ => None,
        })
        .collect();
    let level = |manifest: &Manifest| {
        let mut level = 0;
        let mut team = &manifest.name;
        // The server refuses a deeper tree, and a cycle.
        while manifest.kind == Kind::Team
            && level < 3
            && let Some(parent) = parents.get(team)
        {
            level += 1;
            team = parent;
        }
        level
    };
    manifests
        .sort_by_cached_key(|manifest| (manifest.kind, level(manifest), manifest.name.clone()));
    Ok(manifests)
}

/// How many manifests the provisioning sources hold, after the checks provisioning applies.
#[cfg(test)]
pub(crate) fn validate_provision(sources: Vec<ProvisionSource>) -> Result<usize> {
    Ok(load(sources, true)?.len())
}

/// Creates each provisioned resource that is missing, and returns the resources that exist and
/// differ from what the sources say of them, as `Kind/name`. Provisioning never changes an
/// existing resource beyond the Sets and Roles it adds, so an edit to a provisioned manifest
/// does nothing until it is applied: the caller says so.
pub(crate) async fn provision(
    channel: ProtocolChannel,
    token: &str,
    sources: Vec<ProvisionSource>,
) -> Result<Vec<String>> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let manifests = load(sources.clone(), true)?;
    let mut catalog = plan::Catalog::new(channel.clone(), token, "provision", true)?;
    let changes = catalog.plan(manifests).await?;
    for change in changes {
        catalog.apply(change, false).await?;
    }
    // What `supertag apply` would change now, with nothing written. Best effort: a source
    // that applying would refuse says nothing here.
    let differing = async {
        let mut catalog = plan::Catalog::new(channel, token, "", false)?;
        let changes = catalog.plan(load(sources, true)?).await?;
        anyhow::Ok(
            changes
                .iter()
                .filter_map(plan::Change::updated)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    }
    .await
    .unwrap_or_default();
    Ok(differing)
}

/// What `supertag up` says when provisioned resources differ from their manifests.
pub(crate) fn provision_differs(differing: &[String]) -> Option<String> {
    const SHOWN: usize = 8;
    if differing.is_empty() {
        return None;
    }
    let more = differing.len().saturating_sub(SHOWN);
    Some(format!(
        "{} {} from `provision` in supertag.yaml and {} not changed: `supertag up` only creates what is missing. Apply a manifest's change with `supertag apply -f FILE`, adding `--force-conflicts` when it names a field's owner",
        format_args!(
            "{}{}",
            crate::terminal::text(&differing[..differing.len().min(SHOWN)].join(", ")),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        ),
        if differing.len() == 1 {
            "differs"
        } else {
            "differ"
        },
        if differing.len() == 1 { "was" } else { "were" },
    ))
}

pub async fn run(args: ManifestArgs, apply: bool) -> Result<()> {
    let sources = files(args.files)?
        .into_iter()
        .map(ProvisionSource::File)
        .collect();
    let manifests = load(sources, false)?;
    let (channel, token) = crate::connect_operator(args.connection).await?;
    let mut catalog = plan::Catalog::new(
        channel,
        &token,
        args.manager.as_deref().unwrap_or_default(),
        false,
    )?;
    let changes = catalog.plan(manifests).await?;
    let conflicts = catalog.field_conflicts(args.force_conflicts).await?;
    let gains = std::mem::take(&mut catalog.gains);
    if !apply {
        let mut lines = changes
            .iter()
            .map(plan::Change::preview)
            .collect::<Vec<_>>();
        lines.extend(gains.iter().map(|line| crate::terminal::text(line)));
        lines.extend(conflicts.iter().map(|conflict| {
            format!(
                "conflict {}  (use --force-conflicts)",
                crate::terminal::text(conflict)
            )
        }));
        if args.prune {
            lines.extend(
                catalog
                    .reconcile_apply_set(true, true)
                    .await?
                    .iter()
                    .map(|line| crate::terminal::text(line)),
            );
        }
        if lines.is_empty() {
            outln!("No changes.");
        }
        for line in lines {
            outln!("{line}");
        }
        return Ok(());
    }
    if !conflicts.is_empty() {
        bail!(
            "Nothing was applied. {}. Use --force-conflicts to take ownership",
            crate::terminal::text(&conflicts.join("; "))
        );
    }
    let unchanged = changes.is_empty();
    catalog.claim_apply_set().await?;
    for change in changes {
        if let Err(error) = catalog.apply(change, true).await {
            // Record what this apply created so a rerun still owns it; never prune here.
            if let Err(record) = catalog.reconcile_apply_set(false, false).await {
                return Err(error.context(format!("{record:#}")));
            }
            return Err(error);
        }
    }
    catalog.record_fields().await?;
    for line in &gains {
        outln!("{}", crate::terminal::text(line));
    }
    let pruned = catalog.reconcile_apply_set(args.prune, false).await?;
    if unchanged && pruned.is_empty() {
        outln!("No changes.");
    }
    for line in pruned {
        outln!("{}", crate::terminal::text(&line));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(kind: &str, spec: Value) -> Result<Manifest> {
        manifest(
            json!({"apiVersion": "supertag/v1", "kind": kind, "metadata": {"name": "n"}, "spec": spec}),
            "test",
            None,
        )
    }

    #[test]
    fn every_kind_takes_one_camel_case_name_per_field() {
        let accepted = [
            (
                "Role",
                json!({"roleId": "n", "purpose": "p", "permissionSets": ["a"], "contextSets": ["b"],
                       "execution": {"models": ["m"]}}),
            ),
            (
                "Role",
                json!({"purpose": "p", "success": "s", "responsibilities":
                       ["plain", {"text": "t", "standing": true, "paused": false, "taskLimit": 10, "budgetLimitMinor": 123, "budgetCurrency": "USD", "runtimeActions": []}, {"id": "k", "text": "u"}]}),
            ),
            (
                "PermissionSet",
                json!({"setId": "n", "permissions": [{"target": "surface", "action": "post",
                       "surfaceAccountId": "s", "approvalRequired": true}]}),
            ),
            (
                "ContextSet",
                json!({"setId": "n", "items": [{"itemKey": "k", "type": "t", "version": 1, "config": {}}]}),
            ),
            (
                "SurfaceAccount",
                json!({"accountId": "n", "identity": {"provider": "lark", "appId": "a", "tenantKey": "t"},
                       "enabled": true, "gateway": "local"}),
            ),
            (
                "SurfaceLocation",
                json!({"locationId": "n", "accountId": "a", "connectorAccountId": "c", "tagId": "t",
                       "scope": {"provider": "microsoft_teams", "teamId": "x", "channelId": "y"},
                       "enabled": true, "permissionSets": ["a"], "contextSets": []}),
            ),
            ("Project", json!({"ownerTagId": "t", "outcome": "o"})),
            (
                "Project",
                json!({"ownerTagId": "t", "outcome": "o", "instructions": "i", "workspace":
                       {"id": "docs", "ref": "main", "references": [{"workspace": "api"}]}}),
            ),
            ("Tag", json!({"execution": {"models": ["m"]}})),
            (
                "Tag",
                json!({"permissionSets": ["tools"], "contextSets": ["skills"]}),
            ),
            (
                "Tag",
                json!({"workspace": {"id": "web", "ref": "main", "references":
                       [{"workspace": "api", "ref": "main"}, {"workspace": "protos", "path": "proto"}]}}),
            ),
            (
                "Trigger",
                json!({"tag": "t", "secret": {"file": "/s"}, "prompt": "p {{event}}",
                       "dedupe": "$.id", "filter": "$.a == \"b\"", "session": "ci",
                       "enabled": false}),
            ),
            (
                "Trigger",
                json!({"tag": "t", "secret": {"credential": "trigger/ci"}, "prompt": "p"}),
            ),
            (
                "Trigger",
                json!({"project": "launch", "secret": {"file": "/s"}, "prompt": "p"}),
            ),
        ];
        for (kind, spec) in accepted {
            parse(kind, spec).unwrap_or_else(|error| panic!("{kind}: {error:#}"));
        }
        let refused = [
            ("Role", json!({"purpose": "p", "permission_set_ids": ["a"]})),
            ("Role", json!({"purpose": "p", "permissionSetIds": ["a"]})),
            ("Role", json!({"purpose": "p", "context_set_ids": ["a"]})),
            (
                "Role",
                json!({"purpose": "p", "responsibilities": [{"text": "t", "recurring": true}]}),
            ),
            ("PermissionSet", json!({"set_id": "n"})),
            (
                "PermissionSet",
                json!({"permissions": [{"target": "runtime", "action": "a", "approval_required": true}]}),
            ),
            (
                "ContextSet",
                json!({"items": [{"item_key": "k", "type": "t", "version": 1, "config": {}}]}),
            ),
            (
                "SurfaceAccount",
                json!({"identity": {"provider": "slack", "team_id": "T"}, "enabled": true, "gateway": "g"}),
            ),
            (
                "SurfaceLocation",
                json!({"account_id": "a", "connectorAccountId": "c", "tagId": "t",
                       "scope": {"provider": "slack", "channelId": "C"}, "enabled": true}),
            ),
            ("Project", json!({"ownerTag": "t", "outcome": "o"})),
            // A Project's Workspace names no MCP servers: those stay the Tag's to grant.
            (
                "Project",
                json!({"ownerTagId": "t", "outcome": "o", "workspace": {"id": "docs", "mcp": ["s"]}}),
            ),
            (
                "Tag",
                json!({"workspace": {"id": "web", "references": [{"workspaceId": "api"}]}}),
            ),
            (
                "Tag",
                json!({"workspace": {"id": "web", "references": [{"workspace": "api", "baseRef": "main"}]}}),
            ),
            (
                "Trigger",
                json!({"tag": "t", "secret": "/s", "prompt": "p"}),
            ),
            (
                "Trigger",
                json!({"tag": "t", "secret": {"file": "/s"}, "prompt": "p", "secretFile": "/s"}),
            ),
            (
                "Trigger",
                json!({"tag": "t", "secret": {"file": "/s", "credential": "c"}, "prompt": "p"}),
            ),
            ("Trigger", json!({"tag": "t", "secret": {}, "prompt": "p"})),
            // A Trigger names a Tag or a Project, and a Project has its own conversation.
            ("Trigger", json!({"secret": {"file": "/s"}, "prompt": "p"})),
            (
                "Trigger",
                json!({"tag": "t", "project": "launch", "secret": {"file": "/s"}, "prompt": "p"}),
            ),
            (
                "Trigger",
                json!({"project": "launch", "session": "ci", "secret": {"file": "/s"}, "prompt": "p"}),
            ),
        ];
        for (kind, spec) in refused {
            assert!(parse(kind, spec.clone()).is_err(), "{kind} accepted {spec}");
        }
    }

    #[test]
    fn a_duty_replaces_the_tag_or_project_and_needs_a_stable_event_id() {
        let schedule = json!({"role":"sales", "responsibility":"follow-up", "every":"0 * * * *", "note":"Flag overdue leads"});
        assert!(parse("Schedule", schedule.clone()).is_ok());
        let mut ambiguous = schedule;
        ambiguous["tag"] = json!("alpha");
        assert!(parse("Schedule", ambiguous).is_err());
        let mut trigger = json!({"role":"sales", "responsibility":"follow-up", "secret":{"file":"/crm.secret"}, "prompt":"Check lead", "dedupe":"$.id"});
        assert!(parse("Trigger", trigger.clone()).is_ok());
        trigger["dedupe"] = Value::Null;
        assert!(parse("Trigger", trigger).is_err());
    }

    #[test]
    fn a_trigger_reads_a_relative_secret_file_from_the_manifest_directory() {
        let spec = json!({"tag": "t", "secret": {"file": "./ci.secret"}, "prompt": "p"});
        let value = json!({"apiVersion": "supertag/v1", "kind": "Trigger", "metadata": {"name": "ci"}, "spec": spec});
        let manifest = manifest(value, "test", Some(Path::new("/etc/supertag"))).unwrap();
        let Resource::Trigger(trigger) = manifest.resource else {
            panic!("not a Trigger");
        };
        assert!(
            matches!(&trigger.secret, TriggerSecretSpec::File(file) if file == Path::new("/etc/supertag/ci.secret"))
        );
        assert!(trigger.enabled);
    }

    #[test]
    fn permission_sets_carry_path_scopes() {
        let manifest = parse(
            "PermissionSet",
            json!({"permissions": [
                {"target": "runtime", "action": "files:write", "paths": ["src/", "tests/"],
                 "exclude": ["src/generated/"], "additionalDirectories": ["~/.cache/pip"]},
                {"target": "runtime", "action": "files:read", "exclude": ["**/.env", "secrets/"]},
            ]}),
        )
        .unwrap();
        let Resource::PermissionSet(set) = manifest.resource else {
            panic!("not a Permission Set");
        };
        assert_eq!(set.permissions[0].paths, ["src/", "tests/"]);
        assert_eq!(set.permissions[0].exclude, ["src/generated/"]);
        assert_eq!(set.permissions[0].additional_directories, ["~/.cache/pip"]);
        assert_eq!(set.permissions[1].exclude, ["**/.env", "secrets/"]);
        // One spelling per field, as everywhere in manifests.
        assert!(
            parse(
                "PermissionSet",
                json!({"permissions": [{"target": "runtime", "action": "files:write",
                       "additional_directories": ["~/.cache/pip"]}]}),
            )
            .is_err()
        );
    }

    #[test]
    fn permission_sets_carry_network_scopes() {
        let manifest = parse(
            "PermissionSet",
            json!({"permissions": [
                {"target": "runtime", "action": "web:fetch", "hosts": ["https://api.github.com"],
                 "methods": ["GET"], "credential": "github"},
            ]}),
        )
        .unwrap();
        let Resource::PermissionSet(set) = manifest.resource else {
            panic!("not a Permission Set");
        };
        assert_eq!(set.permissions[0].hosts, ["https://api.github.com"]);
        assert_eq!(set.permissions[0].methods, ["GET"]);
        assert_eq!(set.permissions[0].credential, "github");
    }

    #[test]
    fn a_workspace_opts_in_to_mascc_with_its_content() {
        let mascc = |spec: Value| {
            let Resource::Workspace(workspace) = parse("Workspace", spec)?.resource else {
                panic!("not a Workspace");
            };
            Ok::<_, anyhow::Error>(workspace.mascc)
        };
        let remote = "https://git.example.com/acme/app.git";
        assert_eq!(mascc(json!({"remote": remote})).unwrap(), None);
        for (content, expected) in [
            (json!({}), WorkspaceMasccContent::Unspecified),
            (json!({"content": "full"}), WorkspaceMasccContent::Full),
            (
                json!({"content": "metadata"}),
                WorkspaceMasccContent::Metadata,
            ),
        ] {
            assert_eq!(
                mascc(json!({"remote": remote, "mascc": content}))
                    .unwrap()
                    .map(|mascc| mascc.content()),
                Some(expected)
            );
        }
        for refused in [
            json!({"content": "none"}),
            json!({"content": "metadata", "paths": []}),
            json!(true),
        ] {
            assert!(mascc(json!({"remote": remote, "mascc": refused})).is_err());
        }
    }
}
