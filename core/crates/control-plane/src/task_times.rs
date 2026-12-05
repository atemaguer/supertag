//! When a Task and each of its Attempts ran, and what each Attempt reported it cost: the claim
//! records' times and the Attempts' reported cost, read for `GetTask` and Task listings.
use std::collections::HashMap;

use sqlx::{Any, Row};
use supertag_protocol::v2::{Task, TaskAttempt, TaskState};

use crate::store::{Result, placeholders};

/// The Task's Attempts, oldest first.
pub(crate) async fn attempts_for(
    pool: &sqlx::Pool<Any>,
    task_id: &str,
) -> Result<Vec<TaskAttempt>> {
    sqlx::query(
        "SELECT c.attempt_id,c.claimed_at_ms,c.started_at_ms,c.reported_at_ms,
                u.amount_minor,u.currency,u.estimated
         FROM supertag_v2_claims c
         LEFT JOIN supertag_v2_attempt_usage u ON u.attempt_id=c.attempt_id
         WHERE c.task_id=$1 AND c.attempt_id IS NOT NULL
         ORDER BY c.claimed_at_ms,c.attempt_id",
    )
    .bind(task_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(|row| {
        let cost = row
            .try_get::<Option<i64>, _>("amount_minor")?
            .zip(row.try_get::<Option<String>, _>("currency")?);
        Ok(TaskAttempt {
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

/// The times one Task's Attempts give it.
#[derive(Default)]
struct Times {
    claimed: Option<i64>,
    started: Option<i64>,
    reported: Option<i64>,
}

/// Sets the Task's claim, start and end times. `finished_at_ms` holds when it succeeded, the one
/// end the Task records itself; any other ended Task ended when its last Attempt's host
/// reported the end.
fn apply(task: &mut Task, times: &Times) {
    task.claimed_at_ms = times.claimed;
    task.started_at_ms = times.started;
    let ended = matches!(
        task.state(),
        TaskState::Succeeded | TaskState::Failed | TaskState::Cancelled
    );
    task.finished_at_ms = if ended {
        task.finished_at_ms.or(times.reported)
    } else {
        None
    };
}

/// Sets the Task's times and Attempts from `attempts`, as `GetTask` returns them.
pub(crate) fn set_attempts(task: &mut Task, attempts: Vec<TaskAttempt>) {
    let times = Times {
        claimed: attempts.iter().filter_map(|a| a.claimed_at_ms).min(),
        started: attempts.iter().filter_map(|a| a.started_at_ms).min(),
        reported: attempts.iter().filter_map(|a| a.finished_at_ms).max(),
    };
    apply(task, &times);
    task.attempts = attempts;
}

/// Sets the times of a page of Tasks with one read.
pub(crate) async fn fill(pool: &sqlx::Pool<Any>, tasks: &mut [Task]) -> Result<()> {
    if tasks.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "SELECT task_id,MIN(claimed_at_ms) AS claimed,MIN(started_at_ms) AS started,
                MAX(reported_at_ms) AS reported
         FROM supertag_v2_claims WHERE attempt_id IS NOT NULL AND task_id IN ({})
         GROUP BY task_id",
        placeholders(1, tasks.len())
    );
    let mut query = sqlx::query(&sql);
    for task in tasks.iter() {
        query = query.bind(&task.task_id);
    }
    let mut found = HashMap::new();
    for row in query.fetch_all(pool).await? {
        found.insert(
            row.try_get::<String, _>("task_id")?,
            Times {
                claimed: row.try_get("claimed")?,
                started: row.try_get("started")?,
                reported: row.try_get("reported")?,
            },
        );
    }
    for task in tasks {
        apply(task, found.get(&task.task_id).unwrap_or(&Times::default()));
    }
    Ok(())
}
