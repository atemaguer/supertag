//! `GetServerInfo`: the release, protocol, database schema and kind, and named capabilities a
//! Control Plane reports, on SQLite and PostgreSQL.
use sqlx::{Connection, Executor};
use supertag_control_plane::{CAPABILITIES, Store};
use uuid::Uuid;

async fn exercise(url: &str, database: &str) {
    let store = Store::open(url).await.unwrap();
    let info = store.server_info().await.unwrap();
    assert_eq!(
        info.release,
        supertag_protocol::negotiation::build_version()
    );
    assert_eq!(
        info.protocol,
        supertag_protocol::negotiation::PROTOCOL.to_string()
    );
    assert!(info.schema_version >= 135, "{}", info.schema_version);
    assert_eq!(info.database, database);
    assert_eq!(info.capabilities, CAPABILITIES);
    for feature in ["triggers", "event-subscriptions", "tag-context"] {
        assert!(
            info.capabilities.iter().any(|name| name == feature),
            "{feature}"
        );
    }
    let mut sorted = info.capabilities.clone();
    sorted.sort();
    assert_eq!(sorted, info.capabilities, "capabilities are in name order");
}

#[tokio::test]
async fn sqlite_server_info_contract() {
    exercise("sqlite::memory:", "sqlite").await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_server_info_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let database = format!("supertag_rust_server_info_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {database}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&database);
    exercise(url.as_str(), "postgresql").await;
    admin
        .execute(format!("DROP DATABASE {database} WITH (FORCE)").as_str())
        .await
        .unwrap();
}
