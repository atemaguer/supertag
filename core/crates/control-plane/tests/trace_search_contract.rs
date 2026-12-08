//! The search index of traces: a Worker indexes the steps of its running Attempt's normalized
//! trace, once each and within the index's bounds; a query is plain words and phrases, whatever
//! it holds; operators narrow a search by Tag, Session, harness, and time, and page through it;
//! and a trace's index rows go when the trace does. Who among a Tag's turns finds what is in
//! `tag_sessions_contract.rs`, beside the rule it shares with `read_trace`.
mod support;
use sha2::Digest;
use sqlx::{AnyPool, Connection, Executor};
use supertag_control_plane::{HostAuthority, Store, StoreError};
use supertag_protocol::{
    traces::{
        MAX_INDEX_BATCH_STEPS, MAX_INDEX_BYTES, MAX_INDEX_OUTPUT_BYTES, MAX_INDEX_TEXT_BYTES,
        MAX_INDEXED_STEPS, MAX_SEARCH_HITS, MAX_SEARCH_QUERY_CHARS, MAX_SNIPPET_BYTES,
    },
    v2::*,
};
use uuid::Uuid;

const OP: &str = "operator:trace-search";

/// Sends `tag` a message in the operator's conversation, runs it on `host`, and stores one
/// segment of its trace, so that the Attempt has a trace to index.
async fn turn(
    store: &Store,
    host: &HostAuthority,
    tag: &str,
    harness: HarnessKind,
) -> InspectAttemptRequest {
    let task = store
        .send_message(
            OP,
            &SendMessageRequest {
                tag_id: tag.into(),
                text: "Work on it".into(),
                operation_id: Uuid::new_v4().to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .task
        .unwrap();
    let assignment = store
        .claim_task_waiting(
            host,
            &ClaimTaskRequest {
                operation_id: Uuid::new_v4().to_string(),
                harness_kind: harness.into(),
                ..Default::default()
            },
            std::time::Duration::ZERO,
        )
        .await
        .unwrap()
        .expect("the host takes the turn at once");
    assert_eq!(assignment.task.as_ref().unwrap().task_id, task.task_id);
    // The Control Plane says it keeps a search index, so the Worker sends entries.
    assert!(assignment.trace_store.unwrap().search_index);
    let attempt = InspectAttemptRequest {
        task_id: task.task_id,
        attempt_id: assignment.attempt_id,
        lease_token: assignment.lease_token,
    };
    store
        .start_task(
            host,
            &StartTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    let bytes = b"{\"n\":1}\n";
    store
        .put_trace_object(
            host,
            &PutTraceObjectRequest {
                attempt: Some(attempt.clone()),
                object: Some(TraceObject {
                    name: "raw/main.jsonl".into(),
                    segment: 0,
                    byte_length: bytes.len() as u64,
                    sha256: format!("{:x}", sha2::Sha256::digest(bytes)),
                }),
                content: bytes.to_vec(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    attempt
}

async fn finish(store: &Store, host: &HostAuthority, attempt: &InspectAttemptRequest) {
    store
        .finish_task(
            host,
            &FinishTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
                result: "Done".into(),
                succeeded: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

fn step(step: u32, text: &str) -> TraceIndexStep {
    TraceIndexStep {
        step,
        source: "agent".into(),
        text: text.into(),
        ..Default::default()
    }
}

fn batch(attempt: &InspectAttemptRequest, steps: Vec<TraceIndexStep>) -> IndexTraceStepsRequest {
    IndexTraceStepsRequest {
        attempt: Some(attempt.clone()),
        steps,
        partial: false,
    }
}

fn query(text: &str) -> SearchTracesRequest {
    SearchTracesRequest {
        query: text.into(),
        ..Default::default()
    }
}

/// The steps an operator's search finds, newest first, as (Attempt, step).
async fn found(store: &Store, request: &SearchTracesRequest) -> Vec<(String, u32)> {
    store
        .search_traces(OP, request)
        .await
        .unwrap_or_else(|error| panic!("{:?}: {error:?}", request.query))
        .hits
        .into_iter()
        .map(|hit| (hit.attempt_id, hit.step))
        .collect()
}

async fn trace(store: &Store, attempt: &InspectAttemptRequest) -> TaskTrace {
    store
        .get_task(&attempt.task_id)
        .await
        .unwrap()
        .traces
        .pop()
        .unwrap()
}

async fn exercise(url: &str) {
    let store = Store::open(url).await.unwrap();
    for (tag, harness) in [
        ("local", HarnessKind::Codex),
        ("writer", HarnessKind::ClaudeCode),
    ] {
        store
            .put_tag_spec(PutTagRequest {
                tag_id: tag.into(),
                instructions: "Keep the work".into(),
                harness_kind: harness.into(),
                allowed_actions: vec!["files:read".into()],
                ..Default::default()
            })
            .await
            .unwrap();
    }
    let laptop = support::register_host(&store, "laptop").await;
    let server = support::register_host(&store, "server").await;

    // A Worker indexes its running Attempt's steps, under its lease. A step is indexed once:
    // the last pass may be repeated, and a repeated call changes nothing, whatever it says.
    let first = turn(&store, &laptop, "local", HarnessKind::Codex).await;
    let steps = vec![
        TraceIndexStep {
            source: "user".into(),
            ..step(1, "Fix the Lease renewal in core/crates/control-plane")
        },
        TraceIndexStep {
            output: "running 1 test\ntest leases::renewal_races_the_sweep ... ok".into(),
            ..step(2, "Running it\nshell {\"command\":\"cargo test lease\"}")
        },
        TraceIndexStep {
            trajectory_id: "subagents/agent-7".into(),
            ..step(1, "Nothing here but the read_trace tool")
        },
    ];
    store
        .index_trace_steps(&laptop, &batch(&first, steps.clone()))
        .await
        .unwrap();
    let before = trace(&store, &first).await;
    assert_eq!((before.indexed_steps, before.index_partial), (3, false));
    store
        .index_trace_steps(&laptop, &batch(&first, steps.clone()))
        .await
        .unwrap();
    store
        .index_trace_steps(
            &laptop,
            &batch(
                &first,
                vec![
                    step(2, "other words under the same step"),
                    step(3, "A later step"),
                ],
            ),
        )
        .await
        .unwrap();
    assert_eq!(trace(&store, &first).await.indexed_steps, 4);
    let attempt = |step: u32| (first.attempt_id.clone(), step);
    assert_eq!(
        found(&store, &query("lease")).await,
        [attempt(2), attempt(1)]
    );
    assert!(found(&store, &query("other words")).await.is_empty());
    assert_eq!(found(&store, &query("later")).await, [attempt(3)]);

    // A hit points at its step and shows a little of it; the tool output's start is indexed
    // with the step.
    let hits = store.search_traces(OP, &query("sweep")).await.unwrap().hits;
    let [hit] = hits.as_slice() else {
        panic!("one hit: {hits:?}")
    };
    let task = store.get_task(&first.task_id).await.unwrap();
    assert_eq!(
        *hit,
        TraceSearchHit {
            tag_id: "local".into(),
            session_id: task.session_id.clone(),
            task_id: first.task_id.clone(),
            attempt_id: first.attempt_id.clone(),
            trajectory_id: String::new(),
            step: 2,
            source: "agent".into(),
            harness: "codex".into(),
            at_ms: hit.at_ms,
            snippet: "Running it shell {\"command\":\"cargo test lease\"} running 1 test test leases::renewal_races_the_sweep ... ok".into(),
        }
    );
    let subagent = store.search_traces(OP, &query("nothing")).await.unwrap();
    assert_eq!(
        (
            subagent.hits[0].trajectory_id.as_str(),
            subagent.hits[0].step
        ),
        ("subagents/agent-7", 1)
    );

    // An entry is within the index's bounds, and a call within a batch.
    let refused = |steps: Vec<TraceIndexStep>| {
        let (store, laptop, request) = (&store, &laptop, batch(&first, steps));
        async move {
            assert!(
                matches!(
                    store.index_trace_steps(laptop, &request).await,
                    Err(StoreError::InvalidArgument(_))
                ),
                "{:?}",
                request.steps.first().map(|step| (step.step, &step.source))
            );
        }
    };
    refused(vec![]).await;
    refused(vec![step(0, "x")]).await;
    refused(vec![step(9, "")]).await;
    refused(vec![step(9, "a\0b")]).await;
    refused(vec![step(9, &"x".repeat(MAX_INDEX_TEXT_BYTES + 1))]).await;
    refused(vec![TraceIndexStep {
        output: "y".repeat(MAX_INDEX_OUTPUT_BYTES + 1),
        ..step(9, "x")
    }])
    .await;
    refused(vec![TraceIndexStep {
        source: "tool".into(),
        ..step(9, "x")
    }])
    .await;
    refused(vec![TraceIndexStep {
        trajectory_id: "t".repeat(129),
        ..step(9, "x")
    }])
    .await;
    refused(
        (0..=MAX_INDEX_BATCH_STEPS as u32)
            .map(|id| step(100 + id, "x"))
            .collect(),
    )
    .await;
    assert_eq!(trace(&store, &first).await.indexed_steps, 4);
    // Only the host that holds the Attempt's lease indexes its trace.
    assert!(
        store
            .index_trace_steps(&server, &batch(&first, vec![step(9, "x")]))
            .await
            .is_err()
    );
    let stale = InspectAttemptRequest {
        lease_token: "another-lease".into(),
        ..first.clone()
    };
    assert!(
        store
            .index_trace_steps(&laptop, &batch(&stale, vec![step(9, "x")]))
            .await
            .is_err()
    );

    // No character of a query is syntax in either database: each query below finds what its
    // words and phrases say, and nothing fails.
    for (asked, steps) in [
        ("lease", vec![2, 1]),
        ("LEASE", vec![2, 1]),
        // Whole words only.
        ("leas", vec![]),
        ("lease*", vec![2, 1]),
        ("leas*", vec![]),
        ("^lease", vec![2, 1]),
        ("-lease", vec![2, 1]),
        ("!lease", vec![2, 1]),
        ("(lease)", vec![2, 1]),
        ("{lease}", vec![2, 1]),
        ("'lease'", vec![2, 1]),
        ("lease;", vec![2, 1]),
        // Every word must be in the step, whatever stands between them.
        ("lease renewal", vec![2, 1]),
        ("lease & renewal", vec![2, 1]),
        ("lease AND renewal", vec![]),
        ("lease | nothing", vec![]),
        ("lease OR nothing", vec![]),
        ("lease NOT renewal", vec![]),
        ("lease <-> renewal", vec![2, 1]),
        ("NEAR(lease renewal)", vec![]),
        ("NEAR(lease renewal, 5)", vec![]),
        ("text:lease", vec![]),
        ("text : lease", vec![]),
        ("lease:*", vec![2, 1]),
        ("lease:A", vec![]),
        // Words joined by punctuation, or quoted, must be side by side, in order.
        ("\"lease renewal\"", vec![1]),
        ("\"renewal lease\"", vec![]),
        ("renewal lease", vec![2, 1]),
        ("lease-renewal", vec![1]),
        ("renewal_lease", vec![]),
        ("core/crates/control-plane", vec![1]),
        ("crates/core", vec![]),
        ("\"cargo test\" lease", vec![2]),
        ("\"lease renewal", vec![1]),
        ("lease\"", vec![2, 1]),
        ("\"\"lease\"\"", vec![2, 1]),
        ("\"lease\" \"\" \"*\"", vec![2, 1]),
        ("lease\\", vec![2, 1]),
        ("lease' OR '1'='1", vec![]),
        ("lease'); DROP TABLE supertag_v2_trace_steps; --", vec![]),
        ("lease\" OR \"renewal", vec![]),
        ("%lease%", vec![2, 1]),
        ("l_ase", vec![]),
        // Letters and digits either database may not count as a word: nothing found, no error.
        ("\u{b2}", vec![]),
        ("\u{2177} \u{0301}a", vec![]),
        ("\u{6771}\u{4eac}", vec![]),
        ("command cargo", vec![2]),
        ("renewal_races_the_sweep", vec![2]),
        ("leases::renewal_races_the_sweep", vec![2]),
    ] {
        assert_eq!(
            found(&store, &query(asked)).await,
            steps.into_iter().map(attempt).collect::<Vec<_>>(),
            "{asked:?}"
        );
    }
    // The longest query is searched; a longer one, and one without a word, is refused by name
    // rather than searched as something else.
    let longest = "lease ".repeat(MAX_SEARCH_QUERY_CHARS / 6);
    let longest = format!("{longest:<MAX_SEARCH_QUERY_CHARS$}");
    assert_eq!(longest.chars().count(), MAX_SEARCH_QUERY_CHARS);
    assert_eq!(
        found(&store, &query(&longest)).await,
        [attempt(2), attempt(1)]
    );
    assert!(
        found(&store, &query(&"é".repeat(MAX_SEARCH_QUERY_CHARS)))
            .await
            .is_empty()
    );
    for unsearchable in [
        "",
        "   ",
        "\"\"",
        "*",
        ": & | ! ( ) * \" ' ; --",
        &"x".repeat(MAX_SEARCH_QUERY_CHARS + 1),
        "lease\0renewal",
    ] {
        assert!(
            matches!(
                store.search_traces(OP, &query(unsearchable)).await,
                Err(StoreError::InvalidArgument(_))
            ),
            "{unsearchable:?}"
        );
    }
    assert_eq!(trace(&store, &first).await.indexed_steps, 4);
    finish(&store, &laptop, &first).await;
    // A finished Attempt's index takes no more.
    assert!(
        store
            .index_trace_steps(&laptop, &batch(&first, vec![step(9, "x")]))
            .await
            .is_err()
    );

    // A trace holds at most 2,000 indexed steps: its Worker indexes the first and says the
    // index is partial, and a call past the bound is refused whole.
    let long = turn(&store, &laptop, "writer", HarnessKind::ClaudeCode).await;
    let numbered = |from: u32, to: u32| -> Vec<TraceIndexStep> {
        (from..=to)
            .map(|id| step(id, &format!("marker{id} lease of the long turn")))
            .collect()
    };
    let mut next = 1;
    while next <= MAX_INDEXED_STEPS {
        let last = (next + MAX_INDEX_BATCH_STEPS as u32 - 1).min(MAX_INDEXED_STEPS);
        store
            .index_trace_steps(
                &laptop,
                &IndexTraceStepsRequest {
                    partial: last == MAX_INDEXED_STEPS,
                    ..batch(&long, numbered(next, last))
                },
            )
            .await
            .unwrap();
        next = last + 1;
    }
    assert!(matches!(
        store
            .index_trace_steps(
                &laptop,
                &batch(&long, numbered(MAX_INDEXED_STEPS, MAX_INDEXED_STEPS + 1))
            )
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    let record = trace(&store, &long).await;
    assert_eq!(
        (record.indexed_steps, record.index_partial),
        (MAX_INDEXED_STEPS, true)
    );
    assert_eq!(
        found(&store, &query(&format!("marker{MAX_INDEXED_STEPS}"))).await,
        [(long.attempt_id.clone(), MAX_INDEXED_STEPS)]
    );
    assert!(
        found(&store, &query(&format!("marker{}", MAX_INDEXED_STEPS + 1)))
            .await
            .is_empty()
    );
    finish(&store, &laptop, &long).await;

    // And at most 1 MiB of index text.
    let wide = turn(&store, &laptop, "writer", HarnessKind::ClaudeCode).await;
    let text = "w".repeat(MAX_INDEX_TEXT_BYTES);
    let full = (MAX_INDEX_BYTES / MAX_INDEX_TEXT_BYTES) as u32;
    for from in (1..=full).step_by(MAX_INDEX_BATCH_STEPS) {
        let to = (from + MAX_INDEX_BATCH_STEPS as u32 - 1).min(full);
        store
            .index_trace_steps(
                &laptop,
                &batch(&wide, (from..=to).map(|id| step(id, &text)).collect()),
            )
            .await
            .unwrap();
    }
    assert!(matches!(
        store
            .index_trace_steps(&laptop, &batch(&wide, vec![step(full + 1, "one more")]))
            .await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert_eq!(trace(&store, &wide).await.indexed_steps, full);
    finish(&store, &laptop, &wide).await;

    // An operator narrows a search by Tag, Session, harness, and time, and pages through it
    // newest first: each page is full while hits remain.
    let all = store.search_traces(OP, &query("lease")).await.unwrap();
    assert_eq!(all.hits.len(), 20);
    assert!(all.hits.iter().all(|hit| hit.attempt_id == long.attempt_id));
    assert_eq!(all.hits[0].step, MAX_INDEXED_STEPS);
    assert!(
        all.hits
            .iter()
            .all(|hit| hit.snippet.len() <= MAX_SNIPPET_BYTES)
    );
    let page = |before: Option<u64>| SearchTracesRequest {
        limit: MAX_SEARCH_HITS,
        before,
        ..query("lease")
    };
    let first_page = store.search_traces(OP, &page(None)).await.unwrap();
    assert_eq!(first_page.hits.len(), MAX_SEARCH_HITS as usize);
    let second_page = store
        .search_traces(OP, &page(first_page.next_before))
        .await
        .unwrap();
    assert_eq!(
        second_page.hits[0].step,
        MAX_INDEXED_STEPS - MAX_SEARCH_HITS
    );
    let local = SearchTracesRequest {
        tag_id: "local".into(),
        ..query("lease")
    };
    assert_eq!(found(&store, &local).await, [attempt(2), attempt(1)]);
    let only = store.search_traces(OP, &local).await.unwrap();
    assert!(only.next_before.is_none());
    let exact = SearchTracesRequest {
        limit: 2,
        ..local.clone()
    };
    assert!(
        store
            .search_traces(OP, &exact)
            .await
            .unwrap()
            .next_before
            .is_none(),
        "a page that holds the last hit names no next one"
    );
    let one = SearchTracesRequest {
        limit: 1,
        ..local.clone()
    };
    let newest = store.search_traces(OP, &one).await.unwrap();
    assert_eq!(newest.hits[0].step, 2);
    let older = SearchTracesRequest {
        before: newest.next_before,
        ..one.clone()
    };
    assert_eq!(found(&store, &older).await, [attempt(1)]);
    for (narrowed, hits) in [
        (
            SearchTracesRequest {
                harness: "codex".into(),
                ..query("lease")
            },
            2,
        ),
        (
            SearchTracesRequest {
                session_id: task.session_id.clone(),
                ..query("lease")
            },
            2,
        ),
        (
            SearchTracesRequest {
                session_id: "no-such-session".into(),
                ..query("lease")
            },
            0,
        ),
        (
            SearchTracesRequest {
                tag_id: "writer".into(),
                harness: "codex".into(),
                ..query("lease")
            },
            0,
        ),
        (
            SearchTracesRequest {
                until_ms: Some(hit.at_ms + 1),
                since_ms: Some(hit.at_ms),
                ..local.clone()
            },
            2,
        ),
        (
            SearchTracesRequest {
                until_ms: Some(hit.at_ms),
                ..local.clone()
            },
            0,
        ),
        (
            SearchTracesRequest {
                since_ms: Some(i64::MAX),
                ..query("lease")
            },
            0,
        ),
    ] {
        assert_eq!(found(&store, &narrowed).await.len(), hits, "{narrowed:?}");
    }
    for invalid in [
        SearchTracesRequest {
            limit: MAX_SEARCH_HITS + 1,
            ..query("lease")
        },
        SearchTracesRequest {
            before: Some(0),
            ..query("lease")
        },
        SearchTracesRequest {
            tag_id: "a\nb".into(),
            ..query("lease")
        },
    ] {
        assert!(matches!(
            store.search_traces(OP, &invalid).await,
            Err(StoreError::InvalidArgument(_))
        ));
    }

    // Deleting a trace removes its index rows with it, and leaves the other traces'.
    store
        .delete_trace(
            OP,
            &DeleteTraceRequest {
                attempt_id: long.attempt_id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        found(&store, &query("lease")).await,
        [attempt(2), attempt(1)]
    );
    assert!(found(&store, &query("marker7")).await.is_empty());

    store.close().await;
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_trace_steps")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 4 + i64::from(full));
    if url.starts_with("sqlite:") {
        // FTS5 is compiled in, and its index agrees with the rows it was built from.
        sqlx::query(
            "INSERT INTO supertag_v2_trace_search (supertag_v2_trace_search, rank) VALUES ('integrity-check', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let indexed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM supertag_v2_trace_search WHERE supertag_v2_trace_search MATCH '\"marker7\"'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(indexed, 0);
    } else {
        // A search uses the GIN index: its expression is the one the migration indexed.
        let mut connection = pool.acquire().await.unwrap();
        sqlx::query("SET enable_seqscan = off")
            .execute(&mut *connection)
            .await
            .unwrap();
        let plan: Vec<String> = sqlx::query_scalar(
            "EXPLAIN SELECT s.id FROM supertag_v2_trace_steps s WHERE to_tsvector('simple'::regconfig, translate(s.text, '!\"#$%&''()*+,-./:;<=>?@[' || chr(92) || ']^_`{|}~', repeat(' ', 32))) @@ phraseto_tsquery('simple'::regconfig, 'lease') ORDER BY s.id + 0 DESC LIMIT 21",
        )
        .fetch_all(&mut *connection)
        .await
        .unwrap();
        assert!(
            plan.iter()
                .any(|line| line.contains("supertag_v2_trace_steps_search")),
            "{plan:#?}"
        );
    }
    // A Session's index rows go by its Tag and Session, as its traces do.
    let deleted =
        sqlx::query("DELETE FROM supertag_v2_trace_steps WHERE tag_id=$1 AND session_id=$2")
            .bind("local")
            .bind(&task.session_id)
            .execute(&pool)
            .await
            .unwrap();
    assert_eq!(deleted.rows_affected(), 4);
    pool.close().await;
}

#[tokio::test]
async fn sqlite_trace_search_contract() {
    let dir = tempfile::tempdir().unwrap();
    exercise(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("trace-search.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_trace_search_contract() {
    let path =
        std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").expect("test database file");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_trace_search_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { exercise(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
    result.unwrap();
}
