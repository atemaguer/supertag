use anyhow::Result;
use clap::Subcommand;
use serde_json::json;
use supertag_protocol::v2::{CriterionObservation, GetOutcomeRequest, SuccessCriterion};

use crate::{Connection, connect_operator, projects, request};

#[derive(Subcommand)]
pub enum OutcomeCommand {
    /// Define a measurable goal.
    Set {
        /// Use project:ID or duty:ROLE:RESPONSIBILITY.
        subject: String,
        /// Measurement name and units.
        #[arg(long)]
        measure: String,
        /// Label identifying the collector.
        #[arg(long)]
        source: String,
        /// Starting value for comparison.
        #[arg(long, allow_negative_numbers = true)]
        baseline: f64,
        /// Threshold that counts as success.
        #[arg(long, allow_negative_numbers = true)]
        target: f64,
        /// Meet the goal at or below the target. By default higher is better.
        #[arg(long)]
        at_most: bool,
        /// How long a measurement stays current, in milliseconds.
        #[arg(long)]
        max_age_ms: u64,
        /// Consecutive misses before alerting on ongoing work.
        #[arg(long, default_value_t = 1)]
        consecutive: u32,
        /// Maximum wake-ups for this revision. Zero only records measurements.
        #[arg(long, default_value_t = 0)]
        wake_limit: u32,
        /// Current revision, required when replacing an existing goal.
        #[arg(long, default_value_t = 0)]
        expected_revision: u64,
    },
    /// Submit a measurement.
    Observe {
        /// Use project:ID or duty:ROLE:RESPONSIBILITY.
        subject: String,
        /// Collector label matching the goal.
        #[arg(long)]
        source: String,
        /// Revision returned when setting the goal.
        #[arg(long)]
        revision: u64,
        /// Stable identifier for retries of the same measurement.
        #[arg(long)]
        event_id: String,
        /// Time measured, in Unix milliseconds.
        #[arg(long)]
        observed_at_ms: i64,
        /// Observed value in the units of the goal.
        #[arg(
            long,
            allow_negative_numbers = true,
            required_unless_present = "missing"
        )]
        value: Option<f64>,
        /// Report that no value was available.
        #[arg(long, conflicts_with = "value")]
        missing: bool,
    },
}

pub async fn run(connection: Connection, command: OutcomeCommand) -> Result<()> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = projects::client(channel);
    let result = match command {
        OutcomeCommand::Set {
            subject,
            measure,
            source,
            baseline,
            target,
            at_most,
            max_age_ms,
            consecutive,
            wake_limit,
            expected_revision,
        } => {
            client
                .set_success_criterion(request(
                    SuccessCriterion {
                        subject,
                        measure,
                        source,
                        baseline,
                        target,
                        at_most,
                        max_age_ms,
                        consecutive,
                        wake_limit,
                        revision: expected_revision,
                    },
                    &token,
                )?)
                .await?
        }
        OutcomeCommand::Observe {
            subject,
            source,
            revision,
            event_id,
            observed_at_ms,
            value,
            ..
        } => {
            client
                .record_observation(request(
                    CriterionObservation {
                        subject,
                        source,
                        revision,
                        event_id,
                        observed_at_ms,
                        value,
                    },
                    &token,
                )?)
                .await?
        }
    }
    .into_inner();
    crate::terminal::print_json(&output(result)?)?;
    Ok(())
}

pub(crate) async fn fetch(
    channel: supertag_protocol::negotiation::ProtocolChannel,
    token: &str,
    subject: String,
) -> Result<serde_json::Value> {
    output(
        projects::client(channel)
            .get_outcome(request(GetOutcomeRequest { subject }, token)?)
            .await?
            .into_inner(),
    )
}

fn output(result: supertag_protocol::v2::Outcome) -> Result<serde_json::Value> {
    let goal = result
        .criterion
        .ok_or_else(|| anyhow::anyhow!("missing success criterion"))?;
    Ok(json!({
        "subject":goal.subject,"revision":goal.revision,"measure":goal.measure,"source":goal.source,
        "baseline":goal.baseline,"target":goal.target,"at_most":goal.at_most,"max_age_ms":goal.max_age_ms,
        "consecutive":goal.consecutive,"wake_limit":goal.wake_limit,"wakes":result.wakes,"status":result.status,
        "observations":result.observations.into_iter().map(|sample| json!({
            "event_id":sample.event_id,"observed_at_ms":sample.observed_at_ms,"value":sample.value
        })).collect::<Vec<_>>(),
    }))
}
