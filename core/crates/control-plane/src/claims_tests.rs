//! A waiting claim is stored in the database: another Store on it, such as a restarted or second
//! replica, sees what the claim can run until the claim ends or lapses.

use sqlx::{Connection, Executor};
use supertag_protocol::v2::{ContextContract, HarnessExecutionProfile, HarnessKind};

use super::waiting_in;
use crate::{Store, store::ClaimScope};

#[tokio::test]
async fn sqlite_waiting_claims_outlive_their_store() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("claims.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_waiting_claims_outlive_their_store() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("dedicated PostgreSQL URL file is required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_rust_claims_{}", uuid::Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let url = url.to_string();
    let outcome = tokio::task::LocalSet::new()
        .run_until(
            async move { tokio::task::spawn_local(async move { contract(&url).await }).await },
        )
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    outcome.expect("PostgreSQL waiting claims contract failed");
}

fn scope(host_id: &str, sandboxed: bool) -> ClaimScope {
    ClaimScope {
        host_id: host_id.into(),
        generation: 3,
        all_tags: 1,
        workspace_ids: vec!["repo".into()],
        gateway_workspace_ids: vec![],
        harness: HarnessKind::ClaudeCode,
        profile: HarnessExecutionProfile {
            command_sandbox: sandboxed,
            ..Default::default()
        },
        contracts: vec![ContextContract::default(), ContextContract::default()],
        workspace_references: false,
    }
}

async fn waiting(
    store: &Store,
    principal: &str,
) -> (
    std::collections::HashMap<String, Vec<ClaimScope>>,
    Vec<ClaimScope>,
) {
    let (mut transaction, _) = store.write().await.unwrap();
    let waiting = waiting_in(&mut transaction, principal).await.unwrap();
    transaction.commit().await.unwrap();
    waiting
}

async fn contract(url: &str) {
    let first = Store::open(url).await.unwrap();
    first
        .record_waiting("vm-claim", "host:vm", &scope("vm", true))
        .await
        .unwrap();
    first
        .record_waiting("laptop-claim", "host:laptop", &scope("laptop", false))
        .await
        .unwrap();
    // Renewing a claim keeps one row.
    first
        .record_waiting("vm-claim", "host:vm", &scope("vm", true))
        .await
        .unwrap();

    // A new Store on the same database, as after a restart or on a second replica.
    let second = Store::open(url).await.unwrap();
    let (others, sandboxed) = waiting(&second, "host:laptop").await;
    assert_eq!(others.len(), 1);
    let vm = &others["vm"][0];
    assert_eq!(
        (vm.generation, vm.all_tags, vm.harness),
        (3, 1, HarnessKind::ClaudeCode)
    );
    assert_eq!(vm.workspace_ids, ["repo"]);
    assert_eq!(vm.contracts.len(), 2);
    assert!(vm.profile.command_sandbox);
    assert_eq!(sandboxed.len(), 1);
    assert_eq!(sandboxed[0].host_id, "vm");
    // A host's own claims are not others', but a sandboxed one still counts as sandboxed.
    let (others, sandboxed) = waiting(&second, "host:vm").await;
    assert_eq!(others.keys().collect::<Vec<_>>(), ["laptop"]);
    assert_eq!(sandboxed.len(), 1);

    // An ended claim is gone, and one whose holder stopped renewing it lapses.
    second.forget_waiting("laptop-claim").await.unwrap();
    sqlx::query("UPDATE supertag_v2_waiting_claims SET expires_at_ms=0 WHERE claim_id='vm-claim'")
        .execute(&second.pool)
        .await
        .unwrap();
    let (others, sandboxed) = waiting(&first, "host:other").await;
    assert!(others.is_empty() && sandboxed.is_empty());
}
