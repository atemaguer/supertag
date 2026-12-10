//! What a Tag's harness supports, and which of the Tag's settings it cannot honor
//! (`Tag.harness_support`). Computed when the Tag is read, from the Tag's composed policy, the
//! capability table in `supertag_protocol::harness`, and its bound Worker Hosts' lanes. The checks
//! are the ones placement and Workers already apply to each Task; this only reports them before
//! a Task runs, and refuses a Tag write that would add a Permission Set or approval rule the
//! harness can never enforce.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::{Any, Transaction};
use supertag_protocol::harness::{self as table, Class};
use supertag_protocol::v2::{
    HarnessExecutionProfile, HarnessGap, HarnessKind, HarnessSupport, HostPhase, ObjectiveStatus,
    PolicyPermissionTarget, ReportedCostLimit, Tag, Task, TaskPolicySnapshot,
};

use crate::{
    policy::{AdmissionBase, admission_in},
    store::Result,
};

const REFUSED: &str = "refused";
const IGNORED: &str = "ignored";
const QUEUED: &str = "queued";

/// A gap, and whether a Tag write that adds it is refused: a security setting no host of the
/// harness can enforce, which placement refuses for every Task of the Tag anyway.
struct Found {
    gap: HarnessGap,
    refuses_write: bool,
}

fn gap(capability: &str, setting: String, effect: &str, detail: String) -> HarnessGap {
    HarnessGap {
        capability: capability.into(),
        class: table::find(capability)
            .map_or(Class::Function, |capability| capability.class)
            .name()
            .into(),
        setting,
        effect: effect.into(),
        detail,
    }
}

/// The Tag's harness support, or `None` for a Tag without a harness, or whose policy does not
/// compose (a Role conflict, which the write that caused it already refused).
pub(crate) async fn of_tag_in(
    tx: &mut Transaction<'_, Any>,
    tag: &Tag,
    now: i64,
) -> Result<Option<HarnessSupport>> {
    Ok(found_in(tx, tag, now).await?.map(|(support, _)| support))
}

/// Refuses a write of `tag` that adds a gap no host of its harness can close, beside the ones
/// `before` (the Tag as it was) already had, and returns the Tag's support.
pub(crate) async fn check_write_in(
    tx: &mut Transaction<'_, Any>,
    before: Option<&Tag>,
    tag: &Tag,
    now: i64,
) -> Result<Option<HarnessSupport>> {
    let refusals = |found: &[Found]| -> BTreeSet<(String, String)> {
        found
            .iter()
            .filter(|found| found.refuses_write)
            .map(|found| (found.gap.capability.clone(), found.gap.detail.clone()))
            .collect()
    };
    let prior = match before {
        Some(before) => found_in(tx, before, now)
            .await?
            .map(|(_, found)| refusals(&found))
            .unwrap_or_default(),
        None => BTreeSet::new(),
    };
    let Some((support, found)) = found_in(tx, tag, now).await? else {
        return Ok(None);
    };
    if let Some((_, detail)) = refusals(&found)
        .into_iter()
        .find(|refusal| !prior.contains(refusal))
    {
        return Err(crate::StoreError::FailedPrecondition(format!(
            "Tag {}: {detail}",
            tag.tag_id
        )));
    }
    Ok(Some(support))
}

async fn found_in(
    tx: &mut Transaction<'_, Any>,
    tag: &Tag,
    now: i64,
) -> Result<Option<(HarnessSupport, Vec<Found>)>> {
    let Ok(policy) = admission_in(
        tx,
        &tag.tag_id,
        AdmissionBase {
            instructions: &tag.instructions,
            allowed_actions: &tag.allowed_actions,
            harness_kind: tag.harness_kind,
            execution: tag.execution.as_ref(),
            approval_rules: &tag.approval_rules,
        },
        None,
    )
    .await
    else {
        return Ok(None);
    };
    let harness = HarnessKind::try_from(policy.harness_kind).unwrap_or_default();
    if harness == HarnessKind::Unspecified {
        return Ok(None);
    }
    let task = Task {
        tag_id: tag.tag_id.clone(),
        allowed_actions: policy.allowed_actions,
        approval_rules: policy.approval_rules,
        harness_kind: policy.harness_kind,
        workspace: tag.workspace.clone(),
        policy_snapshot: Some(policy.snapshot),
        ..Default::default()
    };
    let mut found = settings_gaps(&task, harness, tag);
    found.extend(objective_gaps_in(tx, &tag.tag_id, harness).await?);
    let lanes = lanes_in(tx, &tag.tag_id, harness, now).await?;
    found.extend(lane_gaps(&task, harness, &lanes, &found));
    let (capabilities, partial) = reported(harness, &lanes);
    Ok(Some((
        HarnessSupport {
            harness_kind: harness as i32,
            capabilities,
            partial,
            gaps: found.iter().map(|found| found.gap.clone()).collect(),
            confirmed: !lanes.is_empty(),
        },
        found,
    )))
}

/// The Permission Sets whose runtime grants match `grants`, by name, for a gap's setting.
fn sets(
    snapshot: Option<&TaskPolicySnapshot>,
    grants: impl Fn(&supertag_protocol::v2::PolicyPermission) -> bool,
) -> String {
    let names: BTreeSet<&str> = snapshot
        .into_iter()
        .flat_map(|snapshot| &snapshot.permission_sets)
        .filter(|set| {
            set.permissions.iter().any(|permission| {
                permission.target == PolicyPermissionTarget::Runtime as i32 && grants(permission)
            })
        })
        .map(|set| {
            if set.name.is_empty() {
                set.set_id.as_str()
            } else {
                set.name.as_str()
            }
        })
        .collect();
    if names.is_empty() {
        "the Tag's allowed actions".into()
    } else {
        format!(
            "Permission Sets {}",
            names.into_iter().collect::<Vec<_>>().join(", ")
        )
    }
}

/// Gaps that hold on every host of the harness.
fn settings_gaps(task: &Task, harness: HarnessKind, tag: &Tag) -> Vec<Found> {
    let snapshot = task.policy_snapshot.as_ref();
    let mut found = vec![];
    let mut refuse = |capability: &str, setting: String, detail: String, refuses_write: bool| {
        found.push(Found {
            gap: gap(capability, setting, REFUSED, detail),
            refuses_write,
        });
    };
    if let Some(detail) = crate::placement::unsupported_runtime_actions(
        harness,
        &task.allowed_actions,
        &task.approval_rules,
    ) {
        // Admission already left out the approval rules a harness cannot check per call (below),
        // so what remains is an action outside the harness's scoped tools.
        refuse(
            table::ANY_ACTION,
            sets(snapshot, |permission| {
                task.allowed_actions.contains(&permission.action)
            }),
            detail,
            true,
        );
    }
    // A native action that requires approval is left out of a Task whose harness cannot check
    // each call, while per-call approvals are on.
    if crate::policy::native_tool_approvals()
        && !supertag_protocol::native_tools::checks_calls(harness)
    {
        let withheld: Vec<&str> = snapshot
            .and_then(|snapshot| snapshot.runtime_authority.as_ref())
            .into_iter()
            .flat_map(|authority| &authority.approvals)
            .map(|requirement| requirement.action.as_str())
            .filter(|action| supertag_protocol::native_tools::is_action(action))
            .collect();
        if !withheld.is_empty() {
            refuse(
                table::PER_CALL_APPROVAL,
                sets(snapshot, |permission| permission.approval_required),
                format!(
                    "{} cannot check each call, so its Tasks run without the actions that require approval: {}",
                    table::display_name(harness),
                    withheld.join(", ")
                ),
                false,
            );
        }
    }
    if let Some((capability, detail)) = supertag_protocol::file_scope::harness_gap(task, harness) {
        refuse(
            capability,
            sets(snapshot, |permission| {
                !permission.paths.is_empty()
                    || !permission.exclude.is_empty()
                    || !permission.additional_directories.is_empty()
            }),
            detail,
            true,
        );
    }
    if let Some((capability, detail)) = supertag_protocol::network_scope::harness_gap(task, harness)
    {
        refuse(
            capability,
            sets(snapshot, |permission| {
                permission.action == supertag_protocol::network_scope::WEB_FETCH
                    && (!permission.hosts.is_empty()
                        || !permission.methods.is_empty()
                        || !permission.credential.is_empty())
            }),
            detail,
            true,
        );
    }
    // A named harness that refuses a Task without file access refuses it when it runs.
    if let Some(detail) =
        supertag_protocol::native_tools::file_access_refusal(harness, &task.allowed_actions)
    {
        refuse(
            table::WITHOUT_FILE_ACCESS,
            "the Tag's allowed actions".into(),
            detail,
            false,
        );
    }
    if supertag_protocol::mcp::grants(task).next().is_some()
        && !table::has_anywhere(harness, table::MCP_TASK)
    {
        refuse(
            table::MCP_TASK,
            sets(snapshot, |permission| permission.action.starts_with("mcp:")),
            format!(
                "{} serves no MCP tools a Permission Set grants, so a Task that has them waits; run the Tag on Claude Code, or on Cursor with a remote Workspace",
                table::display_name(harness)
            ),
            false,
        );
    }
    if !table::has_anywhere(harness, table::SKILLS_REQUIRED)
        && !crate::context::task_supported(task, &[])
    {
        refuse(
            table::SKILLS_REQUIRED,
            "Context Sets".into(),
            format!(
                "{} loads no Skills, and the Tag's Context Sets require one",
                table::display_name(harness)
            ),
            false,
        );
    }
    let mut convenience = |capability: &str, setting: &str, effect: &str, detail: String| {
        found.push(Found {
            gap: gap(capability, setting.into(), effect, detail),
            refuses_write: false,
        });
    };
    let name = table::display_name(harness);
    // Efforts the Tag or one of its Roles names, beside the default.
    let efforts = tag
        .execution
        .as_ref()
        .is_some_and(|settings| !settings.efforts.is_empty())
        || snapshot.is_some_and(|snapshot| {
            snapshot.roles.iter().any(|role| {
                role.role
                    .as_ref()
                    .and_then(|role| role.execution.as_ref())
                    .is_some_and(|settings| !settings.efforts.is_empty())
            })
        });
    if efforts && !table::has_anywhere(harness, table::EFFORT) {
        convenience(
            table::EFFORT,
            "efforts",
            IGNORED,
            format!("{name} ignores a Task's reasoning effort"),
        );
    }
    if !table::has_anywhere(harness, table::LIVE_INPUT) {
        convenience(
            table::LIVE_INPUT,
            "",
            QUEUED,
            format!("{name} takes a new message only when its running turn ends"),
        );
    } else if !table::has_anywhere(harness, table::LIVE_INPUT_STEER) {
        convenience(
            table::LIVE_INPUT_STEER,
            "",
            QUEUED,
            format!("{name} reads a new message to a running turn at its next tool call"),
        );
    }
    found
}

/// A budget on one of the Tag's open Objectives that its harness cannot hold per turn: the
/// turns run without that cap, and the pool's spend still refuses new work once it runs out.
async fn objective_gaps_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    harness: HarnessKind,
) -> Result<Vec<Found>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT objective_id,budget_currency FROM supertag_v2_objectives
         WHERE owner_tag_id=$1 AND status IN ($2,$3,$4,$5) AND budget_currency IS NOT NULL
         ORDER BY objective_id LIMIT 20",
    )
    .bind(tag_id)
    .bind(ObjectiveStatus::Working as i64)
    .bind(ObjectiveStatus::Blocked as i64)
    .bind(ObjectiveStatus::Limited as i64)
    .bind(ObjectiveStatus::ReadyForReview as i64)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(objective, currency)| {
            let reason = crate::placement::unsupported_execution_limits(
                harness,
                &supertag_protocol::v2::ExecutionLimits {
                    max_reported_cost: Some(ReportedCostLimit {
                        amount_minor: 1,
                        currency,
                    }),
                    ..Default::default()
                },
            )?;
            Some(Found {
                gap: gap(
                    table::LIMIT_COST,
                    format!("Objective {objective} budget"),
                    IGNORED,
                    format!(
                        "{reason}, so its turns run without a per-turn cap; the Objective's spend still counts"
                    ),
                ),
                refuses_write: false,
            })
        })
        .collect())
}

/// The profiles of the harness's lanes on bound Worker Hosts that are online.
async fn lanes_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    harness: HarnessKind,
    now: i64,
) -> Result<Vec<HarnessExecutionProfile>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT host_id FROM supertag_v2_hosts h WHERE revoked_at_ms IS NULL AND ((all_tags=1 AND NOT EXISTS (SELECT 1 FROM supertag_v2_tags owned WHERE owned.tag_id=$1 AND owned.owner_user IS NOT NULL)) OR EXISTS (SELECT 1 FROM supertag_v2_host_tags scope WHERE scope.host_id=h.host_id AND scope.tag_id=$1)) ORDER BY host_id LIMIT 100",
    )
    .bind(tag_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut lanes = vec![];
    for id in ids {
        let status = crate::store::host_status_in(tx, &id, now).await?;
        if !matches!(
            status.phase(),
            HostPhase::Ready | HostPhase::Busy | HostPhase::Draining
        ) {
            continue;
        }
        if status.harnesses.is_empty() {
            if status.harness_kind() == harness {
                lanes.push(status.execution_profile.clone().unwrap_or_default());
            }
            continue;
        }
        lanes.extend(
            status
                .harnesses
                .iter()
                .filter(|lane| lane.harness_kind() == harness)
                .map(|lane| lane.execution_profile.clone().unwrap_or_default()),
        );
    }
    Ok(lanes)
}

/// What keeps every bound lane from running the Tag's Tasks, when one thing does.
fn lane_gaps(
    task: &Task,
    harness: HarnessKind,
    lanes: &[HarnessExecutionProfile],
    found: &[Found],
) -> Option<Found> {
    let mut blocked = lanes
        .iter()
        .map(|profile| crate::store::lane_requirement(task, harness, profile));
    let first = blocked.next()??;
    if !blocked.all(|other| other.is_some()) {
        return None;
    }
    let (requirement, detail) = first;
    let capability = match requirement.as_str() {
        "file-scope" => table::PATH_SCOPE,
        "network-scope" => table::NETWORK_SCOPE,
        "unsandboxed-commands" => table::COMMAND_SANDBOX,
        "remote-web" => table::WEB_SEARCH,
        "codex-remote-commands" => table::REMOTE_WITHOUT_COMMANDS,
        _ => return None,
    };
    // A harness-wide gap already explains it.
    if found.iter().any(|found| found.gap.detail == detail) {
        return None;
    }
    Some(Found {
        gap: gap(
            capability,
            "bound Worker Hosts".into(),
            REFUSED,
            format!("no bound Worker Host can run the Tag's Tasks: {detail}"),
        ),
        refuses_write: false,
    })
}

/// The names every lane supports, and those only some do; the table alone without lanes.
fn reported(harness: HarnessKind, lanes: &[HarnessExecutionProfile]) -> (Vec<String>, Vec<String>) {
    if lanes.is_empty() {
        let names = table::CAPABILITIES
            .iter()
            .map(|capability| capability.name)
            .filter(|name| table::has_anywhere(harness, name))
            .map(str::to_owned)
            .collect();
        return (names, vec![]);
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for profile in lanes {
        for name in table::trusted(harness, profile) {
            *counts.entry(name).or_default() += 1;
        }
    }
    let (all, some): (Vec<_>, Vec<_>) = counts
        .into_iter()
        .partition(|(_, count)| *count == lanes.len());
    (
        all.into_iter().map(|(name, _)| name).collect(),
        some.into_iter().map(|(name, _)| name).collect(),
    )
}
