//! A Tag finds its own delivered work. Delivery replaces the commits a turn makes in its
//! checkout with one new commit on the Session's branch, so a commit ID the Tag quoted may not
//! exist: the Project's report records the delivered commit and branch, `read_project` names
//! them, and every later root turn's portfolio lists them with their state. The Project's own
//! later turns start from its delivered commit; an unrelated Session still starts from the
//! Workspace's ref.
mod support;

use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::{session_branch, v2::*};
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const BASE: &str = "1111111111111111111111111111111111111111";
/// The commit delivery made.
const HEAD: &str = "2222222222222222222222222222222222222222";
/// The commit the harness made in its checkout and quoted; delivery replaced it.
const QUOTED: &str = "72f9c1e";

async fn start(store: &Store, host: &HostAuthority, expected: &str) -> InspectAttemptRequest {
    let assignment = store
        .claim_run_with_workspaces(host, &Uuid::new_v4().to_string(), &["repo".into()])
        .await
        .unwrap()
        .expect("expected Run");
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

/// Finishes the Attempt with a delivery whose head is `head`, from wherever its Session starts.
async fn deliver(
    store: &Store,
    host: &HostAuthority,
    attempt: &InspectAttemptRequest,
    head: &str,
    result: &str,
    signal: ProjectSignal,
) {
    let start = store
        .get_workspace_continuation(host, attempt)
        .await
        .unwrap()
        .map_or(BASE.to_owned(), |prior| prior.head_commit);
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
            start_commit: start.clone(),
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
                workspace_delivery: delivery.delivery,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

/// The SuperTag context a turn's harness shows: the portfolio, then where its changes go.
async fn portfolio(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) -> String {
    let caps = store
        .attempt_capabilities(&AttemptAccess::new(host, attempt))
        .await
        .unwrap();
    format!("{}\n{}", caps.tag_portfolio, caps.delivery_note)
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_tag_with_workspace(
            "owner",
            "Fix what you are asked to",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let host = support::register_host(&store, "delivered-host").await;
    let project = store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "fix".into(),
                project_id: "fix".into(),
                owner_tag_id: "owner".into(),
                outcome: "Fix slugify for accented input".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let project_branch = session_branch("owner", &project.session_id);

    // The Project's first turn delivers; it is told its branch before it reports.
    let first = start(&store, &host, &project.starting_run_id).await;
    let told = portfolio(&store, &host, &first).await;
    assert!(
        told.contains(&format!(
            "as one new commit on this Session's branch, {project_branch}"
        )) && told.contains("name this branch, not a commit ID"),
        "{told}"
    );
    assert!(!told.contains("Delivered work:"), "{told}");
    deliver(
        &store,
        &host,
        &first,
        HEAD,
        "Slugify handles accents; started.",
        ProjectSignal::Progress,
    )
    .await;

    // Its next turn continues from the delivered commit and sees it as its own.
    let wake: String = {
        let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
        let run = sqlx::query_scalar(
            "SELECT run_id FROM supertag_v2_runs WHERE session_id=$1 AND run_id<>$2 AND state=1",
        )
        .bind(&project.session_id)
        .bind(&project.starting_run_id)
        .fetch_one(&mut database)
        .await
        .unwrap();
        database.close().await.unwrap();
        run
    };
    let second = start(&store, &host, &wake).await;
    assert_eq!(
        store
            .get_workspace_continuation(&host, &second)
            .await
            .unwrap()
            .unwrap()
            .head_commit,
        HEAD
    );
    let own = portfolio(&store, &host, &second).await;
    assert!(
        own.contains(&format!(
            "- Project fix [working] (this Session): branch {project_branch}, commit {HEAD} in Workspace repo"
        )),
        "{own}"
    );
    // The turn quotes the commit its checkout made, which delivery replaced; the report records
    // the delivered commit and branch beside it.
    deliver(
        &store,
        &host,
        &second,
        HEAD,
        &format!("Fixed slugify in {QUOTED}; tests pass."),
        ProjectSignal::ReadyForReview,
    )
    .await;
    let reported = store.get_project(OPERATOR, "fix").await.unwrap();
    assert_eq!(
        reported.completion_summary.as_deref(),
        Some(
            format!(
                "Fixed slugify in {QUOTED}; tests pass.\n\nDelivered by SuperTag as commit {HEAD} on branch {project_branch}."
            )
            .as_str()
        )
    );

    // A later, unrelated Session starts from the Workspace's ref, not the Project's branch, and
    // sees the delivered work, its branch and its state.
    let chat = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: "owner".into(),
                session_id: "chat".into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Did the slugify fix land?".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let later = start(&store, &host, &chat.run_id).await;
    assert!(
        store
            .get_workspace_continuation(&host, &later)
            .await
            .unwrap()
            .is_none()
    );
    let seen = portfolio(&store, &host, &later).await;
    assert!(
        seen.contains("Delivered work:")
            && seen.contains("a commit ID from a checkout or an earlier turn may not exist")
            && seen.contains(&format!(
                "- Project fix [ready_for_review]: branch {project_branch}, commit {HEAD} in Workspace repo, delivered "
            ))
            && seen.contains(&format!(
                "this Session's branch, {}",
                session_branch("owner", "chat")
            )),
        "{seen}"
    );
    assert!(!seen.contains(QUOTED), "{seen}");
    let read = store
        .read_tag_project(
            &AttemptAccess::new(&host, &later),
            &ReadTagProjectRequest {
                project_id: Some("fix".into()),
            },
        )
        .await
        .unwrap();
    let delivery = read.sessions[0].delivery.as_ref().expect("a delivery");
    assert_eq!(
        (delivery.head_commit.as_str(), delivery.branch.as_str()),
        (HEAD, project_branch.as_str())
    );
    assert!(read.sessions[0].failure.is_none());
    deliver(
        &store,
        &host,
        &later,
        BASE,
        &format!("Yes: commit {HEAD} on {project_branch}."),
        ProjectSignal::Progress,
    )
    .await;

    // A Session whose deliveries changed nothing is not listed as delivered work.
    let next = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: "owner".into(),
                session_id: "chat".into(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Thanks".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let after = start(&store, &host, &next.run_id).await;
    let listed = portfolio(&store, &host, &after).await;
    assert!(!listed.contains("- Session chat"), "{listed}");

    // A Work Session reads no portfolio, but it is still told its own branch, so it reports where
    // its work went rather than the branch its checkout shows.
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &after),
            &StartWorkSessionRequest {
                operation_id: "work".into(),
                title: "Prove the lemma".into(),
                instruction: "Prove the lemma".into(),
                harness: None,
            },
        )
        .await
        .unwrap();
    deliver(
        &store,
        &host,
        &after,
        BASE,
        "Started",
        ProjectSignal::Progress,
    )
    .await;
    let child = start(&store, &host, &work.latest_run_id).await;
    let caps = store
        .attempt_capabilities(&AttemptAccess::new(&host, &child))
        .await
        .unwrap();
    assert!(caps.tag_portfolio.is_empty(), "{}", caps.tag_portfolio);
    assert!(
        caps.delivery_note.contains(&format!(
            "this Session's branch, {}",
            session_branch("owner", &work.work_session_id)
        )),
        "{}",
        caps.delivery_note
    );
    // The host's record credits what it delivered, the Work Session's delivery among them.
    deliver(
        &store,
        &host,
        &child,
        HEAD,
        "Proved it",
        ProjectSignal::Progress,
    )
    .await;
    let contribution = store
        .get_host("delivered-host")
        .await
        .unwrap()
        .contribution
        .expect("GetHost reports the contribution");
    assert_eq!(contribution.work_session_deliveries, 1, "{contribution:?}");
    assert!(contribution.deliveries > 1 && contribution.last_delivered_at_ms.is_some());
    assert_eq!(contribution.landed, 0);
    store.close().await;
}

/// The same commit can be delivered by two Projects. Each view must use the review attached to
/// its own Project and source Run, even when the other review is newer.
async fn review_status_views(url: &str) {
    let store = Store::open(url).await.unwrap();
    store
        .put_tag_with_workspace(
            "owner",
            "Deliver",
            vec!["files:read".into()],
            Some(WorkspaceSpec {
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    store.put_tag("reviewer", "Review", vec![]).await.unwrap();
    store.put_tag("reviewer-b", "Review", vec![]).await.unwrap();
    let host = support::register_host(&store, "status-host").await;
    let mut projects = Vec::new();
    for id in ["pending", "approved"] {
        let project = store
            .create_project(
                OPERATOR,
                &CreateProjectRequest {
                    operation_id: id.into(),
                    project_id: id.into(),
                    owner_tag_id: "owner".into(),
                    outcome: format!("Deliver {id}"),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let attempt = start(&store, &host, &project.starting_run_id).await;
        deliver(
            &store,
            &host,
            &attempt,
            HEAD,
            "Delivered",
            ProjectSignal::ReadyForReview,
        )
        .await;
        projects.push(project);
    }
    // These rows model two accepted reviews. Request routing is covered separately; the view
    // contract starts at the durable review records and exercises both public projections.
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let conversation = "review-status-conversation";
    sqlx::query("INSERT INTO supertag_v2_conversations (conversation_id,kind,direct_key,next_seq,created_at_ms) VALUES ($1,1,$2,3,1)")
        .bind(conversation).bind("t:owner\nt:reviewer").execute(&mut database).await.unwrap();
    for (index, project) in projects.iter().enumerate() {
        let message_id = format!("review-status-{index}");
        sqlx::query("INSERT INTO supertag_v2_messages (conversation_id,seq,message_id,sender_kind,sender_id,kind,text,created_at_ms) VALUES ($1,$2,$3,1,'owner',6,'Review fixture',1)")
            .bind(conversation).bind((index + 1) as i64).bind(&message_id).execute(&mut database).await.unwrap();
        let decided = index == 1;
        sqlx::query("INSERT INTO supertag_v2_commit_reviews (request_id,project_id,requester_tag_id,reviewer_tag_id,source_run_id,workspace_id,commit_sha,delivery,requested_at_ms,created_order,decision,summary,verdict_run_id,recorded_at_ms) VALUES ($1,$2,'owner','reviewer',$3,'repo',$4,$5,1,$6,$7,$8,$9,$10)")
            .bind(&message_id).bind(&project.project_id).bind(&project.starting_run_id)
            .bind(HEAD).bind(Vec::<u8>::new()).bind((index + 1) as i64)
            .bind(if decided { Some(CommitReviewDecision::Approved as i64) } else { None })
            .bind(if decided { Some("Approved") } else { None })
            .bind(if decided { Some(project.starting_run_id.as_str()) } else { None })
            .bind(if decided { Some(2_i64) } else { None })
            .execute(&mut database).await.unwrap();
    }
    // A newer approval from another reviewer cannot hide the unresolved request on this
    // Project's exact delivery.
    sqlx::query("INSERT INTO supertag_v2_conversations (conversation_id,kind,direct_key,next_seq,created_at_ms) VALUES ('review-status-second',1,'t:owner\nt:reviewer-b',2,1)")
        .execute(&mut database).await.unwrap();
    sqlx::query("INSERT INTO supertag_v2_messages (conversation_id,seq,message_id,sender_kind,sender_id,kind,text,created_at_ms) VALUES ('review-status-second',1,'review-status-second-request',1,'owner',6,'Review fixture',1)")
        .execute(&mut database).await.unwrap();
    sqlx::query("INSERT INTO supertag_v2_commit_reviews (request_id,project_id,requester_tag_id,reviewer_tag_id,source_run_id,workspace_id,commit_sha,delivery,requested_at_ms,created_order,decision,summary,verdict_run_id,recorded_at_ms) VALUES ('review-status-second-request',$1,'owner','reviewer-b',$2,'repo',$3,$4,1,3,$5,'Approved',$2,2)")
        .bind(&projects[0].project_id).bind(&projects[0].starting_run_id)
        .bind(HEAD).bind(Vec::<u8>::new()).bind(CommitReviewDecision::Approved as i64)
        .execute(&mut database).await.unwrap();
    database.close().await.unwrap();

    let pending = store
        .project_overview(
            OPERATOR,
            &GetProjectOverviewRequest {
                project_id: "pending".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(pending.sessions[0].stage(), ProjectSessionStage::InReview);
    let approved = store
        .project_overview(
            OPERATOR,
            &GetProjectOverviewRequest {
                project_id: "approved".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_ne!(approved.sessions[0].stage(), ProjectSessionStage::InReview);

    let chat = store
        .submit_run(
            OPERATOR,
            &SubmitRunRequest {
                tag_id: "owner".into(),
                session_id: "status-chat".into(),
                operation_id: "status-chat".into(),
                prompt: "Show deliveries".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let turn = start(&store, &host, &chat.run_id).await;
    let shown = portfolio(&store, &host, &turn).await;
    let pending_line = shown
        .lines()
        .find(|line| line.starts_with("- Project pending "))
        .unwrap();
    let approved_line = shown
        .lines()
        .find(|line| line.starts_with("- Project approved "))
        .unwrap();
    assert!(
        pending_line.contains("review requested from reviewer")
            && !pending_line.contains("approved by"),
        "{shown}"
    );
    assert!(
        approved_line.contains("approved by reviewer")
            && !approved_line.contains("review requested"),
        "{shown}"
    );
    store.close().await;
}

async fn review_request_routing(url: &str) {
    let clock = Arc::new(AtomicI64::new(1_900_000_000_000));
    let now = clock.clone();
    let store = Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst));
    store
        .put_tag_with_workspace(
            "owner",
            "Coordinate",
            vec!["files:read".into(), "mailbox:send".into()],
            Some(WorkspaceSpec {
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    store.put_tag("reviewer", "Review", vec![]).await.unwrap();
    store
        .change_mailbox_grant(
            OPERATOR,
            &ChangeMailboxGrantRequest {
                operation_id: "reviewer-grant".into(),
                sender_tag_id: "owner".into(),
                recipient_tag_id: "reviewer".into(),
                granted: true,
            },
        )
        .await
        .unwrap();
    let host = support::register_host(&store, "routing-host").await;
    let mut report = None;
    for id in ["route-a", "route-b"] {
        let project = store
            .create_project(
                OPERATOR,
                &CreateProjectRequest {
                    operation_id: id.into(),
                    project_id: id.into(),
                    owner_tag_id: "owner".into(),
                    outcome: format!("Review {id}"),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let owner = start(&store, &host, &project.starting_run_id).await;
        let child = store
            .start_work_session(
                &AttemptAccess::new(&host, &owner),
                &StartWorkSessionRequest {
                    operation_id: format!("child-{id}"),
                    title: "Build".into(),
                    instruction: "Deliver the same commit".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        deliver(
            &store,
            &host,
            &owner,
            BASE,
            "Delegated",
            ProjectSignal::Progress,
        )
        .await;
        let work = start(&store, &host, &child.latest_run_id).await;
        deliver(&store, &host, &work, HEAD, "Built", ProjectSignal::Progress).await;
        let report_id = store
            .get_work_session(OPERATOR, &child.work_session_id)
            .await
            .unwrap()
            .report_run_id
            .unwrap();
        let turn = start(&store, &host, &report_id).await;
        report.get_or_insert(turn);
    }
    let report = report.unwrap();
    store
        .ask_attempt_tag(
            &AttemptAccess::new(&host, &report),
            &AskAttemptTagRequest {
                operation_id: "ask-routing".into(),
                text: "Request a review".into(),
            },
        )
        .await
        .unwrap();
    clock.fetch_add(5_000, Ordering::SeqCst);
    store.sweep_mailbox().await.unwrap();
    let assignment = store
        .claim_run_with_workspaces(&host, "routing-inbox", &["repo".into()])
        .await
        .unwrap()
        .unwrap();
    let run = assignment.run.unwrap();
    assert_eq!(run.session_id, "inbox:owner");
    let inbox = InspectAttemptRequest {
        run_id: run.run_id,
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    store
        .start_run(
            &host,
            &StartRunRequest {
                run_id: inbox.run_id.clone(),
                attempt_id: inbox.attempt_id.clone(),
                lease_token: inbox.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    for (operation, sha, expected) in [
        ("ambiguous", HEAD, "multiple current verified deliveries"),
        (
            "unrelated",
            "3333333333333333333333333333333333333333",
            "not the current successful verified",
        ),
    ] {
        let result = store
            .send_attempt_tag_message(
                &AttemptAccess::new(&host, &inbox),
                &SendAttemptTagMessageRequest {
                    artifact_ids: vec![],
                    kind: 0,
                    operation_id: operation.into(),
                    recipient_tag_id: "reviewer".into(),
                    text: "Review".into(),
                    recipient_project_id: String::new(),
                    reply_to: String::new(),
                    review: Some(CommitReviewSubmission {
                        kind: Some(commit_review_submission::Kind::Commit(sha.into())),
                    }),
                },
            )
            .await;
        assert!(
            matches!(result, Err(StoreError::FailedPrecondition(ref reason)) if reason.contains(expected)),
            "{result:?}"
        );
    }
    let mut database = sqlx::AnyConnection::connect(url).await.unwrap();
    let recorded: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_commit_reviews")
        .fetch_one(&mut database)
        .await
        .unwrap();
    assert_eq!(recorded, 0, "rejected routes must not record a review");
    database.close().await.unwrap();
    store.close().await;
}

#[tokio::test]
async fn sqlite_delivered_work_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("delivered.db").display()
    ))
    .await;
    let status_dir = tempfile::tempdir().unwrap();
    review_status_views(&format!(
        "sqlite://{}?mode=rwc",
        status_dir.path().join("status.db").display()
    ))
    .await;
    let routing_dir = tempfile::tempdir().unwrap();
    review_request_routing(&format!(
        "sqlite://{}?mode=rwc",
        routing_dir.path().join("routing.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_delivered_work_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap();
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    for scenario in 0..3 {
        let name = format!("supertag_rust_delivered_{}", Uuid::new_v4().simple());
        admin
            .execute(format!("CREATE DATABASE {name}").as_str())
            .await
            .unwrap();
        url.set_path(&name);
        let test_url = url.to_string();
        let result = tokio::task::LocalSet::new()
            .run_until(async move {
                tokio::task::spawn_local(async move {
                    match scenario {
                        0 => contract(&test_url).await,
                        1 => review_status_views(&test_url).await,
                        _ => review_request_routing(&test_url).await,
                    }
                })
                .await
            })
            .await;
        admin
            .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
            .await
            .unwrap();
        result.unwrap();
    }
    admin.close().await.unwrap();
}
