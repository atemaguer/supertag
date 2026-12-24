//! Keeps maintenance work apart: a controller that fails leaves the others to run, and a resource
//! that fails leaves the controller's other resources to settle.
//!
//! A controller settles each resource in a savepoint of its own ([`Failures::settle_in`]). When
//! one is refused, such as a turn for a Session whose Tag's Role now names another harness, its
//! changes roll back and the refusal is recorded in `supertag_v2_maintenance_failures`. The
//! resource waits a little longer after each failure, up to [`RETRY_MAX_MS`], and leaves the
//! table once it settles. A failure is never silent: each is written once to standard error, and
//! again when its reason changes, and the Control Plane's metrics count those that stand.
//!
//! Only a failure of the resource itself is set aside. A database that refuses or drops
//! connections fails the whole controller, whose next pass tries again.
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
};

use sqlx::{Any, Row, Transaction};

use crate::{Store, StoreError, store::Result};

/// The longest a failing resource waits before it is tried again.
const RETRY_MAX_MS: i64 = 30_000;
/// How much of a refusal is kept.
const ERROR_CHARS: usize = 1_000;
/// A failure this long untried is of a resource no controller has to settle any more, such as
/// a Project that closed.
const FORGOTTEN_MS: i64 = 10 * 60 * 1_000;

pub(crate) const PROJECTS: &str = "projects";
pub(crate) const PROJECT_NOTICES: &str = "project-notices";
pub(crate) const DELEGATIONS: &str = "delegations";
pub(crate) const STANDING_PROJECTS: &str = "standing-projects";
pub(crate) const MAILBOX: &str = "mailbox";
pub(crate) const APPROVALS: &str = "approvals";
pub(crate) const WORK_SESSION_REPORTS: &str = "work-session-reports";
pub(crate) const COMMIT_REVIEWS: &str = "commit-reviews";
pub(crate) const SCHEDULES: &str = "schedules";
pub(crate) const ATTENTION: &str = "attention";
pub(crate) const MEMORY_REVIEWS: &str = "memory-reviews";
pub(crate) const EPHEMERAL_HOSTS: &str = "ephemeral-hosts";
pub(crate) const STOPPED_ATTEMPTS: &str = "stopped-attempts";

/// SQL condition: the resource in `column` is not waiting to be tried again. `controller` is one
/// of this module's names and `now` a bound parameter, such as `$1`. A query with a limit needs
/// it, or failing resources at its head would keep the others out.
pub(crate) fn due(controller: &str, column: &str, now: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM supertag_v2_maintenance_failures failing
           WHERE failing.controller='{controller}' AND failing.resource_id={column}
             AND failing.retry_at_ms>{now})"
    )
}

/// Whether the failure is the resource's own, so the others can go on.
fn of_the_resource(error: &StoreError) -> bool {
    match error {
        StoreError::InvalidArgument(_)
        | StoreError::NotFound(_)
        | StoreError::Conflict(_)
        | StoreError::FailedPrecondition(_)
        | StoreError::PermissionDenied
        | StoreError::Data(_) => true,
        StoreError::Storage(error) => match error {
            // Its rows are missing or hold what this release cannot read.
            sqlx::Error::RowNotFound
            | sqlx::Error::ColumnDecode { .. }
            | sqlx::Error::Decode(_) => true,
            sqlx::Error::Database(error) => {
                error.is_unique_violation()
                    || error.is_foreign_key_violation()
                    || error.is_check_violation()
            }
            _ => false,
        },
    }
}

/// The error with what the database said, which `StoreError` leaves out for callers.
fn reason(error: &StoreError) -> String {
    let text = match error {
        StoreError::Storage(cause) => format!("{error}: {cause}"),
        StoreError::Data(cause) => format!("{error}: {cause}"),
        _ => error.to_string(),
    };
    text.chars().take(ERROR_CHARS).collect()
}

/// The standing failures of one controller, read once as it starts.
pub(crate) struct Failures {
    controller: &'static str,
    standing: HashMap<String, (i64, i64)>,
}

impl Failures {
    pub(crate) async fn load_in(
        tx: &mut Transaction<'_, Any>,
        controller: &'static str,
    ) -> Result<Self> {
        let standing = sqlx::query(
            "SELECT resource_id,failures,retry_at_ms FROM supertag_v2_maintenance_failures
             WHERE controller=$1",
        )
        .bind(controller)
        .fetch_all(&mut **tx)
        .await?
        .iter()
        .map(|row| {
            Ok((
                row.try_get("resource_id")?,
                (row.try_get("failures")?, row.try_get("retry_at_ms")?),
            ))
        })
        .collect::<Result<_>>()?;
        Ok(Self {
            controller,
            standing,
        })
    }

    /// Whether the resource failed and is not due to be tried again.
    pub(crate) fn waiting(&self, resource_id: &str, now: i64) -> bool {
        self.standing
            .get(resource_id)
            .is_some_and(|(_, retry_at)| *retry_at > now)
    }

    /// Ends the savepoint `step` a resource was settled in. A refusal rolls it back, is recorded,
    /// and returns `None`; a failure of the database is returned.
    pub(crate) async fn settle<T>(
        &mut self,
        step: Transaction<'_, Any>,
        outcome: Result<T>,
    ) -> Result<std::result::Result<T, StoreError>> {
        match outcome {
            Ok(value) => {
                step.commit().await?;
                Ok(Ok(value))
            }
            Err(error) if of_the_resource(&error) => {
                step.rollback().await?;
                Ok(Err(error))
            }
            Err(error) => Err(error),
        }
    }

    /// Records how the resource settled: a refusal, or that an earlier one is over.
    pub(crate) async fn record_in<T>(
        &mut self,
        tx: &mut Transaction<'_, Any>,
        resource_id: &str,
        now: i64,
        outcome: std::result::Result<T, StoreError>,
    ) -> Result<Option<T>> {
        let error = match outcome {
            Ok(value) => {
                if self.standing.remove(resource_id).is_some() {
                    sqlx::query(
                        "DELETE FROM supertag_v2_maintenance_failures
                         WHERE controller=$1 AND resource_id=$2",
                    )
                    .bind(self.controller)
                    .bind(resource_id)
                    .execute(&mut **tx)
                    .await?;
                }
                return Ok(Some(value));
            }
            Err(error) => reason(&error),
        };
        let failures = self
            .standing
            .get(resource_id)
            .map_or(1, |(count, _)| count + 1);
        // One second, doubling.
        let wait = 1_000_i64
            .checked_shl(u32::try_from(failures - 1).unwrap_or(u32::MAX).min(16))
            .unwrap_or(RETRY_MAX_MS)
            .min(RETRY_MAX_MS);
        let retry_at = now.saturating_add(wait);
        sqlx::query(
            "INSERT INTO supertag_v2_maintenance_failures
                (controller,resource_id,error,failures,first_failed_at_ms,last_failed_at_ms,retry_at_ms)
             VALUES ($1,$2,$3,1,$4,$4,$5)
             ON CONFLICT(controller,resource_id) DO UPDATE SET
                failures=supertag_v2_maintenance_failures.failures+1,
                last_failed_at_ms=excluded.last_failed_at_ms,
                retry_at_ms=excluded.retry_at_ms,
                reported_at_ms=CASE WHEN supertag_v2_maintenance_failures.error=excluded.error
                    THEN supertag_v2_maintenance_failures.reported_at_ms ELSE NULL END,
                error=excluded.error",
        )
        .bind(self.controller)
        .bind(resource_id)
        .bind(&error)
        .bind(now)
        .bind(retry_at)
        .execute(&mut **tx)
        .await?;
        self.standing
            .insert(resource_id.to_owned(), (failures, retry_at));
        Ok(None)
    }
}

/// Runs one resource's step in a savepoint of `$tx` and records how it settled in `$failures`:
/// `Some` of the step's value, or `None` when it was refused.
macro_rules! settle {
    ($failures:expr, $tx:expr, $id:expr, $now:expr, |$step:ident| $work:expr) => {{
        let mut savepoint = sqlx::Acquire::begin(&mut **$tx).await?;
        let outcome = {
            let $step = &mut savepoint;
            $work.await
        };
        let outcome = $failures.settle(savepoint, outcome).await?;
        $failures.record_in($tx, $id, $now, outcome).await?
    }};
}
pub(crate) use settle;

/// The last failure of each controller as a whole, so a database that stays away is written
/// once and not every second.
#[derive(Default)]
pub(crate) struct ControllerLog(Mutex<BTreeMap<&'static str, String>>);

impl ControllerLog {
    /// Writes a controller's failure when it is new, and its recovery. Returns the failure.
    pub(crate) fn note<T>(&self, controller: &'static str, outcome: Result<T>) -> Option<String> {
        let mut failing = self.0.lock().unwrap_or_else(|error| error.into_inner());
        match outcome {
            Ok(_) => {
                if failing.remove(controller).is_some() {
                    supertag_protocol::terminal_text::warn(&format!(
                        "Control Plane maintenance works again: {controller}"
                    ));
                }
                None
            }
            Err(error) => {
                let error = reason(&error);
                if failing.insert(controller, error.clone()).as_ref() != Some(&error) {
                    supertag_protocol::terminal_text::warn(&format!(
                        "Control Plane maintenance failed: {controller}: {error}"
                    ));
                }
                Some(error)
            }
        }
    }
}

impl Store {
    /// Writes each failure not yet reported to standard error, whichever replica recorded it.
    pub(crate) async fn report_maintenance_failures(&self) -> Result<()> {
        // Most passes find nothing to do; only take the write lock when they might.
        let unreported: Option<i64> = sqlx::query_scalar(
            "SELECT CAST(1 AS BIGINT) FROM supertag_v2_maintenance_failures
             WHERE reported_at_ms IS NULL LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        if unreported.is_none() {
            return Ok(());
        }
        let (mut tx, _) = self.write().await?;
        let rows = sqlx::query(
            "UPDATE supertag_v2_maintenance_failures SET reported_at_ms=$1
             WHERE reported_at_ms IS NULL RETURNING controller,resource_id,error",
        )
        .bind(self.execution_now_ms())
        .fetch_all(&mut *tx)
        .await?;
        let mut lines = rows
            .iter()
            .map(|row| {
                Ok(format!(
                    "Control Plane maintenance skips {} {} and keeps trying it: {}",
                    row.try_get::<String, _>("controller")?,
                    row.try_get::<String, _>("resource_id")?,
                    row.try_get::<String, _>("error")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        lines.sort();
        tx.commit().await?;
        for line in lines {
            supertag_protocol::terminal_text::warn(&line);
        }
        Ok(())
    }

    /// Forgets the failures nothing tries any more.
    pub(crate) async fn prune_maintenance_failures(&self) -> Result<()> {
        sqlx::query("DELETE FROM supertag_v2_maintenance_failures WHERE last_failed_at_ms<$1")
            .bind(self.execution_now_ms().saturating_sub(FORGOTTEN_MS))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The resources maintenance could not settle and keeps trying, and since when the oldest
    /// has failed.
    pub(crate) async fn maintenance_backlog(&self) -> Result<(i64, Option<i64>)> {
        Ok(sqlx::query_as(
            "SELECT COUNT(*),MIN(first_failed_at_ms) FROM supertag_v2_maintenance_failures",
        )
        .fetch_one(&self.pool)
        .await?)
    }
}
