//! A Work Session's lifecycle as its parent sees it: continuing always works under the parent's
//! current authority; a report whose turn failed is carried by the next turn of its Session; a
//! close to land stands until the Workspace lands it or a person must decide; a discard stops
//! every pending follow-up; a closed Work Session leaves no queued Run behind; and the open
//! Work Sessions listed are the ones counted.
mod support;

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const REPOSITORY: &str = "repo";
const FIRST: &str = "1111111111111111111111111111111111111111";
const MOVED: &str = "2222222222222222222222222222222222222222";
const HEAD: &str = "3333333333333333333333333333333333333333";
const FIXED: &str = "4444444444444444444444444444444444444444";
const LANDED: &str = "5555555555555555555555555555555555555555";

async fn submit(store: &Store, tag: &str, session: &str, prompt: &str) -> Run {
    store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: prompt.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

/// Claims the next Run, which must be `expected`, with `operation`, and starts it.
async fn claim(
    store: &Store,
    host: &HostAuthority,
    expected: &str,
    operation: &str,
) -> (InspectAttemptRequest, Vec<JoinedMessage>) {
    let assignment = store
        .claim_run_with_workspaces(host, operation, &[REPOSITORY.into()])
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no claim for {expected}"));
    let claimed = assignment.run.as_ref().unwrap();
    assert_eq!(
        claimed.run_id, expected,
        "claimed {} in {}: {}",
        claimed.run_id, claimed.session_id, claimed.prompt
    );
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
    (attempt, assignment.joined)
}

async fn start(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    claim(store, host, expected, &Uuid::new_v4().to_string())
        .await
        .0
}

/// Finishes `attempt`; with `head`, delivers a Workspace commit from where its Session starts.
async fn finish(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    succeeded: bool,
    head: Option<&str>,
) {
    finish_with(
        store,
        host,
        attempt,
        succeeded,
        head,
        ProjectSignal::Progress,
    )
    .await;
}

/// `finish` with a Project signal: an owner turn that waits on a landing reports itself
/// blocked, so no idle wake queues behind it.
async fn finish_with(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    succeeded: bool,
    head: Option<&str>,
    signal: ProjectSignal,
) {
    let delivery = match head {
        Some(head) => Some(deliver(store, host, attempt, head).await),
        None => None,
    };
    store
        .finish_run(
            host,
            &FinishRunRequest {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                succeeded,
                result: if succeeded {
                    "Child result".into()
                } else {
                    "Claude usage limit reached".into()
                },
                failure_detail: if succeeded {
                    vec![]
                } else {
                    vec!["the Worklet is shutting down".into()]
                },
                workspace_delivery: delivery,
                project_signal: signal as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn deliver(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    head: &str,
) -> WorkspaceDeliveryReference {
    let run = store.get_run(&attempt.run_id).await.unwrap();
    let base = run.workspace.as_ref().unwrap().base_commit.clone();
    let start = store
        .get_workspace_continuation(host, attempt)
        .await
        .unwrap()
        .map_or(base.clone(), |prior| prior.head_commit);
    let changed = start != head;
    let blob = BlobReference {
        sha256: "a".repeat(64),
        byte_length: 10,
    };
    let delivery = WorkspaceDeliveryRequest {
        attempt: Some(attempt.clone()),
        delivery: Some(WorkspaceDeliveryReference {
            workspace_id: REPOSITORY.into(),
            delivery_id: format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&(&attempt.run_id, &attempt.attempt_id)).unwrap()
                )
            ),
            base_commit: base,
            start_commit: start,
            head_commit: head.into(),
            committed: changed,
            changed_files: if changed { 2 } else { 0 },
            patch: Some(BlobReference {
                byte_length: if changed { 10 } else { 0 },
                ..blob.clone()
            }),
            bundle: Some(blob),
        }),
    };
    store
        .reserve_workspace_delivery(host, &delivery)
        .await
        .unwrap();
    store
        .commit_workspace_delivery(host, &delivery)
        .await
        .unwrap();
    delivery.delivery.unwrap()
}

fn work(operation: &str, title: &str) -> StartWorkSessionRequest {
    StartWorkSessionRequest {
        operation_id: operation.into(),
        title: title.into(),
        instruction: "Change the repository".into(),
        ..Default::default()
    }
}

/// The queued Runs of a Session, by ID and prompt.
async fn queued(url: &str, session: &str) -> Vec<(String, String)> {
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT run_id, prompt FROM supertag_v2_runs WHERE session_id=$1 AND state=1 ORDER BY accepted_order",
    )
    .bind(session)
    .fetch_all(&mut database)
    .await
    .unwrap();
    database.close().await.unwrap();
    rows
}

/// A continuation runs under the parent turn's current authority: the branch moving on and an
/// instruction-only Tag change refused it before, though neither changes what it may do.
async fn continuation_after_main_moved(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "continue-host").await;
    let following = WorkspaceSpec {
        workspace_id: REPOSITORY.into(),
        base_ref: "main".into(),
        ..Default::default()
    };
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "engineer".into(),
            instructions: "Change the repository".into(),
            workspace: Some(following.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    let resolve = |attempt: &InspectAttemptRequest, commit: &str| ResolveWorkspaceRefRequest {
        attempt: Some(attempt.clone()),
        base_commit: commit.into(),
    };
    let parent = submit(&store, "engineer", "direct", "Build it").await;
    let parent = start(&store, &host, &parent.run_id).await;
    store
        .resolve_workspace_ref(&host, &resolve(&parent, FIRST))
        .await
        .unwrap();
    let started = store
        .start_work_session(
            &AttemptAccess::new(&host, &parent),
            &work("build", "Build the part"),
        )
        .await
        .unwrap();
    finish(&store, &host, &parent, true, Some(FIRST)).await;
    let child = start(&store, &host, &started.latest_run_id).await;
    store
        .resolve_workspace_ref(&host, &resolve(&child, FIRST))
        .await
        .unwrap();
    finish(&store, &host, &child, true, Some(HEAD)).await;
    let report = store
        .get_work_session(OPERATOR, &started.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    let report = start(&store, &host, &report).await;
    store
        .resolve_workspace_ref(&host, &resolve(&report, FIRST))
        .await
        .unwrap();
    finish(&store, &host, &report, true, Some(FIRST)).await;

    // main moved, and the Tag's instructions changed without changing what it may do.
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "engineer".into(),
            instructions: "Change the repository carefully".into(),
            workspace: Some(following),
            ..Default::default()
        })
        .await
        .unwrap();
    let later = submit(&store, "engineer", "direct", "Fix the review comments").await;
    let later = start(&store, &host, &later.run_id).await;
    store
        .resolve_workspace_ref(&host, &resolve(&later, MOVED))
        .await
        .unwrap();
    let continued = store
        .continue_work_session(
            &AttemptAccess::new(&host, &later),
            &ContinueWorkSessionRequest {
                operation_id: "fix".into(),
                work_session_id: started.work_session_id.clone(),
                message: "Address the review comments".into(),
            },
        )
        .await
        .expect("a continuation after main moved and the Tag's instructions changed");
    assert_ne!(continued.latest_run_id, started.latest_run_id);
    let next = store.get_run(&continued.latest_run_id).await.unwrap();
    assert_eq!(next.instructions, "Change the repository carefully");
    // It works on the base its delivery was made on, not where main moved.
    assert_eq!(next.workspace.as_ref().unwrap().base_commit, FIRST);
    finish(&store, &host, &later, true, Some(MOVED)).await;
    // It continues from what it delivered.
    let next = start(&store, &host, &continued.latest_run_id).await;
    let resumed = store
        .get_workspace_continuation(&host, &next)
        .await
        .unwrap()
        .expect("its delivery");
    assert_eq!(resumed.head_commit, HEAD);
    finish(&store, &host, &next, true, Some(FIXED)).await;
    store.close().await;
}

/// A report whose turn failed is carried by the next turn of its parent Session, of any kind,
/// until a turn that carried it succeeds.
async fn report_is_a_durable_outbox(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "outbox-host").await;
    store
        .put_tag("writer", "Write", vec!["files:read".into()])
        .await
        .unwrap();
    let parent = submit(&store, "writer", "talk", "Start the work").await;
    let parent = start(&store, &host, &parent.run_id).await;
    let started = store
        .start_work_session(&AttemptAccess::new(&host, &parent), &work("draft", "Draft"))
        .await
        .unwrap();
    finish(&store, &host, &parent, true, None).await;
    let child = start(&store, &host, &started.latest_run_id).await;
    finish(&store, &host, &child, true, None).await;
    let report = store
        .get_work_session(OPERATOR, &started.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    let (report_attempt, joined) = claim(&store, &host, &report, "report").await;
    assert!(joined.is_empty());
    // The report turn hits a usage limit.
    finish(&store, &host, &report_attempt, false, None).await;

    let carried = |joined: &[JoinedMessage]| {
        joined
            .iter()
            .filter(|message| message.run_id == report)
            .map(|message| message.text.clone())
            .collect::<Vec<_>>()
    };
    let next = submit(&store, "writer", "talk", "Where are we?").await;
    let (next_attempt, joined) = claim(&store, &host, &next.run_id, "next").await;
    let text = carried(&joined);
    assert_eq!(text.len(), 1, "{joined:?}");
    assert!(text[0].contains("Child result"), "{}", text[0]);
    assert!(text[0].contains("did not finish"), "{}", text[0]);
    // It fails too: the one after carries the report again.
    finish(&store, &host, &next_attempt, false, None).await;
    let again = submit(&store, "writer", "talk", "Anything?").await;
    let (again_attempt, joined) = claim(&store, &host, &again.run_id, "again").await;
    assert_eq!(carried(&joined).len(), 1, "{joined:?}");
    // A lost claim response replays the same messages.
    let replay = store
        .claim_run_with_workspaces(&host, "again", &[REPOSITORY.into()])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(carried(&replay.joined).len(), 1);
    finish(&store, &host, &again_attempt, true, None).await;
    // Delivered: no later turn carries it.
    let last = submit(&store, "writer", "talk", "Thanks").await;
    let (last_attempt, joined) = claim(&store, &host, &last.run_id, "last").await;
    assert!(carried(&joined).is_empty(), "{joined:?}");
    finish(&store, &host, &last_attempt, true, None).await;
    store.close().await;
}

async fn project(store: &Store, id: &str) -> Project {
    store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: id.into(),
                project_id: id.into(),
                owner_tag_id: "lead".into(),
                outcome: "Land the change".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
}

/// Starts a Work Session from the Project's first turn, has it deliver HEAD, and closes it to
/// land from its report turn. Returns the Work Session.
async fn delivered_and_closed(store: &Store, host: &HostAuthority, goal: &Project) -> WorkSession {
    let owner = start(store, host, &goal.starting_run_id).await;
    let started = store
        .start_work_session(
            &AttemptAccess::new(host, &owner),
            &work(&format!("{}-work", goal.project_id), "Retention"),
        )
        .await
        .unwrap();
    finish(store, host, &owner, true, Some(FIRST)).await;
    let child = start(store, host, &started.latest_run_id).await;
    finish(store, host, &child, true, Some(HEAD)).await;
    let report = store
        .get_work_session(OPERATOR, &started.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    assert!(
        store
            .get_run(&report)
            .await
            .unwrap()
            .prompt
            .contains(&format!("commit {HEAD} on branch supertag/session/")),
        "the report names the delivered commit and branch"
    );
    let report = start(store, host, &report).await;
    store
        .close_attempt_work_session(
            &AttemptAccess::new(host, &report),
            &CloseAttemptWorkSessionRequest {
                work_session_id: started.work_session_id.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish_with(
        store,
        host,
        &report,
        true,
        Some(FIRST),
        ProjectSignal::Blocked,
    )
    .await;
    started
}

async fn explicit_cross_session_replacement(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "replacement-host").await;
    store
        .put_tag_with_workspace(
            "lead",
            "Integrate",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: REPOSITORY.into(),
                base_commit: FIRST.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let goal = project(&store, "replacement").await;
    let first_owner = start(&store, &host, &goal.starting_run_id).await;
    let original = store
        .start_work_session(
            &AttemptAccess::new(&host, &first_owner),
            &work("original", "Original"),
        )
        .await
        .unwrap();
    finish(&store, &host, &first_owner, true, Some(FIRST)).await;
    let first_child = start(&store, &host, &original.latest_run_id).await;
    finish(&store, &host, &first_child, true, Some(HEAD)).await;
    let first_report = store
        .get_work_session(OPERATOR, &original.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    let first_report = start(&store, &host, &first_report).await;
    store
        .close_attempt_work_session(
            &AttemptAccess::new(&host, &first_report),
            &CloseAttemptWorkSessionRequest {
                work_session_id: original.work_session_id.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let replacement = store
        .start_work_session(
            &AttemptAccess::new(&host, &first_report),
            &work("corrected", "Corrected"),
        )
        .await
        .unwrap();
    finish(&store, &host, &first_report, true, Some(FIRST)).await;
    let second_child = start(&store, &host, &replacement.latest_run_id).await;
    finish(&store, &host, &second_child, true, Some(FIXED)).await;
    let second_report = store
        .get_work_session(OPERATOR, &replacement.work_session_id)
        .await
        .unwrap()
        .report_run_id
        .unwrap();
    let owner = start(&store, &host, &second_report).await;
    let valid = CloseAttemptWorkSessionRequest {
        work_session_id: original.work_session_id.clone(),
        discard: true,
        replacement_work_session_id: replacement.work_session_id.clone(),
        expected_original_commit: HEAD.into(),
        expected_replacement_commit: FIXED.into(),
    };
    let stranger = support::register_host(&store, "replacement-stranger").await;
    assert!(matches!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&stranger, &owner), &valid)
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let mut wrong = valid.clone();
    wrong.expected_replacement_commit = MOVED.into();
    assert!(matches!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&host, &owner), &wrong)
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let mut wrong_original = valid.clone();
    wrong_original.expected_original_commit = MOVED.into();
    assert!(matches!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&host, &owner), &wrong_original)
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&host, &owner), &valid)
            .await
            .is_ok()
    );
    assert!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&host, &owner), &valid)
            .await
            .is_ok()
    );
    assert_eq!(
        store
            .get_work_session(OPERATOR, &original.work_session_id)
            .await
            .unwrap()
            .close_reason(),
        WorkSessionCloseReason::Discarded
    );
    assert_eq!(
        store
            .get_run(&first_child.run_id)
            .await
            .unwrap()
            .workspace_delivery
            .unwrap()
            .head_commit,
        HEAD
    );
    let mut conflict = valid.clone();
    conflict.expected_replacement_commit = HEAD.into();
    assert!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&host, &owner), &conflict)
            .await
            .is_err()
    );
    let reverse = CloseAttemptWorkSessionRequest {
        work_session_id: replacement.work_session_id.clone(),
        discard: true,
        replacement_work_session_id: original.work_session_id.clone(),
        expected_original_commit: FIXED.into(),
        expected_replacement_commit: HEAD.into(),
    };
    assert!(matches!(
        store
            .close_attempt_work_session(&AttemptAccess::new(&host, &owner), &reverse)
            .await,
        Err(StoreError::Conflict(_))
    ));
    assert!(
        store
            .get_work_session(OPERATOR, &replacement.work_session_id)
            .await
            .unwrap()
            .closed_at_ms
            .is_none()
    );
    finish(&store, &host, &owner, true, Some(FIRST)).await;
    store.close().await;
}

fn check_failure(operation: &str, session: &str) -> ReturnLandingCheckFailureRequest {
    ReturnLandingCheckFailureRequest {
        operation_id: operation.into(),
        tag_id: "lead".into(),
        session_id: session.into(),
        target: "main".into(),
        target_commit: FIRST.into(),
        failure: "test session::reports failed".into(),
    }
}

async fn unlanded(store: &Store) -> Vec<WorkSession> {
    store
        .list_work_sessions(
            OPERATOR,
            &ListWorkSessionsRequest {
                unlanded: true,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .work_sessions
}

/// Closing to land stands: after a failed check, the follow-up's fix merges again by itself, and
/// the owner hears once, when it lands. A discard stops a pending follow-up and lands nothing.
async fn close_means_land_when_green(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "landing-host").await;
    store
        .put_tag_with_workspace(
            "lead",
            "Integrate",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: REPOSITORY.into(),
                base_commit: FIRST.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let goal = project(&store, "retention").await;
    let session = delivered_and_closed(&store, &host, &goal).await;
    let id = session.work_session_id.clone();
    assert!(
        unlanded(&store)
            .await
            .iter()
            .any(|work| work.work_session_id == id)
    );

    // The merge fails the Workspace's check: the Work Session gets a follow-up Run.
    let follow_up = store
        .return_landing_check_failure(OPERATOR, &check_failure("check-1", &id))
        .await
        .unwrap();
    let fixing = start(&store, &host, &follow_up.run_id).await;
    finish(&store, &host, &fixing, true, Some(FIXED)).await;
    // The fix merges again with no owner turn: no report, and the supervisor's listing of closed
    // Work Sessions to land names the follow-up's delivery.
    let after = store.get_work_session(OPERATOR, &id).await.unwrap();
    assert_eq!(after.latest_run_id, follow_up.run_id);
    assert_eq!(after.report_run_id, None);
    assert!(
        queued(url, &goal.session_id).await.is_empty(),
        "{:?}",
        queued(url, &goal.session_id).await
    );
    let listed = unlanded(&store).await;
    let pending = listed
        .iter()
        .find(|work| work.work_session_id == id)
        .expect("listed to land");
    assert_eq!(pending.latest_run_id, follow_up.run_id);
    assert_eq!(
        pending.workspace_delivery.as_ref().unwrap().head_commit,
        FIXED
    );

    // It lands: the owner hears once.
    store
        .record_local_landing(
            OPERATOR,
            &RecordLocalLandingRequest {
                operation_id: "landed".into(),
                tag_id: "lead".into(),
                session_id: id.clone(),
                target: "main".into(),
                landed_commit: LANDED.into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    let told = queued(url, &goal.session_id).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].1.contains("landed"), "{}", told[0].1);
    // The owner reads it with its Project.
    let notice = start(&store, &host, &told[0].0).await;
    let view = store
        .read_tag_project(
            &AttemptAccess::new(&host, &notice),
            &ReadTagProjectRequest::default(),
        )
        .await
        .unwrap();
    let listed = view
        .sessions
        .iter()
        .find(|view| view.session_id == id)
        .unwrap();
    assert!(
        listed.title.contains(&format!(
            "closed to land; landing: landed at commit {LANDED}"
        )),
        "{}",
        listed.title
    );
    finish_with(
        &store,
        &host,
        &notice,
        true,
        Some(FIRST),
        ProjectSignal::Blocked,
    )
    .await;

    // A discard while a follow-up works stops it, and nothing lands.
    let goal = project(&store, "discarded").await;
    let session = delivered_and_closed(&store, &host, &goal).await;
    let id = session.work_session_id.clone();
    let closed_at = session.closed_at_ms;
    let follow_up = store
        .return_landing_check_failure(OPERATOR, &check_failure("check-2", &id))
        .await
        .unwrap();
    let running = start(&store, &host, &follow_up.run_id).await;
    let discarded = store
        .close_work_session(
            OPERATOR,
            &CloseWorkSessionRequest {
                work_session_id: id.clone(),
                discard: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(discarded.close_reason(), WorkSessionCloseReason::Discarded);
    assert!(discarded.closed_at_ms >= closed_at);
    let retry = store
        .close_work_session(
            OPERATOR,
            &CloseWorkSessionRequest {
                work_session_id: id.clone(),
                discard: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(retry.closed_at_ms, discarded.closed_at_ms);
    let detail = store.get_work_session(OPERATOR, &id).await.unwrap();
    assert_eq!(
        detail
            .interventions
            .iter()
            .filter(|entry| entry.action == "discarded")
            .count(),
        1
    );
    assert_eq!(detail.interventions[0].actor, OPERATOR);
    assert_eq!(
        store.get_run(&running.run_id).await.unwrap().state(),
        RunState::Cancelled
    );
    assert!(
        !unlanded(&store)
            .await
            .iter()
            .any(|work| work.work_session_id == id)
    );
    assert!(matches!(
        store
            .return_landing_check_failure(OPERATOR, &check_failure("check-3", &id))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));

    // A check that keeps failing gets three follow-ups in a row. A turn that a conflict warning
    // woke between them is no new start: it does not give the check three more.
    let goal = project(&store, "stubborn").await;
    let session = delivered_and_closed(&store, &host, &goal).await;
    let id = session.work_session_id.clone();
    let mut follow_ups = Vec::new();
    for attempt in 0..4 {
        let follow_up = store
            .return_landing_check_failure(
                OPERATOR,
                &check_failure(&format!("stubborn-{attempt}"), &id),
            )
            .await
            .unwrap();
        let fixing = start(&store, &host, &follow_up.run_id).await;
        finish(&store, &host, &fixing, true, Some(FIXED)).await;
        follow_ups.push(follow_up.run_id);
        if attempt == 1 {
            // The second turn, recorded as a conflict wake instead of a check follow-up.
            let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
            sqlx::query("DELETE FROM supertag_v2_landing_check_failures WHERE run_id=$1")
                .bind(&follow_ups[1])
                .execute(&mut database)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO supertag_v2_session_conflict_wakes
                    (tag_id,session_id,warning_id,run_id,woken_at_ms) VALUES ('lead',$1,'w-1',$2,0)",
            )
            .bind(&id)
            .bind(&follow_ups[1])
            .execute(&mut database)
            .await
            .unwrap();
            database.close().await.unwrap();
        }
        // Such a turn reports to its parent like any other of the Work Session's.
        for (report, _) in queued(url, &goal.session_id).await {
            let report = start(&store, &host, &report).await;
            finish_with(
                &store,
                &host,
                &report,
                true,
                Some(FIRST),
                ProjectSignal::Blocked,
            )
            .await;
        }
    }
    match store
        .return_landing_check_failure(OPERATOR, &check_failure("stubborn-4", &id))
        .await
    {
        Err(StoreError::FailedPrecondition(reason)) => {
            assert!(reason.contains("3 follow-up Runs in a row"), "{reason}")
        }
        other => panic!("a fourth follow-up in a row was started: {other:?}"),
    }
    store.close().await;
}

/// A closed Work Session leaves no queued Run behind, a closed Project gets no follow-up that
/// could never run, and the open Work Sessions listed are the ones counted.
async fn no_orphans(url: &str) {
    let store = Store::open(url).await.unwrap();
    let host = support::register_host(&store, "orphan-host").await;
    store
        .put_tag_with_workspace(
            "lead",
            "Integrate",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: REPOSITORY.into(),
                base_commit: FIRST.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();

    // Closing a Work Session cancels its queued Run, with no report.
    let parent = submit(&store, "lead", "talk", "Start and stop").await;
    let parent = start(&store, &host, &parent.run_id).await;
    let started = store
        .start_work_session(&AttemptAccess::new(&host, &parent), &work("stop", "Stop"))
        .await
        .unwrap();
    store
        .close_attempt_work_session(
            &AttemptAccess::new(&host, &parent),
            &CloseAttemptWorkSessionRequest {
                work_session_id: started.work_session_id.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_run(&started.latest_run_id).await.unwrap().state(),
        RunState::Cancelled
    );
    finish(&store, &host, &parent, true, Some(FIRST)).await;
    store.sweep_work_sessions().await.unwrap();
    assert!(queued(url, "talk").await.is_empty());
    assert_eq!(
        store
            .get_work_session(OPERATOR, &started.work_session_id)
            .await
            .unwrap()
            .report_run_id,
        None
    );

    // A landing conflict after the Project was cancelled starts no follow-up.
    let goal = project(&store, "cancelled").await;
    let session = delivered_and_closed(&store, &host, &goal).await;
    store
        .cancel_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: goal.project_id.clone(),
                operation_id: "cancel".into(),
                reason: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .return_landing_conflict(
                OPERATOR,
                &ReturnLandingConflictRequest {
                    operation_id: "conflict".into(),
                    tag_id: "lead".into(),
                    session_id: session.work_session_id.clone(),
                    target: "main".into(),
                    target_commit: MOVED.into(),
                    conflicts: vec!["CHANGELOG.md".into()],
                },
            )
            .await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("Project closed")
    ));
    assert!(queued(url, &session.work_session_id).await.is_empty());

    // Two open Work Sessions in two conversations, one of them missing from its conversation's
    // listing: the Tag's listing shows both, as its count does.
    let parents = [
        submit(&store, "lead", "one", "Start").await,
        submit(&store, "lead", "two", "Start").await,
    ];
    let mut open = Vec::new();
    for (parent, conversation) in parents.iter().zip(["one", "two"]) {
        let parent = start(&store, &host, &parent.run_id).await;
        open.push(
            store
                .start_work_session(
                    &AttemptAccess::new(&host, &parent),
                    &work(conversation, conversation),
                )
                .await
                .unwrap(),
        );
        finish(&store, &host, &parent, true, Some(FIRST)).await;
    }
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    database
        .execute(
            sqlx::query("DELETE FROM supertag_v2_work_session_runs WHERE run_id=$1")
                .bind(&open[1].latest_run_id),
        )
        .await
        .unwrap();
    database.close().await.unwrap();
    let by_conversation = store
        .list_work_sessions(
            OPERATOR,
            &ListWorkSessionsRequest {
                parent_tag_id: "lead".into(),
                parent_session_id: "two".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(by_conversation.work_sessions.is_empty());
    let all = store
        .list_work_sessions(
            OPERATOR,
            &ListWorkSessionsRequest {
                parent_tag_id: "lead".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut listed: Vec<_> = all
        .work_sessions
        .iter()
        .map(|work| work.work_session_id.clone())
        .collect();
    listed.sort();
    let mut expected: Vec<_> = open
        .iter()
        .map(|work| work.work_session_id.clone())
        .collect();
    expected.sort();
    assert_eq!(listed, expected);
    assert_eq!(all.open_work_sessions as usize, listed.len());
    store.close().await;
}

/// Each scenario runs against its own database, so no Run one leaves queued is claimed by another.
async fn scenario(name: &str, url: String) {
    match name {
        "continue" => continuation_after_main_moved(&url).await,
        "outbox" => report_is_a_durable_outbox(&url).await,
        "landing" => close_means_land_when_green(&url).await,
        "orphans" => no_orphans(&url).await,
        "replacement" => explicit_cross_session_replacement(&url).await,
        _ => unreachable!(),
    }
}

const SCENARIOS: [&str; 5] = ["continue", "outbox", "landing", "orphans", "replacement"];

/// Debug builds of these contracts nest the store's largest futures deeper than a test thread's
/// default stack allows.
fn on_large_stack<F: std::future::Future<Output = ()>>(test: impl FnOnce() -> F + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(test());
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

#[test]
fn sqlite_work_session_lifecycle() {
    on_large_stack(|| async {
        let directory = tempfile::tempdir().unwrap();
        for name in SCENARIOS {
            scenario(
                name,
                format!(
                    "sqlite://{}?mode=rwc",
                    directory.path().join(format!("{name}.db")).display()
                ),
            )
            .await;
        }
    });
}

#[test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
fn postgres_work_session_lifecycle() {
    on_large_stack(|| async {
        let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
            .expect("dedicated PostgreSQL URL file required");
        let admin_url = std::fs::read_to_string(path).unwrap();
        let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
        for scenario_name in SCENARIOS {
            let mut url = url::Url::parse(admin_url.trim()).unwrap();
            let name = format!("supertag_rust_lifecycle_{}", Uuid::new_v4().simple());
            admin
                .execute(format!("CREATE DATABASE {name}").as_str())
                .await
                .unwrap();
            url.set_path(&name);
            let outcome = tokio::task::LocalSet::new()
                .run_until(async move {
                    tokio::task::spawn_local(scenario(scenario_name, url.to_string())).await
                })
                .await;
            admin
                .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
                .await
                .unwrap();
            outcome.expect("PostgreSQL Work Session lifecycle contract failed");
        }
        admin.close().await.unwrap();
    });
}
