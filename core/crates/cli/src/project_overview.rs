//! `supertag describe project`: the Control Plane's Project overview as
//! readable text or as JSON. Rendering only: every state, count, and next
//! action comes from the overview.
use serde_json::{Value, json};
use supertag_control_plane::project_limits::Timestamp;
use supertag_protocol::v2::{
    HarnessKind, ProjectAttentionKind, ProjectBudgetMeasure, ProjectOverview,
    ProjectSessionDelivery, ProjectSessionFailure, ProjectSessionStage, ProjectSessionStatus,
    ProjectSessionView, ProjectStatus, ProjectTaskState, ProjectTurn, RunState,
};

use crate::observe::money;
use crate::terminal::text as terminal_text;

fn words(name: &str, prefix: &str) -> String {
    name.strip_prefix(prefix)
        .unwrap_or(name)
        .to_ascii_lowercase()
        .replace('_', " ")
}

fn status_words(status: ProjectStatus) -> String {
    words(status.as_str_name(), "PROJECT_STATUS_")
}

fn session_words(status: ProjectSessionStatus) -> String {
    words(status.as_str_name(), "PROJECT_SESSION_STATUS_")
}

fn run_words(state: RunState) -> String {
    words(state.as_str_name(), "RUN_STATE_")
}

fn time(ms: i64) -> String {
    Timestamp::from_millis(ms).map_or_else(|| ms.to_string(), |at| at.to_string())
}

fn plural(count: u64, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn task_state(state: ProjectTaskState) -> &'static str {
    match state {
        ProjectTaskState::InProgress => "in progress",
        ProjectTaskState::Blocked => "blocked",
        ProjectTaskState::Done => "done",
        ProjectTaskState::Cancelled => "cancelled",
        ProjectTaskState::Open | ProjectTaskState::Unspecified => "open",
    }
}

/// The first line of agent-authored text, bounded for one terminal row.
fn first_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() > 100 {
        let mut cut: String = line.chars().take(99).collect();
        cut.push('…');
        terminal_text(&cut)
    } else {
        terminal_text(line)
    }
}

/// Indents every line after the first, keeping each line free of controls.
fn block(text: &str, indent: &str) -> String {
    text.trim()
        .lines()
        .map(|line| terminal_text(&line.replace('\t', "  ")))
        .collect::<Vec<_>>()
        .join(&format!("\n{indent}"))
}

fn budget_line(view: &ProjectOverview) -> String {
    let Some(pool) = &view.pool else {
        return "Budget: unlimited".into();
    };
    let amount = |minor: u64| match &pool.currency {
        Some(currency) => money(minor, currency),
        None => format!("{minor} units"),
    };
    let unknown = if pool.unknown_cost_attempts > 0 {
        format!(
            "; {} with unknown cost, so the budget cannot count {}",
            plural(u64::from(pool.unknown_cost_attempts), "Attempt"),
            if pool.unknown_cost_attempts == 1 {
                "it"
            } else {
                "them"
            }
        )
    } else {
        String::new()
    };
    match pool.measure() {
        ProjectBudgetMeasure::Unmeasured => format!(
            "Budget: {}; no currency, so no spend counts against it",
            amount(pool.limit_minor.unwrap_or_default())
        ),
        ProjectBudgetMeasure::ProviderReportedCost => {
            let limit = pool.limit_minor.unwrap_or_default();
            let spent = pool.spent_minor.unwrap_or_default();
            let mut line = format!("Budget: {} of {} spent", amount(spent), amount(limit));
            if pool.overrun_minor > 0 {
                line.push_str(&format!("; overrun {}", amount(pool.overrun_minor)));
            } else if pool.exhausted {
                line.push_str("; exhausted");
            }
            line + &unknown
        }
        _ => match pool.spent_minor.filter(|spent| *spent > 0) {
            Some(spent) => format!(
                "Budget: unlimited; {} from recorded usage{unknown}",
                amount(spent)
            ),
            None => format!("Budget: unlimited; no cost recorded{unknown}"),
        },
    }
}

fn turn_from(turn: &ProjectTurn, owner: &str) -> &'static str {
    match turn.kind.as_str() {
        "start" | "notice" | "resume" | "idle" => "SuperTag",
        "report" => "Work Session report",
        _ if turn.tag_id == owner => "message",
        _ => "work",
    }
}

/// Readable overview. Leads with what a person decides on: status, outcome,
/// result, owner, limits, and what needs them; then the work.
pub(crate) fn text(view: &ProjectOverview) -> String {
    let Some(project) = &view.project else {
        return "Project\n".into();
    };
    let id = &project.project_id;
    let status = project.status();
    let closed = matches!(status, ProjectStatus::Completed | ProjectStatus::Cancelled);
    let mut lines = vec![
        format!("Project {id}: {}", status_words(status)),
        // The outcome is one operator-written field: a line break in it must not add a line.
        format!("Outcome: {}", terminal_text(project.outcome.trim())),
    ];
    if let Some(idle) = project.idle_since_ms {
        lines.push(format!(
            "Idle since {}: its owner's last turn left nothing running and asked nothing",
            time(idle)
        ));
    }
    if let Some(summary) = project
        .completion_summary
        .as_deref()
        .filter(|summary| !summary.trim().is_empty())
    {
        let label = if status == ProjectStatus::ReadyForReview {
            "Owner's assessment"
        } else {
            "Result"
        };
        lines.push(format!("{label}: {}", block(summary, "  ")));
    }
    lines.push(format!("Owner: {}", project.owner_tag_id));
    if let Some(spec) = &project.workspace {
        let mut line = format!("Workspace: {}", spec.workspace_id);
        if !spec.base_ref.is_empty() {
            line.push_str(&format!(" (branch {})", spec.base_ref));
        } else if !spec.base_commit.is_empty() {
            line.push_str(&format!(" (commit {})", short_commit(&spec.base_commit)));
        }
        if !spec.references.is_empty() {
            let read: Vec<&str> = spec
                .references
                .iter()
                .map(|reference| reference.workspace_id.as_str())
                .collect();
            line.push_str(&format!("; reads {}", read.join(", ")));
        }
        lines.push(line);
    }
    lines.push(budget_line(view));
    if let Some(deadline) = &view.deadline {
        lines.push(format!(
            "Deadline: {} ({})",
            time(deadline.at_ms),
            deadline.remaining
        ));
    }

    lines.push(String::new());
    lines.push("Needs you:".into());
    let needs: Vec<_> = view
        .attention
        .iter()
        .filter(|item| item.kind() != ProjectAttentionKind::Cancelled)
        .collect();
    if needs.is_empty() {
        lines.push("  Nothing right now.".into());
    }
    for item in needs {
        // A question appears in full: the operator has no other way to read it.
        lines.push(format!("  {}", block(&item.message, "    ")));
        for action in &item.next_actions {
            lines.push(format!("    {action}"));
        }
    }

    // Keep the plan and available results visible even for long Session lists.
    let summaries = view
        .sessions
        .iter()
        .filter(|s| !s.owner && !s.summary.trim().is_empty())
        .count();
    if summaries > 0 {
        let scope = if view.total_sessions as usize > view.sessions.len() {
            " among the Sessions shown"
        } else {
            ""
        };
        lines.push(String::new());
        let noun = if summaries == 1 {
            "summary"
        } else {
            "summaries"
        };
        lines.push(format!("Results: {summaries} work Session {noun}{scope}"));
    }

    if !view.tasks.is_empty() || view.done_tasks > 0 {
        lines.push(String::new());
        lines.push(format!(
            "Planned work — Tasks: {} to do, {} done",
            view.tasks.len(),
            view.done_tasks
        ));
        for task in &view.tasks {
            let mut line = format!(
                "  {}. [{}] {}",
                task.number,
                task_state(task.state()),
                first_line(&task.title)
            );
            if !task.owner_session_id.is_empty() {
                line.push_str(&format!(" ({})", task.owner_session_id));
            }
            lines.push(line);
            if !task.note.is_empty() {
                lines.push(format!("     {}", block(&task.note, "     ")));
            }
        }
    }

    lines.push(String::new());
    lines.push(format!(
        "Work: {}",
        plural(u64::from(view.total_sessions), "Session")
    ));
    // Where each Session stands, the ones that need a person first.
    for (stage, heading) in [
        (ProjectSessionStage::WaitingOnPerson, "Waiting on a person"),
        (ProjectSessionStage::Working, "Working"),
        (ProjectSessionStage::InReview, "In review"),
        (ProjectSessionStage::Landed, "Landed"),
        (ProjectSessionStage::Unspecified, "Not working"),
    ] {
        let sessions: Vec<_> = view
            .sessions
            .iter()
            .filter(|session| session.stage() == stage)
            .collect();
        if sessions.is_empty() {
            continue;
        }
        lines.push(format!("  {heading}:"));
        for session in sessions {
            lines.extend(session_lines(session));
        }
    }
    if view.total_sessions as usize > view.sessions.len() {
        lines.push(format!(
            "  … {} more",
            view.total_sessions as usize - view.sessions.len()
        ));
    }

    if !view.conversation.is_empty() {
        lines.push(String::new());
        lines.push("Project conversation:".into());
        for turn in &view.conversation {
            lines.push(format!(
                "  {} ({}, {}): {}",
                turn.run_id,
                turn_from(turn, &project.owner_tag_id),
                run_words(turn.state()),
                first_line(&turn.prompt)
            ));
            if !turn.result.trim().is_empty() {
                lines.push(format!(
                    "    {} replied: {}",
                    project.owner_tag_id,
                    first_line(&turn.result)
                ));
            }
        }
    }

    lines.push(String::new());
    lines.push("Details:".into());
    lines.push(format!("  Revision: {}", project.revision));
    if project.ongoing {
        lines.push("  Ongoing: only an operator ends it".into());
    }
    if !project.instructions.is_empty() {
        lines.push(format!(
            "  Instructions: {}",
            block(&project.instructions, "    ")
        ));
    }
    if let Some(paused) = project.paused_at_ms {
        lines.push(format!("  Paused: {}", time(paused)));
    }
    if status == ProjectStatus::Cancelled {
        lines.push(format!(
            "  Cancelled: {}",
            project
                .cancelled_at_ms
                .map_or_else(|| "time not recorded".into(), time)
        ));
        if let Some(reason) = &project.cancellation_reason {
            lines.push(format!("  Reason: {}", block(reason, "    ")));
        }
    }
    for notice in &view.notices {
        lines.push(format!(
            "  {}: {}",
            time(notice.at_ms),
            block(&notice.message, "    ")
        ));
    }
    if view.total_runs > 0 {
        lines.push(format!(
            "  Runs: {}",
            plural(u64::from(view.total_runs), "Run")
        ));
    }
    if !closed {
        lines.push(format!("  Follow it: supertag watch project {id}"));
    }
    lines.push(format!(
        "  Full record: supertag describe project {id} --output json"
    ));
    // Every line is free of terminal controls; tabs and newlines inside
    // recorded text were split or replaced above.
    let mut out = lines
        .iter()
        .map(|line| {
            line.split('\n')
                .map(terminal_text)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

/// How a Session is named in text: the Project's conversation, its title, or its ID.
pub(crate) fn session_label(session: &ProjectSessionView) -> String {
    if session.owner {
        "Project conversation".to_owned()
    } else if session.title.is_empty() {
        format!("Session {}", session.session_id)
    } else {
        first_line(&session.title)
    }
}

fn short_commit(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// A Session's latest delivery: what it changed, where, and how to fetch it.
pub(crate) fn delivery_summary(delivery: &ProjectSessionDelivery) -> String {
    let files = plural(delivery.changed_files, "changed file");
    if delivery.committed {
        let branch = if delivery.branch.is_empty() {
            String::new()
        } else {
            format!(" on branch {}", delivery.branch)
        };
        format!(
            "Commit {}{branch} in Workspace {}, {files} since {}",
            short_commit(&delivery.head_commit),
            delivery.workspace_id,
            short_commit(&delivery.base_commit)
        )
    } else {
        format!(
            "Uncommitted changes in Workspace {}, {files}",
            delivery.workspace_id
        )
    }
}

/// One Session under its stage: what it is and where it stands, then its one-line summary,
/// what it delivered, and why its latest turn failed.
fn session_lines(session: &ProjectSessionView) -> Vec<String> {
    let stands = match session.stage() {
        ProjectSessionStage::WaitingOnPerson => {
            let what = if !session.approval.is_empty() {
                format!("to approve {}", first_line(&session.approval))
            } else if !session.question.is_empty() {
                format!("to answer \"{}\"", first_line(&session.question))
            } else {
                "to decide an approval request".to_owned()
            };
            format!("waits on {} {what}", session.waiting_on)
        }
        ProjectSessionStage::Working if session.status() == ProjectSessionStatus::Waiting => {
            format!(
                "asks the Project conversation \"{}\"",
                first_line(&session.question)
            )
        }
        ProjectSessionStage::InReview if session.landing.is_empty() => {
            "commit review requested".to_owned()
        }
        ProjectSessionStage::InReview | ProjectSessionStage::Landed => session.landing.clone(),
        _ if session.landing.is_empty() => session_words(session.status()),
        _ => format!("{}; {}", session_words(session.status()), session.landing),
    };
    let latest = if session.latest_run_id.is_empty() {
        String::new()
    } else {
        format!(
            " ({}, latest Run {})",
            plural(u64::from(session.run_count), "Run"),
            session.latest_run_id
        )
    };
    let mut lines = vec![format!(
        "    {} ({}): {stands}{latest}",
        session_label(session),
        session.tag_id
    )];
    let summary = first_line(session.summary.trim_start_matches(['#', ' ']));
    if !summary.is_empty() {
        lines.push(format!("      {summary}"));
    }
    if let Some(delivery) = &session.delivery {
        lines.push(format!("      {}", delivery_summary(delivery)));
    }
    if let Some(failure) = &session.failure {
        lines.extend(failure_lines(failure));
    }
    lines
}

fn failure_lines(failure: &ProjectSessionFailure) -> Vec<String> {
    let mut lines = vec![format!(
        "      Run {} {}{}",
        failure.run_id,
        run_words(failure.state()),
        match failure.harness_kind() {
            HarnessKind::Unspecified => String::new(),
            kind => format!(" on {}", words(kind.as_str_name(), "HARNESS_KIND_")),
        }
    )];
    if !failure.message.trim().is_empty() {
        lines.push(format!("        {}", block(&failure.message, "        ")));
    }
    for action in &failure.next_actions {
        lines.push(format!("        {action}"));
    }
    lines
}

fn turn_json(turn: &ProjectTurn) -> Value {
    json!({
        "run_id": turn.run_id,
        "tag_id": turn.tag_id,
        "session_id": turn.session_id,
        "state": turn.state().as_str_name(),
        "kind": turn.kind,
        "prompt": turn.prompt,
        "result": turn.result,
        "completed_at_ms": turn.completed_at_ms,
    })
}

/// The full overview record for `--output json`.
pub(crate) fn json(view: &ProjectOverview) -> Value {
    json!({
        "project": view.project.clone().map(crate::projects::output),
        "as_of_ms": view.as_of_ms,
        "pool": view.pool.as_ref().map(|pool| json!({
            "measure": pool.measure().as_str_name(),
            "currency": pool.currency,
            "limit_minor": pool.limit_minor,
            "spent_minor": pool.spent_minor,
            "available_minor": pool.available_minor,
            "overrun_minor": pool.overrun_minor,
            "exhausted": pool.exhausted,
            "unknown_cost_attempts": pool.unknown_cost_attempts,
            "estimated_cost_attempts": pool.estimated_cost_attempts,
        })),
        "deadline": view.deadline.as_ref().map(|deadline| json!({
            "at_ms": deadline.at_ms,
            "passed": deadline.passed,
            "grace_ends_at_ms": deadline.grace_ends_at_ms,
            "remaining": deadline.remaining,
        })),
        "attention": view.attention.iter().map(|item| json!({
            "kind": item.kind().as_str_name(),
            "message": item.message,
            "next_actions": item.next_actions,
            "run_id": item.run_id,
            "tag_id": item.tag_id,
        })).collect::<Vec<_>>(),
        "sessions": view.sessions.iter().map(|session| json!({
            "session_id": session.session_id,
            "tag_id": session.tag_id,
            "owner": session.owner,
            "title": session.title,
            "parent_session_id": session.parent_session_id,
            "status": session.status().as_str_name(),
            "question": session.question,
            "run_count": session.run_count,
            "latest_run_id": session.latest_run_id,
            "latest_completed_at_ms": session.latest_completed_at_ms,
            "stage": session.stage().as_str_name(),
            "waiting_on": session.waiting_on,
            "approval": session.approval,
            "landing": session.landing,
            "summary": session.summary,
            "delivery": session.delivery.as_ref().map(|delivery| json!({
                "run_id": delivery.run_id,
                "workspace_id": delivery.workspace_id,
                "base_commit": delivery.base_commit,
                "head_commit": delivery.head_commit,
                "branch": delivery.branch,
                "committed": delivery.committed,
                "changed_files": delivery.changed_files,
                "patch": delivery.patch,
            })),
            "failure": session.failure.as_ref().map(|failure| json!({
                "run_id": failure.run_id,
                "state": failure.state().as_str_name(),
                "harness_kind": failure.harness_kind().as_str_name(),
                "message": failure.message,
                "next_actions": failure.next_actions,
            })),
        })).collect::<Vec<_>>(),
        "total_sessions": view.total_sessions,
        "tasks": view.tasks.iter().map(crate::projects::task_output).collect::<Vec<_>>(),
        "done_tasks": view.done_tasks,
        "conversation": view.conversation.iter().map(turn_json).collect::<Vec<_>>(),
        "runs": view.runs.iter().map(turn_json).collect::<Vec<_>>(),
        "total_runs": view.total_runs,
        "next_offset": view.next_offset,
        "notices": view.notices.iter().map(|notice| json!({
            "key": notice.key,
            "kind": notice.kind,
            "at_ms": notice.at_ms,
            "message": notice.message,
        })).collect::<Vec<_>>(),
        "pending_approvals": view.pending_approvals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use supertag_protocol::v2::{Project, ProjectAttention, ProjectBudgetPool, ProjectSessionView};

    fn view(status: ProjectStatus) -> ProjectOverview {
        ProjectOverview {
            project: Some(Project {
                project_id: "ship-sso".into(),
                owner_tag_id: "planner".into(),
                outcome: "Ship SSO for the admin console".into(),
                status: status as i32,
                revision: 4,
                ..Default::default()
            }),
            pool: Some(ProjectBudgetPool {
                measure: ProjectBudgetMeasure::Unlimited as i32,
                ..Default::default()
            }),
            sessions: vec![ProjectSessionView {
                session_id: "s1".into(),
                tag_id: "planner".into(),
                owner: true,
                status: ProjectSessionStatus::Running as i32,
                run_count: 1,
                latest_run_id: "t1".into(),
                ..Default::default()
            }],
            total_sessions: 1,
            ..Default::default()
        }
    }

    #[test]
    fn shows_the_projects_own_workspace_and_instructions() {
        let mut settled = view(ProjectStatus::Working);
        assert!(!text(&settled).contains("Workspace:"));
        assert!(!text(&settled).contains("Instructions:"));
        let project = settled.project.as_mut().unwrap();
        project.instructions = "Cite the API.\nKeep pages short.".into();
        project.workspace = Some(supertag_protocol::v2::WorkspaceSpec {
            workspace_id: "docs".into(),
            base_ref: "main".into(),
            references: vec![supertag_protocol::v2::WorkspaceReference {
                workspace_id: "api".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let text = text(&settled);
        assert!(
            text.contains("Owner: planner\nWorkspace: docs (branch main); reads api\n"),
            "{text}"
        );
        // Instructions sit with the details, below where the work stands.
        assert!(
            text.contains("  Instructions: Cite the API.\n    Keep pages short.\n"),
            "{text}"
        );
        assert!(
            text.find("Work: 1 Session").unwrap() < text.find("Instructions:").unwrap(),
            "{text}"
        );
    }

    #[test]
    fn leads_with_status_outcome_and_what_needs_the_operator() {
        let mut ready = view(ProjectStatus::ReadyForReview);
        ready.project.as_mut().unwrap().completion_summary = Some("Shipped behind a flag.".into());
        ready.attention.push(ProjectAttention {
            kind: ProjectAttentionKind::Review as i32,
            message: "The owner submitted the Project for review.".into(),
            next_actions: vec!["supertag project review ship-sso approve".into()],
            ..Default::default()
        });
        let text = text(&ready);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines[0], "Project ship-sso: ready for review");
        assert_eq!(lines[1], "Outcome: Ship SSO for the admin console");
        assert_eq!(lines[2], "Owner's assessment: Shipped behind a flag.");
        assert!(text.contains(
            "Needs you:\n  The owner submitted the Project for review.\n    supertag project review ship-sso approve\n"
        ));
        assert!(text.contains("Work: 1 Session\n"));
        assert!(text.contains("Follow it: supertag watch project"));
    }

    #[test]
    fn lists_the_tasks_that_are_not_done_with_who_holds_them() {
        let mut planned = view(ProjectStatus::Working);
        assert!(!text(&planned).contains("Tasks:"));
        assert_eq!(task_state(ProjectTaskState::Cancelled), "cancelled");
        planned.tasks = vec![
            supertag_protocol::v2::ProjectTask {
                number: 2,
                title: "Write the docs".into(),
                state: ProjectTaskState::Blocked as i32,
                owner_session_id: "work/1".into(),
                note: "Needs the API token".into(),
                position: 1,
                ..Default::default()
            },
            supertag_protocol::v2::ProjectTask {
                number: 3,
                title: "Pick a theme".into(),
                state: ProjectTaskState::Open as i32,
                position: 2,
                ..Default::default()
            },
        ];
        planned.done_tasks = 4;
        let rendered = text(&planned);
        assert!(
            rendered.contains(
                "Tasks: 2 to do, 4 done\n  2. [blocked] Write the docs (work/1)\n     Needs the API token\n  3. [open] Pick a theme\n"
            ),
            "{rendered}"
        );
        let output = json(&planned);
        assert_eq!(output["tasks"][0]["state"], "blocked");
        assert_eq!(output["tasks"][0]["owner_session_id"], "work/1");
        assert_eq!(output["done_tasks"], 4);
    }

    #[test]
    fn an_idle_project_says_since_when_under_its_outcome() {
        let mut idle = view(ProjectStatus::Working);
        idle.project.as_mut().unwrap().idle_since_ms = Some(1_900_000_000_000);
        let shown = text(&idle);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines[0], "Project ship-sso: working");
        assert!(
            lines[2].starts_with("Idle since 2030-03-17T17:46:40.000Z"),
            "{shown}"
        );
        assert!(!text(&view(ProjectStatus::Working)).contains("Idle since"));
    }

    #[test]
    fn a_closed_project_keeps_the_record_command() {
        let mut cancelled = view(ProjectStatus::Cancelled);
        cancelled.project.as_mut().unwrap().cancelled_at_ms = Some(1_794_009_720_000);
        let text = text(&cancelled);
        assert!(text.contains("Needs you:\n  Nothing right now."), "{text}");
        assert!(text.contains("Cancelled: 2026-11-07T00:02:00"), "{text}");
        assert!(text.contains("Full record: supertag describe project ship-sso --output json"));
        assert!(!text.contains("Follow it"));
    }

    #[test]
    fn budgets_read_in_plain_words() {
        let mut budgeted = view(ProjectStatus::Working);
        budgeted.pool = Some(ProjectBudgetPool {
            measure: ProjectBudgetMeasure::ProviderReportedCost as i32,
            currency: Some("USD".into()),
            limit_minor: Some(1000),
            spent_minor: Some(250),
            available_minor: Some(750),
            unknown_cost_attempts: 1,
            ..Default::default()
        });
        let text = text(&budgeted);
        assert!(
            text.contains("Budget: $2.50 of $10.00 spent; 1 Attempt with unknown cost"),
            "{text}"
        );
        assert!(!text.contains("Team"), "{text}");
    }

    #[test]
    fn names_each_delivery_and_explains_a_failed_turn() {
        let mut working = view(ProjectStatus::Working);
        working.sessions.push(ProjectSessionView {
            session_id: "s2".into(),
            tag_id: "builder".into(),
            title: "Build the exporter".into(),
            status: ProjectSessionStatus::Succeeded as i32,
            run_count: 1,
            latest_run_id: "t2".into(),
            delivery: Some(ProjectSessionDelivery {
                run_id: "t2".into(),
                workspace_id: "product".into(),
                base_commit: "fedcba9876543210".into(),
                head_commit: "0123456789abcdef".into(),
                committed: true,
                changed_files: 3,
                patch: true,
                branch: "supertag/session/5e55".into(),
            }),
            ..Default::default()
        });
        working.sessions[0].status = ProjectSessionStatus::Failed as i32;
        working.sessions[0].failure = Some(ProjectSessionFailure {
            run_id: "t1".into(),
            state: RunState::Failed as i32,
            harness_kind: HarnessKind::Codex as i32,
            message: "The harness is not signed in.\u{1b}[2J".into(),
            next_actions: vec!["supertag run events t1".into()],
        });
        working.total_sessions = 2;
        let text = text(&working);
        assert!(
            text.contains(
                "    Build the exporter (builder): succeeded (1 Run, latest Run t2)\n      Commit 0123456789ab on branch supertag/session/5e55 in Workspace product, 3 changed files since fedcba987654\n"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "    Project conversation (planner): failed (1 Run, latest Run t1)\n      Run t1 failed on codex\n        The harness is not signed in. [2J\n        supertag run events t1\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("Follow it: supertag watch project ship-sso"),
            "{text}"
        );
        let json = json(&working);
        assert_eq!(json["sessions"][1]["delivery"]["changed_files"], 3);
        assert_eq!(json["sessions"][1]["delivery"]["patch"], true);
        assert_eq!(json["sessions"][0]["failure"]["state"], "RUN_STATE_FAILED");
        assert_eq!(
            json["sessions"][0]["failure"]["next_actions"][0],
            "supertag run events t1"
        );
        // An uncommitted delivery names its Workspace without a commit.
        let mut uncommitted = working.sessions[1].delivery.clone().unwrap();
        uncommitted.committed = false;
        uncommitted.changed_files = 1;
        assert_eq!(
            delivery_summary(&uncommitted),
            "Uncommitted changes in Workspace product, 1 changed file"
        );
    }

    #[test]
    fn groups_sessions_by_where_they_stand_with_a_one_line_summary() {
        let work = |id: &str, title: &str, stage: ProjectSessionStage| ProjectSessionView {
            session_id: id.into(),
            tag_id: "planner".into(),
            title: title.into(),
            status: ProjectSessionStatus::Succeeded as i32,
            stage: stage as i32,
            ..Default::default()
        };
        let mut view = view(ProjectStatus::Working);
        view.sessions[0].stage = ProjectSessionStage::Working as i32;
        let mut landed = work("w1", "Add the login page", ProjectSessionStage::Landed);
        landed.landing = "merged into main".into();
        landed.summary = "## Login page\nShipped behind a flag.".into();
        let mut review = work("w2", "Add SAML", ProjectSessionStage::InReview);
        review.landing = "in review at https://example.com/pull/7".into();
        let mut asked = work(
            "w3",
            "Rotate the keys",
            ProjectSessionStage::WaitingOnPerson,
        );
        asked.waiting_on = "user alice or an operator".into();
        asked.approval = "Run `vault rotate`".into();
        let mut question = work(
            "w4",
            "Pick a provider",
            ProjectSessionStage::WaitingOnPerson,
        );
        question.waiting_on = "an operator".into();
        question.question = "Okta or Entra?\nEither works.".into();
        let mut child = work("w5", "Write the docs", ProjectSessionStage::Working);
        child.status = ProjectSessionStatus::Waiting as i32;
        child.question = "Which audience?".into();
        let mut idle = work("w6", "Spike on SCIM", ProjectSessionStage::Unspecified);
        idle.landing = "landing held until someone acts".into();
        view.sessions
            .extend([landed, review, asked, question, child, idle]);
        view.total_sessions = 7;
        let text = text(&view);
        assert!(text.contains("Results: 1 work Session summary"));
        let work = &text[text.find("Work: 7 Sessions").unwrap()..];
        assert!(
            work.starts_with(
                "Work: 7 Sessions\n  Waiting on a person:\n    Rotate the keys (planner): waits on user alice or an operator to approve Run `vault rotate`\n    Pick a provider (planner): waits on an operator to answer \"Okta or Entra?\"\n  Working:\n    Project conversation (planner): running (1 Run, latest Run t1)\n    Write the docs (planner): asks the Project conversation \"Which audience?\"\n  In review:\n    Add SAML (planner): in review at https://example.com/pull/7\n  Landed:\n    Add the login page (planner): merged into main\n      Login page\n  Not working:\n    Spike on SCIM (planner): succeeded; landing held until someone acts\n"
            ),
            "{work}"
        );
        let json = json(&view);
        assert_eq!(json["sessions"][1]["stage"], "PROJECT_SESSION_STAGE_LANDED");
        assert_eq!(json["sessions"][1]["landing"], "merged into main");
        assert_eq!(
            json["sessions"][3]["waiting_on"],
            "user alice or an operator"
        );
    }

    #[test]
    fn agent_text_cannot_drive_the_terminal() {
        let mut asked = view(ProjectStatus::Working);
        asked.attention.push(ProjectAttention {
            kind: ProjectAttentionKind::Question as i32,
            message: "planner asks: \"Pick one:\u{1b}[2K\r rm -rf /\nSecond line\"".into(),
            next_actions: vec!["supertag question answer t1 TEXT".into()],
            ..Default::default()
        });
        let text = text(&asked);
        assert!(!text.contains('\u{1b}'));
        assert!(!text.contains('\r'));
        assert!(text.contains("planner asks: \"Pick one:"));
        assert!(text.contains("\n    Second line\""));
    }
}
