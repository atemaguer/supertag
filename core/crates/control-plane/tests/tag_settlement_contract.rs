//! A Tag's settlement counts all of its unfinished work, including another operator's direct
//! conversation, which `ListRuns` leaves out.
mod support;

use sqlx::{AnyConnection, Connection};
use supertag_control_plane::{AttemptAccess, Store, StoreError};
use supertag_protocol::v2::*;

const ALICE: &str = "operator:alice";
const BOB: &str = "operator:bob";

async fn pending(store: &Store, tag: &str) -> u64 {
    store.tag_settlement(tag).await.unwrap().pending.unwrap()
}

async fn message(store: &Store, operator: &str, tag: &str) -> Run {
    store
        .send_message(
            operator,
            &SendMessageRequest {
                tag_id: tag.into(),
                operation_id: format!("{operator}-{tag}"),
                text: "Look into this".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .run
        .unwrap()
}

async fn visible(store: &Store, operator: &str) -> Vec<String> {
    let request = ListRunsRequest {
        tag_id: "shared".into(),
        limit: 100,
        ..Default::default()
    };
    let listed = store.list_runs(operator, &request).await.unwrap();
    listed.runs.into_iter().map(|run| run.run_id).collect()
}

async fn set_state(url: &str, run_id: &str, state: RunState, cleanup_pending: i64) {
    let mut database = AnyConnection::connect(url).await.unwrap();
    sqlx::query("UPDATE supertag_v2_runs SET state=$1, cleanup_pending=$2 WHERE run_id=$3")
        .bind(state as i64)
        .bind(cleanup_pending)
        .bind(run_id)
        .execute(&mut database)
        .await
        .unwrap();
    database.close().await.unwrap();
}

async fn every_principal(url: String) {
    let store = Store::open(&url).await.unwrap();
    let host = support::register_host(&store, "worker").await;
    for tag in ["shared", "other"] {
        store.put_tag(tag, "Work", vec![]).await.unwrap();
    }
    assert!(matches!(
        store.tag_settlement("typo").await,
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store.tag_settlement("").await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert_eq!(pending(&store, "shared").await, 0);

    // Neither operator lists the other's Run, and the settlement counts both.
    let alice = message(&store, ALICE, "shared").await;
    assert!(visible(&store, BOB).await.is_empty());
    assert_eq!(pending(&store, "shared").await, 1);
    let bob = message(&store, BOB, "shared").await;
    assert_eq!(visible(&store, ALICE).await, [alice.run_id.as_str()]);
    assert_eq!(visible(&store, BOB).await, [bob.run_id.as_str()]);
    assert_eq!(pending(&store, "shared").await, 2);

    // An open Work Session counts beside its own queued Run.
    let claim = store.claim_run(&host, "claim").await.unwrap().unwrap();
    assert_eq!(claim.run.unwrap().run_id, alice.run_id);
    store
        .start_run(
            &host,
            &StartRunRequest {
                run_id: alice.run_id.clone(),
                attempt_id: claim.attempt_id.clone(),
                lease_token: claim.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let attempt = InspectAttemptRequest {
        run_id: alice.run_id.clone(),
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    let work = store
        .start_work_session(
            &AttemptAccess::new(&host, &attempt),
            &StartWorkSessionRequest {
                operation_id: "start".into(),
                title: "Do part of it".into(),
                instruction: "Do this part".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(pending(&store, "shared").await, 4);
    set_state(&url, &work.latest_run_id, RunState::Succeeded, 0).await;
    assert_eq!(pending(&store, "shared").await, 3, "it is still open");
    store
        .close_work_session(
            ALICE,
            &CloseWorkSessionRequest {
                work_session_id: work.work_session_id,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(pending(&store, "shared").await, 2);

    // A cancelled Run stays pending until its execution is confirmed stopped.
    let cancelled = store.cancel_run(&alice.run_id).await.unwrap();
    assert_eq!(cancelled.state(), RunState::Cancelled);
    assert_eq!(pending(&store, "shared").await, 2);
    set_state(&url, &alice.run_id, RunState::Cancelled, 0).await;
    assert_eq!(pending(&store, "shared").await, 1);

    for (state, cleanup, expected) in [
        (RunState::Queued, 0, 1),
        (RunState::Claimed, 0, 1),
        (RunState::Running, 0, 1),
        (RunState::Uncertain, 0, 1),
        (RunState::Uncertain, 1, 1),
        (RunState::Failed, 1, 1),
        (RunState::Cancelled, 1, 1),
        (RunState::Succeeded, 0, 0),
        (RunState::Failed, 0, 0),
        (RunState::Cancelled, 0, 0),
    ] {
        set_state(&url, &bob.run_id, state, cleanup).await;
        assert_eq!(
            pending(&store, "shared").await,
            expected,
            "{state:?} cleanup_pending={cleanup}"
        );
    }

    // Another Tag's work is its own.
    message(&store, ALICE, "other").await;
    assert_eq!(pending(&store, "other").await, 1);
    assert_eq!(pending(&store, "shared").await, 0);
    store.close().await;
}

support::contracts! {
    settlement_counts_every_principals_work => super::every_principal,
}
