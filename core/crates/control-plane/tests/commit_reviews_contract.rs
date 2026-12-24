mod support;

use prost::Message;
use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:reviews";
const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";
const NOW: i64 = 1_900_000_000_000;
/// The clock once the first contract's three review requests have each waited out the debounce.
const REQUESTED: i64 = NOW + 9_000;

async fn open(url: &str, clock: &Arc<AtomicI64>) -> Store {
    let clock = clock.clone();
    Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || clock.load(Ordering::SeqCst))
}

async fn start(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_run_with_workspaces(host, &Uuid::new_v4().to_string(), &["repo".into()])
        .await
        .unwrap()
        .unwrap();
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
    head: Option<&str>,
) {
    finish_waiting(store, host, attempt, head, vec![]).await;
}

async fn finish_waiting(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    head: Option<&str>,
    waiting: Vec<String>,
) {
    let mut input = FinishRunRequest {
        run_id: attempt.run_id.clone(),
        attempt_id: attempt.attempt_id.clone(),
        lease_token: attempt.lease_token.clone(),
        result: "Completed fixture".into(),
        succeeded: true,
        waiting_approval_ids: waiting,
        ..Default::default()
    };
    if let Some(head) = head {
        let prior = store
            .get_workspace_continuation(host, attempt)
            .await
            .unwrap();
        let start = prior
            .as_ref()
            .map_or(BASE, |value| value.head_commit.as_str());
        let blob = BlobReference {
            sha256: "a".repeat(64),
            byte_length: 10,
        };
        let delivery = WorkspaceDeliveryRequest {
            attempt: Some(attempt.clone()),
            delivery: Some(WorkspaceDeliveryReference {
                workspace_id: "repo".into(),
                delivery_id: format!(
                    "{:x}",
                    Sha256::digest(
                        serde_json::to_vec(&(&attempt.run_id, &attempt.attempt_id)).unwrap()
                    )
                ),
                base_commit: BASE.into(),
                start_commit: start.into(),
                head_commit: head.into(),
                committed: start != head,
                changed_files: u64::from(start != head),
                patch: Some(BlobReference {
                    byte_length: if start == head { 0 } else { 10 },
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
        input.workspace_delivery = delivery.delivery;
    }
    store.finish_run(host, &input).await.unwrap();
}

/// Only a Tag's inbox Session reaches other Tags, so it requests reviews for its Tag's
/// Projects: the Project's report asks its Tag (`ask_tag`), and this starts the inbox turn
/// that ask wakes.
async fn inbox_turn(
    store: &Store,
    host: &HostAuthority,
    clock: &Arc<AtomicI64>,
    report: &InspectAttemptRequest,
    tag: &str,
) -> InspectAttemptRequest {
    let access = supertag_control_plane::AttemptAccess::new(host, report);
    assert!(
        !store
            .attempt_capabilities(&access)
            .await
            .unwrap()
            .may_request_commit_review,
        "a Project's Session asks its Tag instead of requesting a review"
    );
    assert!(matches!(
        store
            .send_attempt_tag_message(&access, &request("from-report", "reviewer", HEAD))
            .await,
        Err(StoreError::PermissionDenied)
    ));
    store
        .ask_attempt_tag(
            &access,
            &AskAttemptTagRequest {
                operation_id: format!("ask-{}", report.run_id),
                text: format!("Have another Tag review commit {HEAD}."),
            },
        )
        .await
        .unwrap();
    // The ask waits out the debounce; the rest of the fixture keeps its own times.
    let asked_at = clock.fetch_add(5_000, Ordering::SeqCst);
    store.sweep_mailbox().await.unwrap();
    let assignment = store
        .claim_run_with_workspaces(host, &Uuid::new_v4().to_string(), &["repo".into()])
        .await
        .unwrap()
        .expect("the ask wakes the inbox Session");
    let run = assignment.run.unwrap();
    assert_eq!(run.session_id, format!("inbox:{tag}"));
    let attempt = InspectAttemptRequest {
        run_id: run.run_id,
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
    clock.store(asked_at, Ordering::SeqCst);
    attempt
}

fn request(operation: &str, reviewer: &str, commit: &str) -> SendAttemptTagMessageRequest {
    SendAttemptTagMessageRequest {
        artifact_ids: vec![],
        kind: 0,
        operation_id: operation.into(),
        recipient_tag_id: reviewer.into(),
        text: "Review this exact commit".into(),
        review: Some(CommitReviewSubmission {
            kind: Some(commit_review_submission::Kind::Commit(commit.into())),
        }),
        recipient_project_id: String::new(),
        reply_to: String::new(),
    }
}

fn response(request: &str) -> SendAttemptTagMessageRequest {
    SendAttemptTagMessageRequest {
        artifact_ids: vec![],
        kind: 0,
        operation_id: "verdict".into(),
        recipient_tag_id: "owner".into(),
        text: "Approved after inspecting the immutable patch".into(),
        review: Some(CommitReviewSubmission {
            kind: Some(commit_review_submission::Kind::Response(
                CommitReviewResponse {
                    request_id: request.into(),
                    verdict: CommitReviewDecision::Approved.into(),
                },
            )),
        }),
        recipient_project_id: String::new(),
        reply_to: String::new(),
    }
}

// Keep scenario locals in separate async poll frames so both database contracts
// fit the default test thread stack without changing the assertions or runtime.
struct DeliveredChildren {
    child: WorkSession,
    no_op_child: WorkSession,
    work: InspectAttemptRequest,
}

struct AcceptedReviews {
    first: TagMessage,
    second: TagMessage,
    no_op_review: TagMessage,
    continuation: WorkSession,
}

async fn contract(url: &str) {
    gated_request_contract(url).await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    let pool = sqlx::AnyPool::connect(url).await.unwrap();
    let host = support::register_host(&store, "reviews").await;
    let delivered = deliver_children(&store, &host).await;
    let reviews = request_child_reviews(&store, &host, &clock, &delivered).await;
    pending_review_projection(&store, &pool, &reviews).await;
    let recorded =
        record_paused_verdict(&store, &host, &pool, &reviews.first, &delivered.work).await;
    restore_owner_binding(&store).await;
    store.close().await;
    let store = open(url, &clock).await;
    defer_notice_after_restart(&store, &pool, &reviews.first).await;
    store.close().await;
    let store = open(url, &clock).await;
    restore_owner_binding(&store).await;
    recover_notice(&store, &pool, &clock, &reviews.first, &recorded).await;
    close_project_with_pending_review(&store, &host, &pool, &reviews).await;
    approve_no_op_verdict(&store, &host, &pool, &reviews.no_op_review).await;
    unrelated_reviewer_authority(&store, &host, &reviews.first, &recorded).await;
    bounded_review_history(&store, &pool, &reviews.first).await;
    pool.close().await;
    store.close().await;
}

async fn deliver_children(store: &Store, host: &HostAuthority) -> DeliveredChildren {
    store
        .put_tag_with_workspace(
            "owner",
            "Coordinate the review",
            vec!["files:read".into(), "mailbox:send".into()],
            Some(WorkspaceSpec {
                base_ref: String::new(),
                mcp_servers: vec![],
                mounts: vec![],
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                remote: None,
                merge_commit: String::new(),
                author_name: String::new(),
                author_email: String::new(),
                co_author: String::new(),
                references: vec![],
            }),
        )
        .await
        .unwrap();
    for tag in ["reviewer", "second", "stranger", "gated"] {
        store
            .put_tag(
                tag,
                "Inspect the commit",
                vec!["files:read".into(), "mailbox:send".into()],
            )
            .await
            .unwrap();
        for (sender, recipient) in [("owner", tag), (tag, "owner")] {
            store
                .change_mailbox_grant(
                    OPERATOR,
                    &ChangeMailboxGrantRequest {
                        operation_id: format!("{sender}-{recipient}"),
                        sender_tag_id: sender.into(),
                        recipient_tag_id: recipient.into(),
                        granted: true,
                    },
                )
                .await
                .unwrap();
        }
    }
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "gated".into(),
            instructions: "Inspect the commit".into(),
            allowed_actions: vec!["files:read".into(), "mailbox:send".into()],
            approval_rules: vec![ApprovalRule {
                action: "mailbox:send".into(),
                operator_ids: vec!["reviews".into()],
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    let project = store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "goal".into(),
                project_id: "goal".into(),
                owner_tag_id: "owner".into(),
                outcome: "Ship a reviewed change".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let owner = start(store, host, &project.starting_run_id).await;
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(host, &owner),
                &request("undelivered", "reviewer", HEAD)
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let child = store
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(host, &owner),
            &StartWorkSessionRequest {
                operation_id: "implementation".into(),
                title: "Implement".into(),
                instruction: "Change the fixture".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let no_op_child = store
        .start_work_session(
            &supertag_control_plane::AttemptAccess::new(host, &owner),
            &StartWorkSessionRequest {
                operation_id: "unchanged".into(),
                title: "Inspect".into(),
                instruction: "Inspect without changes".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    finish(store, host, &owner, Some(BASE)).await;
    let work = start(store, host, &child.latest_run_id).await;
    finish(store, host, &work, Some(HEAD)).await;
    let unchanged = start(store, host, &no_op_child.latest_run_id).await;
    finish(store, host, &unchanged, Some(BASE)).await;
    DeliveredChildren {
        child,
        no_op_child,
        work,
    }
}

/// Lets the debounce of the review requests sent so far pass, so their reviewers' inbox turns
/// are queued.
async fn wake_reviewers(store: &Store, clock: &Arc<AtomicI64>) {
    clock.fetch_add(3_000, Ordering::SeqCst);
    store.sweep_mailbox().await.unwrap();
}

async fn request_child_reviews(
    store: &Store,
    host: &HostAuthority,
    clock: &Arc<AtomicI64>,
    delivered: &DeliveredChildren,
) -> AcceptedReviews {
    let DeliveredChildren {
        child,
        no_op_child,
        work,
    } = delivered;
    let child = store
        .get_work_session(OPERATOR, &child.work_session_id)
        .await
        .unwrap();
    let report = start(store, host, child.report_run_id.as_ref().unwrap()).await;
    let inbox = inbox_turn(store, host, clock, &report, "owner").await;
    assert!(
        store
            .attempt_capabilities(&supertag_control_plane::AttemptAccess::new(host, &inbox))
            .await
            .unwrap()
            .may_request_commit_review
    );
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(host, &inbox),
                &request("wrong-commit", "reviewer", &"3".repeat(40))
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let input = request("first-review", "reviewer", HEAD);
    let access = supertag_control_plane::AttemptAccess::new(host, &inbox);
    let (left, right) = tokio::join!(
        store.send_attempt_tag_message(&access, &input),
        store.send_attempt_tag_message(&access, &input)
    );
    let first = left.unwrap().message.unwrap();
    assert_eq!(right.unwrap().message.unwrap(), first);
    wake_reviewers(store, clock).await;
    let pinned = first.review.as_ref().unwrap();
    assert_eq!(pinned.source_run_id, work.run_id);
    assert_eq!(pinned.commit, HEAD);
    assert!(pinned.verdict.is_none());
    assert!(matches!(
        store
            .get_review_artifact(
                host,
                &GetReviewArtifactRequest {
                    attempt: Some(inbox.clone()),
                    review_id: first.message_id.clone()
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let second = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &inbox),
            &request("second-review", "second", HEAD),
        )
        .await
        .unwrap()
        .message
        .unwrap();
    wake_reviewers(store, clock).await;
    let continuation = store
        .continue_work_session(
            &supertag_control_plane::AttemptAccess::new(host, &report),
            &ContinueWorkSessionRequest {
                operation_id: "obsolete-child".into(),
                work_session_id: child.work_session_id.clone(),
                message: "Inspect one more detail".into(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(host, &inbox),
                &request("obsolete-commit", "reviewer", HEAD)
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    assert_eq!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(host, &inbox),
                &input
            )
            .await
            .unwrap()
            .message
            .unwrap(),
        first,
        "accepted request replay stays stable after the child advances"
    );
    // The inbox Session requests a review of any of its Projects' current deliveries.
    let no_op_review = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &inbox),
            &request("no-op-review", "gated", BASE),
        )
        .await
        .unwrap()
        .message
        .unwrap();
    wake_reviewers(store, clock).await;
    finish(store, host, &inbox, Some(BASE)).await;
    finish(store, host, &report, Some(BASE)).await;
    let no_op_child = store
        .get_work_session(OPERATOR, &no_op_child.work_session_id)
        .await
        .unwrap();
    let no_op_report = start(store, host, no_op_child.report_run_id.as_ref().unwrap()).await;
    finish(store, host, &no_op_report, Some(BASE)).await;
    AcceptedReviews {
        first,
        second,
        no_op_review,
        continuation,
    }
}

async fn pending_review_projection(store: &Store, pool: &sqlx::AnyPool, reviews: &AcceptedReviews) {
    let AcceptedReviews {
        first,
        second,
        no_op_review,
        ..
    } = reviews;
    assert_eq!(
        store
            .get_project("operator:local", "goal")
            .await
            .unwrap()
            .status(),
        ProjectStatus::Working
    );
    let idle: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_notices WHERE project_id='goal' AND notice_key LIKE 'idle:%'").fetch_one(pool).await.unwrap();
    assert_eq!(
        idle, 0,
        "a pending commit review prevents premature finite-Project idle continuation"
    );
    let page = store
        .list_project_commit_reviews(
            "operator:local",
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                limit: 1,
                before_order: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(page.reviews[0].request_id, no_op_review.message_id);
    assert_ne!(page.next_before_order, 0);
    let page2 = store
        .list_project_commit_reviews(
            "operator:local",
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                limit: 1,
                before_order: page.next_before_order,
            },
        )
        .await
        .unwrap();
    assert_eq!(page2.reviews[0].request_id, second.message_id);
    let page3 = store
        .list_project_commit_reviews(
            "operator:local",
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                limit: 1,
                before_order: page2.next_before_order,
            },
        )
        .await
        .unwrap();
    assert_eq!(page3.reviews[0].request_id, first.message_id);
    assert_eq!(page3.next_before_order, 0);
}

async fn record_paused_verdict(
    store: &Store,
    host: &HostAuthority,
    pool: &sqlx::AnyPool,
    first: &TagMessage,
    work: &InspectAttemptRequest,
) -> CommitReview {
    let assignment = store
        .claim_run_with_workspaces(host, "reviewer-first", &["repo".into()])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(assignment.run.as_ref().unwrap().tag_id, "reviewer");
    let reviewer = InspectAttemptRequest {
        run_id: assignment.run.unwrap().run_id,
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    let artifact = GetReviewArtifactRequest {
        attempt: Some(reviewer.clone()),
        review_id: first.message_id.clone(),
    };
    assert!(matches!(
        store.get_review_artifact(host, &artifact).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: reviewer.run_id.clone(),
                attempt_id: reviewer.attempt_id.clone(),
                lease_token: reviewer.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let frozen = store.get_review_artifact(host, &artifact).await.unwrap();
    assert_eq!(
        frozen,
        store
            .get_run(&work.run_id)
            .await
            .unwrap()
            .workspace_delivery
            .unwrap()
    );
    // The reviewer's host reads the patch from the producer's Session branch: a local Workspace
    // names no remote, so only its holder can.
    let holder = store.workspace_delivery_holder(&frozen).await.unwrap();
    assert_eq!(holder.attempt_id, work.attempt_id);
    let work_run = store.get_run(&work.run_id).await.unwrap();
    assert_eq!(
        store.delivery_source(&holder).await.unwrap(),
        (
            None,
            supertag_protocol::session_branch(&work_run.tag_id, &work_run.session_id)
        )
    );
    let wrong_token = GetReviewArtifactRequest {
        attempt: Some(InspectAttemptRequest {
            lease_token: "wrong".into(),
            ..reviewer.clone()
        }),
        ..artifact.clone()
    };
    assert!(matches!(
        store.get_review_artifact(host, &wrong_token).await,
        Err(StoreError::PermissionDenied)
    ));
    let other_host = support::register_host(store, "wrong-host").await;
    assert!(matches!(
        store.get_review_artifact(&other_host, &artifact).await,
        Err(StoreError::PermissionDenied)
    ));
    store
        .put_tag("owner", "Changed future settings", vec![])
        .await
        .unwrap();
    assert_eq!(
        store.get_review_artifact(host, &artifact).await.unwrap(),
        frozen
    );
    store
        .pause_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: "goal".into(),
                operation_id: "pause".into(),
                reason: "Await operator".into(),
            },
        )
        .await
        .unwrap();
    let verdict = response(&first.message_id);
    let access = supertag_control_plane::AttemptAccess::new(host, &reviewer);
    let (left, right) = tokio::join!(
        store.send_attempt_tag_message(&access, &verdict),
        store.send_attempt_tag_message(&access, &verdict)
    );
    let recorded = left.unwrap().review.unwrap();
    assert_eq!(right.unwrap().review.unwrap(), recorded);
    assert_eq!(recorded.verdict.as_ref().unwrap().run_id, reviewer.run_id);
    let mut conflict = verdict.clone();
    conflict.operation_id = "conflicting-verdict".into();
    conflict.text = "Changed opinion".into();
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(host, &reviewer),
                &conflict
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    store.sweep_commit_reviews().await.unwrap();
    let notices: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM supertag_v2_project_notices WHERE notice_key LIKE 'review:%'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        notices, 0,
        "paused Projects retain verdicts without executing notices"
    );
    finish(store, host, &reviewer, None).await;
    assert!(matches!(
        store.get_review_artifact(host, &artifact).await,
        Err(StoreError::FailedPrecondition(_))
    ));
    recorded
}

async fn restore_owner_binding(store: &Store) {
    store
        .put_tag_with_workspace(
            "owner",
            "Coordinate the review",
            vec!["files:read".into(), "mailbox:send".into()],
            Some(WorkspaceSpec {
                base_ref: String::new(),
                mcp_servers: vec![],
                mounts: vec![],
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                remote: None,
                merge_commit: String::new(),
                author_name: String::new(),
                author_email: String::new(),
                co_author: String::new(),
                references: vec![],
            }),
        )
        .await
        .unwrap();
}

async fn defer_notice_after_restart(store: &Store, pool: &sqlx::AnyPool, first: &TagMessage) {
    store
        .resume_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: "goal".into(),
                operation_id: "resume".into(),
                reason: "Continue".into(),
            },
        )
        .await
        .unwrap();
    // A changed owner binding prevents admission, but cannot erase a verdict or
    // make its outbox entry block the sweeper transaction indefinitely.
    store
        .put_tag("owner", "A temporarily incompatible binding", vec![])
        .await
        .unwrap();
    store.sweep_commit_reviews().await.unwrap();
    let deferred: i64 = sqlx::query_scalar(
        "SELECT notice_retry_at_ms FROM supertag_v2_commit_reviews WHERE request_id=$1",
    )
    .bind(&first.message_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(deferred, REQUESTED + 30_000);
    let notices: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_notices WHERE notice_key=$1")
            .bind(format!("review:{}", first.message_id))
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(notices, 0);
}

async fn recover_notice(
    store: &Store,
    pool: &sqlx::AnyPool,
    clock: &Arc<AtomicI64>,
    first: &TagMessage,
    recorded: &CommitReview,
) {
    clock.store(REQUESTED + 30_001, Ordering::SeqCst);
    store.sweep_commit_reviews().await.unwrap();
    store.sweep_commit_reviews().await.unwrap();
    let notices: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_notices WHERE notice_key=$1")
            .bind(format!("review:{}", first.message_id))
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(notices, 1);
    let review = store
        .list_project_commit_reviews(
            "operator:local",
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .reviews
        .into_iter()
        .find(|r| r.request_id == first.message_id)
        .unwrap();
    assert_eq!(&review, recorded);
}

async fn close_project_with_pending_review(
    store: &Store,
    host: &HostAuthority,
    pool: &sqlx::AnyPool,
    reviews: &AcceptedReviews,
) {
    let AcceptedReviews {
        first,
        second,
        continuation,
        ..
    } = reviews;
    let second_id: String = sqlx::query_scalar(
        "SELECT DISTINCT admitted_run_id FROM supertag_v2_session_inputs WHERE tag_id='second' AND kind=4 AND admitted_run_id IS NOT NULL",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let second_attempt = start(store, host, &second_id).await;
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(host, &second_attempt),
                &response(&first.message_id)
            )
            .await,
        Err(StoreError::PermissionDenied) | Err(StoreError::NotFound(_))
    ));
    store
        .cancel_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: "goal".into(),
                operation_id: "close".into(),
                reason: "Stop".into(),
            },
        )
        .await
        .unwrap();
    let closed_verdict = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &second_attempt),
            &response(&second.message_id),
        )
        .await
        .unwrap()
        .review
        .unwrap();
    assert!(
        closed_verdict.verdict.is_some(),
        "closure retains the attributable audit verdict"
    );
    store.sweep_commit_reviews().await.unwrap();
    let notices: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_project_notices WHERE notice_key=$1")
            .bind(format!("review:{}", second.message_id))
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        notices, 0,
        "closed Projects are not restarted by reviewer replies"
    );
    assert_eq!(
        store
            .get_run(&continuation.latest_run_id)
            .await
            .unwrap()
            .state(),
        RunState::Cancelled
    );
    finish(store, host, &second_attempt, None).await;
}

async fn approve_no_op_verdict(
    store: &Store,
    host: &HostAuthority,
    pool: &sqlx::AnyPool,
    no_op_review: &TagMessage,
) {
    let gated_id: String = sqlx::query_scalar(
        "SELECT DISTINCT admitted_run_id FROM supertag_v2_session_inputs WHERE tag_id='gated' AND kind=4 AND admitted_run_id IS NOT NULL",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let gated = start(store, host, &gated_id).await;
    let patch = store
        .get_review_artifact(
            host,
            &GetReviewArtifactRequest {
                attempt: Some(gated.clone()),
                review_id: no_op_review.message_id.clone(),
            },
        )
        .await
        .unwrap();
    assert!(!patch.committed);
    assert_eq!(
        patch.patch.as_ref().unwrap().byte_length,
        0,
        "a no-op delivery honestly retains an empty patch"
    );
    let gated_input = response(&no_op_review.message_id);
    let pending = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &gated),
            &gated_input,
        )
        .await
        .unwrap();
    assert!(pending.review.is_none());
    let approval = pending.approval.unwrap();
    let stored = store
        .list_project_commit_reviews(
            "operator:local",
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .reviews;
    assert!(
        stored
            .iter()
            .find(|r| r.request_id == no_op_review.message_id)
            .unwrap()
            .verdict
            .is_none()
    );
    store
        .finish_run(
            host,
            &FinishRunRequest {
                run_id: gated.run_id.clone(),
                attempt_id: gated.attempt_id.clone(),
                lease_token: gated.lease_token.clone(),
                result: "Waiting for verdict approval".into(),
                succeeded: true,
                waiting_approval_ids: vec![approval.approval_id.clone()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let decided = store
        .decide_approval(
            OPERATOR,
            &DecideApprovalRequest {
                approval_id: approval.approval_id,
                operation_id: "approve-verdict".into(),
                approve: true,
                scope: ApprovalScope::Once.into(),
                reason: "Inspected exact response".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let continued = start(store, host, decided.continuation_run_id.as_ref().unwrap()).await;
    assert_eq!(
        store
            .get_review_artifact(
                host,
                &GetReviewArtifactRequest {
                    attempt: Some(continued.clone()),
                    review_id: no_op_review.message_id.clone()
                }
            )
            .await
            .unwrap(),
        patch
    );
    let gated_input = response(&no_op_review.message_id);
    let approved = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &continued),
            &gated_input,
        )
        .await
        .unwrap()
        .review
        .unwrap();
    assert_eq!(approved.verdict.as_ref().unwrap().run_id, continued.run_id);
    let duplicate = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &continued),
            &SendAttemptTagMessageRequest {
                artifact_ids: vec![],
                operation_id: "duplicate-verdict".into(),
                ..gated_input
            },
        )
        .await
        .unwrap();
    assert!(duplicate.duplicate);
    assert_eq!(duplicate.review.unwrap(), approved);
    finish(store, host, &continued, None).await;
}

async fn unrelated_reviewer_authority(
    store: &Store,
    host: &HostAuthority,
    first: &TagMessage,
    recorded: &CommitReview,
) {
    let unrelated = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "reviewer".into(),
                session_id: "unrelated".into(),
                operation_id: "unrelated".into(),
                prompt: "Other work".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let unrelated = start(store, host, &unrelated.run_id).await;
    assert!(matches!(
        store
            .get_review_artifact(
                host,
                &GetReviewArtifactRequest {
                    attempt: Some(unrelated.clone()),
                    review_id: first.message_id.clone()
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let correlated = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &unrelated),
            &response(&first.message_id),
        )
        .await
        .unwrap();
    assert!(correlated.duplicate);
    assert_eq!(
        &correlated.review.unwrap(),
        recorded,
        "another authorized reviewer root may repeat the correlated verdict without changing its original attribution"
    );
    store.cancel_run(&unrelated.run_id).await.unwrap();
    assert!(matches!(
        store
            .get_review_artifact(
                host,
                &GetReviewArtifactRequest {
                    attempt: Some(unrelated),
                    review_id: first.message_id.clone()
                }
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
}

async fn bounded_review_history(store: &Store, pool: &sqlx::AnyPool, first: &TagMessage) {
    // A history page must fit the transport even when every maximum-length
    // UTF-16 summary uses three-byte UTF-8 characters. Populate audit-only rows
    // after closure to exercise the projection without scheduling fixture work.
    let summary = "界".repeat(8_000);
    let mut tx = pool.begin().await.unwrap();
    for i in 0..60 {
        let id = format!("page-{i}");
        // Audit-only copies of the request message, at seqs past the conversation's own.
        sqlx::query("INSERT INTO supertag_v2_messages (conversation_id,seq,message_id,sender_kind,sender_id,kind,text,hops,source_run_id,origin_run_id,project_id,created_at_ms) SELECT conversation_id,$2,$1,sender_kind,sender_id,kind,text,hops,source_run_id,origin_run_id,project_id,created_at_ms FROM supertag_v2_messages WHERE message_id=$3")
            .bind(&id).bind(10_000_i64+i).bind(&first.message_id).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO supertag_v2_commit_reviews (request_id,project_id,requester_tag_id,reviewer_tag_id,source_run_id,workspace_id,commit_sha,delivery,requested_at_ms,created_order,decision,summary,verdict_run_id,recorded_at_ms) SELECT $1,project_id,requester_tag_id,reviewer_tag_id,source_run_id,workspace_id,commit_sha,delivery,requested_at_ms,$2,decision,$3,verdict_run_id,recorded_at_ms FROM supertag_v2_commit_reviews WHERE request_id=$4")
            .bind(id).bind(10_000_i64+i).bind(&summary).bind(&first.message_id).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut cursor = 0;
    loop {
        let page = store
            .list_project_commit_reviews(
                "operator:local",
                &ListProjectCommitReviewsRequest {
                    project_id: "goal".into(),
                    limit: 100,
                    before_order: cursor,
                },
            )
            .await
            .unwrap();
        assert!(page.encoded_len() <= supertag_protocol::MAX_MESSAGE_BYTES);
        if cursor == 0 {
            assert_ne!(
                page.next_before_order, 0,
                "byte limit must page this result"
            );
        }
        for review in page.reviews {
            assert!(seen.insert(review.request_id));
        }
        cursor = page.next_before_order;
        if cursor == 0 {
            break;
        }
    }
    assert_eq!(seen.len(), 63);
}
async fn gated_request_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    let host = support::register_host(&store, "scoped-review-host").await;
    let (child_a, inbox) = prepare_gated_reports(&store, &host, &clock).await;
    let sent = approve_scoped_request(&store, &host, &child_a, &inbox).await;
    record_separate_root_verdict(&store, &host, &clock, sent).await;
    store.close().await;
}

async fn prepare_gated_reports(
    store: &Store,
    host: &HostAuthority,
    clock: &Arc<AtomicI64>,
) -> (WorkSession, InspectAttemptRequest) {
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "scoped-owner".into(),
            instructions: "Only review this child".into(),
            allowed_actions: vec!["files:read".into(), "mailbox:send".into()],
            workspace: Some(WorkspaceSpec {
                base_ref: String::new(),
                mcp_servers: vec![],
                mounts: vec![],
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                remote: None,
                merge_commit: String::new(),
                author_name: String::new(),
                author_email: String::new(),
                co_author: String::new(),
                references: vec![],
            }),
            approval_rules: vec![ApprovalRule {
                action: "mailbox:send".into(),
                operator_ids: vec!["reviews".into()],
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    store
        .put_tag("scoped-reviewer", "Review", vec![])
        .await
        .unwrap();
    store
        .change_mailbox_grant(
            OPERATOR,
            &ChangeMailboxGrantRequest {
                operation_id: "scoped-route".into(),
                sender_tag_id: "scoped-owner".into(),
                recipient_tag_id: "scoped-reviewer".into(),
                granted: true,
            },
        )
        .await
        .unwrap();
    let project = store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "scoped-goal".into(),
                project_id: "scoped-goal".into(),
                owner_tag_id: "scoped-owner".into(),
                outcome: "Review each child".into(),
                ongoing: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let owner = start(store, host, &project.starting_run_id).await;
    let mut children = vec![];
    for id in ["a", "b"] {
        children.push(
            store
                .start_work_session(
                    &supertag_control_plane::AttemptAccess::new(host, &owner),
                    &StartWorkSessionRequest {
                        operation_id: format!("scoped-child-{id}"),
                        title: id.into(),
                        instruction: "Inspect the fixture".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap(),
        );
    }
    finish(store, host, &owner, Some(BASE)).await;
    let other_host = support::register_host(store, "scoped-other-host").await;
    let child_a_attempt = start(store, host, &children[0].latest_run_id).await;
    let child_b_attempt = start(store, &other_host, &children[1].latest_run_id).await;
    finish(store, &other_host, &child_b_attempt, Some(BASE)).await;
    finish(store, host, &child_a_attempt, Some(HEAD)).await;
    let child_a = store
        .get_work_session(OPERATOR, &children[0].work_session_id)
        .await
        .unwrap();
    let child_b = store
        .get_work_session(OPERATOR, &children[1].work_session_id)
        .await
        .unwrap();
    let report_b = start(store, host, child_b.report_run_id.as_ref().unwrap()).await;
    finish(store, host, &report_b, Some(BASE)).await;
    let report = start(store, host, child_a.report_run_id.as_ref().unwrap()).await;
    let inbox = inbox_turn(store, host, clock, &report, "scoped-owner").await;
    finish(store, host, &report, Some(BASE)).await;
    (child_a, inbox)
}

async fn approve_scoped_request(
    store: &Store,
    host: &HostAuthority,
    child_a: &WorkSession,
    report: &InspectAttemptRequest,
) -> TagMessage {
    let original_report_run = store.get_run(&report.run_id).await.unwrap();
    let pending = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, report),
            &request("gated-request", "scoped-reviewer", HEAD),
        )
        .await
        .unwrap();
    assert!(pending.message.is_none());
    let approval = pending.approval.unwrap();
    finish_waiting(
        store,
        host,
        report,
        Some(BASE),
        vec![approval.approval_id.clone()],
    )
    .await;
    // The approved request continues in the inbox Session.
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "scoped-owner".into(),
            instructions: "Changed future owner instructions".into(),
            allowed_actions: vec![
                "files:read".into(),
                "mailbox:send".into(),
                "files:write".into(),
            ],
            workspace: Some(WorkspaceSpec {
                base_ref: String::new(),
                mcp_servers: vec![],
                mounts: vec![],
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                remote: None,
                merge_commit: String::new(),
                author_name: String::new(),
                author_email: String::new(),
                co_author: String::new(),
                references: vec![],
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    let approved = store
        .decide_approval(
            OPERATOR,
            &DecideApprovalRequest {
                approval_id: approval.approval_id,
                operation_id: "approve-request".into(),
                approve: true,
                scope: ApprovalScope::Once.into(),
                reason: "Approve only this exact request".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let continued = start(store, host, approved.continuation_run_id.as_ref().unwrap()).await;
    let run = store.get_run(&continued.run_id).await.unwrap();
    assert_eq!(run.session_id, original_report_run.session_id);
    let sent = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &continued),
            &request("approved-inherited-child", "scoped-reviewer", HEAD),
        )
        .await
        .unwrap()
        .message
        .unwrap();
    assert_eq!(
        sent.review.as_ref().unwrap().source_run_id,
        child_a.latest_run_id
    );
    finish(store, host, &continued, Some(BASE)).await;
    sent
}

async fn record_separate_root_verdict(
    store: &Store,
    host: &HostAuthority,
    clock: &Arc<AtomicI64>,
    sent: TagMessage,
) {
    wake_reviewers(store, clock).await;
    let claim = store
        .claim_run_with_workspaces(host, "scoped-reviewer", &["repo".into()])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.run.as_ref().unwrap().tag_id, "scoped-reviewer");
    let reviewer = InspectAttemptRequest {
        run_id: claim.run.unwrap().run_id,
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: reviewer.run_id.clone(),
                attempt_id: reviewer.attempt_id.clone(),
                lease_token: reviewer.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    finish(store, host, &reviewer, None).await;
    store
        .cancel_project(
            OPERATOR,
            &ProjectActionRequest {
                project_id: "scoped-goal".into(),
                operation_id: "close-scoped-goal".into(),
                reason: "Fixture complete".into(),
            },
        )
        .await
        .unwrap();
    store
        .put_tag(
            "scoped-reviewer",
            "Record the already inspected review",
            vec!["mailbox:send".into()],
        )
        .await
        .unwrap();
    store
        .change_mailbox_grant(
            OPERATOR,
            &ChangeMailboxGrantRequest {
                operation_id: "scoped-reverse-route".into(),
                sender_tag_id: "scoped-reviewer".into(),
                recipient_tag_id: "scoped-owner".into(),
                granted: true,
            },
        )
        .await
        .unwrap();
    let root = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                output_policy: None,
                execution_limits: None,
                tag_id: "scoped-reviewer".into(),
                session_id: "separate-review-session".into(),
                operation_id: "separate-review-session".into(),
                prompt: "Record the verdict from the review".into(),
                input_artifacts: vec![],
            },
        )
        .await
        .unwrap();
    let root = start(store, host, &root.run_id).await;
    assert!(matches!(
        store
            .get_review_artifact(
                host,
                &GetReviewArtifactRequest {
                    attempt: Some(root.clone()),
                    review_id: sent.message_id.clone()
                }
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let verdict = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(host, &root),
            &SendAttemptTagMessageRequest {
                artifact_ids: vec![],
                kind: 0,
                operation_id: "separate-root-verdict".into(),
                recipient_tag_id: "scoped-owner".into(),
                text: "Approved based on the inspected commit".into(),
                review: Some(CommitReviewSubmission {
                    kind: Some(commit_review_submission::Kind::Response(
                        CommitReviewResponse {
                            request_id: sent.message_id,
                            verdict: CommitReviewDecision::Approved.into(),
                        },
                    )),
                }),
                recipient_project_id: String::new(),
                reply_to: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(!verdict.duplicate);
    assert_eq!(verdict.review.unwrap().verdict.unwrap().run_id, root.run_id);
    finish(store, host, &root, None).await;
}

async fn failed_request_retry_contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let store = open(url, &clock).await;
    let host = support::register_host(&store, "retry-host").await;
    let delivered = deliver_children(&store, &host).await;
    let child = store
        .get_work_session(OPERATOR, &delivered.child.work_session_id)
        .await
        .unwrap();
    let report = start(&store, &host, child.report_run_id.as_ref().unwrap()).await;
    let inbox = inbox_turn(&store, &host, &clock, &report, "owner").await;
    let access = supertag_control_plane::AttemptAccess::new(&host, &inbox);
    let first = store
        .send_attempt_tag_message(&access, &request("failed-first", "reviewer", HEAD))
        .await
        .unwrap()
        .message
        .unwrap();
    assert!(matches!(
        store
            .send_attempt_tag_message(&access, &request("premature-retry", "reviewer", HEAD))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    wake_reviewers(&store, &clock).await;
    let reviewer = next_attempt(&store, &host).await;
    let mut invalid = response(&first.message_id);
    invalid.reply_to = first.message_id.clone();
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &supertag_control_plane::AttemptAccess::new(&host, &reviewer),
                &invalid
            )
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    store
        .finish_run(
            &host,
            &FinishRunRequest {
                run_id: reviewer.run_id.clone(),
                attempt_id: reviewer.attempt_id.clone(),
                lease_token: reviewer.lease_token.clone(),
                result: "Invalid replyTo and review".into(),
                succeeded: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let failed_reviewer_run_id = reviewer.run_id.clone();
    let blocker = |operation: &str| CompleteProjectRequest {
        project_id: "goal".into(),
        operation_id: operation.into(),
        summary: "Reviewed".into(),
        ..Default::default()
    };
    assert!(matches!(
        store.complete_project(OPERATOR, &blocker("failed-without-retry")).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("pending commit review")
    ));
    let stale = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(&host, &reviewer),
            &response(&first.message_id),
        )
        .await;
    assert!(
        matches!(stale, Err(StoreError::FailedPrecondition(_))),
        "{stale:?}"
    );
    let retry = store
        .send_attempt_tag_message(&access, &request("fresh-retry", "reviewer", HEAD))
        .await
        .unwrap()
        .message
        .unwrap();
    assert_ne!(first.message_id, retry.message_id);
    let history = store
        .list_project_commit_reviews(
            OPERATOR,
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .reviews;
    assert_eq!(history.len(), 2);
    assert!(history.iter().all(|r| r.verdict.is_none()));
    finish(&store, &host, &report, Some(BASE)).await;
    let unchanged = store
        .get_work_session(OPERATOR, &delivered.no_op_child.work_session_id)
        .await
        .unwrap();
    let unchanged_report = start(&store, &host, unchanged.report_run_id.as_ref().unwrap()).await;
    finish(&store, &host, &unchanged_report, Some(BASE)).await;
    assert!(matches!(
        store.complete_project(OPERATOR, &blocker("retry-pending")).await,
        Err(StoreError::FailedPrecondition(message)) if message.contains("pending commit review")
    ));
    wake_reviewers(&store, &clock).await;
    let reviewer = next_attempt(&store, &host).await;
    assert_eq!(
        store.get_run(&reviewer.run_id).await.unwrap().tag_id,
        "reviewer"
    );
    assert_eq!(
        store.get_run(&reviewer.run_id).await.unwrap().state(),
        RunState::Running
    );
    // The Mailbox may have multiple bound inputs spanning the same message.
    // A later failed Run must not replace the first bound turn as its owner.
    let pool = sqlx::AnyPool::connect(url).await.unwrap();
    let inserted = sqlx::query("INSERT INTO supertag_v2_session_inputs (input_id,tag_id,session_id,position,kind,source_key,requester,audience,admitted_run_id,run_id,bound_at_ms,created_at_ms,conversation_id,reasons,priority,first_seq,last_seq,through_seq,hops) SELECT $1,i.tag_id,i.session_id,(SELECT MAX(position)+1000000 FROM supertag_v2_session_inputs),i.kind,$2,i.requester,i.audience,i.admitted_run_id,$3,i.bound_at_ms+1,i.created_at_ms,i.conversation_id,i.reasons,i.priority,i.first_seq,i.last_seq,i.through_seq,i.hops FROM supertag_v2_session_inputs i JOIN supertag_v2_messages m ON m.conversation_id=i.conversation_id AND m.seq BETWEEN i.first_seq AND i.through_seq WHERE m.message_id=$4 AND i.run_id=$5 ORDER BY i.bound_at_ms,i.position LIMIT 1")
        .bind(Uuid::new_v4().to_string()).bind(Uuid::new_v4().to_string())
        .bind(&failed_reviewer_run_id).bind(&retry.message_id).bind(&reviewer.run_id)
        .execute(&pool).await.unwrap();
    assert_eq!(inserted.rows_affected(), 1);
    assert!(matches!(
        store
            .send_attempt_tag_message(
                &access,
                &request("later-failed-duplicate", "reviewer", HEAD)
            )
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let stale = store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(&host, &reviewer),
            &response(&first.message_id),
        )
        .await;
    assert!(
        matches!(stale, Err(StoreError::FailedPrecondition(_))),
        "{stale:?}"
    );
    store
        .send_attempt_tag_message(
            &supertag_control_plane::AttemptAccess::new(&host, &reviewer),
            &response(&retry.message_id),
        )
        .await
        .unwrap();
    let notice: Option<String> = sqlx::query_scalar(
        "SELECT notice_run_id FROM supertag_v2_commit_reviews WHERE request_id=$1",
    )
    .bind(&retry.message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(notice.is_none());
    assert!(matches!(
        store
            .send_attempt_tag_message(&access, &request("verdict-recorded", "reviewer", HEAD))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    finish(&store, &host, &reviewer, None).await;
    store.sweep_commit_reviews().await.unwrap();
    let notice: Option<String> = sqlx::query_scalar(
        "SELECT notice_run_id FROM supertag_v2_commit_reviews WHERE request_id=$1",
    )
    .bind(&retry.message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(notice.is_some());
    assert!(matches!(
        store
            .send_attempt_tag_message(&access, &request("verdict-noticed", "reviewer", HEAD))
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    finish(&store, &host, &inbox, Some(BASE)).await;
    pool.close().await;
    let history = store
        .list_project_commit_reviews(
            OPERATOR,
            &ListProjectCommitReviewsRequest {
                project_id: "goal".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .reviews;
    assert_eq!(history.len(), 2);
    assert!(
        history
            .iter()
            .find(|r| r.request_id == first.message_id)
            .unwrap()
            .verdict
            .is_none()
    );
    assert!(
        history
            .iter()
            .find(|r| r.request_id == retry.message_id)
            .unwrap()
            .verdict
            .is_some()
    );
    assert!(
        matches!(
            store.complete_project(OPERATOR, &blocker("retry-settled")).await,
            Err(StoreError::FailedPrecondition(message)) if !message.contains("pending commit review")
        ) || store.get_project(OPERATOR, "goal").await.unwrap().status()
            == ProjectStatus::Completed
    );
    store.close().await;
}

async fn next_attempt(store: &Store, host: &HostAuthority) -> InspectAttemptRequest {
    let assignment = store
        .claim_run_with_workspaces(host, &Uuid::new_v4().to_string(), &["repo".into()])
        .await
        .unwrap()
        .unwrap();
    let run = assignment.run.unwrap();
    let attempt = InspectAttemptRequest {
        run_id: run.run_id,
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

#[tokio::test]
async fn sqlite_failed_commit_review_retry() {
    let dir = tempfile::tempdir().unwrap();
    failed_request_retry_contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("retry.db").display()
    ))
    .await;
}
#[tokio::test]
async fn sqlite_commit_reviews() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reviews.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_failed_commit_review_retry() {
    let admin_url = std::fs::read_to_string(
        std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("URL file"),
    )
    .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let db = format!("supertag_review_retry_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {db}").as_str())
        .await
        .unwrap();
    url.set_path(&db);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(
                async move { failed_request_retry_contract(url.as_str()).await },
            )
            .await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {db} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL"]
async fn postgres_commit_reviews() {
    let admin_url = std::fs::read_to_string(
        std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("URL file"),
    )
    .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let db = format!("supertag_reviews_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {db}").as_str())
        .await
        .unwrap();
    url.set_path(&db);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {db} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
