//! How one Control Plane holds up under hundreds of Work Sessions. Synthetic and model-free: TAGS
//! Tags each get a conversation turn that starts SESSIONS Work Sessions (320 by default), and
//! HOSTS Worker Hosts claim, start, and finish every Task at once: the parent turns, each Work
//! Session's Task, and the report turns that follow. The run prints each call's latency
//! percentiles, the Tasks finished per second, and the database's size, and checks that every
//! Work Session ran and reported.
//!
//! A benchmark, not a contract: CI runs ignored tests, so it also needs
//! `SUPERTAG_SCALE_BENCHMARK=1`. `SUPERTAG_SCALE_TAGS`, `SUPERTAG_SCALE_SESSIONS`, and
//! `SUPERTAG_SCALE_HOSTS` change the shape.
//!
//! ```sh
//! SUPERTAG_SCALE_BENCHMARK=1 cargo test --manifest-path core/Cargo.toml --release \
//!   -p supertag-control-plane --test scale_benchmark -- --ignored --nocapture
//! ```
//!
//! The PostgreSQL case also needs `SUPERTAG_RUST_TEST_POSTGRES_URL_FILE`.
mod support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store};
use supertag_protocol::v2::*;
use tokio::sync::Mutex;
use uuid::Uuid;

const OPERATOR: &str = "operator:scale";
const PARENT: &str = "Coordinate the scale run";
/// Every host idle this long, with work done, ends the run.
const QUIET: Duration = Duration::from_secs(3);
const LIMIT: Duration = Duration::from_secs(30 * 60);

fn enabled() -> bool {
    let on = std::env::var_os("SUPERTAG_SCALE_BENCHMARK").is_some_and(|value| value == "1");
    if !on {
        eprintln!("skipped: set SUPERTAG_SCALE_BENCHMARK=1 to run the scale benchmark");
    }
    on
}

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

#[derive(Default)]
struct Timings(Mutex<BTreeMap<&'static str, Vec<Duration>>>);

impl Timings {
    async fn time<T>(&self, call: &'static str, future: impl Future<Output = T>) -> T {
        let started = Instant::now();
        let value = future.await;
        let elapsed = started.elapsed();
        self.0.lock().await.entry(call).or_default().push(elapsed);
        value
    }

    async fn print(&self) {
        println!(
            "{:<20} {:>7} {:>9} {:>9} {:>9} {:>9}",
            "call", "count", "p50 ms", "p95 ms", "p99 ms", "max ms"
        );
        for (call, durations) in self.0.lock().await.iter_mut() {
            durations.sort();
            let at = |quantile: f64| {
                let index = ((durations.len() as f64 - 1.0) * quantile).round() as usize;
                durations[index].as_secs_f64() * 1000.0
            };
            println!(
                "{call:<20} {:>7} {:>9.1} {:>9.1} {:>9.1} {:>9.1}",
                durations.len(),
                at(0.5),
                at(0.95),
                at(0.99),
                at(1.0)
            );
        }
    }
}

struct Run {
    store: Store,
    timings: Timings,
    sessions: usize,
    finished: AtomicU64,
    parents: AtomicU64,
    started_sessions: AtomicU64,
    /// Milliseconds since `begun` of the last claim any host made.
    last_claim_ms: AtomicU64,
    begun: Instant,
}

async fn host_loop(run: Arc<Run>, host: HostAuthority) {
    loop {
        let claim = run
            .timings
            .time(
                "claim_task",
                run.store.claim_task(&host, &Uuid::new_v4().to_string()),
            )
            .await
            .unwrap();
        let Some(claim) = claim else {
            let idle =
                run.begun.elapsed().as_millis() as u64 - run.last_claim_ms.load(Ordering::SeqCst);
            if run.finished.load(Ordering::SeqCst) > 0 && idle > QUIET.as_millis() as u64 {
                return;
            }
            assert!(run.begun.elapsed() < LIMIT, "the run took too long");
            tokio::time::sleep(Duration::from_millis(25)).await;
            continue;
        };
        run.last_claim_ms
            .store(run.begun.elapsed().as_millis() as u64, Ordering::SeqCst);
        let task = claim.task.unwrap();
        let attempt = InspectAttemptRequest {
            task_id: task.task_id.clone(),
            attempt_id: claim.attempt_id,
            lease_token: claim.lease_token,
        };
        run.timings
            .time(
                "start_task",
                run.store.start_task(
                    &host,
                    &StartTaskRequest {
                        task_id: attempt.task_id.clone(),
                        attempt_id: attempt.attempt_id.clone(),
                        lease_token: attempt.lease_token.clone(),
                    },
                ),
            )
            .await
            .unwrap();
        if task.prompt == PARENT {
            run.parents.fetch_add(1, Ordering::SeqCst);
            for index in 0..run.sessions {
                run.timings
                    .time(
                        "start_work_session",
                        run.store.start_work_session(
                            &AttemptAccess::new(&host, &attempt),
                            &StartWorkSessionRequest {
                                operation_id: format!("{}-{index}", task.task_id),
                                title: format!("Scale session {index}"),
                                instruction: "Change nothing and report".into(),
                                ..Default::default()
                            },
                        ),
                    )
                    .await
                    .unwrap();
                run.started_sessions.fetch_add(1, Ordering::SeqCst);
            }
        }
        run.timings
            .time(
                "finish_task",
                run.store.finish_task(
                    &host,
                    &FinishTaskRequest {
                        task_id: attempt.task_id.clone(),
                        attempt_id: attempt.attempt_id.clone(),
                        lease_token: attempt.lease_token.clone(),
                        succeeded: true,
                        result: "Done".into(),
                        ..Default::default()
                    },
                ),
            )
            .await
            .unwrap();
        run.finished.fetch_add(1, Ordering::SeqCst);
    }
}

async fn benchmark(url: &str, size: impl AsyncFnOnce() -> u64) {
    let tags = setting("SUPERTAG_SCALE_TAGS", 40);
    let sessions = setting("SUPERTAG_SCALE_SESSIONS", 8);
    let hosts = setting("SUPERTAG_SCALE_HOSTS", 16);
    println!("{tags} Tags x {sessions} Work Sessions, {hosts} Worker Hosts, on {url:.12}");
    let store = Store::open(url).await.unwrap();
    let mut authorities = Vec::new();
    for index in 0..hosts {
        authorities.push(support::register_host(&store, &format!("scale-{index}")).await);
    }
    for index in 0..tags {
        store
            .put_tag(
                &format!("tag-{index}"),
                "Coordinate",
                vec!["files:read".into()],
            )
            .await
            .unwrap();
    }
    let run = Arc::new(Run {
        store: store.clone(),
        timings: Timings::default(),
        sessions,
        finished: AtomicU64::new(0),
        parents: AtomicU64::new(0),
        started_sessions: AtomicU64::new(0),
        last_claim_ms: AtomicU64::new(0),
        begun: Instant::now(),
    });
    for index in 0..tags {
        run.timings
            .time(
                "submit_task",
                store.submit_task(
                    OPERATOR,
                    &SubmitTaskRequest {
                        tag_id: format!("tag-{index}"),
                        session_id: format!("scale-{index}"),
                        operation_id: format!("scale-{index}"),
                        prompt: PARENT.into(),
                        ..Default::default()
                    },
                ),
            )
            .await
            .unwrap();
    }
    let workers: Vec<_> = authorities
        .into_iter()
        .map(|host| tokio::spawn(host_loop(Arc::clone(&run), host)))
        .collect();
    for worker in workers {
        worker.await.unwrap();
    }
    let elapsed = run.begun.elapsed() - QUIET;
    let finished = run.finished.load(Ordering::SeqCst);
    run.timings.print().await;
    println!(
        "{finished} Tasks finished in {:.1} s: {:.1} per second; database {} MB",
        elapsed.as_secs_f64(),
        finished as f64 / elapsed.as_secs_f64(),
        size().await / 1_000_000
    );
    assert_eq!(run.parents.load(Ordering::SeqCst), tags as u64);
    assert_eq!(
        run.started_sessions.load(Ordering::SeqCst),
        (tags * sessions) as u64
    );
    // Each parent turn, each Work Session's Task, and each report turn ran.
    assert!(
        finished >= (tags + 2 * tags * sessions) as u64,
        "{finished} Tasks finished"
    );
    store.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "a benchmark: run with SUPERTAG_SCALE_BENCHMARK=1 and --ignored"]
async fn sqlite_scale_benchmark() {
    if !enabled() {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("scale.sqlite3");
    let url = format!("sqlite://{}?mode=rwc", path.display());
    benchmark(&url, async || {
        ["", "-wal"]
            .iter()
            .filter_map(|suffix| std::fs::metadata(format!("{}{suffix}", path.display())).ok())
            .map(|metadata| metadata.len())
            .sum()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "a benchmark: run with SUPERTAG_SCALE_BENCHMARK=1, --ignored, and SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_scale_benchmark() {
    if !enabled() {
        return;
    }
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_scale_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    let name = database.clone();
    let admin_for_size = admin_url.trim().to_owned();
    benchmark(url.as_str(), async move || {
        let mut connection = sqlx::PgConnection::connect(&admin_for_size).await.unwrap();
        let size: i64 = sqlx::query_scalar("SELECT pg_database_size($1)")
            .bind(&name)
            .fetch_one(&mut connection)
            .await
            .unwrap();
        size as u64
    })
    .await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
}
