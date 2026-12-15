//! Collectors submit scalar readings. The write lock serializes revision changes,
//! deduplication, evaluation, budget accounting and the resulting Session input.
use prost::Message;
use sqlx::{Any, Row, Transaction};
use supertag_protocol::v2::{
    CriterionObservation, Outcome, ProjectStatus, RoleStatus, SuccessCriterion,
};

use crate::store::{Result, name, resource_id};
use crate::{Store, StoreError};

enum Subject<'a> {
    Project(&'a str),
    Duty(&'a str, &'a str),
}

fn invalid(reason: &str) -> StoreError {
    StoreError::InvalidArgument(reason.into())
}

fn operator(actor: &str) -> Result<()> {
    if actor.strip_prefix("operator:").is_none_or(str::is_empty) {
        return Err(StoreError::PermissionDenied);
    }
    name("operator", actor)
}

impl<'a> Subject<'a> {
    fn parse(subject: &'a str) -> Result<Self> {
        if let Some(id) = subject.strip_prefix("project:") {
            resource_id("Project ID", id)?;
            return Ok(Self::Project(id));
        }
        if let Some((role, duty)) = subject
            .strip_prefix("duty:")
            .and_then(|v| v.split_once(':'))
        {
            resource_id("Role ID", role)?;
            resource_id("Role responsibility ID", duty)?;
            return Ok(Self::Duty(role, duty));
        }
        Err(invalid("expected project:ID or duty:ROLE:RESPONSIBILITY"))
    }

    async fn is_ongoing(&self, tx: &mut Transaction<'_, Any>) -> Result<bool> {
        match *self {
            Self::Project(id) => {
                let p = crate::projects::project_in(tx, id).await?;
                if matches!(
                    p.status(),
                    ProjectStatus::Completed | ProjectStatus::Cancelled
                ) {
                    return Err(StoreError::FailedPrecondition("Project is closed".into()));
                }
                Ok(p.ongoing)
            }
            Self::Duty(role, duty) => {
                let r = crate::policy::role_in(tx, role).await?;
                if r.role_id != role
                    || r.status() != RoleStatus::Active
                    || !r
                        .responsibilities
                        .iter()
                        .any(|item| item.standing && item.id == duty)
                {
                    return Err(StoreError::NotFound(
                        "active Role duty was not found".into(),
                    ));
                }
                Ok(true)
            }
        }
    }

    async fn wake(
        &self,
        tx: &mut Transaction<'_, Any>,
        reading: &CriterionObservation,
        prompt: &str,
        now: i64,
    ) -> Result<Option<String>> {
        let key = format!(
            "criterion/{}/{}/{}",
            reading.subject, reading.revision, reading.observed_at_ms
        );
        match *self {
            Self::Project(id) => {
                crate::projects::criterion_turn_in(tx, id, &key, prompt, now).await
            }
            Self::Duty(role, duty) => Ok(crate::duty_events::queue_in(
                tx, role, duty, &key, prompt, now,
            )
            .await?
            .map(|run| run.run_id)),
        }
    }
}

struct State {
    criterion: SuccessCriterion,
    observations: Vec<CriterionObservation>,
    wakes: u32,
    alerted: bool,
}

fn decode<T: Message + Default>(bytes: Vec<u8>) -> Result<T> {
    T::decode(bytes.as_slice())
        .map_err(|_| StoreError::FailedPrecondition("invalid stored criterion data".into()))
}

async fn load(tx: &mut Transaction<'_, Any>, subject: &str) -> Result<Option<State>> {
    let Some(row) = sqlx::query("SELECT definition,wakes,alerted FROM supertag_v2_success_criteria WHERE subject=$1 ORDER BY revision DESC LIMIT 1")
        .bind(subject).fetch_optional(&mut **tx).await? else {return Ok(None)};
    let criterion: SuccessCriterion = decode(row.try_get("definition")?)?;
    let observations = sqlx::query_scalar("SELECT observation FROM supertag_v2_criterion_observations WHERE subject=$1 AND revision=$2 ORDER BY observed_at_ms DESC LIMIT 50")
        .bind(subject).bind(criterion.revision as i64).fetch_all(&mut **tx).await?
        .into_iter().map(decode).collect::<Result<_>>()?;
    Ok(Some(State {
        criterion,
        observations,
        wakes: row.try_get::<i64, _>("wakes")? as u32,
        alerted: row.try_get::<i64, _>("alerted")? != 0,
    }))
}

impl State {
    fn evaluate(&self, observation: &CriterionObservation, now: i64) -> Option<bool> {
        let c = &self.criterion;
        if now.abs_diff(observation.observed_at_ms) > c.max_age_ms
            || now < observation.observed_at_ms
        {
            return None;
        }
        observation.value.map(|v| {
            if c.at_most {
                v <= c.target
            } else {
                v >= c.target
            }
        })
    }

    fn status(&self, now: i64) -> &'static str {
        match self
            .observations
            .first()
            .and_then(|o| self.evaluate(o, now))
        {
            None => "unknown",
            Some(true) => "met",
            Some(false) => "missed",
        }
    }

    fn outcome(self, now: i64) -> Outcome {
        Outcome {
            status: self.status(now).into(),
            criterion: Some(self.criterion),
            observations: self.observations,
            wakes: self.wakes,
        }
    }

    async fn assess(
        &mut self,
        tx: &mut Transaction<'_, Any>,
        subject: Subject<'_>,
        ongoing: bool,
        now: i64,
    ) -> Result<Option<String>> {
        let c = &self.criterion;
        let latest = &self.observations[0];
        // An unknown interval breaks a streak. One wake per continuous episode,
        // retrying on the next reading if pause or another limit prevented work.
        if self.evaluate(latest, now) != Some(!ongoing) {
            self.alerted = false;
            return Ok(None);
        }
        if self
            .observations
            .get(1)
            .and_then(|o| self.evaluate(o, now))
            .is_none()
        {
            self.alerted = false;
        }
        if self.alerted || self.wakes >= c.wake_limit {
            return Ok(None);
        }
        let action = if ongoing {
            let misses = self
                .observations
                .iter()
                .take_while(|o| self.evaluate(o, now) == Some(false))
                .count();
            if misses < c.consecutive as usize {
                return Ok(None);
            }
            format!("Investigate {misses} consecutive misses and report the exception.")
        } else {
            "The target was reached. Assess the evidence before proposing completion.".to_string()
        };
        let prompt = format!(
            "{action} Criterion revision {}. Measurement {:?} from {:?} at {} ms: {}, baseline {}, target {} {}.",
            c.revision,
            c.measure,
            c.source,
            latest.observed_at_ms,
            latest.value.unwrap(),
            c.baseline,
            if c.at_most { "<=" } else { ">=" },
            c.target
        );
        let run = Box::pin(subject.wake(tx, latest, &prompt, now)).await?;
        if run.is_some() {
            self.wakes += 1;
            self.alerted = true;
        }
        Ok(run)
    }
}

impl Store {
    pub async fn set_success_criterion(
        &self,
        mut criterion: SuccessCriterion,
        now_ms: i64,
        actor: &str,
    ) -> Result<Outcome> {
        operator(actor)?;
        let subject = Subject::parse(&criterion.subject)?;
        name("source", criterion.source.trim())?;
        name("measure", criterion.measure.trim())?;
        name("source", &criterion.source)?;
        name("measure", &criterion.measure)?;
        if !criterion.baseline.is_finite()
            || !criterion.target.is_finite()
            || criterion.max_age_ms == 0
            || !(1..=50).contains(&criterion.consecutive)
        {
            return Err(invalid(
                "expected finite baseline and target, positive maximum age and 1–50 consecutive readings",
            ));
        }
        let (mut tx, _) = self.write().await?;
        subject.is_ongoing(&mut tx).await?;
        let revision: Option<i64> = sqlx::query_scalar("SELECT revision FROM supertag_v2_success_criteria WHERE subject=$1 ORDER BY revision DESC LIMIT 1")
            .bind(&criterion.subject).fetch_optional(&mut *tx).await?;
        if criterion.revision != revision.unwrap_or(0) as u64
            || criterion.revision >= i64::MAX as u64
        {
            return Err(StoreError::Conflict("criterion revision changed".into()));
        }
        criterion.revision += 1;
        sqlx::query("INSERT INTO supertag_v2_success_criteria (subject,revision,definition,actor,created_at_ms) VALUES ($1,$2,$3,$4,$5)")
            .bind(&criterion.subject).bind(criterion.revision as i64).bind(criterion.encode_to_vec()).bind(actor).bind(now_ms).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Outcome {
            criterion: Some(criterion),
            status: "unknown".into(),
            ..Default::default()
        })
    }

    pub async fn outcome(&self, subject: &str, now_ms: i64) -> Result<Outcome> {
        Subject::parse(subject)?;
        let mut tx = self.pool.begin().await?;
        // Keep wake accounting and the latest readings in the same snapshot.
        if !tx.backend_name().eq_ignore_ascii_case("sqlite") {
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
        }
        let state = load(&mut tx, subject)
            .await?
            .ok_or_else(|| StoreError::NotFound("criterion was not found".into()))?;
        tx.commit().await?;
        Ok(state.outcome(now_ms))
    }

    pub async fn record_observation(
        &self,
        observation: CriterionObservation,
        now_ms: i64,
        actor: &str,
    ) -> Result<Outcome> {
        operator(actor)?;
        let subject = Subject::parse(&observation.subject)?;
        name("event ID", &observation.event_id)?;
        if observation.observed_at_ms <= 0
            || observation.observed_at_ms > now_ms
            || observation.value.is_some_and(|v| !v.is_finite())
        {
            return Err(invalid(
                "expected a past or current observation time and a finite value or no value",
            ));
        }
        let (mut tx, _) = self.write().await?;
        let mut state = load(&mut tx, &observation.subject)
            .await?
            .ok_or_else(|| StoreError::NotFound("criterion was not found".into()))?;
        if observation.revision != state.criterion.revision
            || observation.source != state.criterion.source
        {
            return Err(StoreError::Conflict(
                "criterion revision or source changed".into(),
            ));
        }
        let prior: Option<Vec<u8>> = sqlx::query_scalar("SELECT observation FROM supertag_v2_criterion_observations WHERE subject=$1 AND revision=$2 AND event_id=$3")
            .bind(&observation.subject).bind(observation.revision as i64).bind(&observation.event_id).fetch_optional(&mut *tx).await?;
        if let Some(prior) = prior {
            if decode::<CriterionObservation>(prior)? != observation {
                return Err(StoreError::Conflict("event ID already used".into()));
            }
            tx.commit().await?;
            return Ok(state.outcome(now_ms));
        }
        if state
            .observations
            .first()
            .is_some_and(|o| o.observed_at_ms >= observation.observed_at_ms)
        {
            return Err(StoreError::Conflict(
                "observation must be newer than the previous reading".into(),
            ));
        }
        let ongoing = subject.is_ongoing(&mut tx).await?;
        state.observations.insert(0, observation.clone());
        state.observations.truncate(50);
        let run = Box::pin(state.assess(&mut tx, subject, ongoing, now_ms)).await?;
        sqlx::query("INSERT INTO supertag_v2_criterion_observations (subject,revision,event_id,observed_at_ms,observation,actor,received_at_ms,wake_run_id) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(&observation.subject).bind(observation.revision as i64).bind(&observation.event_id).bind(observation.observed_at_ms).bind(observation.encode_to_vec()).bind(actor).bind(now_ms).bind(run).execute(&mut *tx).await?;
        sqlx::query("UPDATE supertag_v2_success_criteria SET wakes=$3,alerted=$4 WHERE subject=$1 AND revision=$2")
            .bind(&observation.subject).bind(observation.revision as i64).bind(i64::from(state.wakes)).bind(i64::from(state.alerted)).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(state.outcome(now_ms))
    }
}

pub(crate) async fn completion_blocker_in(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
    now_ms: i64,
) -> Result<Option<String>> {
    let Some(state) = load(tx, &format!("project:{project_id}")).await? else {
        return Ok(None);
    };
    let status = state.status(now_ms);
    Ok((status != "met").then(|| {
        format!("Success criterion is {status}. Current evidence meeting the target is required.")
    }))
}

pub(crate) async fn completion_evidence_in(
    tx: &mut Transaction<'_, Any>,
    project_id: &str,
    now_ms: i64,
) -> Result<Option<String>> {
    let Some(state) = load(tx, &format!("project:{project_id}")).await? else {
        return Ok(None);
    };
    let c = &state.criterion;
    let reading = state
        .observations
        .first()
        .and_then(|o| o.value.map(|v| format!("{v:?} at {} ms", o.observed_at_ms)))
        .unwrap_or_else(|| "none".into());
    Ok(Some(format!(
        "Criterion revision {}: {}. Baseline {:?}, target {} {:?}, latest reading {reading}.",
        c.revision,
        state.status(now_ms),
        c.baseline,
        if c.at_most { "<=" } else { ">=" },
        c.target
    )))
}
