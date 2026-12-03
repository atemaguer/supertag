//! Spend by Team: each Task Attempt counts toward the home Team of its Tag as membership stands
//! when the report is read, a Team's totals roll up to the Teams above it, and the Tags with no
//! home Team share one group, so the top of the tree adds up to all recorded spend.
mod support;

use sqlx::{Connection, Executor};
use supertag_control_plane::{AttemptAccess, Store};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:local";

/// One Task Attempt of `tag` that reports `cost` US cents and 10 tokens.
async fn attempt(store: &Store, tag: &str, cost: u64) {
    let host = support::register_host(store, &format!("host-{}", Uuid::new_v4())).await;
    let task = store
        .submit_task(
            OPERATOR,
            &SubmitTaskRequest {
                tag_id: tag.into(),
                session_id: Uuid::new_v4().to_string(),
                operation_id: Uuid::new_v4().to_string(),
                prompt: "Work".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let claim = store
        .claim_task(&host, &Uuid::new_v4().to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.unwrap().task_id, task.task_id);
    let attempt = InspectAttemptRequest {
        task_id: task.task_id,
        attempt_id: claim.attempt_id,
        lease_token: claim.lease_token,
    };
    store
        .start_task(
            &host,
            &StartTaskRequest {
                task_id: attempt.task_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                lease_token: attempt.lease_token.clone(),
            },
        )
        .await
        .unwrap();
    store
        .report_attempt_usage(
            &AttemptAccess::new(&host, &attempt),
            &ReportAttemptUsageRequest {
                sequence: 1,
                native_usage: Some(NativeTokenUsage {
                    input_tokens: 7,
                    cached_input_tokens: 0,
                    output_tokens: 3,
                    total_tokens: Some(10),
                    observed_model: Some("model".into()),
                }),
                amount_minor: Some(cost),
                currency: Some("USD".into()),
                estimated: false,
            },
        )
        .await
        .unwrap();
}

async fn team(store: &Store, id: &str, name: &str, parent: &str, members: &[&str]) {
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: format!("create-{id}"),
                team_id: id.into(),
                name: name.into(),
                member_tag_ids: members.iter().map(|id| (*id).into()).collect(),
                parent: parent.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
}

async fn by(store: &Store, by: SpendGrouping) -> Vec<SpendGroup> {
    store
        .spend_report(&GetSpendRequest {
            by: by as i32,
            since_ms: None,
        })
        .await
        .unwrap()
        .groups
}

/// A group as `(key, name, parent, own Attempts, own cents, rolled-up Attempts, rolled-up cents)`.
fn line(group: &SpendGroup) -> (&str, &str, &str, u64, u64, u64, u64) {
    let cents = |group: &SpendGroup| {
        assert!(group.reported_cost.len() <= 1);
        group.reported_cost.first().map_or(0, |cost| {
            assert_eq!(cost.currency, "USD");
            cost.amount_minor
        })
    };
    let rolled_up = group.rolled_up.as_deref().unwrap();
    assert_eq!(
        (
            rolled_up.key.as_str(),
            rolled_up.name.as_str(),
            rolled_up.parent.as_str(),
            rolled_up.rolled_up.is_none()
        ),
        ("", "", "", true)
    );
    assert_eq!(group.reported_tokens.unwrap_or(0), group.attempts * 10);
    assert_eq!(rolled_up.reported_tokens, Some(rolled_up.attempts * 10));
    (
        &group.key,
        &group.name,
        &group.parent,
        group.attempts,
        cents(group),
        rolled_up.attempts,
        cents(rolled_up),
    )
}

async fn contract(url: &str) {
    let store = Store::open(url).await.unwrap();
    for tag in ["top", "deep", "named", "split", "loose", "idle"] {
        store.put_tag(tag, "Work", vec![]).await.unwrap();
    }
    // Engineering > Platform > Infra, with Apps beside Platform. Platform has no member Tags.
    team(&store, "eng", "Engineering", "", &["top", "split"]).await;
    team(&store, "platform", "Platform", "eng", &[]).await;
    team(&store, "infra", "infra", "platform", &["deep", "named"]).await;
    team(&store, "apps", "Apps", "eng", &["named", "split"]).await;
    // A Team with no recorded spend in it or under it.
    team(&store, "quiet", "Quiet", "", &["idle"]).await;
    // `named` is in two Teams and names Infra as its home. `split` is in two and names none.
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "named".into(),
            instructions: "Work".into(),
            home_team: Some("infra".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    assert!(by(&store, SpendGrouping::Team).await.is_empty());
    for (tag, cost) in [
        ("top", 100),
        ("deep", 200),
        ("named", 400),
        ("split", 800),
        ("loose", 1600),
    ] {
        attempt(&store, tag, cost).await;
    }

    let groups = by(&store, SpendGrouping::Team).await;
    assert_eq!(
        groups.iter().map(line).collect::<Vec<_>>(),
        [
            // Its own Tag, and everything under it across three levels.
            ("eng", "Engineering", "", 1, 100, 3, 700),
            // No Tag of its own with spend: only what rolls up from Infra.
            ("platform", "Platform", "eng", 0, 0, 2, 600),
            // A Tag in one Team, and a Tag in two that names this one.
            ("infra", "infra", "platform", 2, 600, 2, 600),
            // A Tag in several Teams with none named, and a Tag in no Team.
            ("no-home-team", "", "", 2, 2400, 2, 2400),
        ]
    );
    // Rolled-up totals at the top of the tree add up to all recorded spend.
    let all: u64 = by(&store, SpendGrouping::Tag)
        .await
        .iter()
        .map(|group| group.reported_cost[0].amount_minor)
        .sum();
    assert_eq!(all, 3100);
    let top: u64 = groups
        .iter()
        .filter(|group| group.parent.is_empty())
        .map(|group| group.rolled_up.as_ref().unwrap().reported_cost[0].amount_minor)
        .sum();
    assert_eq!(top, all);
    // The other groupings carry no Team fields.
    assert!(
        by(&store, SpendGrouping::Tag)
            .await
            .iter()
            .all(|group| group.parent.is_empty() && group.rolled_up.is_none())
    );

    // The home Team is today's: naming one moves the Tag's past spend with it.
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "split".into(),
            instructions: "Work".into(),
            home_team: Some("apps".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        by(&store, SpendGrouping::Team)
            .await
            .iter()
            .map(line)
            .collect::<Vec<_>>(),
        [
            ("eng", "Engineering", "", 1, 100, 4, 1500),
            // Teams side by side are in name order.
            ("apps", "Apps", "eng", 1, 800, 1, 800),
            ("platform", "Platform", "eng", 0, 0, 2, 600),
            ("infra", "infra", "platform", 2, 600, 2, 600),
            ("no-home-team", "", "", 1, 1600, 1, 1600),
        ]
    );

    let later = store
        .spend_report(&GetSpendRequest {
            by: SpendGrouping::Team as i32,
            since_ms: Some(32_503_680_000_000),
        })
        .await
        .unwrap();
    assert_eq!(later.by(), SpendGrouping::Team);
    assert!(later.groups.is_empty());
}

#[tokio::test]
async fn sqlite_spend_by_team() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("spend.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_spend_by_team() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_spend_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap();
}
