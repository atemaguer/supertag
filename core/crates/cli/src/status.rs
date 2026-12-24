//! `supertag status` and `supertag version`.
use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use serde::Serialize;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    negotiation::PROTOCOL,
    v2::{
        HostPhase, ListHostsRequest, ListInboxItemsRequest, ListProjectsRequest, ListTagsRequest,
        ProjectStatus, inbox_client::InboxClient, operator_client::OperatorClient,
        projects_client::ProjectsClient,
    },
};

use crate::{
    Connection,
    lifecycle::{self, Output, Supervisor},
    local_config,
};

const PAGE: u32 = 100;
/// Bounds every listing so one command cannot page forever.
const MAX_PAGES: usize = 100;

#[derive(Args)]
pub struct StatusArgs {
    /// Remote Gateway URL or saved name; a URL reads SUPERTAG_OPERATOR_TOKEN.
    #[arg(long, conflicts_with = "state_directory")]
    gateway: Option<String>,
    /// Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
    /// Print readable text, or JSON for scripts.
    #[arg(long, value_enum, default_value_t)]
    output: Output,
}

#[derive(Serialize)]
struct StatusView {
    worker_hosts: Vec<HostView>,
    /// Worker Hosts on this machine whose memory endpoint isn't listening, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    memory_endpoint_problems: Vec<String>,
    tags: Vec<TagView>,
    projects: Vec<ProjectView>,
    /// Reusable Auth Keys and Operator Tokens that expire within 7 days, soonest first.
    expiring_credentials: Vec<CredentialView>,
    inbox: InboxView,
}

#[derive(Serialize)]
struct CredentialView {
    /// `auth_key` or `operator_token`.
    credential: String,
    name: String,
    expires_at_ms: i64,
}

#[derive(Serialize)]
struct HostView {
    id: String,
    phase: String,
    draining: bool,
    running: u32,
    capacity: u32,
    harness: String,
    /// Why this machine's supervisor stopped the host's Worklet for good: the Control Plane
    /// fenced or revoked its registration. The phase is then the other registration's.
    #[serde(skip_serializing_if = "Option::is_none")]
    fenced: Option<String>,
}

#[derive(Serialize)]
struct TagView {
    id: String,
    name: String,
    harness: String,
    /// The Workspace the Tag works in, and its folder when a Worker Host on this machine maps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace_path: Option<String>,
}

#[derive(Serialize)]
struct ProjectView {
    id: String,
    status: String,
    owner: String,
    spent_minor: Option<u64>,
    budget_limit_minor: Option<u64>,
    currency: Option<String>,
    deadline_ms: Option<i64>,
    needs_operator: usize,
}

#[derive(Serialize)]
struct InboxView {
    items: usize,
    truncated: bool,
}

/// What the organization is doing now: Worker Hosts, Tags, unfinished Projects, and the
/// operator inbox, read through the Control Plane's operator API.
pub async fn status(args: StatusArgs) -> Result<()> {
    let connection = Connection {
        gateway: args.gateway,
        state_directory: args.state_directory,
    };
    let local = crate::local_state_of(&connection)?;
    // The hosts this machine's supervisor stopped because their registration was fenced.
    let fenced = local
        .as_deref()
        .and_then(|state| match lifecycle::inspect(state) {
            Ok(Supervisor::Running(status)) => Some(status),
            _ => None,
        })
        .map(|status| {
            status
                .services
                .into_iter()
                .filter(|service| service.kind == lifecycle::HOST)
                .filter_map(|service| Some((service.host_id?, service.fenced?)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let (channel, token) = crate::connect_operator(connection).await?;
    let mut operator = OperatorClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES);
    let mut projects_client = ProjectsClient::new(channel.clone())
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES);
    let mut inbox = InboxClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES);

    let mut hosts = Vec::new();
    let mut cursor = String::new();
    for _ in 0..MAX_PAGES {
        let page = operator
            .list_hosts(crate::request(
                ListHostsRequest {
                    limit: PAGE,
                    cursor: cursor.clone(),
                },
                &token,
            )?)
            .await?
            .into_inner();
        hosts.extend(
            page.hosts
                .into_iter()
                .filter(|host| host.revoked_at_ms.is_none()),
        );
        if page.next_cursor.is_empty() {
            break;
        }
        cursor = page.next_cursor;
    }
    let mut tags = Vec::new();
    let mut cursor = String::new();
    for _ in 0..MAX_PAGES {
        let page = operator
            .list_tags(crate::request(
                ListTagsRequest {
                    limit: PAGE,
                    cursor: cursor.clone(),
                    include_retired: false,
                },
                &token,
            )?)
            .await?
            .into_inner();
        tags.extend(page.tags);
        if page.next_cursor.is_empty() {
            break;
        }
        cursor = page.next_cursor;
    }
    let mut projects = Vec::new();
    let mut after = String::new();
    for _ in 0..MAX_PAGES {
        let page = projects_client
            .list_projects(crate::request(
                ListProjectsRequest {
                    limit: PAGE,
                    after_id: after.clone(),
                },
                &token,
            )?)
            .await?
            .into_inner();
        projects.extend(page.projects.into_iter().filter(|project| {
            !matches!(
                project.status(),
                ProjectStatus::Completed | ProjectStatus::Cancelled
            )
        }));
        if page.next_cursor.is_empty() {
            break;
        }
        after = page.next_cursor;
    }
    let mut items = Vec::new();
    let mut expiring = Vec::new();
    let mut truncated = false;
    let mut cursor = String::new();
    for _ in 0..MAX_PAGES {
        let page = inbox
            .list_items(crate::request(
                ListInboxItemsRequest {
                    page_size: PAGE,
                    cursor: cursor.clone(),
                    ..Default::default()
                },
                &token,
            )?)
            .await?
            .into_inner();
        truncated |= !page.truncated_kinds.is_empty();
        for item in page.items.into_iter().filter(|item| item.operator_eligible) {
            if let Some(expiry) = &item.credential_expiry {
                expiring.push(CredentialView {
                    credential: expiry.credential.clone(),
                    name: expiry.name.clone(),
                    expires_at_ms: expiry.expires_at_ms,
                });
            }
            items.push(item.project_id);
        }
        if page.next_cursor.is_empty() {
            break;
        }
        cursor = page.next_cursor;
    }
    let paths = local
        .as_deref()
        .map(crate::local_workspaces::paths)
        .unwrap_or_default();
    let view = StatusView {
        memory_endpoint_problems: crate::memories::endpoint_problems(local.as_deref()),
        worker_hosts: hosts
            .iter()
            .map(|host| HostView {
                id: host.host_id.clone(),
                phase: phase(host.phase()).into(),
                draining: host.draining,
                running: host.active_attempts,
                capacity: host.capacity,
                harness: harness(host.harness_kind().as_str_name()),
                fenced: fenced
                    .iter()
                    .find(|(id, _)| *id == host.host_id)
                    .map(|(_, reason)| reason.clone()),
            })
            .collect(),
        tags: tags
            .iter()
            .map(|tag| {
                let workspace = tag
                    .workspace
                    .as_ref()
                    .map(|spec| spec.workspace_id.clone())
                    .filter(|id| !id.is_empty());
                TagView {
                    id: tag.tag_id.clone(),
                    name: tag.name.clone(),
                    harness: harness(tag.harness_kind().as_str_name()),
                    workspace_path: workspace
                        .as_ref()
                        .and_then(|id| paths.get(id))
                        .map(|path| path.display().to_string()),
                    workspace,
                }
            })
            .collect(),
        projects: projects
            .iter()
            .map(|project| ProjectView {
                id: project.project_id.clone(),
                status: project
                    .status()
                    .as_str_name()
                    .trim_start_matches("PROJECT_STATUS_")
                    .to_ascii_lowercase()
                    .replace('_', " "),
                owner: project.owner_tag_id.clone(),
                spent_minor: project.reported_spend_minor,
                budget_limit_minor: project.budget_limit_minor,
                currency: project.budget_currency.clone(),
                deadline_ms: project.deadline_ms,
                needs_operator: items.iter().filter(|id| **id == project.project_id).count(),
            })
            .collect(),
        expiring_credentials: {
            expiring.sort_by(|a, b| (a.expires_at_ms, &a.name).cmp(&(b.expires_at_ms, &b.name)));
            expiring
        },
        inbox: InboxView {
            items: items.len(),
            truncated,
        },
    };
    match args.output {
        Output::Json => crate::terminal::print_json_pretty(&view)?,
        Output::Text => out!("{}", format_status(&view, now_ms())),
    }
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

fn phase(phase: HostPhase) -> &'static str {
    match phase {
        HostPhase::Unspecified => "unknown",
        HostPhase::Pending => "pending",
        HostPhase::Ready => "ready",
        HostPhase::Busy => "busy",
        HostPhase::Suppressed => "suppressed",
        HostPhase::Offline => "offline",
        HostPhase::Draining => "draining",
        HostPhase::Revoked => "revoked",
    }
}

fn harness(name: &str) -> String {
    match name.trim_start_matches("HARNESS_KIND_") {
        "UNSPECIFIED" => "any harness".into(),
        other => other.to_ascii_lowercase().replace('_', "-"),
    }
}

fn format_status(view: &StatusView, now_ms: i64) -> String {
    let mut lines = vec!["Worker Hosts".to_owned()];
    if view.worker_hosts.is_empty() {
        lines.push("  none; add one with supertag up".into());
    }
    for host in &view.worker_hosts {
        lines.push(format!(
            "  {}  {}{}  {}/{} Attempts running ({})",
            host.id,
            host.phase,
            if host.draining && host.phase != "draining" {
                ", draining"
            } else {
                ""
            },
            host.running,
            host.capacity,
            host.harness
        ));
        if let Some(reason) = &host.fenced {
            lines.push(format!(
                "    this machine's Worklet for it stopped: {reason}. Another process registered it with its credential; stop that process, then run supertag up"
            ));
        }
    }
    for problem in &view.memory_endpoint_problems {
        lines.push(format!(
            "  {problem}; supertag get memories can't read its memory"
        ));
    }
    lines.push(String::new());
    lines.push("Tags".into());
    if view.tags.is_empty() {
        lines.push("  none".into());
    }
    for tag in &view.tags {
        let name = if tag.name.is_empty() || tag.name == tag.id {
            String::new()
        } else {
            format!(" ({})", tag.name)
        };
        let works_in = match (&tag.workspace, &tag.workspace_path) {
            (Some(workspace), Some(path)) => format!("  works in Workspace {workspace} ({path})"),
            (Some(workspace), None) => format!("  works in Workspace {workspace}"),
            (None, _) => String::new(),
        };
        lines.push(format!("  {}{name}  {}{works_in}", tag.id, tag.harness));
    }
    lines.push(String::new());
    lines.push("Projects not finished".into());
    if view.projects.is_empty() {
        lines.push("  none".into());
    }
    for project in &view.projects {
        let mut details = vec![project.status.clone(), format!("owner {}", project.owner)];
        details.push(match (project.budget_limit_minor, &project.currency) {
            (Some(limit), Some(currency)) => format!(
                "{} of {limit} {currency} minor units",
                project.spent_minor.unwrap_or(0)
            ),
            (Some(limit), None) => format!(
                "{} of {limit} budget units",
                project.spent_minor.unwrap_or(0)
            ),
            (None, _) => "no budget".into(),
        });
        details.push(match project.deadline_ms {
            None => "no deadline".into(),
            Some(deadline) => {
                if deadline < now_ms {
                    format!("deadline passed {} ago", span((now_ms - deadline) / 60_000))
                } else {
                    format!("deadline in {}", span((deadline - now_ms) / 60_000))
                }
            }
        });
        if project.needs_operator > 0 {
            details.push(format!("{} need you", project.needs_operator));
        }
        lines.push(format!("  {}  {}", project.id, details.join("; ")));
    }
    if !view.expiring_credentials.is_empty() {
        lines.push(String::new());
        lines.push("Credentials expiring within 7 days".into());
    }
    for credential in &view.expiring_credentials {
        let (label, renew) = if credential.credential == "operator_token" {
            (
                "Operator Token",
                format!("supertag operator-token rotate {}", credential.name),
            )
        } else {
            ("Auth Key", "supertag auth-key create".to_owned())
        };
        lines.push(format!(
            "  {label} {}  expires in {}; renew with {renew}",
            credential.name,
            span(((credential.expires_at_ms - now_ms) / 60_000).max(0))
        ));
    }
    lines.push(String::new());
    lines.push(if view.inbox.items == 0 && !view.inbox.truncated {
        "Operator inbox: empty".into()
    } else {
        format!(
            "Operator inbox: {}{} {}; see supertag get inbox-items",
            if view.inbox.truncated {
                "at least "
            } else {
                ""
            },
            view.inbox.items,
            if view.inbox.items == 1 {
                "item"
            } else {
                "items"
            }
        )
    });
    lines
        .into_iter()
        .map(|line| format!("{}\n", crate::terminal::text(&line)))
        .collect()
}

fn span(minutes: i64) -> String {
    let hours = minutes / 60;
    if hours >= 48 {
        format!("{}d", hours / 24)
    } else if hours > 0 {
        format!("{hours}h {}m", minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

#[derive(Args)]
pub struct VersionArgs {
    /// Local state directory (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
    /// Print readable text, or JSON for scripts.
    #[arg(long, value_enum, default_value_t)]
    output: Output,
}

#[derive(Serialize)]
struct VersionReport {
    cli: String,
    /// The protocol version this CLI speaks, such as `0.1.0`.
    protocol: String,
    local_services: LocalVersion,
}

#[derive(Serialize)]
struct LocalVersion {
    running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    /// Their release and protocol, such as `0.3.32 (protocol 0.1.0)`, for the text output.
    #[serde(skip)]
    release: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matches_cli: Option<bool>,
}

/// This CLI's version, and the version of the local services when they run.
pub fn version(args: VersionArgs) -> Result<()> {
    let cli = env!("CARGO_PKG_VERSION").to_owned();
    let state = local_config::state_directory(args.state_directory)?;
    let local_services = match lifecycle::inspect(&state)? {
        Supervisor::Running(status) => LocalVersion {
            running: true,
            matches_cli: Some(lifecycle::same_build(&status)),
            release: Some(lifecycle::supervisor_release(&status)),
            version: Some(status.version),
            pid: Some(status.pid),
        },
        _ => LocalVersion {
            running: false,
            version: None,
            release: None,
            pid: None,
            matches_cli: None,
        },
    };
    let report = VersionReport {
        cli,
        protocol: PROTOCOL.to_string(),
        local_services,
    };
    match args.output {
        Output::Json => crate::terminal::print_json_pretty(&report)?,
        Output::Text => {
            outln!("supertag {} (protocol {})", report.cli, report.protocol);
            match (&report.local_services.release, report.local_services.pid) {
                (Some(release), Some(pid)) => {
                    outln!("Local services: {release}, process {pid}");
                    if report.local_services.matches_cli == Some(false) {
                        outln!(
                            "The local services run a different build; supertag up restarts them with this CLI's."
                        );
                    }
                }
                _ => outln!("Local services: not running"),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_text_names_every_section_and_neutralizes_terminal_escapes() {
        let view = StatusView {
            memory_endpoint_problems: vec![
                "Worker Host laptop runs here, but its memory endpoint did not start: denied"
                    .into(),
            ],
            worker_hosts: vec![
                HostView {
                    id: "laptop".into(),
                    phase: "ready".into(),
                    draining: false,
                    running: 1,
                    capacity: 2,
                    harness: "codex".into(),
                    fenced: None,
                },
                HostView {
                    id: "desk".into(),
                    phase: "offline".into(),
                    draining: false,
                    running: 0,
                    capacity: 1,
                    harness: "codex".into(),
                    fenced: Some(
                        "Worker Host registration generation 2 is no longer current".into(),
                    ),
                },
            ],
            tags: vec![TagView {
                id: "lead".into(),
                name: "Lead\u{1b}[31m".into(),
                harness: "codex".into(),
                workspace: Some("app".into()),
                workspace_path: Some("/work/app".into()),
            }],
            projects: vec![ProjectView {
                id: "ship".into(),
                status: "working".into(),
                owner: "lead".into(),
                spent_minor: Some(120),
                budget_limit_minor: Some(1000),
                currency: Some("USD".into()),
                deadline_ms: Some(3 * 3_600_000 + 5 * 60_000),
                needs_operator: 2,
            }],
            expiring_credentials: vec![
                CredentialView {
                    credential: "operator_token".into(),
                    name: "ci".into(),
                    expires_at_ms: 3 * 86_400_000,
                },
                CredentialView {
                    credential: "auth_key".into(),
                    name: "fleet".into(),
                    expires_at_ms: 90 * 60_000,
                },
            ],
            inbox: InboxView {
                items: 2,
                truncated: false,
            },
        };
        let text = format_status(&view, 0);
        assert!(
            text.contains("  laptop  ready  1/2 Attempts running (codex)\n"),
            "{text}"
        );
        assert!(
            text.contains("  desk  offline  0/1 Attempts running (codex)\n    this machine's Worklet for it stopped: Worker Host registration generation 2 is no longer current. "),
            "{text}"
        );
        assert!(
            text.contains("  Worker Host laptop runs here, but its memory endpoint did not start: denied; supertag get memories can't read its memory\n"),
            "{text}"
        );
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(
            text.contains("  codex  works in Workspace app (/work/app)\n"),
            "{text}"
        );
        assert!(text.contains("  ship  working; owner lead; 120 of 1000 USD minor units; deadline in 3h 5m; 2 need you\n"), "{text}");
        assert!(
            text.contains("Credentials expiring within 7 days\n  Operator Token ci  expires in 3d; renew with supertag operator-token rotate ci\n  Auth Key fleet  expires in 1h 30m; renew with supertag auth-key create\n"),
            "{text}"
        );
        assert!(
            text.ends_with("Operator inbox: 2 items; see supertag get inbox-items\n"),
            "{text}"
        );
    }

    #[test]
    fn status_text_omits_the_credential_section_when_none_expire_soon() {
        let view = StatusView {
            worker_hosts: vec![],
            memory_endpoint_problems: vec![],
            tags: vec![],
            projects: vec![],
            expiring_credentials: vec![],
            inbox: InboxView {
                items: 0,
                truncated: false,
            },
        };
        assert!(!format_status(&view, 0).contains("Credentials expiring"));
    }
}

#[cfg(test)]
mod release_regression {
    use super::*;

    #[test]
    fn deadline_direction_uses_milliseconds_before_rounding_to_minutes() {
        let now_ms = 1_700_000_000_000;
        let status_at = |deadline_ms| {
            let view = StatusView {
                worker_hosts: vec![],
                memory_endpoint_problems: vec![],
                tags: vec![],
                projects: vec![ProjectView {
                    id: "ship".into(),
                    status: "working".into(),
                    owner: "lead".into(),
                    spent_minor: None,
                    budget_limit_minor: None,
                    currency: None,
                    deadline_ms: Some(deadline_ms),
                    needs_operator: 0,
                }],
                expiring_credentials: vec![],
                inbox: InboxView {
                    items: 0,
                    truncated: false,
                },
            };
            format_status(&view, now_ms)
        };

        let output = status_at(1_699_999_970_000);
        assert!(output.contains("deadline passed 0m ago"));
        assert!(!output.contains("deadline in 0m"));
        assert!(status_at(now_ms).contains("deadline in 0m"));
        assert!(status_at(now_ms + 30_000).contains("deadline in 0m"));
        let older = status_at(now_ms - 90_000);
        assert!(older.contains("deadline passed 1m ago"));
        assert!(!older.contains("deadline in 0m"));
    }
}
