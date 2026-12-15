#[path = "support/children.rs"]
mod children;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;
#[path = "support/operator_services.rs"]
mod operator_services;

use anyhow::Result;
use operator_services::OperatorServices;
use serde_json::Value;
database_tests! {
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    campaign_measurement_round_trips_through_the_gateway;
}
async fn campaign_measurement_round_trips_through_the_gateway(database: String) -> Result<()> {
    let services = OperatorServices::start(&database).await?;
    services
        .ok(&[
            "tag",
            "put",
            "growth",
            "--name",
            "Growth",
            "--instructions",
            "Review campaign conversions.",
            "--allow",
            "files:read",
        ])
        .await?;
    services
        .ok(&[
            "project",
            "create",
            "launch",
            "Reach 100 conversions",
            "--owner",
            "growth",
        ])
        .await?;
    let set = [
        "outcome",
        "set",
        "project:launch",
        "--measure",
        "conversions",
        "--source",
        "analytics",
        "--baseline",
        "40",
        "--target",
        "100",
        "--max-age-ms",
        "3600000",
    ];
    let initial: Value = serde_json::from_str(&services.ok(&set).await?)?;
    assert_eq!(initial["status"], "unknown");
    assert_eq!(initial["revision"], 1);
    services.fails(&set).await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis()
        .to_string();
    let submit = [
        "outcome",
        "observe",
        "project:launch",
        "--source",
        "analytics",
        "--revision",
        "1",
        "--event-id",
        "daily-1",
        "--observed-at-ms",
        &now,
        "--value",
        "103",
    ];
    services.ok(&submit).await?;
    services.ok(&submit).await?;
    let current: Value =
        serde_json::from_str(&services.ok(&["get", "outcome", "project:launch"]).await?)?;
    assert_eq!(current["status"], "met");
    assert_eq!(current["wakes"], 0);
    assert_eq!(current["observations"].as_array().unwrap().len(), 1);
    assert_eq!(current["observations"][0]["value"], 103.0);
    let description = services
        .ok(&["describe", "outcome", "project:launch"])
        .await?;
    assert!(
        description.contains("conversions") && description.contains("met"),
        "{description}"
    );
    services.stop().await
}
