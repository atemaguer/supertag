//! When a Run and each of its Attempts ran, and what each Attempt reported it cost: the claim
//! records' times and the Attempts' reported cost, read for `GetRun` and Run listings.
use std::collections::HashMap;

use sqlx::{Any, Row};
use supertag_protocol::v2::{Attempt, Run, RunState};

use crate::store::{Result, placeholders};

/// The Run's Attempts, oldest first.
pub(crate) async fn attempts_for(pool: &sqlx::Pool<Any>, run_id: &str) -> Result<Vec<Attempt>> {
    sqlx::query(
        "SELECT c.attempt_id,c.claimed_at_ms,c.started_at_ms,c.reported_at_ms,
                u.amount_minor,u.currency,u.estimated
         FROM supertag_v2_claims c
         LEFT JOIN supertag_v2_attempt_usage u ON u.attempt_id=c.attempt_id
         WHERE c.run_id=$1 AND c.attempt_id IS NOT NULL
         ORDER BY c.claimed_at_ms,c.attempt_id",
    )
    .bind(run_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| {
        let cost = row
            .try_get::<Option<i64>, _>("amount_minor")?
            .zip(row.try_get::<Option<String>, _>("currency")?);
        Ok(Attempt {
            attempt_id: row.try_get("attempt_id")?,
            claimed_at_ms: row.try_get("claimed_at_ms")?,
            started_at_ms: row.try_get("started_at_ms")?,
            finished_at_ms: row.try_get("reported_at_ms")?,
            cost_amount_minor: cost.as_ref().map(|(amount, _)| (*amount).max(0) as u64),
            cost_currency: cost.map(|(_, currency)| currency),
            cost_estimated: row.try_get::<Option<i64>, _>("estimated")?.unwrap_or(0) != 0,
        })
    })
    .collect()
}

/// The times one Run's Attempts give it.
#[derive(Default)]
struct Times {
    claimed: Option<i64>,
    started: Option<i64>,
    reported: Option<i64>,
}

/// Sets the Run's claim, start and end times. `finished_at_ms` holds when it succeeded, the one
/// end the Run records itself; any other ended Run ended when its last Attempt's host
/// reported the end.
fn apply(run: &mut Run, times: &Times) {
    run.claimed_at_ms = times.claimed;
    run.started_at_ms = times.started;
    let ended = matches!(
        run.state(),
        RunState::Succeeded | RunState::Failed | RunState::Cancelled
    );
    run.finished_at_ms = if ended {
        run.finished_at_ms.or(times.reported)
    } else {
        None
    };
}

/// Sets the Run's times and Attempts from `attempts`, as `GetRun` returns them.
pub(crate) fn set_attempts(run: &mut Run, attempts: Vec<Attempt>) {
    let times = Times {
        claimed: attempts.iter().filter_map(|a| a.claimed_at_ms).min(),
        started: attempts.iter().filter_map(|a| a.started_at_ms).min(),
        reported: attempts.iter().filter_map(|a| a.finished_at_ms).max(),
    };
    apply(run, &times);
    run.attempts = attempts;
}

/// Sets the times of a page of Runs with one read.
pub(crate) async fn fill(pool: &sqlx::Pool<Any>, runs: &mut [Run]) -> Result<()> {
    if runs.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "SELECT run_id,MIN(claimed_at_ms) AS claimed,MIN(started_at_ms) AS started,
                MAX(reported_at_ms) AS reported
         FROM supertag_v2_claims WHERE attempt_id IS NOT NULL AND run_id IN ({})
         GROUP BY run_id",
        placeholders(1, runs.len())
    );
    let mut query = sqlx::query(&sql);
    for run in runs.iter() {
        query = query.bind(&run.run_id);
    }
    let mut found = HashMap::new();
    for row in query.fetch_all(pool).await? {
        found.insert(
            row.try_get::<String, _>("run_id")?,
            Times {
                claimed: row.try_get("claimed")?,
                started: row.try_get("started")?,
                reported: row.try_get("reported")?,
            },
        );
    }
    for run in runs {
        apply(run, found.get(&run.run_id).unwrap_or(&Times::default()));
    }
    Ok(())
}
