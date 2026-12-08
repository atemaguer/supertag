//! The operator Inbox warns about reusable Auth Keys and Operator Tokens that expire within 7
//! days: not about single-use keys, User invite keys, revoked ones, expired ones, or ones that expire later. Only
//! the admin operator, who manages Operator Tokens, sees theirs.
use sha2::{Digest, Sha256};
use sqlx::{Connection, Executor};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use supertag_control_plane::Store;
use supertag_protocol::v2::*;
use uuid::Uuid;

const ADMIN: &str = "operator:local";
const TOKEN: &str = "operator:token:ci";
const NOW: i64 = 1_900_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

async fn key(store: &Store, name: &str, reusable: bool, expires_in_ms: i64) {
    store
        .create_auth_key(
            ADMIN,
            &CreateAuthKeyRequest {
                name: name.into(),
                role: PrincipalRole::Host.into(),
                reusable,
                operation_id: format!("create-{name}"),
                key_digest: Sha256::digest(name.as_bytes()).to_vec(),
                expires_in_ms: expires_in_ms as u64,
                all_tags: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn token(store: &Store, name: &str) {
    store
        .create_operator_token(
            "local",
            &CreateOperatorTokenRequest {
                name: name.into(),
                operation_id: format!("create-{name}"),
                secret_digest: Sha256::digest(format!("token-{name}").as_bytes()).to_vec(),
            },
        )
        .await
        .unwrap();
}

/// The Inbox's credential expiry items for `principal`, as (key, expires at).
async fn expiring(store: &Store, principal: &str) -> Vec<(String, i64)> {
    let page = store
        .list_inbox_items(
            principal,
            &ListInboxItemsRequest {
                kind: InboxItemKind::CredentialExpiry as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(page.truncated_kinds.is_empty());
    page.items
        .into_iter()
        .map(|item| {
            assert_eq!(item.kind(), InboxItemKind::CredentialExpiry);
            assert!(item.operator_eligible);
            let expiry = item.credential_expiry.unwrap();
            assert_eq!(
                item.key,
                format!("credential_expiry:{}:{}", expiry.credential, expiry.name)
            );
            assert_eq!(item.actionable_since_ms, expiry.expires_at_ms - 7 * DAY);
            (item.key, expiry.expires_at_ms)
        })
        .collect()
}

async fn contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let now = clock.clone();
    let store = Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst));
    // Operator Tokens live 90 days: `ci` expires 5 days after the clock moves on 85 days.
    token(&store, "ci").await;
    clock.store(NOW + 85 * DAY, Ordering::SeqCst);
    let now = NOW + 85 * DAY;
    token(&store, "fresh").await;
    key(&store, "soon", true, 3 * DAY).await;
    key(&store, "edge", true, 7 * DAY).await;
    key(&store, "later", true, 8 * DAY).await;
    key(&store, "lapsed", true, 60_000).await;
    key(&store, "revoked", true, 2 * DAY).await;
    key(&store, "once", false, 3_600_000).await;
    store
        .invite_user(
            ADMIN,
            &InviteUserRequest {
                operation_id: "invite-alice".into(),
                name: "alice".into(),
                display_name: "Alice".into(),
                key_digest: Sha256::digest(b"invite").to_vec(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    store.revoke_auth_key(ADMIN, "revoked").await.unwrap();
    clock.store(now + 120_000, Ordering::SeqCst);
    let now = now + 120_000;

    let shown = expiring(&store, ADMIN).await;
    assert_eq!(
        shown,
        vec![
            (
                "credential_expiry:auth_key:soon".into(),
                now - 120_000 + 3 * DAY
            ),
            ("credential_expiry:operator_token:ci".into(), NOW + 90 * DAY),
            (
                "credential_expiry:auth_key:edge".into(),
                now - 120_000 + 7 * DAY
            ),
        ]
    );
    // An Operator Token sees the Auth Keys, but no Operator Token: only the admin manages them.
    assert_eq!(
        expiring(&store, TOKEN)
            .await
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>(),
        vec![
            "credential_expiry:auth_key:soon".to_owned(),
            "credential_expiry:auth_key:edge".to_owned(),
        ]
    );
    // No Objective owns a credential, and a User sees none.
    let for_objective = store
        .list_inbox_items(
            ADMIN,
            &ListInboxItemsRequest {
                objective_id: "anything".into(),
                kind: InboxItemKind::CredentialExpiry as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(for_objective.items.is_empty());
    let all = store
        .list_inbox_items(ADMIN, &ListInboxItemsRequest::default())
        .await
        .unwrap();
    let reason = &all
        .items
        .iter()
        .find(|item| item.key == "credential_expiry:operator_token:ci")
        .unwrap()
        .reason;
    assert_eq!(
        reason,
        "Operator Token ci expires in 4 days. Rotate it with `supertag operator-token rotate ci` before then."
    );
    // Rotating a token moves its expiry out of the window.
    store
        .rotate_operator_token(&RotateOperatorTokenRequest {
            name: "ci".into(),
            operation_id: "rotate-ci".into(),
            secret_digest: Sha256::digest(b"rotated-ci").to_vec(),
        })
        .await
        .unwrap();
    assert!(
        !expiring(&store, ADMIN)
            .await
            .iter()
            .any(|(key, _)| key.contains("operator_token"))
    );
}

#[tokio::test]
async fn sqlite_credential_expiry_contract() {
    let dir = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("credentials.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
async fn postgres_credential_expiry_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE").unwrap();
    let admin_url = std::fs::read_to_string(path).unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    let name = format!("supertag_rust_credentials_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    url.set_path(&name);
    contract(url.as_str()).await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
}
