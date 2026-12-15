//! A Project home can see progress, but isn't an operator. Keep questions,
//! summaries, Task titles, links, identities and approval details out of chat.
use sqlx::{Any, Transaction};
use supertag_protocol::v2::{
    GetProjectOverviewRequest, ProjectAttentionKind, ProjectOverview, ProjectSessionStage,
    ProjectTaskState,
};

use crate::store::Result;

pub(super) async fn read_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    now_ms: i64,
) -> Result<String> {
    let request = GetProjectOverviewRequest {
        project_id: id.into(),
        ..Default::default()
    };
    // The overview's Run page is unnecessary for a compact reply.
    let view = crate::project_overview::overview_in(tx, &request, 0, now_ms).await?;
    Ok(compact(&view))
}

fn compact(view: &ProjectOverview) -> String {
    let Some(project) = &view.project else {
        return "Project status unavailable.".into();
    };
    let status = project
        .status()
        .as_str_name()
        .trim_start_matches("PROJECT_STATUS_")
        .to_ascii_lowercase()
        .replace('_', " ");
    let mut needs = Vec::new();
    for item in &view.attention {
        let label = match item.kind() {
            ProjectAttentionKind::Question => "question",
            ProjectAttentionKind::Review => "Project review",
            ProjectAttentionKind::Limited => "limit reached",
            ProjectAttentionKind::Paused => "paused",
            ProjectAttentionKind::Blocked => "blocked",
            ProjectAttentionKind::Approvals => "approval pending",
            ProjectAttentionKind::Cancelled => continue,
            ProjectAttentionKind::Unspecified => "check overview",
        };
        if !needs.contains(&label) {
            needs.push(label);
        }
    }
    let count = |stage| view.sessions.iter().filter(|s| s.stage() == stage).count();
    if count(ProjectSessionStage::WaitingOnPerson) > 0 && needs.is_empty() {
        needs.push("waiting on a person");
    }
    if needs.is_empty() {
        needs.push("none");
    }
    let mut lines = vec![
        format!("Project {} — {status}", project.project_id),
        format!("Needs attention: {}", needs.join(", ")),
    ];
    let summaries = view
        .sessions
        .iter()
        .filter(|s| !s.owner && !s.summary.trim().is_empty())
        .count();
    let mut results = match summaries {
        0 => "Results: no work Session summaries".to_owned(),
        1 => "Results: 1 work Session summary".to_owned(),
        _ => format!("Results: {summaries} work Session summaries"),
    };
    if project
        .completion_summary
        .as_ref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        results.push_str(", assessment recorded");
    }
    for (stage, label) in [
        (ProjectSessionStage::InReview, "in review"),
        (ProjectSessionStage::Landed, "landed"),
    ] {
        let total = count(stage);
        if total > 0 {
            results.push_str(&format!(", {total} {label}"));
        }
    }
    lines.push(results);
    if view.total_sessions as usize > view.sessions.len() {
        lines.push(format!(
            "Showing {} of {} Sessions",
            view.sessions.len(),
            view.total_sessions
        ));
    }
    if !view.tasks.is_empty() || view.done_tasks > 0 {
        let blocked = view
            .tasks
            .iter()
            .filter(|t| t.state() == ProjectTaskState::Blocked)
            .count();
        lines.push(format!(
            "Planned work: {} remaining ({blocked} blocked), {} done",
            view.tasks.len(),
            view.done_tasks
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use supertag_protocol::v2::{
        Project, ProjectAttention, ProjectSessionView, ProjectStatus, ProjectTask,
    };

    #[test]
    fn shares_progress_without_operator_content_or_inferred_delivery() {
        let mut view = ProjectOverview {
            project: Some(Project {
                project_id: "sales".into(),
                status: ProjectStatus::ReadyForReview.into(),
                completion_summary: Some("Private assessment".into()),
                ..Default::default()
            }),
            attention: vec![ProjectAttention {
                kind: ProjectAttentionKind::Approvals.into(),
                message: "Private request".into(),
                ..Default::default()
            }],
            sessions: vec![ProjectSessionView {
                summary: "Private result".into(),
                ..Default::default()
            }],
            total_sessions: 1,
            tasks: vec![ProjectTask {
                title: "Private customer".into(),
                state: ProjectTaskState::Blocked.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let reply = compact(&view);
        assert!(reply.contains("Needs attention: approval pending"));
        assert!(reply.contains("assessment recorded"));
        assert!(reply.contains("1 remaining (1 blocked), 0 done"));
        assert!(!reply.contains("Private"));
        assert!(!reply.contains("landed"));
        assert!(!reply.contains("in review"));
        view.sessions[0].stage = ProjectSessionStage::Landed.into();
        assert!(compact(&view).contains("1 landed"));
    }
}
