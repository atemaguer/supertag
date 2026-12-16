//! `supertag tag put|retire`, and the Tag reads behind `supertag get tag`.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        ApprovalRule, GetTagRequest, HarnessKind, ListTagsRequest, PolicyExecutionSettings,
        PolicySetReferences, PutTagRequest, RetireTagRequest, StartRate, WorkspaceReference,
        WorkspaceSpec, operator_client::OperatorClient,
    },
};

use crate::{Connection, connect_operator, harness::Harness, request, tag_json};

#[derive(Subcommand)]
pub enum TagCommand {
    /// Inspect portable Tag knowledge and published Skills, or manage an onboarding mandate.
    Context {
        /// Tag ID.
        tag_id: String,
        /// Enrolled event source whose fresh Runs may use this knowledge.
        #[arg(long)]
        source: String,
        /// Use configure for the owner alone or configure-workers to include its Work Sessions. Changes require the current revision.
        #[arg(long,default_value="inspect",value_parser=["inspect","configure","configure-workers","approve","reject","disable","restore"])]
        action: String,
        /// Shared owner Project allowed to propose changes.
        #[arg(long, default_value = "")]
        project: String,
        /// Publish successful proposals from authorized Sessions automatically for this scope.
        #[arg(long)]
        auto_publish: bool,
        /// Expected revision, zero on first configuration.
        #[arg(long, default_value_t = 0)]
        revision: u64,
        /// Proposal ID for review or rollback.
        #[arg(long, default_value = "")]
        candidate: String,
        /// Read the selected proposal or current snapshot on this local file Volume.
        #[arg(long)]
        read_from: Option<PathBuf>,
    },
    /// Set the instructions and allowed actions for a Tag.
    Put(Box<PutArgs>),
    /// Retire a Tag by ID while preserving its work history.
    Retire {
        tag_id: String,
        /// Show blockers and what retirement would detach.
        #[arg(long)]
        dry_run: bool,
    },
    /// Change where a Tag works: add or remove its location on a connected surface. Its own
    /// --control-plane, --state-directory, and --file name the local configuration it edits.
    #[command(
        after_help = "The local Gateway serves one location per Surface Account and one per provider; remove a location before adding another."
    )]
    Update(Box<crate::surface_setup::UpdateTag>),
}

#[derive(Args)]
pub struct PutArgs {
    tag_id: String,
    /// Display name. Defaults to the Tag ID for a new Tag.
    #[arg(long = "name")]
    display_name: Option<String>,
    /// Standing instructions the Tag follows in every Run.
    #[arg(long)]
    instructions: String,
    /// Action the Tag may take, such as files:read. Repeat for each action.
    #[arg(long)]
    allow: Vec<String>,
    /// A Permission Set the Tag holds itself, by ID or name: it applies to all the Tag's work, as
    /// if a Role it holds named it. Repeat for each; the list replaces the Tag's own Permission
    /// Sets, and none removes them. Omit to keep them as they are.
    #[arg(long = "permission-set", value_name = "SET")]
    permission_sets: Vec<String>,
    /// A Context Set the Tag holds itself, by ID or name, as --permission-set describes.
    #[arg(long = "context-set", value_name = "SET")]
    context_sets: Vec<String>,
    /// A shared Resource Set, by ID or name. Repeat to replace all direct bindings or use none to clear.
    #[arg(long = "resource-set", value_name = "SET")]
    resource_sets: Vec<String>,
    /// Require approval before this Tag posts to a Team Workstream.
    #[arg(long)]
    require_workstream_approval: bool,
    /// Bare operator ID eligible to approve. Omit to allow any eligible operator.
    #[arg(long, requires = "require_workstream_approval")]
    workstream_approver: Vec<String>,
    /// Require approval before this Tag sends a direct message.
    #[arg(long)]
    require_mailbox_approval: bool,
    /// Bare operator ID eligible to approve a direct message.
    #[arg(long, requires = "require_mailbox_approval")]
    mailbox_approver: Vec<String>,
    /// The Workspace to work in, or a folder such as . or ../site: the local services add its
    /// git repository as a Workspace first when they don't have it, and the Tag follows the
    /// branch checked out there unless --workspace-ref or --workspace-base says otherwise.
    #[arg(long = "workspace", value_name = "WORKSPACE|PATH")]
    workspace_id: Option<String>,
    /// Full local Git base commit every Session starts from. Omit for a remote Workspace.
    #[arg(long, requires = "workspace_id", conflicts_with = "workspace_ref")]
    workspace_base: Option<String>,
    /// Local Git branch whose current commit each new Session starts from, such as main.
    #[arg(long, requires = "workspace_id")]
    workspace_ref: Option<String>,
    /// JSON array of {volumeId,destination,maxBytes,access} for Workspace Volume copies; maxBytes
    /// defaults to 1 GiB (at most 20 GiB); access is read-only (default) or read-write.
    #[arg(long, requires = "workspace_id")]
    workspace_mounts: Option<PathBuf>,
    /// A server the Workspace's `.mcp.json` declares that this Tag's Runs may use, read
    /// from the Run's base commit. May be repeated.
    #[arg(long = "workspace-mcp", requires = "workspace_id")]
    workspace_mcp: Vec<String>,
    /// Another Workspace this Tag's Runs read, checked out read-only beside its own and never
    /// delivered: a Workspace a Worker Host maps, read at the branch its repository has checked
    /// out, or a remote Workspace, at the commit each Session pins. May be repeated.
    #[arg(
        long = "workspace-reference",
        value_name = "WORKSPACE",
        requires = "workspace_id"
    )]
    workspace_references: Vec<String>,
    /// Required harness for Runs accepted from this Tag.
    #[arg(long)]
    harness: Option<Harness>,
    /// Allowed model IDs, with the default first. May be repeated.
    #[arg(long = "model", value_delimiter = ',')]
    models: Vec<String>,
    /// Allowed reasoning efforts, with the default first. May be repeated.
    #[arg(long = "effort", value_delimiter = ',')]
    efforts: Vec<String>,
    /// Make this the Control Plane's lead Tag, or with false, stop it being the lead. Omit to keep
    /// it as it is. At most one Tag is the lead.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    lead: Option<bool>,
    /// How many Work Sessions the Tag may have open at once, across all its conversations, from 1
    /// to 1,024. Omit to keep it as it is; a new Tag gets 8.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=1024))]
    max_work_sessions: Option<u32>,
    /// Harness for Work Sessions started without one: any, or empty to use the Tag harness.
    #[arg(long, value_parser = ["any", ""])]
    work_session_harness: Option<String>,
    /// Keep memory: notes the Tag writes and a daily review of its work. With false, the Tag
    /// keeps no notes and does not review. Omit to keep it as it is; a new Tag keeps memory.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    memory: Option<bool>,
    /// At most how many of the Tag's Attempts start per period, as STARTS/PERIOD such as
    /// 10/1h (periods in m, h, or d, from 1m to 7d), or none to remove it. A Run over it waits;
    /// a person's message always starts. Omit to keep it as it is; a new Tag has none.
    #[arg(long, value_parser = parse_start_rate)]
    start_rate: Option<StartRate>,
    /// The Volume that keeps the Tag's work beyond any one Worker Host: a copy of every capture,
    /// written by the capturing host directly. none removes it. A capture fails when its copy
    /// cannot be written. Omit to keep it as it is; a new Tag has none.
    #[arg(long, value_name = "VOLUME", value_parser = parse_volume)]
    volume: Option<String>,
    /// The Tag's Sponsor: the User accountable for it, who may decide its approval requests and
    /// receives the questions it asks. none removes it. Refused for a personal Tag, whose owner
    /// is its Sponsor. Omit to keep it as it is; a new Tag has none.
    #[arg(long, value_name = "USER", value_parser = parse_sponsor)]
    sponsor: Option<String>,
    /// The Tag's home Team, by ID or name: the one of its Teams whose Workstream it posts to and
    /// whose lead answers for it. A Tag in one Team needs none named. none removes the name.
    /// Omit to keep it as it is.
    #[arg(long, value_name = "TEAM", value_parser = parse_home_team)]
    home_team: Option<String>,
}

/// The Sets a repeated `--permission-set` or `--context-set` names: none when it is absent, which
/// keeps the Tag's, and an empty list for `none`, which removes them.
fn set_references(values: Vec<String>) -> Option<PolicySetReferences> {
    if values.is_empty() {
        return None;
    }
    let ids = if values.len() == 1 && values[0].trim().eq_ignore_ascii_case("none") {
        Vec::new()
    } else {
        values
    };
    Some(PolicySetReferences { ids })
}

/// A Team's ID or name, or `none`, which removes the Tag's named home Team.
fn parse_home_team(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("none") {
        return Ok(String::new());
    }
    if value.is_empty() {
        return Err("name a Team, or none".into());
    }
    Ok(value.to_owned())
}

/// A User's name, or `none`, which removes the Tag's Sponsor.
fn parse_sponsor(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("none") {
        return Ok(String::new());
    }
    if value.is_empty() {
        return Err("name a User, or none".into());
    }
    Ok(value.to_owned())
}

/// A Volume ID, or `none`, which removes the Tag's Volume.
fn parse_volume(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("none") {
        return Ok(String::new());
    }
    if value.is_empty() {
        return Err("name a Volume, or none".into());
    }
    Ok(value.to_owned())
}

/// `STARTS/PERIOD`, such as `10/1h`, or `none`, which removes the limit.
pub(crate) fn parse_start_rate(value: &str) -> Result<StartRate, String> {
    if value.trim().eq_ignore_ascii_case("none") {
        return Ok(StartRate::default());
    }
    let refused = || format!("{value:?} is not STARTS/PERIOD, such as 10/1h, or none");
    let (starts, period) = value.trim().split_once('/').ok_or_else(refused)?;
    let starts: u32 = starts.trim().parse().map_err(|_| refused())?;
    let period = period.trim();
    let (count, unit) = period.split_at(period.len().saturating_sub(1));
    let count: u64 = count.parse().map_err(|_| refused())?;
    let unit_ms = match unit {
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return Err(refused()),
    };
    let per_ms = count.checked_mul(unit_ms).ok_or_else(refused)?;
    if !(1..=10_000).contains(&starts) {
        return Err("a start rate allows 1 to 10,000 starts".into());
    }
    if !(60_000..=7 * 86_400_000).contains(&per_ms) {
        return Err("a start rate's period is 1m to 7d".into());
    }
    Ok(StartRate { starts, per_ms })
}

/// A start rate as `10/1h`.
/// What a Tag's harness supports and which of its settings it cannot honor, for JSON output.
pub(crate) fn harness_support_json(
    support: Option<&supertag_protocol::v2::HarnessSupport>,
) -> Value {
    let Some(support) = support else {
        return Value::Null;
    };
    json!({
        "harness": supertag_protocol::harness_name(support.harness_kind()),
        "confirmed": support.confirmed,
        "capabilities": support.capabilities,
        "partial": support.partial,
        "gaps": support.gaps.iter().map(|gap| json!({
            "capability": gap.capability,
            "class": gap.class,
            "setting": (!gap.setting.is_empty()).then_some(&gap.setting),
            "effect": gap.effect,
            "detail": gap.detail,
        })).collect::<Vec<_>>(),
    })
}

/// One line per harness gap, most severe first, for a person reading a write's result.
pub(crate) fn gap_lines(tag: &supertag_protocol::v2::Tag) -> Vec<String> {
    let Some(support) = &tag.harness_support else {
        return vec![];
    };
    let rank = |effect: &str| match effect {
        "refused" => 0,
        "ignored" => 1,
        _ => 2,
    };
    let mut gaps: Vec<_> = support.gaps.iter().collect();
    gaps.sort_by_key(|gap| rank(&gap.effect));
    gaps.into_iter()
        .map(|gap| {
            let setting = if gap.setting.is_empty() {
                String::new()
            } else {
                format!(" ({})", gap.setting)
            };
            crate::terminal::text(&format!(
                "{} {}: {} {}{setting}: {}",
                tag.tag_id,
                supertag_protocol::harness_name(support.harness_kind()).unwrap_or("harness"),
                gap.effect,
                gap.capability,
                gap.detail
            ))
        })
        .collect()
}

pub(crate) fn start_rate_text(rate: &StartRate) -> String {
    let per = rate.per_ms / 60_000;
    let period = if per.is_multiple_of(1440) {
        format!("{}d", per / 1440)
    } else if per.is_multiple_of(60) {
        format!("{}h", per / 60)
    } else {
        format!("{per}m")
    };
    format!("{}/{period}", rate.starts)
}

// Options for `supertag get tags`: active Tags, and optionally retired identities.
#[derive(Args)]
pub struct ListArgs {
    /// Also list retired Tags.
    #[arg(long, conflicts_with = "id")]
    include_retired: bool,
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 100, conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

fn client(channel: ProtocolChannel) -> OperatorClient<ProtocolChannel> {
    OperatorClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

pub async fn run(connection: Connection, command: TagCommand) -> Result<()> {
    let command = match command {
        // tag update edits local configuration first and connects on its own.
        TagCommand::Update(args) => return crate::surface_setup::update_tag(*args).await,
        TagCommand::Put(mut args) => {
            if let Some(folder) = args.workspace_id.clone().filter(|value| is_folder(value)) {
                if connection.gateway.is_some()
                    || std::env::var_os("SUPERTAG_GATEWAY_URL").is_some()
                {
                    anyhow::bail!(
                        "--workspace names a folder only for this machine's local services; on a Gateway, name a Workspace its Worker Hosts serve"
                    );
                }
                let (workspace, start) = crate::local_workspaces::ensure(
                    connection.state_directory.clone(),
                    PathBuf::from(folder),
                )
                .await?;
                args.workspace_id = Some(workspace);
                if args.workspace_base.is_none() && args.workspace_ref.is_none() {
                    match start {
                        crate::init::Start::Branch(branch) => args.workspace_ref = Some(branch),
                        crate::init::Start::Commit(commit) => args.workspace_base = Some(commit),
                    }
                }
            }
            TagCommand::Put(args)
        }
        command => command,
    };
    let (channel, token) = connect_operator(connection).await?;
    if matches!(&command, TagCommand::Put(args) if !args.resource_sets.is_empty()) {
        crate::policy::require_resource_sets(&channel, &token).await?;
    }
    let mut operator = client(channel.clone());
    let output = match command {
        TagCommand::Context {
            tag_id,
            source,
            action,
            project,
            auto_publish,
            revision,
            candidate,
            read_from,
        } => {
            use supertag_protocol::v2::{
                BlobReference, TagContextRequest, memories_client::MemoriesClient,
            };
            let meta = MemoriesClient::new(channel)
                .tag_context(request(
                    TagContextRequest {
                        tag_id,
                        source,
                        action,
                        project,
                        auto_publish,
                        revision,
                        candidate: candidate.clone(),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            let mut value: Value = serde_json::from_str(&meta.json)?;
            if let Some(root) = read_from {
                let row = if candidate.is_empty() {
                    &value
                } else {
                    value["history"]
                        .as_array()
                        .and_then(|h| h.iter().find(|r| r["candidate"] == candidate))
                        .ok_or_else(|| anyhow::anyhow!("candidate missing"))?
                };
                let blob = BlobReference {
                    sha256: row["digest"].as_str().unwrap_or_default().into(),
                    byte_length: row["bytes"].as_u64().unwrap_or_default(),
                };
                anyhow::ensure!(
                    !blob.sha256.is_empty(),
                    "no published Tag Context yet. Select a proposal with --candidate"
                );
                let key = format!(
                    "{}/{}",
                    value["prefix"].as_str().unwrap_or_default(),
                    blob.sha256
                );
                let mut bytes = vec![];
                supertag_workspaces::artifact_volumes::FileVolume::open(&root)?
                    .read_verified(&key, &blob, &mut bytes)?;
                value["files"] = serde_json::from_slice(&bytes)?;
            }
            value
        }
        TagCommand::Update(_) => unreachable!("handled above"),
        TagCommand::Put(args) => {
            let PutArgs {
                tag_id,
                display_name,
                instructions,
                mut allow,
                permission_sets,
                context_sets,
                resource_sets,
                require_workstream_approval,
                workstream_approver,
                require_mailbox_approval,
                mailbox_approver,
                workspace_id,
                workspace_base,
                workspace_ref,
                workspace_mounts,
                workspace_mcp,
                workspace_references,
                harness,
                models,
                efforts,
                lead,
                max_work_sessions,
                work_session_harness,
                memory,
                start_rate,
                volume,
                sponsor,
                home_team,
            } = *args;
            let mounts = workspace_mounts
                .as_deref()
                .map(crate::workspace_mounts::read_declarations)
                .transpose()?
                .unwrap_or_default();
            let workspace = workspace_id.map(|workspace_id| WorkspaceSpec {
                mcp_servers: workspace_mcp,
                workspace_id,
                base_commit: workspace_base.unwrap_or_default(),
                base_ref: workspace_ref.unwrap_or_default(),
                mounts,
                references: workspace_references
                    .into_iter()
                    .map(|workspace_id| WorkspaceReference {
                        workspace_id,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            });
            let mut approval_rules = Vec::new();
            for (required, action, operator_ids) in [
                (
                    require_workstream_approval,
                    "workstream:post",
                    workstream_approver,
                ),
                (require_mailbox_approval, "mailbox:send", mailbox_approver),
            ] {
                if !required {
                    continue;
                }
                let action = action.to_string();
                allow.push(action.clone());
                approval_rules.push(ApprovalRule {
                    action,
                    operator_ids,
                });
            }
            let tag = operator
                .put_tag(request(
                    PutTagRequest {
                        tag_id,
                        name: display_name,
                        instructions,
                        allowed_actions: allow,
                        workspace,
                        harness_kind: harness.map_or(HarnessKind::Unspecified, Harness::kind)
                            as i32,
                        approval_rules,
                        expected_revision: None,
                        lead,
                        max_work_sessions,
                        work_session_harness,
                        memory,
                        execution: (!models.is_empty() || !efforts.is_empty()).then_some(
                            PolicyExecutionSettings {
                                models,
                                efforts,
                                harness: None,
                            },
                        ),
                        start_rate,
                        volume,
                        sponsor,
                        home_team,
                        permission_sets: set_references(permission_sets),
                        context_sets: set_references(context_sets),
                        resource_sets: set_references(resource_sets),
                    },
                    &token,
                )?)
                .await?
                .into_inner();
            for line in gap_lines(&tag) {
                errln!("{line}");
            }
            json!({
                "tag_id": tag.tag_id,
                "name": tag.name,
                "revision": tag.revision,
                "lead": tag.lead,
                "max_work_sessions": tag.max_work_sessions,
                "work_session_harness": tag.work_session_harness,
                "memory": tag.memory,
                "start_rate": tag.start_rate.as_ref().map(start_rate_text),
                "volume": (!tag.volume.is_empty()).then_some(&tag.volume),
                "sponsor": (!tag.sponsor.is_empty()).then_some(&tag.sponsor),
                "home_team": (!tag.home_team.is_empty()).then_some(&tag.home_team),
                "permission_set_ids": tag.permission_set_ids,
                "context_set_ids": tag.context_set_ids,
                "resource_set_ids": tag.resource_set_ids,
                "harness_support": harness_support_json(tag.harness_support.as_ref()),
            })
        }
        TagCommand::Retire { tag_id, dry_run } => {
            let response = operator
                .retire_tag(request(RetireTagRequest { tag_id, dry_run }, &token)?)
                .await?
                .into_inner();
            json!({
                "tag": response.tag.as_ref().map(tag_json),
                "dry_run": dry_run,
                "blockers": response.blockers,
                "surface_locations": response.surface_locations,
                "host_bindings": response.host_bindings,
                "mailbox_grants": response.mailbox_grants,
                "role_assignments": response.role_assignments,
            })
        }
    };
    crate::terminal::print_json(&output)?;
    Ok(())
}

/// A Tag by its permanent ID, including after retirement.
pub(crate) async fn fetch(channel: ProtocolChannel, token: &str, tag_id: String) -> Result<Value> {
    Ok(tag_json(
        &client(channel)
            .get_tag(request(GetTagRequest { tag_id }, token)?)
            .await?
            .into_inner(),
    ))
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let page = client(channel)
        .list_tags(request(
            ListTagsRequest {
                limit: args.limit,
                cursor: args.cursor,
                include_retired: args.include_retired,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(json!({
        "tags": page.tags.iter().map(tag_json).collect::<Vec<_>>(),
        "next_cursor": page.next_cursor,
    }))
}

/// Whether `--workspace` names a folder rather than a Workspace: Workspace IDs have no slash.
fn is_folder(value: &str) -> bool {
    value == "." || value == ".." || value.contains(['/', '\\'])
}

#[cfg(test)]
mod start_rate_tests {
    use super::*;

    #[test]
    fn a_workspace_id_with_a_slash_or_dots_is_a_folder() {
        for folder in [".", "..", "./site", "../site", "/work/site", "site/"] {
            assert!(is_folder(folder), "{folder}");
        }
        for workspace in ["site", "site-2", "handbook"] {
            assert!(!is_folder(workspace), "{workspace}");
        }
    }

    #[test]
    fn start_rates_parse_as_starts_per_period() {
        let rate = parse_start_rate("10/1h").unwrap();
        assert_eq!((rate.starts, rate.per_ms), (10, 3_600_000));
        assert_eq!(start_rate_text(&rate), "10/1h");
        assert_eq!(parse_start_rate(" 3/90m ").unwrap().per_ms, 90 * 60_000);
        assert_eq!(start_rate_text(&parse_start_rate("1/7d").unwrap()), "1/7d");
        assert_eq!(parse_start_rate("none").unwrap().starts, 0);
        for refused in [
            "0/1h", "10/30s", "10/8d", "10", "ten/1h", "10/h", "10001/1h",
        ] {
            assert!(parse_start_rate(refused).is_err(), "{refused}");
        }
    }
}
