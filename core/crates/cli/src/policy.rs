use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use uuid::Uuid;

use crate::{Connection, connect_operator, request, surface_setup};

#[derive(Clone, Copy)]
pub enum Kind {
    PermissionSet,
    ContextSet,
    ResourceSet,
    Role,
}

/// `supertag role VERB`.
#[derive(Subcommand)]
pub enum RoleCommand {
    /// Create or replace a Role from a JSON specification. Retire one by putting it with status
    /// retired.
    Put(PutArgs),
}

/// `supertag permission-set VERB` and `supertag context-set VERB`.
#[derive(Subcommand)]
pub enum SetCommand {
    /// Create or replace the set from a JSON specification.
    Put(PutArgs),
    /// Apply the set to a Tag's work at a surface location.
    Activate(surface_setup::ActivationArgs),
    /// Stop applying the set at a surface location.
    Deactivate(surface_setup::ActivationArgs),
}

#[derive(Subcommand)]
pub enum ResourceCommand {
    /// Create or replace one shared Resource Set from a JSON specification.
    Put(PutArgs),
    /// Inspect current balances and the history of reservations and charges.
    Usage {
        /// Stable Resource Set ID, including a deleted set.
        set_id: String,
        /// Most ledger entries to return on one page.
        #[arg(long, default_value_t = 20)]
        limit: u32,
        /// Continue from the cursor the previous page returned.
        #[arg(long, default_value = "")]
        cursor: String,
    },
}

pub async fn run_resource(connection: Connection, command: ResourceCommand) -> Result<()> {
    let (set_id, limit, cursor) = match command {
        ResourceCommand::Put(args) => return put(connection, Kind::ResourceSet, args).await,
        ResourceCommand::Usage {
            set_id,
            limit,
            cursor,
        } => (set_id, limit, cursor),
    };
    let (channel, token) = connect_operator(connection).await?;
    let report = client(channel)
        .get_resource_usage(request(
            GetResourceUsageRequest {
                set_id: set_id.clone(),
                limit,
                cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    let balances = report.balances.into_iter().map(|b| json!({
        "rule": b.rule.map(limit_json), "used": b.used, "held": b.held, "resets_at_ms": b.resets_at_ms,
    })).collect::<Vec<_>>();
    let entries = report.entries.into_iter().map(|e| json!({
        "revision":e.revision, "rule":e.rule.map(limit_json), "tag_id":e.tag_id,
        "run_id":e.run_id, "attempt_id":e.attempt_id, "recorded_at_ms":e.recorded_at_ms,
        "blocked_by":e.blocked_by.map(|b| json!({"used":b.used,"held":b.held,"resets_at_ms":b.resets_at_ms})),
        "active":e.active, "used":e.used, "held":e.held, "observed":e.observed, "estimated":e.estimated,
    })).collect::<Vec<_>>();
    crate::terminal::print_json(&json!({
        "set_id":set_id, "balances":balances, "entries":entries, "next_cursor":report.next_cursor
    }))?;
    Ok(())
}

/// `supertag role-assignment VERB`.
#[derive(Subcommand)]
pub enum AssignmentCommand {
    /// Assign an active Role to a Tag.
    Create {
        role: String,
        tag_id: String,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Deactivate a Role assignment.
    Deactivate {
        assignment_id: String,
        /// The revision you last read. The change is refused when the resource has changed since.
        #[arg(long)]
        expected_revision: u64,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
}

#[derive(Args)]
pub struct PutArgs {
    /// JSON specification to read.
    file: PathBuf,
    /// The revision you last read. If given, the change is refused when the resource has changed since.
    #[arg(long)]
    expected_revision: Option<u64>,
    /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
    #[arg(long)]
    operation_id: Option<String>,
}

// Options for `supertag get role-assignments`.
#[derive(Args)]
pub struct AssignmentListArgs {
    /// Only assignments of this Role.
    #[arg(long, default_value = "")]
    role: String,
    /// Only assignments to this Tag.
    #[arg(long, default_value = "")]
    tag: String,
    /// Only assignments in effect now.
    #[arg(long)]
    active: bool,
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 20)]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "")]
    cursor: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PermissionSpec {
    /// The resource ID; generated when omitted.
    #[serde(default)]
    pub(crate) set_id: String,
    /// The name clients show; defaults to the current one, or the ID for a new resource.
    pub(crate) display_name: Option<String>,
    #[serde(default)]
    approvers: Vec<String>,
    #[serde(default)]
    permissions: Vec<GrantSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Target {
    Runtime,
    Surface,
    Mcp,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GrantSpec {
    target: Target,
    action: String,
    #[serde(default)]
    surface_account_id: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    reference: String,
    #[serde(default)]
    resource: String,
    #[serde(default)]
    approval_required: bool,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
    #[serde(default)]
    additional_directories: Vec<String>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    methods: Vec<String>,
    #[serde(default)]
    credential: String,
}

impl From<PermissionSpec> for PermissionSet {
    fn from(spec: PermissionSpec) -> Self {
        Self {
            set_id: spec.set_id,
            name: spec.display_name.unwrap_or_default(),
            approvers: spec.approvers,
            permissions: spec
                .permissions
                .into_iter()
                .map(|grant| PolicyPermission {
                    target: match grant.target {
                        Target::Runtime => PolicyPermissionTarget::Runtime,
                        Target::Surface => PolicyPermissionTarget::Surface,
                        Target::Mcp => PolicyPermissionTarget::Mcp,
                    }
                    .into(),
                    action: grant.action,
                    surface_account_id: grant.surface_account_id,
                    scope: grant.scope,
                    reference: grant.reference,
                    resource: grant.resource,
                    approval_required: grant.approval_required,
                    paths: grant.paths,
                    exclude: grant.exclude,
                    additional_directories: grant.additional_directories,
                    hosts: grant.hosts,
                    methods: grant.methods,
                    credential: grant.credential,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ContextSpec {
    /// The resource ID; generated when omitted.
    #[serde(default)]
    pub(crate) set_id: String,
    /// The name clients show; defaults to the current one, or the ID for a new resource.
    pub(crate) display_name: Option<String>,
    #[serde(default)]
    items: Vec<ContextItemSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ContextItemSpec {
    item_key: String,
    #[serde(rename = "type")]
    kind: String,
    version: u32,
    #[serde(default)]
    required: bool,
    config: Value,
}

impl From<ContextSpec> for ContextSet {
    fn from(spec: ContextSpec) -> Self {
        Self {
            set_id: spec.set_id,
            name: spec.display_name.unwrap_or_default(),
            items: spec
                .items
                .into_iter()
                .map(|item| PolicyContextItem {
                    artifact_snapshot: None,
                    item_key: item.item_key,
                    r#type: item.kind,
                    version: item.version,
                    required: item.required,
                    config_json: item.config.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ResourceSpec {
    #[serde(default)]
    pub(crate) set_id: String,
    pub(crate) display_name: Option<String>,
    #[serde(default)]
    organization: bool,
    resources: Vec<LimitSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitSpec {
    resource: String,
    unit: String,
    limit: u64,
    #[serde(default)]
    period: String,
    #[serde(default)]
    reserve: u64,
}

impl From<ResourceSpec> for ResourceSet {
    fn from(spec: ResourceSpec) -> Self {
        Self {
            set_id: spec.set_id,
            name: spec.display_name.unwrap_or_default(),
            organization: spec.organization,
            resources: spec
                .resources
                .into_iter()
                .map(|limit| ResourceLimit {
                    resource: limit.resource,
                    unit: limit.unit,
                    period: limit.period,
                    limit: limit.limit,
                    reserve: limit.reserve,
                })
                .collect(),
            ..Default::default()
        }
    }
}

fn limit_json(rule: ResourceLimit) -> Value {
    json!({"resource":rule.resource, "unit":rule.unit, "limit":rule.limit, "period":rule.period, "reserve":rule.reserve})
}

fn resource_json(set: ResourceSet) -> Value {
    json!({"set_id":set.set_id, "name":set.name, "revision":set.revision, "organization":set.organization,
        "resources":set.resources.into_iter().map(limit_json).collect::<Vec<_>>()})
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RoleState {
    #[default]
    Active,
    Retired,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct RoleSpec {
    /// The resource ID; generated when omitted.
    #[serde(default)]
    pub(crate) role_id: String,
    /// The name clients show; defaults to the current one, or the ID for a new resource.
    pub(crate) display_name: Option<String>,
    purpose: String,
    /// Ongoing duties, in order: a plain string, or `{text, standing, id}`.
    #[serde(default)]
    responsibilities: Vec<ResponsibilitySpec>,
    /// How the Tag works in this Role.
    #[serde(default)]
    instructions: String,
    /// What success looks like in this Role.
    #[serde(default)]
    success: String,
    #[serde(default, rename = "permissionSets")]
    permission_set_ids: Vec<String>,
    #[serde(default, rename = "contextSets")]
    context_set_ids: Vec<String>,
    resource_sets: Option<Vec<String>>,
    #[serde(default)]
    status: RoleState,
    execution: Option<ExecutionSpec>,
}

/// One responsibility: its text alone, or the text with a standing flag and an optional ID.
#[derive(Deserialize)]
#[serde(untagged)]
enum ResponsibilitySpec {
    Text(String),
    Detailed(DetailedResponsibility),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DetailedResponsibility {
    #[serde(default)]
    id: String,
    text: String,
    #[serde(default)]
    standing: bool,
    #[serde(default)]
    paused: bool,
    budget_limit_minor: Option<u64>,
    budget_currency: Option<String>,
    task_limit: Option<u64>,
    runtime_actions: Option<Vec<String>>,
}

impl From<ResponsibilitySpec> for RoleResponsibility {
    fn from(spec: ResponsibilitySpec) -> Self {
        match spec {
            ResponsibilitySpec::Text(text) => Self {
                text,
                ..Default::default()
            },
            ResponsibilitySpec::Detailed(item) => Self {
                id: item.id,
                text: item.text,
                standing: item.standing,
                paused: item.paused,
                budget_limit_minor: item.budget_limit_minor,
                budget_currency: item.budget_currency,
                task_limit: item.task_limit,
                runtime_actions: item
                    .runtime_actions
                    .map(|actions| DutyRuntimeActions { actions }),
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ExecutionSpec {
    harness: Option<String>,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    efforts: Vec<String>,
}

impl From<ExecutionSpec> for PolicyExecutionSettings {
    fn from(execution: ExecutionSpec) -> Self {
        Self {
            harness: execution.harness,
            models: execution.models,
            efforts: execution.efforts,
        }
    }
}

impl From<RoleSpec> for Role {
    fn from(spec: RoleSpec) -> Self {
        Self {
            role_id: spec.role_id,
            name: spec.display_name.unwrap_or_default(),
            purpose: spec.purpose,
            responsibilities: spec.responsibilities.into_iter().map(Into::into).collect(),
            instructions: spec.instructions,
            success: spec.success,
            permission_set_ids: spec.permission_set_ids,
            context_set_ids: spec.context_set_ids,
            resource_sets: spec.resource_sets.map(|ids| ResourceSetReferences { ids }),
            status: match spec.status {
                RoleState::Active => RoleStatus::Active,
                RoleState::Retired => RoleStatus::Retired,
            }
            .into(),
            execution: spec.execution.map(Into::into),
            ..Default::default()
        }
    }
}

fn spec<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let file = std::fs::File::open(path).context("open policy specification")?;
    if file.metadata()?.len() > MAX_MESSAGE_BYTES as u64 {
        bail!("policy specification exceeds the request limit");
    }
    serde_json::from_reader(file).context("read policy specification")
}

fn operation_id(id: Option<String>) -> String {
    id.unwrap_or_else(|| Uuid::new_v4().to_string())
}

// Options for `supertag get roles`, `permission-sets`, and `context-sets`.
#[derive(Args)]
pub struct ListArgs {
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 20, conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

// Options for `supertag delete permission-set` and `context-set`, which delete an unused set.
#[derive(Args)]
pub struct DeleteArgs {
    /// The revision you last read. The change is refused when the resource has changed since.
    #[arg(long)]
    expected_revision: u64,
    /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
    #[arg(long)]
    operation_id: Option<String>,
    /// Check the deletion and show what it would remove, without deleting anything.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

fn client(channel: ProtocolChannel) -> policy_catalog_client::PolicyCatalogClient<ProtocolChannel> {
    policy_catalog_client::PolicyCatalogClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

/// An older Gateway can drop a new field on an existing RPC. Verify that both it and
/// the Control Plane speak the new catalog methods before writing an attachment.
pub(crate) async fn require_resource_sets(channel: &ProtocolChannel, token: &str) -> Result<()> {
    client(channel.clone())
        .list_resource_sets(request(
            ListPolicyResourcesRequest {
                limit: 1,
                cursor: String::new(),
            },
            token,
        )?)
        .await
        .context("Resource Sets require a Gateway and Control Plane with Resource Set support")?;
    Ok(())
}

/// A catalog resource by ID or name.
pub(crate) async fn fetch(
    channel: ProtocolChannel,
    token: &str,
    kind: Kind,
    reference: String,
) -> Result<Value> {
    let mut client = client(channel);
    let input = request(GetPolicyResourceRequest { reference }, token)?;
    Ok(match kind {
        Kind::PermissionSet => {
            permission_json(client.get_permission_set(input).await?.into_inner())
        }
        Kind::ContextSet => context_json(client.get_context_set(input).await?.into_inner())?,
        Kind::ResourceSet => resource_json(client.get_resource_set(input).await?.into_inner()),
        Kind::Role => role_json(client.get_role(input).await?.into_inner()),
    })
}

pub(crate) async fn list(connection: Connection, kind: Kind, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel);
    let input = request(
        ListPolicyResourcesRequest {
            limit: args.limit,
            cursor: args.cursor,
        },
        &token,
    )?;
    Ok(match kind {
        Kind::PermissionSet => {
            let page = client.list_permission_sets(input).await?.into_inner();
            json!({ "permission_sets": page.permission_sets.into_iter().map(permission_json).collect::<Vec<_>>(), "next_cursor":page.next_cursor })
        }
        Kind::ContextSet => {
            let page = client.list_context_sets(input).await?.into_inner();
            json!({ "context_sets": page.context_sets.into_iter().map(context_json).collect::<Result<Vec<_>>>()?, "next_cursor":page.next_cursor })
        }
        Kind::ResourceSet => {
            let page = client.list_resource_sets(input).await?.into_inner();
            json!({ "resource_sets": page.resource_sets.into_iter().map(resource_json).collect::<Vec<_>>(), "next_cursor":page.next_cursor })
        }
        Kind::Role => {
            let page = client.list_roles(input).await?.into_inner();
            json!({ "roles": page.roles.into_iter().map(role_json).collect::<Vec<_>>(), "next_cursor":page.next_cursor })
        }
    })
}

/// Deletes an unused Permission Set, Context Set or Resource Set.
pub(crate) async fn delete(
    connection: Connection,
    kind: Kind,
    reference: String,
    args: DeleteArgs,
) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel);
    let input = request(
        DeletePolicyResourceRequest {
            reference,
            expected_revision: args.expected_revision,
            operation_id: operation_id(args.operation_id),
            dry_run: args.dry_run,
        },
        &token,
    )?;
    let deleted = match kind {
        Kind::PermissionSet => client.delete_permission_set(input).await?,
        Kind::ContextSet => client.delete_context_set(input).await?,
        Kind::ResourceSet => client.delete_resource_set(input).await?,
        Kind::Role => bail!("Retire a Role by replacing its specification with status retired"),
    }
    .into_inner()
    .deleted;
    Ok(json!({ "deleted": deleted }))
}

/// Create or replace a Role or a set from its JSON specification.
pub async fn put(connection: Connection, kind: Kind, args: PutArgs) -> Result<()> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel.clone());
    let operation_id = operation_id(args.operation_id);
    let expected_revision = args.expected_revision;
    let output = match kind {
        Kind::PermissionSet => permission_json(
            client
                .put_permission_set(request(
                    PutPermissionSetRequest {
                        operation_id,
                        expected_revision,
                        permission_set: Some(spec::<PermissionSpec>(&args.file)?.into()),
                    },
                    &token,
                )?)
                .await?
                .into_inner(),
        ),
        Kind::ContextSet => context_json(
            client
                .put_context_set(request(
                    PutContextSetRequest {
                        operation_id,
                        expected_revision,
                        context_set: Some(spec::<ContextSpec>(&args.file)?.into()),
                    },
                    &token,
                )?)
                .await?
                .into_inner(),
        )?,
        Kind::ResourceSet => resource_json(
            client
                .put_resource_set(request(
                    PutResourceSetRequest {
                        operation_id,
                        expected_revision,
                        resource_set: Some(spec::<ResourceSpec>(&args.file)?.into()),
                    },
                    &token,
                )?)
                .await?
                .into_inner(),
        ),
        Kind::Role => {
            let role = spec::<RoleSpec>(&args.file)?;
            if role.resource_sets.is_some() {
                require_resource_sets(&channel, &token).await?;
            }
            role_json(
                client
                    .put_role(request(
                        PutRoleRequest {
                            operation_id,
                            expected_revision,
                            role: Some(role.into()),
                        },
                        &token,
                    )?)
                    .await?
                    .into_inner(),
            )
        }
    };
    crate::terminal::print_json(&output)?;
    Ok(())
}

pub async fn run_set(
    connection: Connection,
    kind: surface_setup::SetKind,
    command: SetCommand,
) -> Result<()> {
    match command {
        SetCommand::Put(args) => {
            let kind = match kind {
                surface_setup::SetKind::PermissionSet => Kind::PermissionSet,
                surface_setup::SetKind::ContextSet => Kind::ContextSet,
            };
            put(connection, kind, args).await
        }
        SetCommand::Activate(args) => surface_setup::activation(true, kind, args).await,
        SetCommand::Deactivate(args) => surface_setup::activation(false, kind, args).await,
    }
}

pub(crate) async fn list_assignments(
    connection: Connection,
    args: AssignmentListArgs,
) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let status = if args.active {
        RoleAssignmentStatus::Active
    } else {
        RoleAssignmentStatus::Unspecified
    };
    let page = client(channel)
        .list_role_assignments(request(
            ListRoleAssignmentsRequest {
                role: args.role,
                tag_id: args.tag,
                status: status.into(),
                limit: args.limit,
                cursor: args.cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(
        json!({ "assignments": page.assignments.into_iter().map(assignment_json).collect::<Vec<_>>(), "next_cursor":page.next_cursor }),
    )
}

pub async fn run_assignment(connection: Connection, command: AssignmentCommand) -> Result<()> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel.clone());
    let assignment = match command {
        AssignmentCommand::Create {
            role,
            tag_id,
            operation_id: id,
        } => {
            // Say what the Tag gains, on standard error so the assignment stays JSON.
            let mut operator = operator_client::OperatorClient::new(channel.clone())
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES);
            let before =
                crate::tag_policy::read(&mut operator, &mut client, &token, &tag_id).await?;
            let assignment = client
                .assign_role(request(
                    AssignRoleRequest {
                        role,
                        tag_id: tag_id.clone(),
                        operation_id: operation_id(id),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            let after =
                crate::tag_policy::read(&mut operator, &mut client, &token, &tag_id).await?;
            for line in crate::tag_policy::gains(Some(&before), &after) {
                errln!("{line}");
            }
            assignment
        }
        AssignmentCommand::Deactivate {
            assignment_id,
            expected_revision,
            operation_id: id,
        } => client
            .deactivate_role_assignment(request(
                DeactivateRoleAssignmentRequest {
                    assignment_id,
                    expected_revision,
                    operation_id: operation_id(id),
                },
                &token,
            )?)
            .await?
            .into_inner(),
    };
    crate::terminal::print_json(&assignment_json(assignment))?;
    Ok(())
}

pub(crate) fn permission_json(set: PermissionSet) -> Value {
    let permissions = set.permissions.into_iter().map(|grant| {
        let mut value = json!({
            "permission_id":grant.permission_id, "target":grant.target().as_str_name().trim_start_matches("POLICY_PERMISSION_TARGET_").to_ascii_lowercase(),
            "action":grant.action, "surface_account_id":grant.surface_account_id, "scope":grant.scope,
            "reference":grant.reference, "resource":grant.resource, "approval_required":grant.approval_required,
        });
        // Path and network scopes appear only on the grants that have them.
        for (key, values) in [
            ("paths", grant.paths),
            ("exclude", grant.exclude),
            ("additional_directories", grant.additional_directories),
            ("hosts", grant.hosts),
            ("methods", grant.methods),
        ] {
            if !values.is_empty() {
                value[key] = json!(values);
            }
        }
        if !grant.credential.is_empty() {
            value["credential"] = json!(grant.credential);
        }
        value
    }).collect::<Vec<_>>();
    json!({ "set_id":set.set_id, "name":set.name, "revision":set.revision, "approvers":set.approvers, "permissions":permissions })
}

pub(crate) fn context_json(set: ContextSet) -> Result<Value> {
    let items = set.items.into_iter().map(|item| -> Result<Value> {
        Ok(json!({
            "item_id":item.item_id, "item_key":item.item_key, "type":item.r#type,
            "version":item.version, "required":item.required, "config":serde_json::from_str::<Value>(&item.config_json)?,
        }))
    }).collect::<Result<Vec<_>>>()?;
    Ok(json!({ "set_id":set.set_id, "name":set.name, "revision":set.revision, "items":items }))
}

pub(crate) fn role_json(role: Role) -> Value {
    json!({
        "role_id":role.role_id, "name":role.name, "purpose":role.purpose,
        "responsibilities":role.responsibilities.iter().map(|item| json!({
            "id":item.id, "text":item.text, "standing":item.standing, "paused":item.paused,
            "budget_limit_minor":item.budget_limit_minor, "budget_currency":item.budget_currency,
            "task_limit":item.task_limit, "runtime_actions":item.runtime_actions.as_ref().map(|r| &r.actions)
        })).collect::<Vec<_>>(),
        "instructions":role.instructions, "success":role.success,
        "resource_set_ids":role.resource_sets.as_ref().map(|r| r.ids.as_slice()).unwrap_or_default(),
        "permission_set_ids":role.permission_set_ids, "context_set_ids":role.context_set_ids,
        "status":role.status().as_str_name().trim_start_matches("ROLE_STATUS_").to_ascii_lowercase(), "revision":role.revision,
        "execution":role.execution.map(|execution| json!({ "harness":execution.harness, "models":execution.models, "efforts":execution.efforts})),
    })
}

fn assignment_json(value: RoleAssignment) -> Value {
    json!({
        "assignment_id":value.assignment_id, "role_id":value.role_id, "tag_id":value.tag_id,
        "status":value.status().as_str_name().trim_start_matches("ROLE_ASSIGNMENT_STATUS_").to_ascii_lowercase(), "revision":value.revision,
    })
}
