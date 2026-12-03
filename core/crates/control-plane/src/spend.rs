//! Operator spend report. Each claimed Attempt is counted once, with its
//! latest native usage receipt and its cumulative reported or estimated cost,
//! matching the evidence that Objective budget accounting uses.
use std::collections::{BTreeMap, HashMap};

use prost::Message;
use sqlx::Row;
use supertag_protocol::v2::*;
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store,
    store::{Result, invalid},
    usage::{effective_total, usage_row},
};

const DAY_MS: i64 = 86_400_000;
/// The Team grouping's key for the Attempts of Tags with no home Team.
const NO_HOME_TEAM: &str = "no-home-team";

#[derive(Default)]
struct Totals {
    name: String,
    attempts: u64,
    cost: BTreeMap<String, u64>,
    unknown_cost: u64,
    estimated_cost: u64,
    unpriced: BTreeMap<String, u64>,
    unpriced_tokens: u64,
    tokens: Option<u64>,
    unknown_tokens: u64,
    budget: Option<SpendBudget>,
}

impl Totals {
    fn add(&mut self, other: &Totals) {
        self.attempts += other.attempts;
        for (currency, amount) in &other.cost {
            let total = self.cost.entry(currency.clone()).or_default();
            *total = total.saturating_add(*amount);
        }
        self.unknown_cost += other.unknown_cost;
        self.estimated_cost += other.estimated_cost;
        for (model, attempts) in &other.unpriced {
            *self.unpriced.entry(model.clone()).or_default() += attempts;
        }
        self.unpriced_tokens = self.unpriced_tokens.saturating_add(other.unpriced_tokens);
        if let Some(tokens) = other.tokens {
            self.tokens = Some(self.tokens.unwrap_or(0).saturating_add(tokens));
        }
        self.unknown_tokens += other.unknown_tokens;
    }

    fn group(self, key: String) -> SpendGroup {
        SpendGroup {
            key,
            name: self.name,
            attempts: self.attempts,
            reported_cost: self
                .cost
                .into_iter()
                .map(|(currency, amount_minor)| SpendAmount {
                    currency,
                    amount_minor,
                })
                .collect(),
            unknown_cost_attempts: self.unknown_cost,
            estimated_cost_attempts: self.estimated_cost,
            unpriced_models: self
                .unpriced
                .into_iter()
                .map(|(model, attempts)| SpendUnpricedModel { model, attempts })
                .collect(),
            unpriced_tokens: self.unpriced_tokens,
            reported_tokens: self.tokens,
            unknown_token_attempts: self.unknown_tokens,
            budget: self.budget,
            parent: String::new(),
            rolled_up: None,
        }
    }
}

impl Store {
    pub async fn spend_report(&self, request: &GetSpendRequest) -> Result<SpendReport> {
        let by = match SpendGrouping::try_from(request.by)
            .map_err(|_| invalid("unknown spend grouping"))?
        {
            SpendGrouping::Unspecified | SpendGrouping::Objective => SpendGrouping::Objective,
            other => other,
        };
        if let Some(since) = request.since_ms
            && since < 0
        {
            return Err(invalid("since must not precede the Unix epoch"));
        }
        // One row per claimed Attempt. The latest native receipt is a single
        // keyed lookup per Attempt through the native usage primary key.
        let rows = sqlx::query(
            "SELECT c.attempt_id, c.claimed_at_ms, c.attempt_execution, t.tag_id, tag.name AS tag_name, \
             ot.objective_id, o.budget_limit_minor, o.budget_currency, \
             u.amount_minor, u.currency, u.estimated, \
             n.input_tokens, n.cached_input_tokens, n.output_tokens, n.observed_model, n.total_tokens \
             FROM supertag_v2_claims c \
             JOIN supertag_v2_tasks t ON t.task_id=c.task_id \
             JOIN supertag_v2_tags tag ON tag.tag_id=t.tag_id \
             LEFT JOIN supertag_v2_objective_tasks ot ON ot.task_id=c.task_id \
             LEFT JOIN supertag_v2_objectives o ON o.objective_id=ot.objective_id \
             LEFT JOIN supertag_v2_attempt_usage u ON u.attempt_id=c.attempt_id \
             LEFT JOIN supertag_v2_native_usage n ON n.attempt_id=c.attempt_id AND n.sequence=\
               (SELECT MAX(latest.sequence) FROM supertag_v2_native_usage latest WHERE latest.attempt_id=c.attempt_id) \
             WHERE c.attempt_id IS NOT NULL AND ($1 < 0 OR (c.claimed_at_ms IS NOT NULL AND c.claimed_at_ms >= $1)) \
             ORDER BY c.attempt_id",
        )
        .bind(request.since_ms.unwrap_or(-1))
        .fetch_all(&self.pool)
        .await?;
        // Each Tag's home Team as membership stands now, by the one rule Tags follow.
        let mut homes = HashMap::<String, String>::new();
        if by == SpendGrouping::Team {
            let rows = sqlx::query(concat!(
                "SELECT tag.tag_id,",
                crate::tags::home_team_sql!("tag.tag_id"),
                " AS home_team FROM supertag_v2_tags tag"
            ))
            .fetch_all(&self.pool)
            .await?;
            for row in rows {
                if let Some(home) = row.try_get::<Option<String>, _>("home_team")? {
                    homes.insert(row.try_get("tag_id")?, home);
                }
            }
        }
        let mut groups = BTreeMap::<String, Totals>::new();
        for row in rows {
            let key = match by {
                SpendGrouping::Tag => row.try_get::<String, _>("tag_id")?,
                // Empty, which no Team's ID is, for a Tag with no home Team.
                SpendGrouping::Team => homes
                    .get(&row.try_get::<String, _>("tag_id")?)
                    .cloned()
                    .unwrap_or_default(),
                SpendGrouping::Day => match row.try_get::<Option<i64>, _>("claimed_at_ms")? {
                    Some(at) => day(at),
                    None => "undated".into(),
                },
                _ => row
                    .try_get::<Option<String>, _>("objective_id")?
                    .unwrap_or_else(|| "unassigned".into()),
            };
            let group = groups.entry(key).or_default();
            if group.attempts == 0 {
                if by == SpendGrouping::Tag {
                    group.name = row
                        .try_get::<Option<String>, _>("tag_name")?
                        .unwrap_or_else(|| row.try_get("tag_id").unwrap_or_default());
                }
                if by == SpendGrouping::Objective
                    && let Some(limit) = row.try_get::<Option<i64>, _>("budget_limit_minor")?
                {
                    group.budget = Some(SpendBudget {
                        limit_minor: limit as u64,
                        currency: row.try_get("budget_currency")?,
                    });
                }
            }
            group.attempts += 1;
            let native = match row.try_get::<Option<i64>, _>("input_tokens")? {
                Some(_) => Some(usage_row(&row)?),
                None => None,
            };
            let cost = row
                .try_get::<Option<i64>, _>("amount_minor")?
                .zip(row.try_get::<Option<String>, _>("currency")?);
            match cost {
                Some((amount, currency)) => {
                    if row.try_get::<Option<i64>, _>("estimated")? == Some(1) {
                        group.estimated_cost += 1;
                    }
                    let total = group.cost.entry(currency).or_default();
                    *total = total.saturating_add(amount as u64);
                }
                None => {
                    group.unknown_cost += 1;
                    // Like TypeScript, only a harness that estimates cost from a
                    // price table (Codex, Cursor) leaves an unpriced model; any other
                    // harness simply reported no cost.
                    let execution = row
                        .try_get::<Option<Vec<u8>>, _>("attempt_execution")?
                        .and_then(|bytes| AttemptExecutionSelection::decode(bytes.as_slice()).ok());
                    let priced_harness = execution.as_ref().is_some_and(|execution| {
                        matches!(
                            execution.harness_kind(),
                            HarnessKind::Codex | HarnessKind::Cursor
                        )
                    });
                    if let Some(usage) = native.as_ref().filter(|_| priced_harness) {
                        let selected = execution
                            .and_then(|execution| execution.selection)
                            .and_then(|selection| selection.model);
                        if let Some(model) = selected.or_else(|| usage.observed_model.clone()) {
                            *group.unpriced.entry(model).or_default() += 1;
                            group.unpriced_tokens = group
                                .unpriced_tokens
                                .saturating_add(effective_total(usage)?);
                        }
                    }
                }
            }
            match &native {
                Some(usage) => {
                    group.tokens = Some(
                        group
                            .tokens
                            .unwrap_or(0)
                            .saturating_add(effective_total(usage)?),
                    );
                }
                None => group.unknown_tokens += 1,
            }
        }
        Ok(SpendReport {
            by: by as i32,
            since_ms: request.since_ms,
            groups: if by == SpendGrouping::Team {
                self.team_groups(groups).await?
            } else {
                groups
                    .into_iter()
                    .map(|(key, totals)| totals.group(key))
                    .collect()
            },
        })
    }

    /// The Team grouping's groups from each home Team's own totals: every Team with an Attempt
    /// in it or under it, a Team before the Teams under it and Teams side by side by name, each
    /// with its totals rolled up the tree, then the Tags with no home Team.
    async fn team_groups(&self, mut own: BTreeMap<String, Totals>) -> Result<Vec<SpendGroup>> {
        let rows = sqlx::query(
            "SELECT team_id,name,parent_team_id FROM supertag_v2_teams ORDER BY name,team_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut parents = HashMap::<String, String>::new();
        let mut names = HashMap::<String, String>::new();
        // The Teams under each Team, and under none (the empty key), by name.
        let mut under = HashMap::<String, Vec<String>>::new();
        for row in rows {
            let id: String = row.try_get("team_id")?;
            let parent = row
                .try_get::<Option<String>, _>("parent_team_id")?
                .unwrap_or_default();
            under.entry(parent.clone()).or_default().push(id.clone());
            names.insert(id.clone(), row.try_get("name")?);
            parents.insert(id, parent);
        }
        let mut rolled = HashMap::<String, Totals>::new();
        for (key, totals) in &own {
            let mut team = Some(key);
            // A tree has three levels, so a Team has at most two above it.
            for _ in 0..3 {
                let Some(id) = team else { break };
                rolled.entry(id.clone()).or_default().add(totals);
                team = parents.get(id).filter(|parent| !parent.is_empty());
            }
        }
        let mut groups = Vec::new();
        let mut next: Vec<String> = under.remove("").unwrap_or_default();
        next.reverse();
        while let Some(id) = next.pop() {
            let Some(total) = rolled.remove(&id) else {
                continue;
            };
            next.extend(under.remove(&id).unwrap_or_default().into_iter().rev());
            let mut group = own.remove(&id).unwrap_or_default().group(id.clone());
            group.name = names.remove(&id).unwrap_or_default();
            group.parent = parents.remove(&id).unwrap_or_default();
            group.rolled_up = Some(Box::new(total.group(String::new())));
            groups.push(group);
        }
        if let Some(total) = rolled.remove("") {
            let mut group = total.group(NO_HOME_TEAM.into());
            group.rolled_up = Some(Box::new(SpendGroup {
                key: String::new(),
                ..group.clone()
            }));
            groups.push(group);
        }
        Ok(groups)
    }
}

/// UTC calendar day without a date library: civil-from-days (Howard Hinnant).
fn day(at_ms: i64) -> String {
    let days = at_ms.div_euclid(DAY_MS);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

impl ControlPlane {
    pub fn spend_service(&self) -> spend_server::SpendServer<Self> {
        spend_server::SpendServer::new(self.clone())
            .max_decoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES)
            .max_encoding_message_size(supertag_protocol::MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl spend_server::Spend for ControlPlane {
    async fn get_spend(
        &self,
        request: Request<GetSpendRequest>,
    ) -> std::result::Result<Response<SpendReport>, Status> {
        self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store.spend_report(request.get_ref()).await?,
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_days() {
        assert_eq!(super::day(0), "1970-01-01");
        assert_eq!(super::day(951_782_400_000), "2000-02-29");
        assert_eq!(super::day(1_794_441_599_999), "2026-11-11");
        assert_eq!(super::day(-1), "1969-12-31");
    }
}
