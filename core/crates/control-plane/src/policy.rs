//! Reusable policy catalog and immutable, resolved admission snapshots.
use std::collections::{BTreeMap, BTreeSet};

use prost::Message;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::{
    ControlPlane, Store, StoreError,
    store::{MAILBOX_SEND_ACTION, Result, WORKSTREAM_POST_ACTION, invalid, name, resource_id},
    surface_policy::AdmissionSurface,
};

const RESOURCE_BYTES: usize = 192 * 1024;
const SNAPSHOT_BYTES: usize = 384 * 1024;
pub(crate) const PAGE_BYTES: usize = 768 * 1024;
const BUILTIN_HARNESSES: [(HarnessKind, &str); 5] = [
    (HarnessKind::Codex, "codex"),
    (HarnessKind::ClaudeCode, "claude-code"),
    (HarnessKind::OpenaiAgents, "openai-agents"),
    (HarnessKind::Opencode, "opencode"),
    (HarnessKind::Cursor, "cursor"),
];

/// The wire name of a built-in harness, such as `claude-code`; `None` for a custom adapter.
pub(crate) fn harness_wire_name(harness: HarnessKind) -> Option<&'static str> {
    BUILTIN_HARNESSES
        .iter()
        .find(|(kind, _)| *kind == harness)
        .map(|(_, name)| *name)
}

pub(crate) fn harness_for_name(name: &str) -> Option<HarnessKind> {
    BUILTIN_HARNESSES
        .iter()
        .find(|(_, candidate)| *candidate == name)
        .map(|(kind, _)| *kind)
}

pub(crate) fn operator(principal: &str) -> Result<()> {
    if principal
        .strip_prefix("operator:")
        .is_none_or(str::is_empty)
    {
        return Err(StoreError::PermissionDenied);
    }
    name("operator principal", principal)
}
fn bounded(value: &str, label: &str, maximum: usize, empty: bool) -> Result<String> {
    let value = value.trim();
    if (!empty && value.is_empty())
        || value.encode_utf16().count() > maximum
        || value.chars().any(|c| c == '\0')
    {
        return Err(invalid(&format!(
            "{label} is empty or exceeds its supported length"
        )));
    }
    Ok(value.into())
}
fn identity(value: &str, label: &str) -> Result<String> {
    let value = value.trim();
    name(label, value)?;
    Ok(value.into())
}
/// A policy resource's display name: 1–256 bytes without control characters, trimmed.
fn display_name(value: &str, label: &str) -> Result<String> {
    identity(value, label)
}
fn size<M: Message>(value: &M, maximum: usize) -> Result<()> {
    if value.encoded_len() > maximum {
        return Err(invalid("policy exceeds its supported encoded size"));
    }
    Ok(())
}
pub(crate) fn decode<M: Message + Default>(bytes: &[u8]) -> Result<M> {
    M::decode(bytes).map_err(|_| StoreError::FailedPrecondition("stored policy is invalid".into()))
}
pub(crate) fn snapshot_from_row(row: &AnyRow) -> Result<Option<RunPolicySnapshot>> {
    let bytes: Vec<u8> = row.try_get("policy_snapshot")?;
    if bytes.is_empty() {
        Ok(None)
    } else {
        Ok(Some(decode(&bytes)?))
    }
}
pub(crate) fn digest<M: Message>(method: &str, input: &M) -> String {
    let mut hash = Sha256::new();
    hash.update(method.as_bytes());
    hash.update([0]);
    hash.update(input.encode_to_vec());
    format!("{:x}", hash.finalize())
}
pub(crate) async fn replay<M: Message + Default>(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    operation: &str,
    request_digest: &str,
) -> Result<Option<M>> {
    let row=sqlx::query("SELECT request_digest,response FROM supertag_v2_policy_operations WHERE principal=$1 AND operation_id=$2").bind(principal).bind(operation).fetch_optional(&mut **tx).await?;
    if let Some(row) = row {
        if row.try_get::<String, _>("request_digest")? != request_digest {
            return Err(StoreError::Conflict(
                "operation ID was already used for different policy input".into(),
            ));
        }
        return Ok(Some(decode(&row.try_get::<Vec<u8>, _>("response")?)?));
    }
    Ok(None)
}
pub(crate) async fn receipt<M: Message>(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    operation: &str,
    request_digest: &str,
    response: &M,
) -> Result<()> {
    sqlx::query("INSERT INTO supertag_v2_policy_operations (principal,operation_id,request_digest,response) VALUES ($1,$2,$3,$4)").bind(principal).bind(operation).bind(request_digest).bind(response.encode_to_vec()).execute(&mut **tx).await?;
    Ok(())
}

pub(crate) trait Resource: Message + Default + Clone {
    const TABLE: &'static str;
    const KEY: &'static str;
    const KIND: &'static str;
    const APPLY_KIND: &'static str;
    /// How errors name the resource's ID, such as "Role ID".
    const ID_LABEL: &'static str;
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn set_name(&mut self, name: String);
    fn revision(&self) -> u64;
    fn set_identity(&mut self, id: String, revision: u64);
    fn normalize(&mut self, prior: Option<&Self>) -> Result<()>;
}

// The CLI previews these declarations with the same canonicalization used on write.
macro_rules! manifest_normalizer {
    ($function:ident, $resource:ty) => {
        pub fn $function(value: &mut $resource, prior: Option<&$resource>) -> Result<()> {
            value.normalize(prior)?;
            size(value, RESOURCE_BYTES)
        }
    };
}

manifest_normalizer!(normalize_manifest_context, ContextSet);
manifest_normalizer!(normalize_manifest_permission, PermissionSet);
manifest_normalizer!(normalize_manifest_role, Role);
manifest_normalizer!(normalize_manifest_resource, ResourceSet);
macro_rules! resource_fields {
    ($ty:ty,$table:literal,$key:ident,$kind:literal,$label:literal) => {
        const TABLE: &'static str = $table;
        const ID_LABEL: &'static str = $label;
        const KEY: &'static str = stringify!($key);
        const KIND: &'static str = $kind;
        const APPLY_KIND: &'static str = stringify!($ty);
        fn id(&self) -> &str {
            &self.$key
        }
        fn name(&self) -> &str {
            &self.name
        }
        fn set_name(&mut self, name: String) {
            self.name = name;
        }
        fn revision(&self) -> u64 {
            self.revision
        }
        fn set_identity(&mut self, id: String, revision: u64) {
            self.$key = id;
            self.revision = revision;
        }
    };
}
impl Resource for PermissionSet {
    resource_fields!(
        PermissionSet,
        "supertag_v2_permission_sets",
        set_id,
        "permission-set",
        "Permission Set ID"
    );
    fn normalize(&mut self, prior: Option<&Self>) -> Result<()> {
        self.name = display_name(&self.name, "Permission Set display name")?;
        if self.approvers.len() > 50 || self.permissions.len() > 256 {
            return Err(invalid(
                "Permission Set has too many approvers or permissions",
            ));
        }
        let mut approvers = BTreeSet::new();
        for value in &self.approvers {
            const FORMAT: &str = "approvers must be operator:<id> or user:<name>";
            let (kind, id) = value
                .trim()
                .split_once(':')
                .ok_or_else(|| invalid(FORMAT))?;
            match kind {
                "operator" | "user" => {}
                // Approval is a person's check on a Tag's work, so no Tag decides one.
                "tag" => {
                    return Err(invalid(&format!(
                        "approver {value:?} names a Tag, and Tags never decide approval requests; {FORMAT}"
                    )));
                }
                _ => return Err(invalid(FORMAT)),
            }
            let id = bounded(id, "approver identity", 200, false)?;
            name("approver identity", &id)?;
            approvers.insert(format!("{kind}:{id}"));
        }
        self.approvers = approvers.into_iter().collect();
        let previous: BTreeMap<_, _> = prior
            .into_iter()
            .flat_map(|p| p.permissions.iter())
            .map(|p| (permission_key(p), p.permission_id.clone()))
            .collect();
        let mut permissions = BTreeMap::new();
        for mut p in std::mem::take(&mut self.permissions) {
            p.action = identity(&p.action, "permission action")?;
            p.surface_account_id = p.surface_account_id.trim().into();
            p.scope = p.scope.trim().into();
            p.reference = p.reference.trim().into();
            p.resource = p.resource.trim().into();
            let target = PolicyPermissionTarget::try_from(p.target).ok();
            if target != Some(PolicyPermissionTarget::Runtime)
                && (!p.paths.is_empty()
                    || !p.exclude.is_empty()
                    || !p.additional_directories.is_empty())
            {
                return Err(invalid(
                    "only runtime files:write and files:read permissions take paths, exclude, or additionalDirectories",
                ));
            }
            if target != Some(PolicyPermissionTarget::Runtime)
                && (!p.hosts.is_empty() || !p.methods.is_empty() || !p.credential.is_empty())
            {
                return Err(invalid(
                    "only runtime web:fetch permissions take hosts, methods, or credential",
                ));
            }
            match target {
                Some(PolicyPermissionTarget::Runtime) => {
                    if !p.surface_account_id.is_empty()
                        || !p.scope.is_empty()
                        || !p.reference.is_empty()
                        || !p.resource.is_empty()
                    {
                        return Err(invalid(
                            "runtime permission cannot carry surface or MCP resource fields",
                        ));
                    }
                    supertag_protocol::file_scope::normalize_permission(
                        &p.action,
                        supertag_protocol::file_scope::PermissionPaths {
                            paths: &mut p.paths,
                            exclude: &mut p.exclude,
                            additional_directories: &mut p.additional_directories,
                        },
                    )
                    .map_err(|reason| invalid(&reason))?;
                    supertag_protocol::network_scope::normalize_permission(
                        &p.action,
                        supertag_protocol::network_scope::PermissionNetwork {
                            hosts: &mut p.hosts,
                            methods: &mut p.methods,
                            credential: &mut p.credential,
                            paths: &mut p.paths,
                        },
                    )
                    .map_err(|reason| invalid(&reason))?;
                }
                Some(PolicyPermissionTarget::Surface) => {
                    name("surface account", &p.surface_account_id)?;
                    name("surface scope", &p.scope)?;
                    if p.reference.len() > 2048 || !p.resource.is_empty() {
                        return Err(invalid("invalid surface permission reference or resource"));
                    }
                }
                Some(PolicyPermissionTarget::Mcp) => {
                    if !p.surface_account_id.is_empty()
                        || !p.scope.is_empty()
                        || !p.reference.is_empty()
                    {
                        return Err(invalid("MCP permission cannot carry surface fields"));
                    }
                    validate_mcp(&p.action, &p.resource)?;
                }
                _ => return Err(invalid("permission target is required")),
            }
            let key = permission_key(&p);
            p.permission_id = element_id(&p.permission_id, previous.get(&key))?;
            if let Some(old) = permissions.insert(key, p.clone())
                && old.approval_required != p.approval_required
            {
                return Err(invalid(
                    "duplicate permission has conflicting approval requirements",
                ));
            }
        }
        self.permissions = permissions.into_values().collect();
        Ok(())
    }
}
fn permission_key(p: &PolicyPermission) -> String {
    // Two grants of one action with different path or network scopes stay distinct.
    if !p.hosts.is_empty() || !p.methods.is_empty() || !p.credential.is_empty() {
        return serde_json::to_string(&(
            p.target,
            &p.action,
            &p.surface_account_id,
            &p.scope,
            &p.resource,
            ("network", &p.hosts, &p.methods, &p.credential, &p.paths),
        ))
        .expect("permission key serializes");
    }
    if p.paths.is_empty() && p.exclude.is_empty() && p.additional_directories.is_empty() {
        serde_json::to_string(&(
            p.target,
            &p.action,
            &p.surface_account_id,
            &p.scope,
            &p.resource,
        ))
    } else {
        serde_json::to_string(&(
            p.target,
            &p.action,
            &p.surface_account_id,
            &p.scope,
            &p.resource,
            (&p.paths, &p.exclude, &p.additional_directories),
        ))
    }
    .expect("strings serialize")
}
fn element_id(input: &str, prior: Option<&String>) -> Result<String> {
    if !input.is_empty() && prior.is_none_or(|old| old != input) {
        return Err(invalid(
            "policy element identity must match its existing grant or item",
        ));
    }
    Ok(prior.cloned().unwrap_or_else(|| Uuid::new_v4().to_string()))
}
fn validate_mcp(action: &str, resource: &str) -> Result<()> {
    if !action.contains('/') {
        return Err(invalid("MCP action must be server/tool"));
    }
    if supertag_protocol::mcp::parse_action(action).is_none() {
        return Err(invalid("invalid or reserved MCP server/tool permission"));
    }
    if !resource.is_empty() {
        let Some((kind, value)) = resource.split_once(':') else {
            return Err(invalid("MCP resource must be kind:value"));
        };
        if kind.is_empty()
            || kind.len() > 40
            || !kind.bytes().next().is_some_and(|c| c.is_ascii_lowercase())
            || !kind
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || value.is_empty()
            || value.len() > 400
            || !value.bytes().all(|c| (33..=126).contains(&c) && c != b'*')
        {
            return Err(invalid("invalid MCP resource"));
        }
    }
    Ok(())
}
impl Resource for ContextSet {
    resource_fields!(
        ContextSet,
        "supertag_v2_context_sets",
        set_id,
        "context-set",
        "Context Set ID"
    );
    fn normalize(&mut self, prior: Option<&Self>) -> Result<()> {
        self.name = display_name(&self.name, "Context Set display name")?;
        if self.items.len() > 256 {
            return Err(invalid("Context Set has too many items"));
        }
        let previous: BTreeMap<_, _> = prior
            .into_iter()
            .flat_map(|p| p.items.iter())
            .map(|p| (p.item_key.clone(), p.item_id.clone()))
            .collect();
        let mut items = BTreeMap::new();
        for mut item in std::mem::take(&mut self.items) {
            item.item_key = identity(&item.item_key, "context item key")?;
            item.r#type = identity(&item.r#type, "context type")?;
            if item.version == 0 || item.config_json.len() > 64 * 1024 {
                return Err(invalid("context version or configuration is invalid"));
            }
            let mut config: serde_json::Value = serde_json::from_str(&item.config_json)
                .map_err(|_| invalid("context configuration must be a JSON object"))?;
            if !config.is_object() {
                return Err(invalid("context configuration must be a JSON object"));
            }
            validate_context(&item, &mut config)?;
            item.config_json = serde_json::to_string(&config)?;
            item.item_id = element_id(&item.item_id, previous.get(&item.item_key))?;
            if items.insert(item.item_key.clone(), item).is_some() {
                return Err(invalid("Context Set item keys must be unique"));
            }
        }
        self.items = items.into_values().collect();
        Ok(())
    }
}
fn validate_context(item: &PolicyContextItem, config: &mut serde_json::Value) -> Result<()> {
    if matches!(
        item.r#type.as_str(),
        "supertag/skill" | "supertag/artifacts"
    ) && item.version != 1
    {
        return Err(invalid("unsupported built-in Context version"));
    }
    if item.r#type == "supertag/skill" {
        if config
            .as_object()
            .expect("validated object")
            .keys()
            .any(|key| !matches!(key.as_str(), "reference" | "version" | "digest"))
        {
            return Err(invalid("unsupported Skill Context configuration field"));
        }
        if config
            .get("reference")
            .and_then(serde_json::Value::as_str)
            .is_none_or(|v| v.trim().is_empty())
        {
            return Err(invalid("skill context requires a reference"));
        }
        if crate::context::is_wildcard(config) {
            // `*` loads whatever Skills a Run's host has, so it can neither be required nor
            // pin one package.
            if item.required {
                return Err(invalid(
                    "a Skill Context Item with reference \"*\" cannot be required; set required: false or name the Skill",
                ));
            }
            if config.get("version").is_some() || config.get("digest").is_some() {
                return Err(invalid(
                    "a Skill Context Item with reference \"*\" cannot pin a version or digest; name the Skill to pin it",
                ));
            }
        }
        for key in ["version", "digest"] {
            if config
                .get(key)
                .is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid(
                    "skill context version and digest must be nonempty strings",
                ));
            }
        }
        for value in config
            .as_object_mut()
            .expect("validated object")
            .values_mut()
        {
            *value =
                serde_json::Value::String(value.as_str().expect("validated string").trim().into());
        }
    }
    if item.artifact_snapshot.is_some() {
        return Err(invalid(
            "Context Item snapshots are assigned only at admission",
        ));
    }
    if item.r#type == "supertag/artifacts" {
        if config
            .get("sourceRouteId")
            .and_then(serde_json::Value::as_str)
            .is_none_or(|v| v.trim().is_empty())
            || config
                .pointer("/selection/match")
                .and_then(serde_json::Value::as_str)
                != Some("shared-resource")
        {
            return Err(invalid(
                "artifact context requires a source Route and shared-resource selection",
            ));
        }
        if config
            .get("selection")
            .and_then(serde_json::Value::as_object)
            .is_none_or(|selection| {
                selection
                    .keys()
                    .any(|key| !matches!(key.as_str(), "match" | "maxAgeDays" | "limit"))
            })
        {
            return Err(invalid("unsupported artifact selection field"));
        }
        for (key, maximum) in [("maxAgeDays", 3650), ("limit", 5)] {
            if config
                .pointer(&format!("/selection/{key}"))
                .and_then(serde_json::Value::as_u64)
                .is_none_or(|n| n == 0 || n > maximum)
            {
                return Err(invalid(
                    "artifact context selection requires positive bounds",
                ));
            }
        }
        // Legacy artifact configuration retains only these versioned fields.
        *config = serde_json::json!({"sourceRouteId":config["sourceRouteId"].as_str().expect("validated Route").trim(),"selection":config["selection"]});
    }
    Ok(())
}
impl Resource for ResourceSet {
    resource_fields!(
        ResourceSet,
        "supertag_v2_resource_sets",
        set_id,
        "resource-set",
        "Resource Set ID"
    );
    fn normalize(&mut self, _: Option<&Self>) -> Result<()> {
        self.name = display_name(&self.name, "Resource Set display name")?;
        crate::resources::normalize(&mut self.resources)
    }
}
impl Resource for Role {
    resource_fields!(Role, "supertag_v2_roles", role_id, "role", "Role ID");
    fn normalize(&mut self, prior: Option<&Self>) -> Result<()> {
        if self.resource_sets.is_none() {
            self.resource_sets = prior.and_then(|role| role.resource_sets.clone());
        }
        if let Some(sets) = &mut self.resource_sets {
            sets.ids = references(&sets.ids)?;
        }
        self.name = bounded(&self.name, "Role display name", 100, false)?;
        name("Role display name", &self.name)?;
        self.purpose = bounded(&self.purpose, "Role purpose", 1000, false)?;
        self.instructions = self.instructions.trim().into();
        if self.instructions.len() > 32768 || self.instructions.contains('\0') {
            return Err(invalid("Role instructions exceed 32 KiB or contain NUL"));
        }
        if self.status == 0 {
            self.status = RoleStatus::Active as i32;
        }
        if !matches!(
            RoleStatus::try_from(self.status),
            Ok(RoleStatus::Active | RoleStatus::Retired)
        ) {
            return Err(invalid("invalid Role status"));
        }
        self.permission_set_ids = references(&self.permission_set_ids)?;
        self.context_set_ids = references(&self.context_set_ids)?;
        self.execution = normalize_execution(self.execution.take())?;
        self.responsibilities = responsibilities(std::mem::take(&mut self.responsibilities))?;
        self.success = self.success.trim().into();
        if self.success.len() > 8192 || self.success.contains('\0') {
            return Err(invalid("Role success exceeds 8 KiB or contains NUL"));
        }
        Ok(())
    }
}
/// A Role's responsibilities, trimmed, in order. A standing one without an ID gets the first 12
/// hex digits of its text's SHA-256, so events can refer to it by a stable key.
fn responsibilities(input: Vec<RoleResponsibility>) -> Result<Vec<RoleResponsibility>> {
    if input.len() > 64 {
        return Err(invalid("a Role may have at most 64 responsibilities"));
    }
    let mut ids = BTreeSet::new();
    let mut texts = BTreeSet::new();
    input
        .into_iter()
        .map(|mut item| {
            crate::duty_limits::validate(&item)?;
            item.text = bounded(&item.text, "Role responsibility", 1000, false)?;
            item.id = item.id.trim().into();
            if item.id.is_empty() && item.standing {
                item.id = format!("{:x}", Sha256::digest(item.text.as_bytes()))[..12].into();
            }
            if !item.id.is_empty() {
                resource_id("Role responsibility ID", &item.id)?;
                if !ids.insert(item.id.clone()) {
                    return Err(invalid(&format!(
                        "Role responsibility ID {} is used twice",
                        item.id
                    )));
                }
            }
            if !texts.insert(item.text.clone()) {
                return Err(invalid("a Role lists the same responsibility twice"));
            }
            Ok(item)
        })
        .collect()
}
/// What a Tag reads about one of its Roles at the start of every Run.
pub(crate) fn role_instructions(role: &Role) -> String {
    let mut text = format!(
        "\n\nYou are acting in the {} Role.\nPurpose: {}",
        role.name, role.purpose
    );
    if !role.responsibilities.is_empty() {
        text.push_str("\nResponsibilities:");
        for item in &role.responsibilities {
            text.push_str(&format!("\n- {}", item.text));
            if item.standing {
                text.push_str(" (standing: act when assigned an event for this duty)");
            }
        }
    }
    if !role.instructions.is_empty() {
        text.push_str(&format!("\nHow you work:\n{}", role.instructions));
    }
    if !role.success.is_empty() {
        text.push_str(&format!("\nWhat success looks like:\n{}", role.success));
    }
    text
}
fn references(input: &[String]) -> Result<Vec<String>> {
    if input.len() > 64 {
        return Err(invalid("a Role may reference at most 64 of each Set"));
    }
    input
        .iter()
        .map(|id| resource_id("Set ID", id).map(|()| id.clone()))
        .collect::<Result<BTreeSet<_>>>()
        .map(|s| s.into_iter().collect())
}
pub(crate) fn normalize_execution(
    input: Option<PolicyExecutionSettings>,
) -> Result<Option<PolicyExecutionSettings>> {
    let Some(mut execution) = input else {
        return Ok(None);
    };
    if let Some(harness) = execution.harness.as_mut() {
        *harness = harness.trim().to_lowercase();
        if harness.is_empty()
            || harness.len() > 63
            || !harness
                .bytes()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || !harness.bytes().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
            })
        {
            return Err(invalid("invalid execution harness"));
        }
    }
    if execution.models.len() > 32 || execution.efforts.len() > 3 {
        return Err(invalid("too many execution models or efforts"));
    }
    let mut seen = BTreeSet::new();
    let mut models = vec![];
    for model in execution.models {
        let model = bounded(&model, "model name", 200, false)?;
        if model
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(invalid("execution models must be identifiers"));
        }
        if !seen.insert(model.clone()) {
            return Err(invalid("execution models must not repeat"));
        }
        models.push(model);
    }
    execution.models = models;
    seen.clear();
    let mut efforts = vec![];
    for effort in execution.efforts {
        if !matches!(effort.as_str(), "low" | "medium" | "high") {
            return Err(invalid("effort must be low, medium, or high"));
        }
        if !seen.insert(effort.clone()) {
            return Err(invalid("execution efforts must not repeat"));
        }
        efforts.push(effort);
    }
    execution.efforts = efforts;
    if execution.harness.is_none() && execution.models.is_empty() && execution.efforts.is_empty() {
        Ok(None)
    } else {
        Ok(Some(execution))
    }
}

pub fn normalize_tag_execution(
    harness: HarnessKind,
    input: Option<PolicyExecutionSettings>,
) -> Result<(HarnessKind, Option<PolicyExecutionSettings>)> {
    let execution = normalize_execution(input)?;
    let Some(name) = execution
        .as_ref()
        .and_then(|settings| settings.harness.as_deref())
    else {
        return Ok((harness, execution));
    };
    let selected =
        harness_for_name(name).ok_or_else(|| invalid("unsupported Tag execution harness"))?;
    if harness != HarnessKind::Unspecified && harness != selected {
        return Err(invalid("Tag harness and execution settings disagree"));
    }
    Ok((selected, execution))
}

async fn optional_resource<M: Resource>(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
) -> Result<Option<M>> {
    let query = format!(
        "SELECT payload FROM {} WHERE {}=$1 OR name=$1 ORDER BY {} LIMIT 2",
        M::TABLE,
        M::KEY,
        M::KEY
    );
    let rows = sqlx::query(&query)
        .bind(reference)
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() > 1 {
        return Err(StoreError::Conflict("policy reference is ambiguous".into()));
    }
    rows.first()
        .map(|r| decode(&r.try_get::<Vec<u8>, _>("payload")?))
        .transpose()
}
async fn delete_policy_in<M: Resource>(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
    expected_revision: u64,
) -> Result<()> {
    let value = resource::<M>(tx, reference).await?;
    if expected_revision != value.revision() {
        return Err(StoreError::Conflict("policy revision changed".into()));
    }
    if M::APPLY_KIND == "ResourceSet" {
        crate::resources::require_unbound_in(tx, value.id()).await?;
    } else {
        let (references, locations) = match M::APPLY_KIND {
            "ContextSet" => (
                "supertag_v2_role_context_sets",
                "supertag_v2_surface_location_context_sets",
            ),
            "PermissionSet" => (
                "supertag_v2_role_permission_sets",
                "supertag_v2_surface_location_permission_sets",
            ),
            _ => return Err(invalid("unknown Set kind")),
        };
        let reference: Option<String> = sqlx::query_scalar(&format!(
            "SELECT role_id FROM {references} WHERE set_id=$1 LIMIT 1"
        ))
        .bind(value.id())
        .fetch_optional(&mut **tx)
        .await?;
        if reference.is_some() {
            return Err(StoreError::FailedPrecondition(
                "policy Set is still referenced by a Role".into(),
            ));
        }
        if let Some(tag) = tag_holding_in::<M>(tx, value.id()).await? {
            return Err(StoreError::FailedPrecondition(format!(
                "policy Set is still held by Tag {tag}"
            )));
        }
        let location: Option<String> = sqlx::query_scalar(&format!(
            "SELECT location_id FROM {locations} WHERE set_id=$1 LIMIT 1"
        ))
        .bind(value.id())
        .fetch_optional(&mut **tx)
        .await?;
        if location.is_some() {
            return Err(StoreError::FailedPrecondition(
                "policy Set is still referenced by a Surface location".into(),
            ));
        }
    }
    sqlx::query(&format!("DELETE FROM {} WHERE {}=$1", M::TABLE, M::KEY))
        .bind(value.id())
        .execute(&mut **tx)
        .await?;
    crate::apply_sets::forget(tx, M::APPLY_KIND, value.id()).await
}

pub(crate) async fn delete_permission_set_in(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
    expected_revision: u64,
) -> Result<()> {
    delete_policy_in::<PermissionSet>(tx, reference, expected_revision).await
}

pub(crate) async fn delete_context_set_in(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
    expected_revision: u64,
) -> Result<()> {
    delete_policy_in::<ContextSet>(tx, reference, expected_revision).await
}

pub(crate) async fn delete_resource_set_in(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
    expected_revision: u64,
) -> Result<()> {
    delete_policy_in::<ResourceSet>(tx, reference, expected_revision).await
}

/// The `supertag_v2_tags` column that lists the Sets of this kind a Tag holds itself.
fn tag_column<M: Resource>() -> &'static str {
    match M::APPLY_KIND {
        "ContextSet" => "context_set_ids",
        "ResourceSet" => "resource_set_ids",
        _ => "permission_set_ids",
    }
}

/// The first active Tag, by ID, that holds the Set itself.
async fn tag_holding_in<M: Resource>(
    tx: &mut Transaction<'_, Any>,
    set_id: &str,
) -> Result<Option<String>> {
    let column = tag_column::<M>();
    // The pattern only narrows the scan; each candidate's list decides.
    let rows = sqlx::query(&format!(
        "SELECT tag_id,{column} AS ids FROM supertag_v2_tags
         WHERE retired_at_ms IS NULL AND {column} LIKE $1 ORDER BY tag_id"
    ))
    .bind(format!("%{}%", serde_json::to_string(set_id)?))
    .fetch_all(&mut **tx)
    .await?;
    for row in rows {
        let ids: Vec<String> = serde_json::from_str(&row.try_get::<String, _>("ids")?)?;
        if ids.iter().any(|id| id == set_id) {
            return Ok(Some(row.try_get("tag_id")?));
        }
    }
    Ok(None)
}

/// The Sets of `M`'s kind a Tag being written holds itself, by ID: as requested, by ID or name,
/// else as they were. A new Tag holds none.
pub(crate) async fn tag_sets_in<M: Resource>(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    requested: Option<PolicySetReferences>,
) -> Result<Vec<String>> {
    let Some(requested) = requested else {
        let column = tag_column::<M>();
        let current: Option<String> = sqlx::query_scalar(&format!(
            "SELECT {column} FROM supertag_v2_tags WHERE tag_id=$1"
        ))
        .bind(tag_id)
        .fetch_optional(&mut **tx)
        .await?;
        return Ok(current
            .map(|ids| serde_json::from_str(&ids))
            .transpose()?
            .unwrap_or_default());
    };
    if requested.ids.len() > 64 {
        return Err(invalid("a Tag may hold at most 64 of each Set"));
    }
    let mut ids = BTreeSet::new();
    for reference in &requested.ids {
        name("policy reference", reference)?;
        ids.insert(resource::<M>(tx, reference).await?.id().to_owned());
    }
    Ok(ids.into_iter().collect())
}

/// The Permission Set and Context Set IDs a Tag row says the Tag holds itself.
pub(crate) fn tag_sets_from_row(row: &AnyRow) -> Result<(Vec<String>, Vec<String>)> {
    Ok((
        serde_json::from_str(&row.try_get::<String, _>("permission_set_ids")?)?,
        serde_json::from_str(&row.try_get::<String, _>("context_set_ids")?)?,
    ))
}

/// What a Tag holds: its active Roles, with their assignments, and the Sets it holds itself.
#[derive(Default)]
pub(crate) struct TagHoldings {
    pub roles: Vec<(RoleAssignment, Role)>,
    pub permission_set_ids: Vec<String>,
    pub context_set_ids: Vec<String>,
}

impl TagHoldings {
    /// Every Permission Set that applies to the Tag's work: its own and its Roles'.
    pub(crate) fn permission_sets(&self) -> BTreeSet<String> {
        let roles = self
            .roles
            .iter()
            .flat_map(|(_, role)| &role.permission_set_ids);
        self.permission_set_ids
            .iter()
            .chain(roles)
            .cloned()
            .collect()
    }
    /// Every Context Set that applies to the Tag's work: its own and its Roles'.
    pub(crate) fn context_sets(&self) -> BTreeSet<String> {
        let roles = self
            .roles
            .iter()
            .flat_map(|(_, role)| &role.context_set_ids);
        self.context_set_ids.iter().chain(roles).cloned().collect()
    }
}

/// The Tag's holdings as they stand; none for a Tag that does not exist.
pub(crate) async fn holdings_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<TagHoldings> {
    let Some(row) = sqlx::query(
        "SELECT permission_set_ids,context_set_ids FROM supertag_v2_tags WHERE tag_id=$1",
    )
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(TagHoldings::default());
    };
    let (permission_set_ids, context_set_ids) = tag_sets_from_row(&row)?;
    let rows = sqlx::query("SELECT a.* FROM supertag_v2_role_assignments a JOIN supertag_v2_roles r ON a.role_id=r.role_id WHERE a.tag_id=$1 AND a.status=1 AND r.status=1 ORDER BY a.role_id,a.assignment_id").bind(tag_id).fetch_all(&mut **tx).await?;
    if rows.len() > 128 {
        return Err(StoreError::FailedPrecondition(
            "too many active Role assignments to admit a Run".into(),
        ));
    }
    let mut roles = Vec::with_capacity(rows.len());
    for row in rows {
        let assignment = assignment_row(&row)?;
        let role = resource::<Role>(tx, &assignment.role_id).await?;
        roles.push((assignment, role));
    }
    Ok(TagHoldings {
        roles,
        permission_set_ids,
        context_set_ids,
    })
}

/// The current revision of a live policy resource; a retired Role has none.
pub(crate) async fn policy_revision_in(
    tx: &mut Transaction<'_, Any>,
    kind: &str,
    reference: &str,
) -> Result<Option<u64>> {
    Ok(match kind {
        "PermissionSet" => optional_resource::<PermissionSet>(tx, reference)
            .await?
            .map(|value| value.revision),
        "ContextSet" => optional_resource::<ContextSet>(tx, reference)
            .await?
            .map(|value| value.revision),
        "ResourceSet" => optional_resource::<ResourceSet>(tx, reference)
            .await?
            .map(|value| value.revision),
        "Role" => optional_resource::<Role>(tx, reference)
            .await?
            .filter(|value| value.status == RoleStatus::Active as i32)
            .map(|value| value.revision),
        _ => return Err(invalid("unknown policy kind")),
    })
}

/// Retires an active Role that no Tag holds. Retired Roles keep their history.
pub(crate) async fn retire_role_in(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
    expected_revision: u64,
) -> Result<()> {
    let mut value = resource::<Role>(tx, reference).await?;
    if expected_revision != value.revision {
        return Err(StoreError::Conflict("policy revision changed".into()));
    }
    let holder: Option<String> = sqlx::query_scalar(
        "SELECT tag_id FROM supertag_v2_role_assignments WHERE role_id=$1 AND status=$2 ORDER BY tag_id LIMIT 1",
    )
    .bind(&value.role_id)
    .bind(RoleAssignmentStatus::Active as i64)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(holder) = holder {
        return Err(StoreError::FailedPrecondition(format!(
            "Role is still assigned to Tag {holder}"
        )));
    }
    value.status = RoleStatus::Retired as i32;
    value.revision = increment(value.revision)?;
    // A retired Role no longer holds its Sets; its payload keeps the history.
    for table in [
        "supertag_v2_role_permission_sets",
        "supertag_v2_role_context_sets",
    ] {
        sqlx::query(&format!("DELETE FROM {table} WHERE role_id=$1"))
            .bind(&value.role_id)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query("UPDATE supertag_v2_roles SET revision=$1,status=$2,payload=$3 WHERE role_id=$4")
        .bind(value.revision as i64)
        .bind(value.status as i64)
        .bind(value.encode_to_vec())
        .bind(&value.role_id)
        .execute(&mut **tx)
        .await?;
    crate::resources::bind_in(tx, "Role", &value.role_id, &[]).await?;
    crate::apply_sets::forget(tx, "Role", &value.role_id).await
}

/// The Role `reference` names, by ID or name.
pub(crate) async fn role_in(tx: &mut Transaction<'_, Any>, reference: &str) -> Result<Role> {
    resource(tx, reference).await
}
async fn resource<M: Resource>(tx: &mut Transaction<'_, Any>, reference: &str) -> Result<M> {
    optional_resource(tx, reference)
        .await?
        .ok_or_else(|| StoreError::NotFound(format!("{} was not found", M::KIND)))
}
pub(crate) async fn resource_ids_in(
    tx: &mut Transaction<'_, Any>,
    references: &[String],
) -> Result<Vec<String>> {
    if references.len() > 64 {
        return Err(invalid("at most 64 Resource Sets may be attached"));
    }
    let mut ids = BTreeSet::new();
    for reference in references {
        name("Resource Set reference", reference)?;
        ids.insert(resource::<ResourceSet>(tx, reference).await?.set_id);
    }
    Ok(ids.into_iter().collect())
}
async fn prepare_resource<M: Resource>(
    tx: &mut Transaction<'_, Any>,
    mut value: M,
    expected: Option<u64>,
) -> Result<M> {
    if !value.id().is_empty() {
        resource_id(M::ID_LABEL, value.id())?;
    }
    let prior = if !value.id().is_empty() {
        optional_resource::<M>(tx, value.id()).await?
    } else if value.name().trim().is_empty() {
        None
    } else {
        optional_resource::<M>(tx, value.name().trim()).await?
    };
    if let Some(prior) = &prior {
        if expected != Some(prior.revision()) {
            return Err(StoreError::Conflict(
                "policy revision changed or expected revision is missing".into(),
            ));
        }
        if !value.id().is_empty() && value.id() != prior.id() {
            return Err(StoreError::Conflict(
                "policy identity belongs to another resource".into(),
            ));
        }
    } else if expected.is_some() {
        return Err(StoreError::Conflict(
            "new policy resource cannot have an expected revision".into(),
        ));
    }
    let id = if let Some(prior) = &prior {
        prior.id().into()
    } else if value.id().is_empty() {
        Uuid::new_v4().to_string()
    } else {
        value.id().into()
    };
    // An omitted display name keeps the current one; a new resource's is its ID.
    if value.name().trim().is_empty() {
        value.set_name(
            prior
                .as_ref()
                .map_or_else(|| id.clone(), |prior| prior.name().into()),
        );
    }
    value.normalize(prior.as_ref())?;
    for reference in [&id, value.name()] {
        if let Some(existing) = optional_resource::<M>(tx, reference).await?
            && existing.id() != id
        {
            return Err(StoreError::Conflict(
                "policy name or identity already exists".into(),
            ));
        }
    }
    // Deleting a Set never reuses its historical (identity, revision) pair.
    let revision = next_revision_in(tx, M::KIND, &id).await?;
    value.set_identity(id, revision);
    size(&value, RESOURCE_BYTES)?;
    Ok(value)
}

pub(crate) async fn next_revision_in(
    tx: &mut Transaction<'_, Any>,
    kind: &str,
    id: &str,
) -> Result<u64> {
    let historical: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM supertag_v2_policy_revisions WHERE kind=$1 AND resource_id=$2",
    )
    .bind(kind)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let revision = increment(historical.unwrap_or(0) as u64)?;
    sqlx::query("INSERT INTO supertag_v2_policy_revisions (kind,resource_id,revision) VALUES ($1,$2,$3) ON CONFLICT(kind,resource_id) DO UPDATE SET revision=excluded.revision")
        .bind(kind).bind(id).bind(revision as i64).execute(&mut **tx).await?;
    Ok(revision)
}
async fn save_resource<M: Resource>(tx: &mut Transaction<'_, Any>, value: &M) -> Result<()> {
    let query = format!(
        "INSERT INTO {} ({},name,revision,payload) VALUES ($1,$2,$3,$4) ON CONFLICT({}) DO UPDATE SET name=excluded.name,revision=excluded.revision,payload=excluded.payload",
        M::TABLE,
        M::KEY,
        M::KEY
    );
    sqlx::query(&query)
        .bind(value.id())
        .bind(value.name())
        .bind(value.revision() as i64)
        .bind(value.encode_to_vec())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u8,
    kind: String,
    scope: String,
    after: String,
}
pub(crate) fn page(
    input: &ListPolicyResourcesRequest,
    kind: &str,
    scope: &str,
) -> Result<(usize, String)> {
    let limit = if input.limit == 0 {
        50
    } else {
        input.limit.min(100)
    } as usize;
    if input.cursor.is_empty() {
        return Ok((limit, String::new()));
    }
    if input.cursor.len() > 4096 {
        return Err(invalid("invalid policy cursor"));
    }
    let cursor: Cursor =
        serde_json::from_str(&input.cursor).map_err(|_| invalid("invalid policy cursor"))?;
    if cursor.version != 1 || cursor.kind != kind || cursor.scope != scope {
        return Err(invalid("policy cursor does not match this list"));
    }
    Ok((limit, cursor.after))
}
pub(crate) fn next_cursor(kind: &str, scope: &str, after: &str) -> Result<String> {
    Ok(serde_json::to_string(&Cursor {
        version: 1,
        kind: kind.into(),
        scope: scope.into(),
        after: after.into(),
    })?)
}
async fn list<M: Resource>(
    tx: &mut Transaction<'_, Any>,
    input: &ListPolicyResourcesRequest,
) -> Result<(Vec<M>, String)> {
    let (limit, after) = page(input, M::KIND, "")?;
    let query = format!(
        "SELECT payload FROM {} WHERE {}>$1 ORDER BY {} LIMIT $2",
        M::TABLE,
        M::KEY,
        M::KEY
    );
    let rows = sqlx::query(&query)
        .bind(after)
        .bind((limit + 1) as i64)
        .fetch_all(&mut **tx)
        .await?;
    let mut output = vec![];
    let mut bytes = 0;
    let mut more = false;
    for row in rows {
        let item: M = decode(&row.try_get::<Vec<u8>, _>("payload")?)?;
        if output.len() == limit || bytes + item.encoded_len() + 16 > PAGE_BYTES {
            more = true;
            break;
        }
        bytes += item.encoded_len() + 16;
        output.push(item);
    }
    let cursor = if more {
        next_cursor(M::KIND, "", output.last().expect("resource fits page").id())?
    } else {
        String::new()
    };
    Ok((output, cursor))
}

impl Store {
    pub async fn put_permission_set(
        &self,
        principal: &str,
        input: &PutPermissionSetRequest,
    ) -> Result<PermissionSet> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        let hash = digest("put-permission", input);
        let (mut tx, _) = self.write().await?;
        if let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await? {
            return Ok(value);
        }
        let value = prepare_resource(
            &mut tx,
            input
                .permission_set
                .clone()
                .ok_or_else(|| invalid("Permission Set is required"))?,
            input.expected_revision,
        )
        .await?;
        save_resource(&mut tx, &value).await?;
        receipt(&mut tx, principal, &input.operation_id, &hash, &value).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub async fn put_context_set(
        &self,
        principal: &str,
        input: &PutContextSetRequest,
    ) -> Result<ContextSet> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        let hash = digest("put-context", input);
        let (mut tx, _) = self.write().await?;
        if let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await? {
            return Ok(value);
        }
        let value = prepare_resource(
            &mut tx,
            input
                .context_set
                .clone()
                .ok_or_else(|| invalid("Context Set is required"))?,
            input.expected_revision,
        )
        .await?;
        save_resource(&mut tx, &value).await?;
        receipt(&mut tx, principal, &input.operation_id, &hash, &value).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub async fn put_resource_set(
        &self,
        principal: &str,
        input: &PutResourceSetRequest,
    ) -> Result<ResourceSet> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        let hash = digest("put-resource", input);
        let (mut tx, _) = self.write().await?;
        if let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await? {
            return Ok(value);
        }
        let value = prepare_resource(
            &mut tx,
            input
                .resource_set
                .clone()
                .ok_or_else(|| invalid("Resource Set is required"))?,
            input.expected_revision,
        )
        .await?;
        save_resource(&mut tx, &value).await?;
        let global = if value.organization {
            std::slice::from_ref(&value.set_id)
        } else {
            &[]
        };
        crate::resources::bind_in(&mut tx, "Organization", &value.set_id, global).await?;
        receipt(&mut tx, principal, &input.operation_id, &hash, &value).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub async fn put_role(&self, principal: &str, input: &PutRoleRequest) -> Result<Role> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        let hash = digest("put-role", input);
        let (mut tx, _) = self.write().await?;
        if let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await? {
            return Ok(value);
        }
        let mut value: Role = prepare_resource(
            &mut tx,
            input
                .role
                .clone()
                .ok_or_else(|| invalid("Role is required"))?,
            input.expected_revision,
        )
        .await?;
        let mut permissions = BTreeSet::new();
        for id in &value.permission_set_ids {
            permissions.insert(resource::<PermissionSet>(&mut tx, id).await?.set_id);
        }
        value.permission_set_ids = permissions.into_iter().collect();
        let mut contexts = BTreeSet::new();

        for id in &value.context_set_ids {
            contexts.insert(resource::<ContextSet>(&mut tx, id).await?.set_id);
        }
        value.context_set_ids = contexts.into_iter().collect();
        if let Some(sets) = &mut value.resource_sets {
            sets.ids = resource_ids_in(&mut tx, &sets.ids).await?;
        }
        let active = value
            .resource_sets
            .as_ref()
            .filter(|_| value.status() == RoleStatus::Active);
        crate::resources::bind_in(
            &mut tx,
            "Role",
            &value.role_id,
            active.map_or(&[], |sets| sets.ids.as_slice()),
        )
        .await?;
        sqlx::query("INSERT INTO supertag_v2_roles (role_id,name,revision,status,payload) VALUES ($1,$2,$3,$4,$5) ON CONFLICT(role_id) DO UPDATE SET name=excluded.name,revision=excluded.revision,status=excluded.status,payload=excluded.payload").bind(&value.role_id).bind(&value.name).bind(value.revision as i64).bind(value.status as i64).bind(value.encode_to_vec()).execute(&mut *tx).await?;
        for table in [
            "supertag_v2_role_permission_sets",
            "supertag_v2_role_context_sets",
        ] {
            sqlx::query(&format!("DELETE FROM {table} WHERE role_id=$1"))
                .bind(&value.role_id)
                .execute(&mut *tx)
                .await?;
        }
        for (table, ids) in [
            (
                "supertag_v2_role_permission_sets",
                &value.permission_set_ids,
            ),
            ("supertag_v2_role_context_sets", &value.context_set_ids),
        ] {
            for id in ids {
                sqlx::query(&format!(
                    "INSERT INTO {table} (role_id,set_id) VALUES ($1,$2)"
                ))
                .bind(&value.role_id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            }
        }
        check_role_holders_in(&mut tx, &value.role_id).await?;
        crate::duty_limits::remember_in(&mut tx, &value).await?;
        crate::duty_limits::reconcile_in(&mut tx, &value.role_id, self.execution_now_ms()).await?;
        receipt(&mut tx, principal, &input.operation_id, &hash, &value).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub async fn get_permission_set(
        &self,
        principal: &str,
        reference: &str,
    ) -> Result<PermissionSet> {
        operator(principal)?;
        name("policy reference", reference)?;
        resource(&mut self.pool.begin().await?, reference).await
    }
    pub async fn get_context_set(&self, principal: &str, reference: &str) -> Result<ContextSet> {
        operator(principal)?;
        name("policy reference", reference)?;
        resource(&mut self.pool.begin().await?, reference).await
    }
    pub async fn get_resource_set(&self, principal: &str, reference: &str) -> Result<ResourceSet> {
        operator(principal)?;
        name("policy reference", reference)?;
        resource(&mut self.pool.begin().await?, reference).await
    }
    pub async fn get_role(&self, principal: &str, reference: &str) -> Result<Role> {
        operator(principal)?;
        name("policy reference", reference)?;
        resource(&mut self.pool.begin().await?, reference).await
    }
    pub async fn list_permission_sets(
        &self,
        principal: &str,
        input: &ListPolicyResourcesRequest,
    ) -> Result<ListPermissionSetsResponse> {
        operator(principal)?;
        let (permission_sets, next_cursor) = list(&mut self.pool.begin().await?, input).await?;
        Ok(ListPermissionSetsResponse {
            permission_sets,
            next_cursor,
        })
    }
    pub async fn list_context_sets(
        &self,
        principal: &str,
        input: &ListPolicyResourcesRequest,
    ) -> Result<ListContextSetsResponse> {
        operator(principal)?;
        let (context_sets, next_cursor) = list(&mut self.pool.begin().await?, input).await?;
        Ok(ListContextSetsResponse {
            context_sets,
            next_cursor,
        })
    }
    pub async fn list_resource_sets(
        &self,
        principal: &str,
        input: &ListPolicyResourcesRequest,
    ) -> Result<ListResourceSetsResponse> {
        operator(principal)?;
        let (resource_sets, next_cursor) = list(&mut self.pool.begin().await?, input).await?;
        Ok(ListResourceSetsResponse {
            resource_sets,
            next_cursor,
        })
    }
    pub async fn list_roles(
        &self,
        principal: &str,
        input: &ListPolicyResourcesRequest,
    ) -> Result<ListRolesResponse> {
        operator(principal)?;
        let (roles, next_cursor) = list(&mut self.pool.begin().await?, input).await?;
        Ok(ListRolesResponse { roles, next_cursor })
    }
    pub async fn delete_permission_set(
        &self,
        principal: &str,
        input: &DeletePolicyResourceRequest,
    ) -> Result<DeletePolicyResourceResponse> {
        self.delete_policy::<PermissionSet>(principal, input).await
    }
    pub async fn delete_context_set(
        &self,
        principal: &str,
        input: &DeletePolicyResourceRequest,
    ) -> Result<DeletePolicyResourceResponse> {
        self.delete_policy::<ContextSet>(principal, input).await
    }
    pub async fn delete_resource_set(
        &self,
        principal: &str,
        input: &DeletePolicyResourceRequest,
    ) -> Result<DeletePolicyResourceResponse> {
        self.delete_policy::<ResourceSet>(principal, input).await
    }
    async fn delete_policy<M: Resource>(
        &self,
        principal: &str,
        input: &DeletePolicyResourceRequest,
    ) -> Result<DeletePolicyResourceResponse> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        name("policy reference", &input.reference)?;
        let hash = digest(&format!("delete-{}", M::KIND), input);
        let (mut tx, _) = self.write().await?;
        if !input.dry_run
            && let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await?
        {
            return Ok(value);
        }
        delete_policy_in::<M>(&mut tx, &input.reference, input.expected_revision).await?;
        let response = DeletePolicyResourceResponse { deleted: true };
        if input.dry_run {
            // A dry run makes every check the deletion makes, then rolls it back unrecorded.
            tx.rollback().await?;
            return Ok(response);
        }
        receipt(&mut tx, principal, &input.operation_id, &hash, &response).await?;
        tx.commit().await?;
        Ok(response)
    }
    pub async fn assign_role(
        &self,
        principal: &str,
        input: &AssignRoleRequest,
    ) -> Result<RoleAssignment> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        resource_id("Tag ID", &input.tag_id)?;
        resource_id("Role ID", &input.role)?;
        let hash = digest("assign-role", input);
        let (mut tx, _) = self.write().await?;
        if let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await? {
            return Ok(value);
        }
        let role = resource::<Role>(&mut tx, &input.role).await?;
        if role.status != RoleStatus::Active as i32 {
            return Err(StoreError::FailedPrecondition(
                "only active Roles can be assigned".into(),
            ));
        }
        crate::tags::require_active(&mut tx, &input.tag_id).await?;
        let prior = sqlx::query(
            "SELECT * FROM supertag_v2_role_assignments WHERE role_id=$1 AND tag_id=$2",
        )
        .bind(&role.role_id)
        .bind(&input.tag_id)
        .fetch_optional(&mut *tx)
        .await?;
        let mut assignment = if let Some(row) = prior {
            assignment_row(&row)?
        } else {
            RoleAssignment {
                assignment_id: Uuid::new_v4().to_string(),
                role_id: role.role_id,
                tag_id: input.tag_id.clone(),
                status: RoleAssignmentStatus::Active as i32,
                revision: 1,
            }
        };
        if assignment.status == RoleAssignmentStatus::Inactive as i32 {
            assignment.status = RoleAssignmentStatus::Active as i32;
            assignment.revision = increment(assignment.revision)?;
            crate::manifest_relationships::imperative_change(
                &mut tx,
                &assignment.tag_id,
                "roles",
                &assignment.role_id,
            )
            .await?;
        }
        save_assignment(&mut tx, &assignment, self.execution_now_ms()).await?;
        check_tag_execution_in(&mut tx, &assignment.tag_id).await?;
        receipt(&mut tx, principal, &input.operation_id, &hash, &assignment).await?;
        tx.commit().await?;
        Ok(assignment)
    }
    pub async fn deactivate_role_assignment(
        &self,
        principal: &str,
        input: &DeactivateRoleAssignmentRequest,
    ) -> Result<RoleAssignment> {
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        name("assignment ID", &input.assignment_id)?;
        let hash = digest("deactivate-role", input);
        let (mut tx, _) = self.write().await?;
        if let Some(value) = replay(&mut tx, principal, &input.operation_id, &hash).await? {
            return Ok(value);
        }
        let row = sqlx::query("SELECT * FROM supertag_v2_role_assignments WHERE assignment_id=$1")
            .bind(&input.assignment_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StoreError::NotFound("Role assignment was not found".into()))?;
        let mut assignment = assignment_row(&row)?;
        if input.expected_revision != assignment.revision {
            return Err(StoreError::Conflict(
                "Role assignment revision changed".into(),
            ));
        }
        if assignment.status != RoleAssignmentStatus::Inactive as i32 {
            assignment.status = RoleAssignmentStatus::Inactive as i32;
            assignment.revision = increment(assignment.revision)?;
            save_assignment(&mut tx, &assignment, self.execution_now_ms()).await?;
            crate::manifest_relationships::imperative_change(
                &mut tx,
                &assignment.tag_id,
                "roles",
                &assignment.role_id,
            )
            .await?;
        }
        receipt(&mut tx, principal, &input.operation_id, &hash, &assignment).await?;
        tx.commit().await?;
        Ok(assignment)
    }
    pub async fn list_role_assignments(
        &self,
        principal: &str,
        input: &ListRoleAssignmentsRequest,
    ) -> Result<ListRoleAssignmentsResponse> {
        operator(principal)?;
        if !matches!(input.status, 0..=2) {
            return Err(invalid("invalid Role assignment status"));
        }
        let mut tx = self.pool.begin().await?;
        let role = if input.role.is_empty() {
            String::new()
        } else {
            resource::<Role>(&mut tx, &input.role).await?.role_id
        };
        let scope = serde_json::to_string(&(&role, &input.tag_id, input.status))?;
        let (limit, after) = page(
            &ListPolicyResourcesRequest {
                limit: input.limit,
                cursor: input.cursor.clone(),
            },
            "assignments",
            &scope,
        )?;
        let rows=sqlx::query("SELECT * FROM supertag_v2_role_assignments WHERE ($1='' OR role_id=$1) AND ($2='' OR tag_id=$2) AND ($3=0 OR status=$3) AND assignment_id>$4 ORDER BY assignment_id LIMIT $5").bind(role).bind(&input.tag_id).bind(input.status as i64).bind(after).bind((limit+1) as i64).fetch_all(&mut *tx).await?;
        let more = rows.len() > limit;
        let assignments = rows
            .iter()
            .take(limit)
            .map(assignment_row)
            .collect::<Result<Vec<_>>>()?;
        let cursor = if more {
            next_cursor(
                "assignments",
                &scope,
                &assignments.last().expect("nonempty page").assignment_id,
            )?
        } else {
            String::new()
        };
        Ok(ListRoleAssignmentsResponse {
            assignments,
            next_cursor: cursor,
        })
    }
}
pub(crate) fn increment(revision: u64) -> Result<u64> {
    revision
        .checked_add(1)
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or_else(|| invalid("policy revision exhausted"))
}
pub(crate) fn assignment_row(row: &AnyRow) -> Result<RoleAssignment> {
    Ok(RoleAssignment {
        assignment_id: row.try_get("assignment_id")?,
        role_id: row.try_get("role_id")?,
        tag_id: row.try_get("tag_id")?,
        status: row.try_get::<i64, _>("status")? as i32,
        revision: row.try_get::<i64, _>("revision")? as u64,
    })
}
/// Assigns an active Role to a new Tag inside a caller's transaction: a personal Tag's Role when
/// its User is invited. `Ok(false)` when the Role does not exist and `required` is false.
pub(crate) async fn assign_new_tag_role_in(
    tx: &mut Transaction<'_, Any>,
    now_ms: i64,
    role_id: &str,
    tag_id: &str,
    required: bool,
) -> Result<bool> {
    let role = match resource::<Role>(tx, role_id).await {
        Ok(role) => role,
        Err(StoreError::NotFound(_)) if !required => return Ok(false),
        Err(error) => return Err(error),
    };
    if role.status != RoleStatus::Active as i32 {
        if !required {
            return Ok(false);
        }
        return Err(StoreError::FailedPrecondition(format!(
            "Role {role_id} is not active"
        )));
    }
    save_assignment(
        tx,
        &RoleAssignment {
            assignment_id: Uuid::new_v4().to_string(),
            role_id: role.role_id,
            tag_id: tag_id.into(),
            status: RoleAssignmentStatus::Active as i32,
            revision: 1,
        },
        now_ms,
    )
    .await?;
    check_tag_execution_in(tx, tag_id).await?;
    Ok(true)
}

/// Save the assignment and recheck outstanding duty work in the same transaction.
pub(crate) async fn save_assignment(
    tx: &mut Transaction<'_, Any>,
    a: &RoleAssignment,
    now_ms: i64,
) -> Result<()> {
    sqlx::query("INSERT INTO supertag_v2_role_assignments (assignment_id,role_id,tag_id,status,revision) VALUES ($1,$2,$3,$4,$5) ON CONFLICT(assignment_id) DO UPDATE SET status=excluded.status,revision=excluded.revision").bind(&a.assignment_id).bind(&a.role_id).bind(&a.tag_id).bind(a.status as i64).bind(a.revision as i64).execute(&mut **tx).await?;
    crate::duty_limits::reconcile_in(tx, &a.role_id, now_ms).await
}

pub(crate) struct AdmissionBase<'a> {
    pub instructions: &'a str,
    pub allowed_actions: &'a [String],
    pub harness_kind: i32,
    pub execution: Option<&'a PolicyExecutionSettings>,
    pub approval_rules: &'a [ApprovalRule],
}
pub(crate) struct AdmissionPolicy {
    pub instructions: String,
    pub allowed_actions: Vec<String>,
    pub harness_kind: i32,
    pub approval_rules: Vec<ApprovalRule>,
    pub snapshot: RunPolicySnapshot,
    pub effective_digest: String,
}

/// A Tag's execution settings: its own `execution` field by field, else the one value its Roles
/// set for that field. Roles that set one field to different values conflict unless the Tag sets
/// it: the error names the Tag, the field, and the Roles. `None` when neither sets anything.
pub fn compose_execution(
    tag_id: &str,
    harness_kind: i32,
    tag: Option<&PolicyExecutionSettings>,
    roles: &[&Role],
) -> std::result::Result<Option<PolicyExecutionSettings>, String> {
    let roles: Vec<(&str, &PolicyExecutionSettings)> = roles
        .iter()
        .filter_map(|role| Some((role.role_id.as_str(), role.execution.as_ref()?)))
        .collect();
    // The one value the Roles give a field the Tag leaves unset, or the conflict.
    fn single<T: PartialEq + Clone>(
        tag_id: &str,
        field: &str,
        values: Vec<(&str, T)>,
    ) -> std::result::Result<Option<T>, String> {
        let Some((_, first)) = values.first() else {
            return Ok(None);
        };
        if values.iter().all(|(_, value)| value == first) {
            return Ok(Some(first.clone()));
        }
        let mut names: Vec<&str> = values.iter().map(|(role, _)| *role).collect();
        names.sort_unstable();
        names.dedup();
        Err(format!(
            "Tag {tag_id} gets execution.{field} from Roles {} with different values; set execution.{field} on the Tag, or give the Roles the same value",
            names.join(", ")
        ))
    }
    let tag_harness = BUILTIN_HARNESSES
        .iter()
        .find(|(kind, _)| *kind as i32 == harness_kind)
        .map(|(_, name)| (*name).to_owned())
        .or_else(|| tag.and_then(|settings| settings.harness.clone()));
    let harness = match tag_harness {
        Some(harness) => Some(harness),
        None => single(
            tag_id,
            "harness",
            roles
                .iter()
                .filter_map(|(role, e)| Some((*role, e.harness.clone()?)))
                .collect(),
        )?,
    };
    // A Role's models apply only to its own harness.
    let models = match tag.filter(|settings| !settings.models.is_empty()) {
        Some(settings) => settings.models.clone(),
        None => single(
            tag_id,
            "models",
            roles
                .iter()
                .filter(|(_, e)| {
                    !e.models.is_empty() && (e.harness.is_none() || e.harness == harness)
                })
                .map(|(role, e)| (*role, e.models.clone()))
                .collect(),
        )?
        .unwrap_or_default(),
    };
    let efforts = match tag.filter(|settings| !settings.efforts.is_empty()) {
        Some(settings) => settings.efforts.clone(),
        None => single(
            tag_id,
            "efforts",
            roles
                .iter()
                .filter(|(_, e)| !e.efforts.is_empty())
                .map(|(role, e)| (*role, e.efforts.clone()))
                .collect(),
        )?
        .unwrap_or_else(|| vec!["low".into(), "medium".into(), "high".into()]),
    };
    if tag.is_none() && roles.is_empty() {
        return Ok(None);
    }
    Ok(Some(PolicyExecutionSettings {
        harness,
        models,
        efforts,
    }))
}

/// Refuses a write that leaves the Tag's active Roles with conflicting execution settings.
pub(crate) async fn check_tag_execution_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<()> {
    let Some(row) =
        sqlx::query("SELECT harness_kind,execution FROM supertag_v2_tags WHERE tag_id=$1")
            .bind(tag_id)
            .fetch_optional(&mut **tx)
            .await?
    else {
        return Ok(());
    };
    let harness_kind = row.try_get::<i64, _>("harness_kind")? as i32;
    let execution = crate::store::tag_execution_from_row(&row)?;
    let holdings = holdings_in(tx, tag_id).await?;
    let roles: Vec<&Role> = holdings.roles.iter().map(|(_, role)| role).collect();
    compose_execution(tag_id, harness_kind, execution.as_ref(), &roles)
        .map(|_| ())
        .map_err(StoreError::FailedPrecondition)
}

/// Checks every Tag that holds `role_id` after the Role changes.
pub(crate) async fn check_role_holders_in(
    tx: &mut Transaction<'_, Any>,
    role_id: &str,
) -> Result<()> {
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT tag_id FROM supertag_v2_role_assignments WHERE role_id=$1 AND status=1 ORDER BY tag_id",
    )
    .bind(role_id)
    .fetch_all(&mut **tx)
    .await?;
    for tag in tags {
        check_tag_execution_in(tx, &tag).await?;
    }
    Ok(())
}

pub(crate) async fn admission_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    base: AdmissionBase<'_>,
    surface: Option<&AdmissionSurface>,
) -> Result<AdmissionPolicy> {
    let holdings = holdings_in(tx, tag_id).await?;
    let mut permission_ids = holdings.permission_sets();
    let mut context_ids = holdings.context_sets();
    let mut snapshot = RunPolicySnapshot {
        version: 1,
        origin: surface.map(|surface| surface.origin.clone()),
        tag_permission_set_ids: holdings.permission_set_ids,
        ..Default::default()
    };
    if let Some(surface) = surface {
        permission_ids.extend(surface.permission_set_ids.iter().cloned());
        context_ids.extend(surface.context_set_ids.iter().cloned());
    }
    let mut instructions = base.instructions.to_owned();
    for (assignment, role) in holdings.roles {
        instructions.push_str(&role_instructions(&role));
        snapshot.roles.push(PolicyRoleSnapshot {
            assignment: Some(assignment),
            role: Some(role),
        });
    }
    if instructions.len() > 256 * 1024 {
        return Err(invalid("composed Run instructions exceed 256 KiB"));
    }
    for id in permission_ids {
        snapshot
            .permission_sets
            .push(resource::<PermissionSet>(tx, &id).await?);
    }
    snapshot
        .permission_sets
        .sort_by(|a, b| a.name.cmp(&b.name).then(a.set_id.cmp(&b.set_id)));
    for id in context_ids {
        snapshot
            .context_sets
            .push(resource::<ContextSet>(tx, &id).await?);
    }
    snapshot
        .context_sets
        .sort_by(|a, b| a.name.cmp(&b.name).then(a.set_id.cmp(&b.set_id)));
    // A location can select a Set, but artifact selection still needs its own
    // admission-time resolver. An unresolved item must never grant access.
    if snapshot
        .context_sets
        .iter()
        .flat_map(|s| &s.items)
        .any(|i| i.r#type == "supertag/artifacts")
        && surface.is_none()
    {
        return Err(StoreError::FailedPrecondition(
            "artifact context requires a supported surface selection resolver".into(),
        ));
    }
    let mut actions: BTreeSet<String> = base.allowed_actions.iter().cloned().collect();
    let mut approvals = BTreeMap::new();
    for rule in base.approval_rules {
        merge_runtime_requirement(&mut approvals, base_runtime_requirement(rule));
    }
    for set in &snapshot.permission_sets {
        for permission in &set.permissions {
            if permission.target != PolicyPermissionTarget::Runtime as i32 {
                continue;
            }
            actions.insert(permission.action.clone());
            if permission.approval_required {
                merge_runtime_requirement(
                    &mut approvals,
                    RuntimeApprovalRequirement {
                        action: permission.action.clone(),
                        permission_set_ids: vec![set.set_id.clone()],
                        approvers: set.approvers.clone(),
                    },
                );
            }
        }
    }
    let roles: Vec<&Role> = snapshot
        .roles
        .iter()
        .filter_map(|r| r.role.as_ref())
        .collect();
    let execution = compose_execution(tag_id, base.harness_kind, base.execution, &roles)
        .map_err(StoreError::FailedPrecondition)?;
    let harness = execution
        .as_ref()
        .and_then(|settings| settings.harness.clone());
    snapshot.execution = execution;
    let harness_kind = match harness.as_deref() {
        None => base.harness_kind,
        Some(name) => harness_for_name(name).ok_or_else(|| {
            StoreError::FailedPrecondition(
                "Role requires a harness this runtime does not support".into(),
            )
        })? as i32,
    };
    let mut policy = AdmissionPolicy {
        instructions,
        allowed_actions: Vec::new(),
        harness_kind,
        approval_rules: Vec::new(),
        snapshot,
        effective_digest: String::new(),
    };
    let files = supertag_protocol::file_scope::compose(
        policy
            .snapshot
            .permission_sets
            .iter()
            .flat_map(|set| &set.permissions)
            .filter(|p| p.target == PolicyPermissionTarget::Runtime as i32)
            .map(|p| supertag_protocol::file_scope::Grant {
                action: &p.action,
                paths: &p.paths,
                exclude: &p.exclude,
                additional_directories: &p.additional_directories,
                // A gated file grant adds access only where each call is checked.
                admitted: !p.approval_required || supported_runtime_gate(&p.action, harness_kind),
            }),
        base.allowed_actions
            .iter()
            .any(|action| action == FILES_WRITE),
    );
    let network = supertag_protocol::network_scope::compose(
        policy
            .snapshot
            .permission_sets
            .iter()
            .flat_map(|set| &set.permissions)
            .filter(|p| p.target == PolicyPermissionTarget::Runtime as i32)
            .map(|p| supertag_protocol::network_scope::Grant {
                action: &p.action,
                hosts: &p.hosts,
                methods: &p.methods,
                credential: &p.credential,
                paths: if p.action == supertag_protocol::network_scope::WEB_FETCH {
                    &p.paths
                } else {
                    &[]
                },
                // A gated grant adds access only where each call is checked.
                admitted: !p.approval_required || supported_runtime_gate(&p.action, harness_kind),
            }),
        base.allowed_actions
            .iter()
            .any(|action| action == supertag_protocol::network_scope::WEB_FETCH),
    );
    project_runtime(
        &mut policy,
        RunRuntimeAuthority {
            actions: actions.into_iter().collect(),
            approvals: approvals.into_values().collect(),
            files,
            network,
            ..Default::default()
        },
    )?;
    Ok(policy)
}

/// The Run's accepted actions that the Tag's current grants no longer include: its own actions,
/// the Permission Sets it holds itself and through its active Role assignments, and, as they read
/// now, the sets its location selected at acceptance. Actions granted since acceptance are never
/// returned.
pub(crate) async fn revoked_actions_in(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
) -> Result<Vec<String>> {
    if run.allowed_actions.is_empty() {
        return Ok(vec![]);
    }
    let Some(tag) = sqlx::query("SELECT allowed_actions FROM supertag_v2_tags WHERE tag_id=$1")
        .bind(&run.tag_id)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(run.allowed_actions.clone());
    };
    let mut granted: BTreeSet<String> =
        serde_json::from_str(&tag.try_get::<String, _>("allowed_actions")?)?;
    let snapshot = run.policy_snapshot.clone().unwrap_or_default();
    // What the Tag held at acceptance, itself or through its Roles; the rest came from its
    // location.
    let admitted_tag_sets: BTreeSet<&String> = snapshot
        .roles
        .iter()
        .filter_map(|r| r.role.as_ref())
        .flat_map(|role| &role.permission_set_ids)
        .chain(&snapshot.tag_permission_set_ids)
        .collect();
    let mut set_ids: BTreeSet<String> = snapshot
        .permission_sets
        .iter()
        .map(|set| &set.set_id)
        .filter(|id| !admitted_tag_sets.contains(id))
        .cloned()
        .collect();
    set_ids.extend(holdings_in(tx, &run.tag_id).await?.permission_sets());
    for id in set_ids {
        let Some(set) = optional_resource::<PermissionSet>(tx, &id).await? else {
            continue;
        };
        granted.extend(
            set.permissions
                .into_iter()
                .filter(|p| p.target == PolicyPermissionTarget::Runtime as i32)
                .map(|p| p.action),
        );
    }
    Ok(run
        .allowed_actions
        .iter()
        .filter(|action| !granted.contains(*action))
        .cloned()
        .collect())
}

const FILES_WRITE: &str = "files:write";

fn base_runtime_requirement(rule: &ApprovalRule) -> RuntimeApprovalRequirement {
    RuntimeApprovalRequirement {
        action: rule.action.clone(),
        permission_set_ids: Vec::new(),
        approvers: rule
            .operator_ids
            .iter()
            .map(|id| {
                if id.starts_with("user:") {
                    id.clone()
                } else {
                    format!("operator:{id}")
                }
            })
            .collect(),
    }
}

fn merge_runtime_requirement(
    requirements: &mut BTreeMap<String, RuntimeApprovalRequirement>,
    requirement: RuntimeApprovalRequirement,
) {
    let RuntimeApprovalRequirement {
        action,
        permission_set_ids,
        approvers,
    } = requirement;
    let current =
        requirements
            .entry(action.clone())
            .or_insert_with(|| RuntimeApprovalRequirement {
                action,
                ..Default::default()
            });
    current.permission_set_ids.extend(permission_set_ids);
    current.permission_set_ids.sort();
    current.permission_set_ids.dedup();
    current.approvers.extend(approvers);
    current.approvers.sort();
    current.approvers.dedup();
}

/// Whether SuperTag checks `action` per call for a Run on `harness`, so its approval
/// requirement admits the action instead of dropping it. Coordination tools ask the Control
/// Plane themselves; a native tool action needs a harness that checks each call, which placement
/// then requires (see `placement::unsupported_runtime_actions`).
fn supported_runtime_gate(action: &str, harness: i32) -> bool {
    matches!(action, WORKSTREAM_POST_ACTION | MAILBOX_SEND_ACTION)
        || (native_tool_approvals()
            && supertag_protocol::native_tools::is_action(action)
            && (harness == HarnessKind::Unspecified as i32
                || supertag_protocol::native_tools::checks_calls(
                    HarnessKind::try_from(harness).unwrap_or_default(),
                )))
}

/// Whether a native action that requires approval is admitted and asked on each call
/// (`SUPERTAG_NATIVE_TOOL_APPROVALS=on`). Off, such an action stays out of the Run, as before
/// per-call checks: a Worker Host from before them would run it without asking, and the Control
/// Plane does not yet know which hosts check each call. Turn it on once every host does.
pub(crate) fn native_tool_approvals() -> bool {
    std::env::var("SUPERTAG_NATIVE_TOOL_APPROVALS").is_ok_and(|value| value == "on")
}

fn project_runtime(policy: &mut AdmissionPolicy, mut authority: RunRuntimeAuthority) -> Result<()> {
    authority.actions.sort();
    authority.actions.dedup();
    let requirements: BTreeMap<&str, &RuntimeApprovalRequirement> = authority
        .approvals
        .iter()
        .map(|requirement| (requirement.action.as_str(), requirement))
        .collect();
    policy.allowed_actions = authority
        .actions
        .iter()
        .filter(|action| {
            requirements.get(action.as_str()).is_none_or(|requirement| {
                supported_runtime_gate(action, policy.harness_kind)
                    && (requirement.approvers.is_empty()
                        || requirement
                            .approvers
                            .iter()
                            .any(|id| id.starts_with("operator:")))
            })
        })
        .cloned()
        .collect();
    // Keep configured effect gates even if the Project removed their grant.
    // The effect boundary checks allowed_actions before offering approval.
    policy.approval_rules = authority
        .approvals
        .iter()
        .filter(|requirement| supported_runtime_gate(&requirement.action, policy.harness_kind))
        .map(|requirement| ApprovalRule {
            action: requirement.action.clone(),
            // Operators by operator ID; clients by their full `client:NAME` principal.
            operator_ids: requirement
                .approvers
                .iter()
                .filter_map(|id| {
                    id.strip_prefix("operator:")
                        .map(str::to_owned)
                        .or_else(|| id.starts_with("user:").then(|| id.clone()))
                })
                .collect(),
        })
        .collect();
    authority
        .approvals
        .retain(|requirement| authority.actions.binary_search(&requirement.action).is_ok());
    // A network scope narrows web:fetch; without the action there is nothing to narrow.
    if authority
        .actions
        .binary_search_by(|action| {
            action
                .as_str()
                .cmp(supertag_protocol::network_scope::WEB_FETCH)
        })
        .is_err()
    {
        authority.network = None;
    }
    policy.snapshot.runtime_authority = Some(authority);
    size(&policy.snapshot, SNAPSHOT_BYTES)?;
    policy.effective_digest = effective_digest(&policy.snapshot)?;
    Ok(())
}

pub(crate) fn runtime_authority(run: &Run) -> RunRuntimeAuthority {
    if let Some(authority) = run
        .policy_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.runtime_authority.as_ref())
    {
        return authority.clone();
    }
    let mut actions = run.allowed_actions.clone();
    actions.sort();
    actions.dedup();
    let mut approvals = BTreeMap::new();
    for rule in &run.approval_rules {
        if actions.binary_search(&rule.action).is_ok() {
            merge_runtime_requirement(&mut approvals, base_runtime_requirement(rule));
        }
    }
    RunRuntimeAuthority {
        actions,
        approvals: approvals.into_values().collect(),
        ..Default::default()
    }
}

pub(crate) fn apply_duty_runtime(policy: &mut AdmissionPolicy, role: &str, id: &str) -> Result<()> {
    let item = policy
        .snapshot
        .roles
        .iter()
        .filter_map(|entry| entry.role.as_ref())
        .find(|r| r.role_id == role)
        .and_then(|r| {
            r.responsibilities
                .iter()
                .find(|d| d.id == id && d.standing && !d.paused)
        })
        .ok_or_else(|| StoreError::FailedPrecondition("Tag no longer holds this duty".into()))?;
    let Some(allowed) = &item.runtime_actions else {
        return Ok(());
    };
    let actions = policy
        .allowed_actions
        .iter()
        .filter(|a| allowed.actions.contains(a))
        .cloned()
        .collect();
    apply_runtime(policy, None, actions)
}

pub(crate) fn apply_project_runtime(
    policy: &mut AdmissionPolicy,
    project_id: &str,
    revision: u64,
    actions: Vec<String>,
) -> Result<()> {
    apply_runtime(policy, Some((project_id, revision)), actions)
}

fn apply_runtime(
    policy: &mut AdmissionPolicy,
    project: Option<(&str, u64)>,
    actions: Vec<String>,
) -> Result<()> {
    let mut authority = policy.snapshot.runtime_authority.take().unwrap_or_default();
    let mut requirements = BTreeMap::new();
    for rule in &policy.approval_rules {
        if !authority
            .approvals
            .iter()
            .any(|gate| gate.action == rule.action)
        {
            merge_runtime_requirement(&mut requirements, base_runtime_requirement(rule));
        }
    }
    for requirement in authority.approvals {
        merge_runtime_requirement(&mut requirements, requirement);
    }
    authority.actions = actions;
    authority.approvals = requirements.into_values().collect();
    authority.project_id = project.map(|(id, _)| id.to_owned());
    authority.project_revision = project.map(|(_, revision)| revision);
    project_runtime(policy, authority)
}

/// Semantic policy excludes mutable catalog identity, revisions and capture time.
/// Instructions, direct actions, harness and workspace are separately fenced.
pub(crate) fn effective_digest(snapshot: &RunPolicySnapshot) -> Result<String> {
    let mut permissions: BTreeMap<String, (bool, BTreeSet<String>, BTreeSet<String>)> =
        BTreeMap::new();
    for set in &snapshot.permission_sets {
        for p in &set.permissions {
            // Runtime grants are already represented by accepted allowed_actions.
            if p.target == PolicyPermissionTarget::Runtime as i32 && !p.approval_required {
                continue;
            }
            let key = serde_json::to_string(&(
                p.target,
                &p.action,
                &p.surface_account_id,
                &p.scope,
                &p.resource,
            ))?;
            let entry = permissions.entry(key).or_default();
            entry.0 |= p.approval_required;
            if p.approval_required {
                entry.1.extend(set.approvers.iter().cloned());
            }
            if !p.reference.is_empty() {
                entry.2.insert(p.reference.clone());
            }
        }
    }
    let mut contexts = BTreeSet::new();
    if let Some(b) = &snapshot.tag_context {
        contexts.insert(serde_json::to_string(&("tag-context", b.encode_to_vec()))?);
    }
    for set in &snapshot.context_sets {
        for i in &set.items {
            contexts.insert(serde_json::to_string(&(
                &i.item_key,
                &i.r#type,
                i.version,
                i.required,
                &i.config_json,
            ))?);
            if let Some(snapshot) = &i.artifact_snapshot {
                let mut semantic = snapshot.clone();
                if let Some(source) = &mut semantic.source {
                    source.location_revision = 0;
                }
                contexts.insert(serde_json::to_string(&(
                    "resolved-artifact-context",
                    semantic.encode_to_vec(),
                ))?);
            }
        }
    }
    // Harness is separately fenced. An explicit default effort range has the
    // same meaning as the implicit range, regardless of the Role that named it.
    let execution = snapshot.execution.as_ref().and_then(|e| {
        let efforts = if e.efforts.is_empty() || e.efforts == ["low", "medium", "high"] {
            &[][..]
        } else {
            e.efforts.as_slice()
        };
        if e.models.is_empty() && efforts.is_empty() {
            None
        } else {
            Some((&e.models, efforts))
        }
    });
    let runtime = snapshot.runtime_authority.as_ref().and_then(|authority| {
        // Executable actions are already compared on the Run. Typed gates are
        // additional authority a live-input join must match.
        if authority.approvals.is_empty() {
            return None;
        }
        let approvals: Vec<_> = authority
            .approvals
            .iter()
            .map(|requirement| (&requirement.action, &requirement.approvers))
            .collect();
        Some(approvals)
    });
    // A path scope is authority a live-input join must match too.
    let files = snapshot
        .runtime_authority
        .as_ref()
        .and_then(|authority| authority.files.as_ref())
        .filter(|scope| !supertag_protocol::file_scope::is_empty(scope));
    // So is a network scope.
    let network = snapshot
        .runtime_authority
        .as_ref()
        .and_then(|authority| authority.network.as_ref())
        .filter(|scope| !scope.rules.is_empty());
    if permissions.is_empty()
        && contexts.is_empty()
        && execution.is_none()
        && snapshot.origin.is_none()
        && runtime.is_none()
        && files.is_none()
        && network.is_none()
    {
        return Ok(String::new());
    }
    let mut encoded = serde_json::to_vec(&(permissions, contexts, execution))?;
    if let Some(runtime) = runtime {
        encoded.extend(serde_json::to_vec(&runtime)?);
    }
    if let Some(files) = files {
        encoded.extend(serde_json::to_vec(&(
            "file_scope",
            (&files.write, &files.read_only, &files.hidden),
            (&files.outside_write, &files.outside_read),
        ))?);
    }
    if let Some(network) = network {
        encoded.extend(serde_json::to_vec(&(
            "network_scope",
            network.encode_to_vec(),
        ))?);
    }
    if let Some(origin) = &snapshot.origin {
        let coordinates = origin.scope.as_ref().map(Message::encode_to_vec);
        encoded.extend(serde_json::to_vec(&(
            &origin.account_id,
            &origin.connector_account_id,
            coordinates,
            &origin.origin_actions,
        ))?);
    }
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

impl ControlPlane {
    pub fn policy_service(&self) -> policy_catalog_server::PolicyCatalogServer<Self> {
        policy_catalog_server::PolicyCatalogServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl policy_catalog_server::PolicyCatalog for ControlPlane {
    async fn put_permission_set(
        &self,
        request: Request<PutPermissionSetRequest>,
    ) -> std::result::Result<Response<PermissionSet>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .put_permission_set(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn get_permission_set(
        &self,
        request: Request<GetPolicyResourceRequest>,
    ) -> std::result::Result<Response<PermissionSet>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .get_permission_set(&principal, &request.get_ref().reference)
                .await?,
        ))
    }
    async fn list_permission_sets(
        &self,
        request: Request<ListPolicyResourcesRequest>,
    ) -> std::result::Result<Response<ListPermissionSetsResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .list_permission_sets(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn delete_permission_set(
        &self,
        request: Request<DeletePolicyResourceRequest>,
    ) -> std::result::Result<Response<DeletePolicyResourceResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .delete_permission_set(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn put_context_set(
        &self,
        request: Request<PutContextSetRequest>,
    ) -> std::result::Result<Response<ContextSet>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .put_context_set(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn get_context_set(
        &self,
        request: Request<GetPolicyResourceRequest>,
    ) -> std::result::Result<Response<ContextSet>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .get_context_set(&principal, &request.get_ref().reference)
                .await?,
        ))
    }
    async fn list_context_sets(
        &self,
        request: Request<ListPolicyResourcesRequest>,
    ) -> std::result::Result<Response<ListContextSetsResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .list_context_sets(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn delete_context_set(
        &self,
        request: Request<DeletePolicyResourceRequest>,
    ) -> std::result::Result<Response<DeletePolicyResourceResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .delete_context_set(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn put_resource_set(
        &self,
        request: Request<PutResourceSetRequest>,
    ) -> std::result::Result<Response<ResourceSet>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .put_resource_set(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn get_resource_set(
        &self,
        request: Request<GetPolicyResourceRequest>,
    ) -> std::result::Result<Response<ResourceSet>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .get_resource_set(&principal, &request.get_ref().reference)
                .await?,
        ))
    }
    async fn list_resource_sets(
        &self,
        request: Request<ListPolicyResourcesRequest>,
    ) -> std::result::Result<Response<ListResourceSetsResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .list_resource_sets(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn delete_resource_set(
        &self,
        request: Request<DeletePolicyResourceRequest>,
    ) -> std::result::Result<Response<DeletePolicyResourceResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .delete_resource_set(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn get_resource_usage(
        &self,
        request: Request<GetResourceUsageRequest>,
    ) -> std::result::Result<Response<ResourceUsage>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .get_resource_usage(&principal, request.get_ref())
                .await?,
        ))
    }

    async fn put_role(
        &self,
        request: Request<PutRoleRequest>,
    ) -> std::result::Result<Response<Role>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store.put_role(&principal, request.get_ref()).await?,
        ))
    }
    async fn get_role(
        &self,
        request: Request<GetPolicyResourceRequest>,
    ) -> std::result::Result<Response<Role>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .get_role(&principal, &request.get_ref().reference)
                .await?,
        ))
    }
    async fn list_roles(
        &self,
        request: Request<ListPolicyResourcesRequest>,
    ) -> std::result::Result<Response<ListRolesResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store.list_roles(&principal, request.get_ref()).await?,
        ))
    }
    async fn assign_role(
        &self,
        request: Request<AssignRoleRequest>,
    ) -> std::result::Result<Response<RoleAssignment>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .assign_role(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn list_role_assignments(
        &self,
        request: Request<ListRoleAssignmentsRequest>,
    ) -> std::result::Result<Response<ListRoleAssignmentsResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .list_role_assignments(&principal, request.get_ref())
                .await?,
        ))
    }
    async fn deactivate_role_assignment(
        &self,
        request: Request<DeactivateRoleAssignmentRequest>,
    ) -> std::result::Result<Response<RoleAssignment>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .deactivate_role_assignment(&principal, request.get_ref())
                .await?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_scope_changes_the_effective_policy() {
        let unscoped = RunPolicySnapshot {
            runtime_authority: Some(RunRuntimeAuthority {
                actions: vec!["files:write".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(effective_digest(&unscoped).unwrap(), "");
        let mut empty = unscoped.clone();
        empty.runtime_authority.as_mut().unwrap().files = Some(FileScope::default());
        assert_eq!(effective_digest(&empty).unwrap(), "");
        let mut scoped = unscoped.clone();
        scoped.runtime_authority.as_mut().unwrap().files = Some(FileScope {
            write: vec!["src/".into()],
            ..Default::default()
        });
        let narrow = effective_digest(&scoped).unwrap();
        assert!(!narrow.is_empty());
        scoped.runtime_authority.as_mut().unwrap().files = Some(FileScope {
            write: vec!["src/".into()],
            hidden: vec!["**/.env".into()],
            ..Default::default()
        });
        assert_ne!(effective_digest(&scoped).unwrap(), narrow);
    }

    #[test]
    fn effective_policy_ignores_catalog_identity_and_unions_required_approvers() {
        let grant = PolicyPermission {
            target: PolicyPermissionTarget::Mcp as i32,
            action: "issues/get".into(),
            resource: "repository:acme/api".into(),
            approval_required: true,
            ..Default::default()
        };
        let mut snapshot = RunPolicySnapshot {
            version: 1,
            permission_sets: vec![
                PermissionSet {
                    set_id: "one".into(),
                    name: "One".into(),
                    revision: 1,
                    approvers: vec!["operator:alice".into()],
                    permissions: vec![grant.clone()],
                },
                PermissionSet {
                    set_id: "two".into(),
                    name: "Two".into(),
                    revision: 2,
                    approvers: vec!["operator:bob".into()],
                    permissions: vec![grant.clone()],
                },
            ],
            ..Default::default()
        };
        let original = effective_digest(&snapshot).unwrap();
        snapshot.permission_sets = vec![PermissionSet {
            set_id: "combined".into(),
            name: "Combined".into(),
            revision: 123,
            approvers: vec!["operator:bob".into(), "operator:alice".into()],
            permissions: vec![PolicyPermission {
                permission_id: "new-identity".into(),
                ..grant
            }],
        }];
        assert_eq!(original, effective_digest(&snapshot).unwrap());
        snapshot.permission_sets[0].permissions[0].resource = "repository:acme/other".into();
        assert_ne!(original, effective_digest(&snapshot).unwrap());
    }

    #[test]
    fn direct_runtime_and_default_execution_add_no_extended_fence() {
        let snapshot = RunPolicySnapshot {
            version: 1,
            permission_sets: vec![PermissionSet {
                permissions: vec![PolicyPermission {
                    target: PolicyPermissionTarget::Runtime as i32,
                    action: "files:read".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            execution: Some(PolicyExecutionSettings {
                harness: Some("codex".into()),
                models: vec![],
                efforts: vec!["low".into(), "medium".into(), "high".into()],
            }),
            ..Default::default()
        };
        assert_eq!(effective_digest(&snapshot).unwrap(), "");
    }

    #[test]
    fn context_configuration_and_execution_order_remain_semantic() {
        let mut snapshot = RunPolicySnapshot {
            version: 1,
            context_sets: vec![ContextSet {
                set_id: "one".into(),
                name: "Knowledge".into(),
                revision: 1,
                items: vec![PolicyContextItem {
                    artifact_snapshot: None,
                    item_id: "old".into(),
                    item_key: "style".into(),
                    r#type: "example/style".into(),
                    version: 1,
                    required: true,
                    config_json: r#"{"content":"Original"}"#.into(),
                }],
            }],
            execution: Some(PolicyExecutionSettings {
                models: vec!["one".into(), "two".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let original = effective_digest(&snapshot).unwrap();
        snapshot.context_sets[0].set_id = "new".into();
        snapshot.context_sets[0].revision = 99;
        snapshot.context_sets[0].items[0].item_id = "new-item".into();
        assert_eq!(original, effective_digest(&snapshot).unwrap());
        snapshot.execution.as_mut().unwrap().models.reverse();
        assert_ne!(original, effective_digest(&snapshot).unwrap());
        snapshot.execution.as_mut().unwrap().models.reverse();
        snapshot.context_sets[0].items[0].required = false;
        assert_ne!(original, effective_digest(&snapshot).unwrap());
    }
}
