//! Project completion, its report to the home thread, and the operator overview (TS
//! `tests/project-completion-report.test.ts`, `tests/project-summary.test.ts`,
//! `packages/control-plane/project-summary.test.ts`, `tests/project-overview.test.ts`,
//! `packages/control-plane/budget-notifications.test.ts`).
mod support;

use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
};

use sqlx::{Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const CONNECTOR: &str = "connector:slack-projects";
const NOW: i64 = 1_893_456_000_000;
const HOME: &str = "1794470000.100000";

fn slack(id: &str, ts: &str, thread: &str, text: &str) -> AcceptSlackEventRequest {
    AcceptSlackEventRequest {
        account_id: "slack-projects".into(),
        event_id: id.into(),
        team_id: "TTEAM1".into(),
        channel_id: "CCHANNEL1".into(),
        message_ts: ts.into(),
        thread_ts: thread.into(),
        prompt: text.into(),
        mention_tag_id: Some("owner".into()),
        actor_id: "UALICE1".into(),
    }
}

/// Starts a Project from a new Slack thread; the thread becomes its home.
async fn surface_project(store: &Store, thread: &str, outcome: &str) -> Project {
    let before = all_projects(store).await;
    store
        .accept_slack_event(
            CONNECTOR,
            &slack(
                &format!("Ev{thread}"),
                thread,
                thread,
                &format!("@SuperTag /project {outcome}"),
            ),
        )
        .await
        .unwrap();
    all_projects(store)
        .await
        .into_iter()
        .find(|project| !before.contains(project))
        .expect("a new Project")
}

async fn all_projects(store: &Store) -> Vec<Project> {
    store
        .list_projects("operator:local", &ListProjectsRequest::default())
        .await
        .unwrap()
        .projects
}

async fn create(store: &Store, id: &str, budget: Option<u64>) -> Project {
    store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: format!("create-{id}"),
                project_id: id.into(),
                owner_tag_id: "owner".into(),
                outcome: "Deliver a reviewed result".into(),
                budget_limit_minor: budget,
                budget_currency: budget.map(|_| "USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

async fn claim(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .expect("a queued Run");
    assert_eq!(assignment.run.unwrap().run_id, expected);
    let attempt = InspectAttemptRequest {
        run_id: expected.into(),
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    attempt
}

async fn finish(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    result: &str,
    signal: ProjectSignal,
) {
    store
        .finish_run(
            host,
            &FinishRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded: true,
                result: result.into(),
                project_signal: signal as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// Replies queued for the home thread whose text contains `needle`.
async fn home_replies(url: &str, needle: &str) -> Vec<String> {
    sqlx::any::install_default_drivers();
    let mut connection = sqlx::AnyConnection::connect(url).await.unwrap();
    let texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM supertag_v2_replies WHERE conversation_id='CCHANNEL1' ORDER BY ready_order",
    )
    .fetch_all(&mut connection)
    .await
    .unwrap();
    connection.close().await.unwrap();
    texts
        .into_iter()
        .filter(|text| text.contains(needle))
        .collect()
}

async fn overview(store: &Store, id: &str) -> ProjectOverview {
    store
        .project_overview(
            "operator:local",
            &GetProjectOverviewRequest {
                project_id: id.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

fn complete(id: &str, operation: &str, summary: &str) -> CompleteProjectRequest {
    CompleteProjectRequest {
        override_reason: None,
        project_id: id.into(),
        operation_id: operation.into(),
        summary: summary.into(),
        expected_revision: None,
    }
}

/// The owner's completion posts its bounded summary once to the home thread;
/// approval posts the owner's assessment; a Project without a home thread,
/// and an operator's own completion, post nothing.
async fn completion_reports(store: &Store, url: &str, host: &HostAuthority) {
    let shipped = surface_project(store, HOME, "Ship the release").await;
    let starting = claim(store, host, &shipped.starting_run_id).await;
    let summary = format!("Released 1.0. {}", "x".repeat(2000));
    finish(store, host, &starting, &summary, ProjectSignal::Completed).await;
    let completed = store
        .get_project("operator:local", &shipped.project_id)
        .await
        .unwrap();
    assert_eq!(completed.status(), ProjectStatus::Completed);
    assert_eq!(
        completed.completion_summary.as_deref(),
        Some(summary.as_str())
    );
    let reports = home_replies(url, "is completed").await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    let report = &reports[0];
    assert!(report.starts_with(&format!(
        "Project {} is completed: Released 1.0.",
        shipped.project_id
    )));
    assert!(report.chars().count() < 1600);
    assert!(report.ends_with('…'));
    // Nothing reports it again: a sweep, a refused second completion, or a read.
    store.sweep_projects().await.unwrap();
    assert!(matches!(
        store
            .complete_project(OPERATOR, &complete(&shipped.project_id, "again", "Again"))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert_eq!(home_replies(url, "is completed").await.len(), 1);

    // Approval completes with the owner's submitted assessment and reports it.
    let thread = "1794470100.100000";
    let reviewed = surface_project(store, thread, "Tidy the docs").await;
    let turn = claim(store, host, &reviewed.starting_run_id).await;
    finish(
        store,
        host,
        &turn,
        "Docs tidied; links checked.",
        ProjectSignal::ReadyForReview,
    )
    .await;
    let ready = overview(store, &reviewed.project_id).await;
    assert_eq!(
        ready
            .project
            .as_ref()
            .unwrap()
            .completion_summary
            .as_deref(),
        Some("Docs tidied; links checked.")
    );
    assert_eq!(
        ready.attention[0].next_actions[0],
        format!("supertag project review {} approve", reviewed.project_id)
    );
    // Approval accepts the owner's assessment as it stands: feedback that would
    // replace it is refused and leaves the Project waiting for review.
    assert!(matches!(
        store
            .review_project(
                OPERATOR,
                &ReviewProjectRequest {
                    project_id: reviewed.project_id.clone(),
                    operation_id: "approve-docs-with-feedback".into(),
                    approved: true,
                    feedback: "Looks fine to me.".into(),
                },
            )
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert_eq!(
        store
            .get_project("operator:local", &reviewed.project_id)
            .await
            .unwrap()
            .status(),
        ProjectStatus::ReadyForReview
    );
    store
        .review_project(
            OPERATOR,
            &ReviewProjectRequest {
                project_id: reviewed.project_id.clone(),
                operation_id: "approve-docs".into(),
                approved: true,
                feedback: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        home_replies(
            url,
            &format!("Project {} is completed", reviewed.project_id)
        )
        .await,
        vec![format!(
            "Project {} is completed: Docs tidied; links checked.",
            reviewed.project_id
        )]
    );

    // An operator's completion of a surface Project changes it without reporting.
    let operated = surface_project(store, "1794470200.100000", "Rotate keys").await;
    store
        .complete_project(
            OPERATOR,
            &complete(
                &operated.project_id,
                "complete-keys",
                "Keys rotated by hand.",
            ),
        )
        .await
        .unwrap();
    assert!(
        home_replies(
            url,
            &format!("Project {} is completed", operated.project_id)
        )
        .await
        .is_empty()
    );

    // A Project without a home thread completes and reports nowhere.
    let before = home_replies(url, "").await.len();
    let quiet = create(store, "quiet", None).await;
    let quiet_turn = claim(store, host, &quiet.starting_run_id).await;
    finish(
        store,
        host,
        &quiet_turn,
        "Backlog tidied",
        ProjectSignal::Completed,
    )
    .await;
    assert_eq!(
        store
            .get_project("operator:local", "quiet")
            .await
            .unwrap()
            .status(),
        ProjectStatus::Completed
    );
    assert_eq!(home_replies(url, "").await.len(), before);
}

/// `supertag project complete`: a required assessment, optimistic revision,
/// idempotent operation IDs, ongoing Projects, and closed ones refused.
async fn operator_completion(store: &Store, host: &HostAuthority) {
    let project = create(store, "operator-complete", None).await;
    let id = project.project_id.as_str();
    for blank in ["", "   \n"] {
        assert!(matches!(
            store
                .complete_project(OPERATOR, &complete(id, "blank", blank))
                .await,
            Err(StoreError::InvalidArgument(_))
        ));
    }
    let mut stale = complete(id, "stale", "Done");
    stale.expected_revision = Some(project.revision + 5);
    assert!(matches!(
        store.complete_project(OPERATOR, &stale).await,
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store
            .complete_project("tag:owner", &complete(id, "tag", "Done"))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let mut exact = complete(id, "complete", "  Verified the importer end to end.  ");
    exact.expected_revision = Some(project.revision);
    let completed = store.complete_project(OPERATOR, &exact).await.unwrap();
    assert_eq!(completed.status(), ProjectStatus::Completed);
    assert_eq!(
        completed.completion_summary.as_deref(),
        Some("Verified the importer end to end.")
    );
    // A lost response is retried with the same operation; different content conflicts.
    assert_eq!(
        store.complete_project(OPERATOR, &exact).await.unwrap(),
        completed
    );
    let mut changed = exact.clone();
    changed.summary = "Something else".into();
    assert!(matches!(
        store.complete_project(OPERATOR, &changed).await,
        Err(StoreError::Conflict(_))
    ));
    // The open starting Run is cancelled; nothing of the Project runs again.
    assert_eq!(
        store
            .get_run(&project.starting_run_id)
            .await
            .unwrap()
            .state(),
        RunState::Cancelled
    );
    // Get and a list page both carry the summary; a page stays bounded by its size instead.
    assert_eq!(
        store
            .get_project("operator:local", id)
            .await
            .unwrap()
            .completion_summary,
        completed.completion_summary
    );
    let listed = all_projects(store).await;
    let listed = listed.iter().find(|o| o.project_id == id).unwrap();
    assert_eq!(listed.completion_summary, completed.completion_summary);
    assert_eq!(listed.status(), ProjectStatus::Completed);

    // Only an operator completes an ongoing responsibility.
    let ongoing = store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "create-ongoing".into(),
                project_id: "ongoing".into(),
                owner_tag_id: "owner".into(),
                outcome: "Keep the service healthy".into(),
                ongoing: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let turn = claim(store, host, &ongoing.starting_run_id).await;
    store
        .finish_run(
            host,
            &FinishRunRequest {
                run_id: turn.run_id.clone(),
                attempt_id: turn.attempt_id.clone(),
                lease_token: turn.lease_token.clone(),
                succeeded: true,
                result: "All healthy".into(),
                project_signal: ProjectSignal::Completed as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        store
            .complete_project(
                OPERATOR,
                &complete("ongoing", "end", "Retired the service.")
            )
            .await
            .unwrap()
            .status(),
        ProjectStatus::Completed
    );

    // A cancelled Project stays cancelled.
    let cancelled = create(store, "cancelled", None).await;
    store
        .cancel_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: cancelled.project_id.clone(),
                operation_id: "cancel".into(),
                reason: "Superseded".into(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .complete_project(OPERATOR, &complete("cancelled", "late", "Done"))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let view = overview(store, "cancelled").await;
    let record = view.project.as_ref().unwrap();
    assert_eq!(record.cancellation_reason.as_deref(), Some("Superseded"));
    assert!(record.cancelled_at_ms.is_some());
    assert_eq!(
        view.attention
            .iter()
            .map(ProjectAttention::kind)
            .collect::<Vec<_>>(),
        [ProjectAttentionKind::Cancelled]
    );
}

/// The overview leads with the owner's Session, then every Work Session; it
/// reports one pool for all of them, what needs a person, and pages over every
/// Run while keeping the totals.
async fn project_overview(store: &Store, host: &HostAuthority, clock: &AtomicI64) {
    let project = create(store, "overview", Some(1000)).await;
    let id = project.project_id.as_str();
    let start = overview(store, id).await;
    assert_eq!(start.sessions.len(), 1);
    let owner = &start.sessions[0];
    assert!(owner.owner);
    assert_eq!(owner.status(), ProjectSessionStatus::Queued);
    assert_eq!(owner.latest_run_id, project.starting_run_id);
    let pool = start.pool.as_ref().unwrap();
    assert_eq!(pool.measure(), ProjectBudgetMeasure::ProviderReportedCost);
    assert_eq!(
        (pool.limit_minor, pool.spent_minor, pool.available_minor),
        (Some(1000), Some(0), Some(1000))
    );
    assert!(start.attention.is_empty(), "{:?}", start.attention);
    assert_eq!(start.conversation.len(), 1);
    assert_eq!(start.conversation[0].kind, "start");
    assert_eq!(start.total_runs, 1);

    // The owner's turn runs, starts a Work Session on its own Tag, and reports cost.
    let turn = claim(store, host, &project.starting_run_id).await;
    let running = overview(store, id).await;
    assert_eq!(running.sessions[0].status(), ProjectSessionStatus::Running);
    let work = store
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(host, &turn),
            &StartWorkSessionRequest {
                operation_id: "build".into(),
                title: "Build the exporter".into(),
                instruction: "Write the exporter".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &turn),
            &ReportAttemptUsageRequest {
                sequence: 1,
                native_usage: Some(NativeTokenUsage {
                    input_tokens: 10,
                    total_tokens: Some(10),
                    ..Default::default()
                }),
                amount_minor: Some(250),
                currency: Some("USD".into()),
                estimated: false,
            },
        )
        .await
        .unwrap();
    store
        .ask_question(
            &supertag_control_plane::AttemptAccess::new(host, &turn),
            &AskQuestionRequest {
                operation_id: "ask".into(),
                text: "Which region first?\u{1b}[2K".into(),
            },
        )
        .await
        .unwrap();
    finish(
        store,
        host,
        &turn,
        "Handing the build to the helper.",
        ProjectSignal::Progress,
    )
    .await;
    clock.fetch_add(60_000, Ordering::SeqCst);
    store.sweep_projects().await.unwrap();

    let view = overview(store, id).await;
    assert_eq!(view.total_sessions, 2);
    assert_eq!(
        view.sessions
            .iter()
            .map(|session| (session.owner, session.tag_id.as_str()))
            .collect::<Vec<_>>(),
        [(true, "owner"), (false, "owner")]
    );
    let owner = &view.sessions[0];
    assert_eq!(owner.status(), ProjectSessionStatus::Waiting);
    assert_eq!(owner.question, "Which region first?\u{1b}[2K");
    let helper = &view.sessions[1];
    assert_eq!(helper.session_id, work.work_session_id);
    assert_eq!(helper.title, "Build the exporter");
    assert_eq!(helper.parent_session_id, project.session_id);
    assert_eq!(helper.status(), ProjectSessionStatus::Queued);
    assert_eq!(helper.run_count, 1);
    let question = &view.attention[0];
    assert_eq!(question.kind(), ProjectAttentionKind::Question);
    assert_eq!(question.run_id, project.starting_run_id);
    assert_eq!(
        question.next_actions,
        [format!(
            "supertag question answer {} TEXT",
            project.starting_run_id
        )]
    );
    // One pool: the owner's reported cost counts against the Project's budget.
    let pool = view.pool.as_ref().unwrap();
    assert_eq!(
        (pool.spent_minor, pool.available_minor, pool.overrun_minor),
        (Some(250), Some(750), 0)
    );
    assert_eq!(
        view.project.as_ref().unwrap().reported_spend_minor,
        Some(250)
    );
    assert_eq!(view.conversation.len(), 1);
    assert_eq!(
        view.conversation[0].result,
        "Handing the build to the helper."
    );

    // Pages cover every Run of every Session while the totals stay whole.
    assert_eq!(view.total_runs, 2);
    let first = store
        .project_overview(
            "operator:local",
            &GetProjectOverviewRequest {
                project_id: id.into(),
                limit: 1,
                offset: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        first
            .runs
            .iter()
            .map(|t| t.run_id.as_str())
            .collect::<Vec<_>>(),
        [project.starting_run_id.as_str()]
    );
    assert_eq!(first.next_offset, Some(1));
    assert_eq!(first.conversation.len(), 1);
    assert_eq!(first.sessions.len(), 2);
    let second = store
        .project_overview(
            "operator:local",
            &GetProjectOverviewRequest {
                project_id: id.into(),
                limit: 1,
                offset: 1,
            },
        )
        .await
        .unwrap();
    assert_eq!(second.runs.len(), 1);
    assert_eq!(second.runs[0].kind, "work");
    assert_eq!(second.runs[0].tag_id, "owner");
    assert_eq!(second.next_offset, None);

    // A paused Project says how to resume it.
    store
        .pause_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: id.into(),
                operation_id: "pause".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    let paused = overview(store, id).await;
    let item = paused
        .attention
        .iter()
        .find(|item| item.kind() == ProjectAttentionKind::Paused)
        .expect("paused attention");
    assert_eq!(item.next_actions, [format!("supertag project resume {id}")]);

    // The overview is a read: it never changes the Project.
    let revision = store
        .get_project("operator:local", id)
        .await
        .unwrap()
        .revision;
    overview(store, id).await;
    assert_eq!(
        store
            .get_project("operator:local", id)
            .await
            .unwrap()
            .revision,
        revision
    );
    assert!(matches!(
        store
            .project_overview(
                "operator:local",
                &GetProjectOverviewRequest {
                    project_id: "missing".into(),
                    ..Default::default()
                }
            )
            .await,
        Err(StoreError::NotFound(_))
    ));
}

/// A reached budget is announced once in the Project's home thread.
async fn budget_notice(store: &Store, url: &str, host: &HostAuthority) {
    let thread = "1794470300.100000";
    let project = surface_project(store, thread, "Benchmark the importer").await;
    let id = project.project_id.as_str();
    store
        .set_project_limits(
            OPERATOR,
            &SetProjectLimitsRequest {
                project_id: id.into(),
                operation_id: "budget".into(),
                budget_limit_minor: Some(100),
                budget_currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let turn = claim(store, host, &project.starting_run_id).await;
    let usage = |sequence: u64, amount: u64| ReportAttemptUsageRequest {
        sequence,
        native_usage: Some(NativeTokenUsage {
            input_tokens: 10 * sequence,
            total_tokens: Some(10 * sequence),
            ..Default::default()
        }),
        amount_minor: Some(amount),
        currency: Some("USD".into()),
        estimated: false,
    };
    // The budget warning reaches the home thread before the budget runs out.
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &turn),
            &usage(1, 80),
        )
        .await
        .unwrap();
    store.sweep_projects().await.unwrap();
    store.sweep_projects().await.unwrap();
    let notices = home_replies(url, &format!("Project {id:?}:")).await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("reached 80% of the Project budget"),
        "{}",
        notices[0]
    );
    assert!(notices[0].contains(&format!("supertag describe project {id}")));
    store
        .report_attempt_usage(
            &supertag_control_plane::AttemptAccess::new(host, &turn),
            &usage(2, 150),
        )
        .await
        .unwrap();
    finish(store, host, &turn, "Benchmarked.", ProjectSignal::Progress).await;
    store.sweep_projects().await.unwrap();
    store.sweep_projects().await.unwrap();
    let notices = home_replies(url, &format!("Project {id:?}:")).await;
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(
        notices[1].contains("reached the Project budget"),
        "{}",
        notices[1]
    );
    let view = overview(store, id).await;
    let pool = view.pool.as_ref().unwrap();
    assert!(pool.exhausted);
    assert_eq!(pool.overrun_minor, 50);
    assert_eq!(pool.available_minor, Some(-50));
    assert!(
        view.notices
            .iter()
            .any(|notice| notice.kind == "project_budget_exhausted")
    );
}

/// An approaching and a passed deadline are each announced once in the home
/// thread; setting the deadline reaches only the owner (TS `projectLimitEvents`
/// through `BudgetNotifications`).
async fn deadline_notices(store: &Store, url: &str, clock: &AtomicI64) {
    let thread = "1794470400.100000";
    let project = surface_project(store, thread, "Cut the release branch").await;
    let id = project.project_id.as_str();
    let deadline = NOW + 2 * 60 * 60 * 1000;
    store
        .set_project_limits(
            OPERATOR,
            &SetProjectLimitsRequest {
                project_id: id.into(),
                operation_id: "deadline".into(),
                deadline_ms: Some(deadline),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store.sweep_projects().await.unwrap();
    let needle = format!("Project {id:?}:");
    let notices = || home_replies(url, &needle);
    assert!(notices().await.is_empty(), "{:?}", notices().await);

    // An hour before the deadline the thread hears how long is left.
    clock.store(deadline - 60 * 60 * 1000, Ordering::SeqCst);
    store.sweep_projects().await.unwrap();
    store.sweep_projects().await.unwrap();
    let posted = notices().await;
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert!(
        posted[0].contains("is near: about 1 hour left."),
        "{}",
        posted[0]
    );
    assert!(posted[0].contains(&format!("supertag describe project {id}")));

    // Once it passes the thread hears that new work is refused, once.
    clock.store(deadline + 1, Ordering::SeqCst);
    store.sweep_projects().await.unwrap();
    store.sweep_projects().await.unwrap();
    let posted = notices().await;
    assert!(
        posted
            .iter()
            .filter(|text| text.contains("passed. New Runs and continuations are refused"))
            .count()
            == 1,
        "{posted:?}"
    );
    assert!(
        !posted
            .iter()
            .any(|text| text.contains("set the Project deadline")),
        "{posted:?}"
    );
}

/// A report the home Tag can no longer accept is skipped; the completion it
/// reports still stands. The store refuses to retire a Tag that owns an open
/// Project, so the test retires it directly to reach this defensive path.
async fn skipped_report(store: &Store, url: &str, host: &HostAuthority) {
    let project = surface_project(store, "1794470500.100000", "Archive the logs").await;
    let turn = claim(store, host, &project.starting_run_id).await;
    sqlx::any::install_default_drivers();
    let mut connection = sqlx::AnyConnection::connect(url).await.unwrap();
    sqlx::query("UPDATE supertag_v2_tags SET retired_at_ms=$1 WHERE tag_id='owner'")
        .bind(NOW)
        .execute(&mut connection)
        .await
        .unwrap();
    connection.close().await.unwrap();
    finish(
        store,
        host,
        &turn,
        "Logs archived.",
        ProjectSignal::Completed,
    )
    .await;
    assert_eq!(
        store
            .get_project("operator:local", &project.project_id)
            .await
            .unwrap()
            .status(),
        ProjectStatus::Completed
    );
    assert!(
        home_replies(url, &format!("Project {} is completed", project.project_id))
            .await
            .is_empty()
    );
}

/// Refusing completion must settle the owner's Run exactly once, preserve
/// the list and provide a bounded path back to review or an explicit override.
async fn completion_checks(store: &Store, url: &str, host: &HostAuthority) {
    let project = surface_project(store, HOME, "Confirm the renewal").await;
    let id = &project.project_id;
    let task = store
        .create_project_task(
            OPERATOR,
            &CreateProjectTaskRequest {
                project_id: id.clone(),
                title: "Confirm payment".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let start = claim(store, host, &project.starting_run_id).await;
    for _ in 0..2 {
        finish(
            store,
            host,
            &start,
            "Renewal submitted",
            ProjectSignal::Completed,
        )
        .await;
    }
    let view = overview(store, id).await;
    assert_eq!(view.project.unwrap().status(), ProjectStatus::Working);
    assert_eq!(view.runs.len(), 2);
    assert_eq!(view.runs[0].state(), RunState::Succeeded);
    assert_eq!(view.runs[1].state(), RunState::Queued);
    assert!(view.runs[1].prompt.contains("#1"));
    assert!(home_replies(url, "is completed").await.is_empty());
    let next = claim(store, host, &view.runs[1].run_id).await;
    finish(
        store,
        host,
        &next,
        "Renewed and paid",
        ProjectSignal::ReadyForReview,
    )
    .await;
    let approve = ReviewProjectRequest {
        operation_id: "approve-renewal".into(),
        project_id: id.clone(),
        approved: true,
        ..Default::default()
    };
    assert!(matches!(store.review_project(OPERATOR, &approve).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("#1")));
    let ready = overview(store, id).await;
    assert!(
        ready
            .attention
            .iter()
            .any(|a| a.kind() == ProjectAttentionKind::Blocked && a.message.contains("#1"))
    );
    store
        .update_project_task(
            OPERATOR,
            &UpdateProjectTaskRequest {
                project_id: id.clone(),
                number: task.number,
                expected_revision: task.revision,
                state: ProjectTaskState::Done as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .review_project(OPERATOR, &approve)
            .await
            .unwrap()
            .status(),
        ProjectStatus::Completed
    );
    let reports = home_replies(url, "is completed").await;
    assert_eq!(reports.len(), 1);
    assert!(reports[0].contains("Renewed and paid"));
    assert!(reports[0].contains("Tasks completed: 1"));
    assert!(!reports[0].contains("Confirm payment"));

    let project = create(store, "exception", None).await;
    store
        .create_project_task(
            OPERATOR,
            &CreateProjectTaskRequest {
                project_id: project.project_id.clone(),
                title: "Attach the receipt".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut request = complete(&project.project_id, "waive", "Payment confirmed");
    assert!(matches!(
        store.complete_project(OPERATOR, &request).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    request.override_reason = Some("  ".into());
    assert!(matches!(
        store.complete_project(OPERATOR, &request).await,
        Err(StoreError::InvalidArgument(_))
    ));
    request.override_reason = Some("Receipt retained by Finance".into());
    assert!(matches!(
        store.complete_project("client:someone", &request).await,
        Err(StoreError::PermissionDenied)
    ));
    let result = store.complete_project(OPERATOR, &request).await.unwrap();
    assert_eq!(result.status(), ProjectStatus::Completed);
    assert!(
        result
            .completion_summary
            .unwrap()
            .contains("Receipt retained by Finance")
    );
}

/// A queued correction is already a path back to the owner. Do not cancel it
/// or wake the owner twice. A pending human decision remains answerable.
async fn pending_decisions(store: &Store, host: &HostAuthority) {
    let project = create(store, "launch", None).await;
    let id = &project.project_id;
    let start = claim(store, host, &project.starting_run_id).await;
    let correction = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: project.owner_tag_id.clone(),
                session_id: project.session_id.clone(),
                operation_id: "correct-date".into(),
                prompt: "Check the date with the supplier".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(
        store,
        host,
        &start,
        "Launch planned",
        ProjectSignal::Completed,
    )
    .await;
    let view = overview(store, id).await;
    assert_eq!(view.runs.len(), 2);
    assert_eq!(view.project.unwrap().status(), ProjectStatus::Working);
    let next = claim(store, host, &correction.run_id).await;
    store
        .ask_question(
            &supertag_control_plane::AttemptAccess::new(host, &next),
            &AskQuestionRequest {
                operation_id: "date".into(),
                text: "Has the supplier confirmed?".into(),
            },
        )
        .await
        .unwrap();
    finish(store, host, &next, "Waiting", ProjectSignal::Progress).await;
    assert!(
        matches!(store.complete_project(OPERATOR, &complete(id, "early", "Ready")).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("unanswered question"))
    );
    assert_eq!(
        store
            .get_question(OPERATOR, &next.run_id)
            .await
            .unwrap()
            .text,
        "Has the supplier confirmed?"
    );
}

/// Each part runs on its own database so no part's queued Runs reach another's claims.
async fn contract(url: String, part: usize) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let now = Arc::clone(&clock);
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst));
    for id in ["owner", "helper"] {
        store
            .put_tag(id, "Deliver carefully", vec!["files:read".into()])
            .await
            .unwrap();
    }
    let host = support::register_host(&store, "worker").await;
    match part {
        0 => completion_reports(&store, &url, &host).await,
        1 => operator_completion(&store, &host).await,
        2 => project_overview(&store, &host, &clock).await,
        3 => budget_notice(&store, &url, &host).await,
        4 => deadline_notices(&store, &url, &clock).await,
        5 => completion_checks(&store, &url, &host).await,
        6 => pending_decisions(&store, &host).await,
        _ => skipped_report(&store, &url, &host).await,
    }
    store.close().await;
}

const PARTS: usize = 8;

#[tokio::test]
async fn sqlite_project_completion_and_overview() {
    for part in 0..PARTS {
        let dir = tempfile::tempdir().unwrap();
        contract(
            format!(
                "sqlite://{}?mode=rwc",
                dir.path().join("state.db").display()
            ),
            part,
        )
        .await;
    }
}

async fn on_postgres<F: Future<Output = ()> + 'static>(run: impl FnOnce(String) -> F) {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_project_overview_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(run(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL Project completion and overview contract failed");
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_project_completion_and_overview() {
    for part in 0..PARTS {
        on_postgres(move |url| contract(url, part)).await;
    }
}
