//! A Tag that names no harness runs on any lane whose harness can run its Tasks: a Codex lane
//! leaves a reply-only Task to another, `placement explain` says why it waits when no lane can,
//! and the Tag may still choose its first harness after it has run.

mod support;

use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
const OP: &str = "operator:alice";
const CODEX_REASON: &str =
    "Codex requires admitted files:read, files:write, or commands:execute access";

/// Reports `host` ready with these harness lanes; a host with one harness names it directly.
async fn report(store: &Store, host: &HostAuthority, lanes: &[HarnessKind]) {
    let mut request = ReportHostRequest {
        sequence: 1,
        capacity: 2 * lanes.len() as u32,
        available_slots: 2 * lanes.len() as u32,
        readiness: HostReadiness::Ready.into(),
        ..Default::default()
    };
    match lanes {
        [lane] => {
            request.harness_kind = (*lane).into();
            request.execution_profile = Some(HarnessExecutionProfile::default());
        }
        _ => {
            request.harnesses = lanes
                .iter()
                .map(|lane| HostHarnessCapacity {
                    harness_kind: (*lane).into(),
                    execution_profile: Some(HarnessExecutionProfile::default()),
                    capacity: 2,
                    available_slots: 2,
                })
                .collect();
        }
    }
    store.report_host(host, &request).await.unwrap();
}

async fn submit(store: &Store, tag: &str, session: &str) -> String {
    store
        .submit_task(
            OP,
            &SubmitTaskRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                operation_id: format!("{tag}-{session}-{}", Uuid::new_v4()),
                prompt: "Say hello".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .task_id
}

async fn claim(store: &Store, host: &HostAuthority, lane: HarnessKind) -> Option<String> {
    store
        .claim_task_for_host(host, &Uuid::new_v4().to_string(), &[], lane)
        .await
        .unwrap()
        .map(|assignment| assignment.task.unwrap().task_id)
}

/// A reply-only Tag with no harness.
async fn reply_only(store: &Store, tag: &str) {
    store
        .put_tag(tag, "Reply to people", vec!["workstream:post".into()])
        .await
        .unwrap();
}

async fn open(directory: &tempfile::TempDir, name: &str) -> Store {
    Store::open(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join(name).display()
    ))
    .await
    .unwrap()
    .with_execution_clock(|| NOW)
}

#[tokio::test]
async fn codex_lane_leaves_reply_only_task_to_claude_code() {
    let directory = tempfile::tempdir().unwrap();
    let store = open(&directory, "lanes.db").await;
    let host = support::register_host(&store, "both").await;
    report(
        &store,
        &host,
        &[HarnessKind::ClaudeCode, HarnessKind::Codex],
    )
    .await;
    reply_only(&store, "personal").await;
    let first = submit(&store, "personal", "first").await;
    let second = submit(&store, "personal", "second").await;

    // The Codex lane cannot run a Task that may not read files, so it leaves both.
    assert_eq!(claim(&store, &host, HarnessKind::Codex).await, None);
    let explained = store.diagnose_task_placement(&first).await.unwrap();
    assert_eq!(
        (explained.requirement.as_str(), explained.summary.as_str()),
        ("", "")
    );
    assert_eq!(
        claim(&store, &host, HarnessKind::ClaudeCode).await,
        Some(first)
    );
    assert_eq!(claim(&store, &host, HarnessKind::Codex).await, None);
    assert_eq!(
        claim(&store, &host, HarnessKind::ClaudeCode).await,
        Some(second)
    );

    // A Tag that may read files runs on the Codex lane too.
    store
        .put_tag("reader", "Read the notes", vec!["files:read".into()])
        .await
        .unwrap();
    let read = submit(&store, "reader", "first").await;
    assert_eq!(claim(&store, &host, HarnessKind::Codex).await, Some(read));
    store.close().await;
}

#[tokio::test]
async fn reply_only_task_waits_with_only_a_codex_lane() {
    let directory = tempfile::tempdir().unwrap();
    let store = open(&directory, "codex.db").await;
    let host = support::register_host(&store, "codex").await;
    report(&store, &host, &[HarnessKind::Codex]).await;
    reply_only(&store, "personal").await;
    let task = submit(&store, "personal", "first").await;

    assert_eq!(claim(&store, &host, HarnessKind::Codex).await, None);
    let waiting = store.diagnose_task_placement(&task).await.unwrap();
    assert_eq!(waiting.requirement, "runtime-actions");
    assert_eq!(
        waiting.summary,
        format!(
            "Waiting: no eligible Worker Host runs a harness that can run this Task. {CODEX_REASON}"
        )
    );
    let [codex] = &waiting.hosts[..] else {
        panic!("{:?}", waiting.hosts)
    };
    assert_eq!(
        (codex.requirement.as_str(), codex.reason.as_str()),
        ("runtime-actions", CODEX_REASON)
    );

    // A Claude Code lane on another host takes it.
    let claude = support::register_host(&store, "claude").await;
    report(&store, &claude, &[HarnessKind::ClaudeCode]).await;
    assert_eq!(
        store
            .diagnose_task_placement(&task)
            .await
            .unwrap()
            .requirement,
        ""
    );
    assert_eq!(
        claim(&store, &claude, HarnessKind::ClaudeCode).await,
        Some(task)
    );
    store.close().await;
}

#[tokio::test]
async fn harnessless_tag_chooses_its_harness_after_it_has_run() {
    let directory = tempfile::tempdir().unwrap();
    let store = open(&directory, "choose.db").await;
    let host = support::register_host(&store, "both").await;
    report(
        &store,
        &host,
        &[HarnessKind::ClaudeCode, HarnessKind::Codex],
    )
    .await;
    reply_only(&store, "personal").await;
    let first = submit(&store, "personal", "inbox").await;
    assert_eq!(
        claim(&store, &host, HarnessKind::ClaudeCode).await,
        Some(first)
    );

    // The owner picks Claude Code after the Tag has run.
    let chosen = store
        .put_tag_configured(
            "personal",
            "Reply to people",
            vec!["workstream:post".into()],
            None,
            HarnessKind::ClaudeCode,
        )
        .await
        .unwrap();
    assert_eq!(chosen.harness_kind(), HarnessKind::ClaudeCode);
    // Its conversation continues on that harness.
    let next = submit(&store, "personal", "inbox").await;
    let next = store.get_task(&next).await.unwrap();
    assert_eq!(next.harness_kind(), HarnessKind::ClaudeCode);

    // After that it keeps its harness.
    let refused = store
        .put_tag_configured(
            "personal",
            "Reply to people",
            vec!["workstream:post".into()],
            None,
            HarnessKind::Codex,
        )
        .await;
    assert!(
        matches!(&refused, Err(StoreError::FailedPrecondition(reason))
            if reason == "Tag personal runs on claude-code, and a Tag keeps its harness. Create a new Tag for codex"),
        "{refused:?}"
    );
    store.close().await;
}
