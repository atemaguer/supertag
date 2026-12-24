use sha2::{Digest, Sha256};
use supertag_control_plane::{HostAuthority, Store};

/// The artifact storage a test Worker Host registers. The Control Plane stores no artifact bytes:
/// every capture names the producing host's registered storage, which holds them.
pub const ARTIFACT_STORAGE: &str = "6f1c6d2e-6c1a-4b7e-9f5d-3c2b1a0f9e8d";

/// Registers [`ARTIFACT_STORAGE`] for `host`'s current generation.
#[allow(dead_code)]
pub async fn hold_artifacts(store: &Store, host: &HostAuthority) {
    store
        .register_artifact_source(
            host,
            &supertag_protocol::v2::RegisterArtifactSourceRequest {
                storage_id: ARTIFACT_STORAGE.into(),
            },
        )
        .await
        .unwrap();
}

pub async fn register_host(store: &Store, id: &str) -> HostAuthority {
    let credential = Sha256::digest(format!("store contract test: {id}"));
    store.seed_host(id, &credential).await.unwrap();
    let record = store.register_host(id, "test-incarnation").await.unwrap();
    HostAuthority::new(format!("host:{id}"), record.generation).unwrap()
}

/// Runs `contract` with the URL of a new, empty PostgreSQL database, dropped afterwards.
#[allow(dead_code)]
pub async fn with_postgres<F>(contract: impl FnOnce(String) -> F)
where
    F: std::future::Future<Output = ()> + 'static,
{
    use sqlx::{Connection, Executor};
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_contract_{}", uuid::Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let contract = contract(url.into());
    let result = tokio::task::LocalSet::new()
        .run_until(async move { tokio::task::spawn_local(contract).await })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.expect("PostgreSQL contract failed");
}

/// Declares `NAME::sqlite` and `NAME::postgres`, each running `NAME_contract(url: String)` on an
/// empty database.
#[allow(unused_macros)]
macro_rules! contracts {
    ($($name:ident => $contract:path),* $(,)?) => {$(
        mod $name {
            #[tokio::test]
            async fn sqlite() {
                let directory = tempfile::tempdir().unwrap();
                let url = format!(
                    "sqlite://{}?mode=rwc",
                    directory.path().join("contract.db").display()
                );
                $contract(url).await;
            }

            #[tokio::test]
            #[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
            async fn postgres() {
                super::support::with_postgres($contract).await;
            }
        }
    )*};
}
#[allow(unused_imports)]
pub(crate) use contracts;
