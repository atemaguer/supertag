//! `portable::export` and `portable::import`: a database's rows, derived rows included, survive
//! a round trip into an empty SQLite or PostgreSQL database, and an import refuses a database
//! that holds tables or a file that is not whole.
mod support;

use std::collections::BTreeMap;

use sqlx::{Connection, Executor};
use supertag_control_plane::{Store, portable};
use supertag_protocol::v2::*;
use uuid::Uuid;

const ALICE: &str = "operator:alice";

/// A Tag, a Worker Host, a conversation with a queued Run, a Schedule, and an indexed step of
/// a trace: rows that triggers derive feeds from, and one a full-text index is built from.
async fn populate(url: &str) {
    let store = Store::open(url).await.unwrap();
    support::register_host(&store, "worker").await;
    store
        .put_tag(
            "lead",
            "Help",
            vec!["files:read".into(), "schedule:create".into()],
        )
        .await
        .unwrap();
    store
        .send_message(
            ALICE,
            &SendMessageRequest {
                tag_id: "lead".into(),
                text: "Hello".into(),
                operation_id: "hello".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store
        .create_schedule(
            ALICE,
            &CreateScheduleRequest {
                operation_id: "check".into(),
                tag_id: "lead".into(),
                note: "Check CI".into(),
                at: String::new(),
                every: "@daily".into(),
                time_zone: Some("UTC".into()),
                role_id: None,
                responsibility_id: None,
                project_id: None,
            },
        )
        .await
        .unwrap();
    store.close().await;
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect(url).await.unwrap();
    sqlx::query(
        "INSERT INTO supertag_v2_trace_steps (id,attempt_id,trajectory_id,step,run_id,tag_id,session_id,harness,source,indexed_at_ms,text)
         VALUES (4096,'attempt-1','',2,'run-1','lead','session-1','codex','agent',1,'Checked the lease sweep')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

async fn export(url: &str) -> Vec<u8> {
    let mut out = Vec::new();
    portable::export(url, &mut out).await.unwrap();
    out
}

/// Each table's rows as column-to-value maps, sorted: column order differs between SQLite and
/// PostgreSQL, where migrations added columns at different points.
fn tables(export: &[u8]) -> BTreeMap<String, Vec<String>> {
    let mut tables = BTreeMap::<String, Vec<String>>::new();
    let mut current = (String::new(), Vec::new());
    for line in std::str::from_utf8(export).unwrap().lines().skip(1) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        if let Some(name) = value["table"].as_str() {
            let columns = value["columns"].as_array().unwrap();
            current = (
                name.to_owned(),
                columns
                    .iter()
                    .map(|column| column[0].as_str().unwrap().to_owned())
                    .collect(),
            );
            tables.entry(name.to_owned()).or_default();
        } else if let serde_json::Value::Array(cells) = value {
            let row: BTreeMap<_, _> = current.1.iter().zip(cells).collect();
            tables
                .get_mut(&current.0)
                .unwrap()
                .push(serde_json::to_string(&row).unwrap());
        }
    }
    for rows in tables.values_mut() {
        rows.sort();
    }
    tables
}

fn sqlite_url(directory: &std::path::Path, name: &str) -> String {
    format!("sqlite://{}?mode=rwc", directory.join(name).display())
}

async fn round_trip(from: &str, to: &str) {
    let first = export(from).await;
    let summary = portable::import(to, first.as_slice(), |_| {})
        .await
        .unwrap();
    let second = export(to).await;
    assert_eq!(tables(&first), tables(&second));
    assert!(summary.rows > 20, "{summary:?}");
    assert!(
        tables(&first)
            .values()
            .filter(|rows| !rows.is_empty())
            .count()
            > 10,
        "the populated store spans many tables"
    );
    // The imported database runs: it reads the Tag, its queued Run, and the Schedule's next time.
    let store = Store::open(to).await.unwrap();
    assert_eq!(store.get_tag("lead").await.unwrap().tag_id, "lead");
    let metrics = store.metrics().await.unwrap();
    assert_eq!(
        metrics.runs.unwrap().queued,
        1,
        "the conversation's Run is queued"
    );
    let schedules = store
        .list_schedules(ALICE, &ListSchedulesRequest::default())
        .await
        .unwrap()
        .schedules;
    assert!(schedules[0].next_due_at_ms.is_some(), "{schedules:?}");
    // Its trace index is searched in the imported database's own way, which no file carried.
    let found = store
        .search_traces(
            ALICE,
            &SearchTracesRequest {
                query: "\"lease sweep\"".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].step, 2);
    store.close().await;
}

#[tokio::test]
async fn sqlite_portable_contract() {
    let directory = tempfile::tempdir().unwrap();
    let source = sqlite_url(directory.path(), "source.sqlite3");
    let copy = sqlite_url(directory.path(), "copy.sqlite3");
    populate(&source).await;
    round_trip(&source, &copy).await;

    // A database with tables refuses an import.
    let file = export(&source).await;
    let error = portable::import(&copy, file.as_slice(), |_| {})
        .await
        .unwrap_err();
    assert!(error.to_string().contains("empty database"), "{error:#}");

    // A file cut short, or not an export, refuses before it touches the database.
    let cut = &file[..file.len() / 2];
    let cut = &cut[..=cut.iter().rposition(|byte| *byte == b'\n').unwrap()];
    let empty = sqlite_url(directory.path(), "empty.sqlite3");
    let error = portable::import(&empty, cut, |_| {}).await.unwrap_err();
    assert!(error.to_string().contains("ends early"), "{error:#}");
    let error = portable::import(
        &sqlite_url(directory.path(), "other.sqlite3"),
        &b"{}\n"[..],
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("not a SuperTag export"),
        "{error:#}"
    );
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_portable_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    let mut urls = Vec::new();
    for _ in 0..2 {
        let database = format!("supertag_rust_portable_{}", Uuid::new_v4().simple());
        admin
            .execute(format!("CREATE DATABASE {database}").as_str())
            .await
            .unwrap();
        let mut url = url::Url::parse(admin_url.trim()).unwrap();
        url.set_path(&database);
        urls.push((database, url.to_string()));
    }
    let directory = tempfile::tempdir().unwrap();
    let sqlite = sqlite_url(directory.path(), "source.sqlite3");
    let back = sqlite_url(directory.path(), "back.sqlite3");
    // SQLite to PostgreSQL, PostgreSQL to PostgreSQL, and back to SQLite.
    populate(&sqlite).await;
    round_trip(&sqlite, &urls[0].1).await;
    round_trip(&urls[0].1, &urls[1].1).await;
    round_trip(&urls[1].1, &back).await;
    for (database, _) in urls {
        admin
            .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
            .await
            .unwrap();
    }
}
