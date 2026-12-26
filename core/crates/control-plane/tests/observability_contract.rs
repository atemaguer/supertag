//! What operators read about Runs: when each ran, what each Attempt reported it cost, when each
//! event was recorded, and Run pages that never outgrow one response.
mod support;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use prost::Message;
use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const BASE: i64 = 1_893_456_000_000;
const OPERATOR: &str = "operator:alice";

fn submit(operation: &str, prompt: String) -> SubmitRunRequest {
    SubmitRunRequest {
        tag_id: "reviewer".into(),
        session_id: format!("session-{operation}"),
        operation_id: operation.into(),
        prompt,
        ..Default::default()
    }
}

async fn start(store: &Store, host: &HostAuthority) -> InspectAttemptRequest {
    let claim = store
        .claim_run(host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    let identity = InspectAttemptRequest {
        run_id: claim.run.unwrap().run_id,
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_run(
            host,
            &StartRunRequest {
                run_id: identity.run_id.clone(),
                attempt_id: identity.attempt_id.clone(),
                lease_token: identity.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    identity
}

fn finish(identity: &InspectAttemptRequest, succeeded: bool) -> FinishRunRequest {
    FinishRunRequest {
        run_id: identity.run_id.clone(),
        attempt_id: identity.attempt_id.clone(),
        lease_token: identity.lease_token.clone(),
        result: "Done".into(),
        succeeded,
        ..Default::default()
    }
}

async fn contract(url: String) {
    let clock = Arc::new(AtomicI64::new(BASE));
    let timer = Arc::clone(&clock);
    let store = Store::open(&url)
        .await
        .unwrap()
        .with_execution_clock(move || timer.load(Ordering::SeqCst));
    let host = support::register_host(&store, "worker").await;
    store
        .put_tag("reviewer", &"i".repeat(60_000), vec!["files:read".into()])
        .await
        .unwrap();
    let tick = |ms: i64| clock.fetch_add(ms, Ordering::SeqCst) + ms;

    // A Run records when it was accepted, claimed, started and ended, and each Attempt its own
    // times and the cost it reported.
    let accepted = store
        .submit_run(OPERATOR, &submit("timed", "Review".into()))
        .await
        .unwrap();
    // Acceptance keeps the system clock's time; the rest, the execution clock's.
    let accepted_at = accepted.accepted_at_ms.expect("accepted time");
    let claimed_at = tick(1_000);
    let identity = start(&store, &host).await;
    assert_eq!(identity.run_id, accepted.run_id);
    let access = AttemptAccess::new(&host, &identity);
    let recorded_at = tick(500);
    let event = store
        .append_event(
            &access,
            &AppendEventRequest {
                sequence: 1,
                text: "Reading the patch".into(),
                kind: RunEventKind::Message as i32,
            },
        )
        .await
        .unwrap();
    assert_eq!(event.recorded_at_ms, Some(recorded_at));
    assert_eq!(
        store
            .list_visible_events(OPERATOR, &accepted.run_id, 0, 0)
            .await
            .unwrap(),
        [event]
    );
    store
        .report_attempt_usage(
            &access,
            &ReportAttemptUsageRequest {
                sequence: 1,
                amount_minor: Some(125),
                currency: Some("USD".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let running = store.read_run(OPERATOR, &accepted.run_id).await.unwrap();
    assert_eq!(
        (
            running.claimed_at_ms,
            running.started_at_ms,
            running.finished_at_ms
        ),
        (Some(claimed_at), Some(claimed_at), None)
    );
    let finished_at = tick(2_000);
    store
        .finish_run(&host, &finish(&identity, true))
        .await
        .unwrap();
    let done = store.read_run(OPERATOR, &accepted.run_id).await.unwrap();
    assert_eq!(done.accepted_at_ms, Some(accepted_at));
    assert_eq!(done.finished_at_ms, Some(finished_at));
    assert_eq!(
        done.attempts,
        [Attempt {
            attempt_id: identity.attempt_id.clone(),
            claimed_at_ms: Some(claimed_at),
            started_at_ms: Some(claimed_at),
            finished_at_ms: Some(finished_at),
            cost_amount_minor: Some(125),
            cost_currency: Some("USD".into()),
            cost_estimated: false,
        }]
    );

    // A failed Run ended when its host reported the end; an Attempt that reported no cost
    // shows none.
    let failing = store
        .submit_run(OPERATOR, &submit("failing", "Review again".into()))
        .await
        .unwrap();
    let identity = start(&store, &host).await;
    assert_eq!(identity.run_id, failing.run_id);
    let failed_at = tick(3_000);
    store
        .finish_run(&host, &finish(&identity, false))
        .await
        .unwrap();
    let failed = store.read_run(OPERATOR, &failing.run_id).await.unwrap();
    assert_eq!(failed.state(), RunState::Failed);
    assert_eq!(failed.finished_at_ms, Some(failed_at));
    assert_eq!(failed.attempts[0].cost_amount_minor, None);

    // Listings carry the same times without Attempts, reports or operator-only provenance.
    let listed = store
        .list_runs(OPERATOR, &ListRunsRequest::default())
        .await
        .unwrap();
    let find = |id: &str| {
        listed
            .runs
            .iter()
            .find(|run| run.run_id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        find(&accepted.run_id),
        Run {
            attempts: vec![],
            execution_report: None,
            provenance: None,
            ..done
        }
    );
    assert_eq!(find(&failing.run_id).finished_at_ms, Some(failed_at));

    // Five Runs of over 300 KiB each fill more than one response: a page stops before it
    // would outgrow one, and its cursor continues after its last Run.
    let mut large = Vec::new();
    for index in 0..5 {
        large.push(
            store
                .submit_run(
                    OPERATOR,
                    &submit(&format!("large-{index}"), "p".repeat(250_000)),
                )
                .await
                .unwrap()
                .run_id,
        );
    }
    large.reverse();
    let mut seen = Vec::new();
    let mut cursor = String::new();
    let mut pages = 0;
    loop {
        let page = store
            .list_runs(
                OPERATOR,
                &ListRunsRequest {
                    limit: 100,
                    cursor: cursor.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(page.encoded_len() <= supertag_protocol::MAX_MESSAGE_BYTES);
        pages += 1;
        seen.extend(page.runs.into_iter().map(|run| run.run_id));
        if page.next_cursor.is_empty() {
            break;
        }
        cursor = page.next_cursor;
    }
    assert!(pages >= 2, "{pages} pages");
    assert_eq!(seen[..5], large[..]);
    assert_eq!(seen.len(), 7);
    store.close().await;
}

#[tokio::test]
async fn sqlite_observability_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("state.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_observability_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_observability_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    let outcome = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract(url.to_string())).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL observability contract failed");
}

#[tokio::test]
async fn sqlite_release_regression() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("runs.db").display());
    let store = Store::open(&url).await.unwrap();
    for tag in ["reviewer", "writer"] {
        store
            .put_tag(tag, &"i".repeat(60_000), vec!["files:read".into()])
            .await
            .unwrap();
    }

    let reader = "user:alice";
    let target = "user/alice/history";
    let mut visible = Vec::new();
    for index in 0..5 {
        let (tag, session) = if index % 2 == 0 {
            ("writer", target)
        } else {
            ("reviewer", "user/alice/other")
        };
        for (tag, session, size) in [(tag, session, 10), ("reviewer", target, 250_000)] {
            let request = SubmitRunRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                ..submit(&format!("run-{}", visible.len()), "p".repeat(size))
            };
            visible.push(store.submit_run(reader, &request).await.unwrap());
        }
    }
    // The newest Run matches both filters but belongs to a different audience.
    let hidden = SubmitRunRequest {
        session_id: target.into(),
        ..submit("hidden", "Private".into())
    };
    store.submit_run(OPERATOR, &hidden).await.unwrap();

    for (tag, session) in [
        ("", ""),
        ("reviewer", ""),
        ("", target),
        ("reviewer", target),
    ] {
        let expected: Vec<_> = visible
            .iter()
            .rev()
            .filter(|run| tag.is_empty() || run.tag_id == tag)
            .filter(|run| session.is_empty() || run.session_id == session)
            .collect();
        for limit in [2, 100] {
            let mut request = ListRunsRequest {
                tag_id: tag.into(),
                session_id: session.into(),
                limit,
                ..Default::default()
            };
            let mut seen = 0;
            loop {
                let page = store.list_runs(reader, &request).await.unwrap();
                assert!(page.encoded_len() <= supertag_protocol::MAX_MESSAGE_BYTES);
                assert!(!page.runs.is_empty());
                assert!(page.runs.len() <= limit as usize);
                if seen == 0 {
                    assert!(!page.next_cursor.is_empty());
                }
                for run in &page.runs {
                    assert_eq!(run, expected[seen]);
                    seen += 1;
                }
                assert_eq!(page.next_cursor.is_empty(), seen == expected.len());
                if page.next_cursor.is_empty() {
                    break;
                }
                request.cursor = page.next_cursor;
            }
        }
    }
    store.close().await;
}
