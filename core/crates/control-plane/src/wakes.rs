//! Wakes: which Tag must take an inbox turn for which messages. A wake is a Tag message input
//! of the Tag's inbox Session (`crate::session_inputs`, kind 4), and the input queue is the only
//! record of a Tag message its recipient has not been given. A pending row (no Run yet) is
//! coalesced per Tag and conversation, so a burst of messages makes one turn; the inbox Run that
//! delivers it binds the row and records the seqs it delivered. A row with a due time wakes the
//! Tag; a held row (no due time) wakes nobody and is bound by the Tag's next inbox turn. An inbox
//! turn binds the rows of several sending Tags at once: the inbox exception to "a run binds only
//! inputs that share its requester and reply audience", under the receiving Tag's own policy
//! (`crate::mailbox`). Only direct messages make rows: a Workstream post wakes nobody and reaches
//! its members in the digest of their next turn.
//!
//! Only Tags' messages come through here, so only they count toward the wake limits: mutual wakes
//! per pair of Tags per originating Run, and Tag-originated wakes per woken Tag and per Project
//! per hour. A wake counts only when it would start an activation, meaning the Tag has no pending
//! wake already; coalesced wakes are free, and held rows count toward neither the limits nor the
//! backlog. Over a limit, a message gets a deferred wake. A wake the pair limit deferred while its
//! originating Run still runs is released when that Run ends, and after an hour at the latest.
//! Past the backlog, a message in a conversation with no wake waiting is held for the Tag's next
//! turn. Nothing is dropped, the sender is told why, and the operator gets one Inbox item per
//! limit and window.
use sqlx::{Any, Transaction};
use supertag_protocol::v2::RunState;
use uuid::Uuid;

use crate::{StoreError, store::Result};

/// A message continues a chain through at most this many inboxes.
pub(crate) const MAX_HOPS: i64 = 4;

/// A burst of messages within this window lands in one turn.
pub(crate) const DEBOUNCE_MS: i64 = 3_000;
/// A Tag with this many pending wakes gets no new wake.
pub(crate) const BACKLOG: i64 = 64;
/// Wake-limit windows are fixed hours.
pub(crate) const HOUR_MS: i64 = 3_600_000;

/// The defaults a Team's `spec.wakeLimits` overrides.
pub(crate) const DEFAULT_MUTUAL_PER_RUN: i64 = 3;
pub(crate) const DEFAULT_PER_TAG_PER_HOUR: i64 = 20;
pub(crate) const DEFAULT_PER_PROJECT_PER_HOUR: i64 = 60;

/// `supertag_v2_wake_limit_trips.scope` (and `supertag_v2_wake_counts.scope` for 1 and 2).
pub(crate) const LIMIT_TAG: i64 = 1;
pub(crate) const LIMIT_PROJECT: i64 = 2;
pub(crate) const LIMIT_PAIR: i64 = 3;

pub(crate) struct WakeRequest<'a> {
    /// The Tag to wake.
    pub tag_id: &'a str,
    /// The direct conversation the message is in.
    pub conversation_id: &'a str,
    pub sender_tag_id: &'a str,
    pub seq: i64,
    pub hops: i64,
    pub origin_run_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    /// The Team whose wake limits apply, if any.
    pub team_id: Option<&'a str>,
    pub now: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WakeOutcome {
    /// The message's row is due, now or deferred: the Tag takes a turn for it. False when the
    /// backlog held it for the Tag's next turn.
    pub woke: bool,
    /// Why the recipient was not woken now; the sender is told.
    pub deferred: Option<String>,
}

/// The wake limits that apply to a Team's messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    pub mutual_per_run: i64,
    pub per_tag_per_hour: i64,
    pub per_project_per_hour: i64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            mutual_per_run: DEFAULT_MUTUAL_PER_RUN,
            per_tag_per_hour: DEFAULT_PER_TAG_PER_HOUR,
            per_project_per_hour: DEFAULT_PER_PROJECT_PER_HOUR,
        }
    }
}

/// The Team's overrides over the defaults; a deleted or missing Team keeps the defaults.
pub(crate) async fn limits_in(
    tx: &mut Transaction<'_, Any>,
    team_id: Option<&str>,
) -> Result<Limits> {
    let mut limits = Limits::default();
    let Some(team_id) = team_id else {
        return Ok(limits);
    };
    let row: Option<(Option<i64>, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT wake_mutual_limit,wake_tag_hourly_limit,wake_project_hourly_limit
         FROM supertag_v2_teams WHERE team_id=$1",
    )
    .bind(team_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((mutual, tag, project)) = row {
        limits.mutual_per_run = mutual.unwrap_or(limits.mutual_per_run);
        limits.per_tag_per_hour = tag.unwrap_or(limits.per_tag_per_hour);
        limits.per_project_per_hour = project.unwrap_or(limits.per_project_per_hour);
    }
    Ok(limits)
}

/// A limit the wake would pass.
struct Trip {
    scope: i64,
    scope_id: String,
    window_start_ms: i64,
    limit: i64,
    /// When a deferred wake comes due at the latest.
    until_ms: i64,
    /// The running Run whose end releases a deferred wake sooner.
    release_run_id: Option<String>,
    /// Why the wake waits, without what happens next.
    reason: String,
}

fn times(count: i64) -> String {
    if count == 1 {
        "once".to_owned()
    } else {
        format!("{count} times")
    }
}

fn window_start(now: i64) -> i64 {
    now - now.rem_euclid(HOUR_MS)
}

fn pair<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    if a <= b { (a, b) } else { (b, a) }
}

async fn counted_in(
    tx: &mut Transaction<'_, Any>,
    scope: i64,
    scope_id: &str,
    window: i64,
) -> Result<i64> {
    let wakes: Option<i64> = sqlx::query_scalar(
        "SELECT wakes FROM supertag_v2_wake_counts
         WHERE scope=$1 AND scope_id=$2 AND window_start_ms=$3",
    )
    .bind(scope)
    .bind(scope_id)
    .bind(window)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(wakes.unwrap_or(0))
}

/// The first limit this wake would pass: the pair's, then the woken Tag's, then the Project's.
async fn trip_in(
    tx: &mut Transaction<'_, Any>,
    request: &WakeRequest<'_>,
    limits: Limits,
) -> Result<Option<Trip>> {
    let now = request.now;
    if let Some(origin) = request.origin_run_id
        && request.sender_tag_id != request.tag_id
    {
        let (a, b) = pair(request.sender_tag_id, request.tag_id);
        let wakes: Option<i64> = sqlx::query_scalar(
            "SELECT wakes FROM supertag_v2_wake_pairs
             WHERE origin_run_id=$1 AND tag_a=$2 AND tag_b=$3",
        )
        .bind(origin)
        .bind(a)
        .bind(b)
        .fetch_optional(&mut **tx)
        .await?;
        if wakes.unwrap_or(0) >= limits.mutual_per_run {
            // The limit is per originating Run: once that Run ends, its exchange is over.
            let state: Option<i64> =
                sqlx::query_scalar("SELECT state FROM supertag_v2_runs WHERE run_id=$1")
                    .bind(origin)
                    .fetch_optional(&mut **tx)
                    .await?;
            let running = state.is_some_and(|state| !ENDED.contains(&state));
            return Ok(Some(Trip {
                scope: LIMIT_PAIR,
                scope_id: format!("{origin}\n{a}\n{b}"),
                window_start_ms: 0,
                limit: limits.mutual_per_run,
                until_ms: now + HOUR_MS,
                release_run_id: running.then(|| origin.to_owned()),
                reason: format!(
                    "{a} and {b} already woke each other {} for Run {origin}",
                    times(limits.mutual_per_run)
                ),
            }));
        }
    }
    let window = window_start(now);
    if counted_in(tx, LIMIT_TAG, request.tag_id, window).await? >= limits.per_tag_per_hour {
        return Ok(Some(Trip {
            scope: LIMIT_TAG,
            scope_id: request.tag_id.to_owned(),
            window_start_ms: window,
            limit: limits.per_tag_per_hour,
            until_ms: window + HOUR_MS,
            release_run_id: None,
            reason: format!(
                "Tag {} was already woken {} this hour by other Tags",
                request.tag_id,
                times(limits.per_tag_per_hour)
            ),
        }));
    }
    if let Some(project) = request.project_id
        && counted_in(tx, LIMIT_PROJECT, project, window).await? >= limits.per_project_per_hour
    {
        return Ok(Some(Trip {
            scope: LIMIT_PROJECT,
            scope_id: project.to_owned(),
            window_start_ms: window,
            limit: limits.per_project_per_hour,
            until_ms: window + HOUR_MS,
            release_run_id: None,
            reason: format!(
                "Project {project} already woke its Tags {} this hour",
                times(limits.per_project_per_hour)
            ),
        }));
    }
    Ok(None)
}

/// Counts a wake that starts an activation against every limit it is under.
async fn count_in(tx: &mut Transaction<'_, Any>, request: &WakeRequest<'_>) -> Result<()> {
    if let Some(origin) = request.origin_run_id
        && request.sender_tag_id != request.tag_id
    {
        let (a, b) = pair(request.sender_tag_id, request.tag_id);
        sqlx::query(
            "INSERT INTO supertag_v2_wake_pairs (origin_run_id,tag_a,tag_b,wakes)
             VALUES ($1,$2,$3,1) ON CONFLICT(origin_run_id,tag_a,tag_b)
             DO UPDATE SET wakes=supertag_v2_wake_pairs.wakes+1",
        )
        .bind(origin)
        .bind(a)
        .bind(b)
        .execute(&mut **tx)
        .await?;
    }
    let window = window_start(request.now);
    let mut scopes = vec![(LIMIT_TAG, request.tag_id)];
    if let Some(project) = request.project_id {
        scopes.push((LIMIT_PROJECT, project));
    }
    for (scope, id) in scopes {
        sqlx::query(
            "INSERT INTO supertag_v2_wake_counts (scope,scope_id,window_start_ms,wakes)
             VALUES ($1,$2,$3,1) ON CONFLICT(scope,scope_id,window_start_ms)
             DO UPDATE SET wakes=supertag_v2_wake_counts.wakes+1",
        )
        .bind(scope)
        .bind(id)
        .bind(window)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// One operator Inbox item per tripped limit and window; each message it holds is counted.
async fn record_trip_in(
    tx: &mut Transaction<'_, Any>,
    request: &WakeRequest<'_>,
    trip: &Trip,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO supertag_v2_wake_limit_trips
            (scope,scope_id,window_start_ms,team_id,project_id,sender_tag_id,recipient_tag_id,
             wake_limit,held,tripped_at_ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,1,$9)
         ON CONFLICT(scope,scope_id,window_start_ms)
         DO UPDATE SET held=supertag_v2_wake_limit_trips.held+1",
    )
    .bind(trip.scope)
    .bind(&trip.scope_id)
    .bind(trip.window_start_ms)
    .bind(request.team_id)
    .bind(request.project_id)
    .bind(request.sender_tag_id)
    .bind(request.tag_id)
    .bind(trip.limit)
    .bind(request.now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Wakes the Tag for a Tag's message, within the wake limits, and says why when it waits.
///
/// The Tag's pending row for the conversation is written or coalesced: it keeps its first seq
/// and origin, and takes the highest hops, the latest seq, and the earliest due time. A message is
/// due after [`DEBOUNCE_MS`], so a burst lands in one turn. Over a wake limit it is due when the
/// limit resets. Past the backlog it is written as a held row instead (`woke: false`), which the
/// Tag's next inbox turn binds.
pub(crate) async fn wake_in(
    tx: &mut Transaction<'_, Any>,
    request: &WakeRequest<'_>,
) -> Result<WakeOutcome> {
    let (pending, active, same): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*),
                COUNT(CASE WHEN deferred_reason IS NULL THEN 1 END),
                COUNT(CASE WHEN conversation_id=$2 THEN 1 END)
         FROM supertag_v2_session_inputs
         WHERE tag_id=$1 AND run_id IS NULL AND conversation_id IS NOT NULL
           AND not_before_ms IS NOT NULL",
    )
    .bind(request.tag_id)
    .bind(request.conversation_id)
    .fetch_one(&mut **tx)
    .await?;
    // `None` holds the message: it waits for the Tag's next inbox turn and wakes nobody.
    let mut not_before = Some(request.now + DEBOUNCE_MS);
    let mut deferred_reason = None;
    let mut release_run_id = None;
    let mut notice = None;
    if same == 0 && pending >= BACKLOG {
        not_before = None;
        notice = Some(format!(
            "Tag {} is behind; it sees this in its next turn.",
            request.tag_id
        ));
    } else if active == 0 {
        // A Tag with a pending wake takes a turn anyway: this wake starts nothing and is free.
        let limits = limits_in(tx, request.team_id).await?;
        match trip_in(tx, request, limits).await? {
            Some(trip) => {
                record_trip_in(tx, request, &trip).await?;
                let when = match &trip.release_run_id {
                    Some(run) => format!("when Run {run} ends"),
                    None => "when the limit resets".to_owned(),
                };
                notice = Some(format!(
                    "{}; Tag {} gets this message {when}, within the hour.",
                    trip.reason, request.tag_id
                ));
                not_before = Some(trip.until_ms);
                deferred_reason = Some(trip.reason);
                release_run_id = trip.release_run_id;
            }
            None => count_in(tx, request).await?,
        }
    }
    let position = crate::store::increment_order(tx).await?;
    let wake_id = Uuid::new_v4().simple().to_string();
    // A due time wins over held (none), and the earlier due time over a later one; the reason it
    // waits and the Run that releases it follow the winning due time. A held message coalesced
    // into a pending wake is delivered with it.
    sqlx::query(
        "INSERT INTO supertag_v2_session_inputs
            (input_id,tag_id,session_id,position,kind,source_key,requester,audience,
             conversation_id,first_seq,last_seq,hops,
             origin_run_id,project_id,not_before_ms,deferred_reason,release_run_id,
             created_at_ms)
         VALUES ($1,$2,$3,$4,4,$5,$6,'',$7,$8,$8,$9,$10,$11,$12,$13,$14,$15)
         ON CONFLICT(tag_id,conversation_id) WHERE run_id IS NULL AND conversation_id IS NOT NULL
         DO UPDATE SET
            last_seq=CASE WHEN excluded.last_seq>supertag_v2_session_inputs.last_seq
                THEN excluded.last_seq ELSE supertag_v2_session_inputs.last_seq END,
            hops=CASE WHEN excluded.hops>supertag_v2_session_inputs.hops
                THEN excluded.hops ELSE supertag_v2_session_inputs.hops END,
            deferred_reason=CASE WHEN excluded.not_before_ms IS NOT NULL
                AND (supertag_v2_session_inputs.not_before_ms IS NULL
                  OR excluded.not_before_ms<supertag_v2_session_inputs.not_before_ms)
                THEN excluded.deferred_reason ELSE supertag_v2_session_inputs.deferred_reason END,
            release_run_id=CASE WHEN excluded.not_before_ms IS NOT NULL
                AND (supertag_v2_session_inputs.not_before_ms IS NULL
                  OR excluded.not_before_ms<supertag_v2_session_inputs.not_before_ms)
                THEN excluded.release_run_id ELSE supertag_v2_session_inputs.release_run_id END,
            not_before_ms=CASE WHEN excluded.not_before_ms IS NOT NULL
                AND (supertag_v2_session_inputs.not_before_ms IS NULL
                  OR excluded.not_before_ms<supertag_v2_session_inputs.not_before_ms)
                THEN excluded.not_before_ms ELSE supertag_v2_session_inputs.not_before_ms END",
    )
    .bind(&wake_id)
    .bind(request.tag_id)
    .bind(format!("inbox:{}", request.tag_id))
    .bind(position)
    .bind(format!("wake\n{wake_id}"))
    .bind(format!("tag:{}", request.sender_tag_id))
    .bind(request.conversation_id)
    .bind(request.seq)
    .bind(request.hops)
    .bind(request.origin_run_id)
    .bind(request.project_id)
    .bind(not_before)
    .bind(deferred_reason)
    .bind(release_run_id)
    .bind(request.now)
    .execute(&mut **tx)
    .await?;
    Ok(WakeOutcome {
        woke: not_before.is_some(),
        deferred: notice,
    })
}

/// Counts a Tag's message that starts a turn of its own instead of joining the recipient's inbox:
/// a reply returned to the Session that asked (`crate::mailbox::replies`). The turn is always an
/// activation, so it counts against every limit it is under. False when it would pass one, and
/// then nothing is counted: the caller wakes the inbox with [`wake_in`] instead, which defers the
/// wake and tells the sender and the operator.
pub(crate) async fn turn_in(
    tx: &mut Transaction<'_, Any>,
    request: &WakeRequest<'_>,
) -> Result<bool> {
    Ok(turn_refusal_in(tx, request).await?.is_none())
}

/// [`turn_in`] for a caller that tells its sender why: the limit the turn would pass, and then
/// nothing is counted, or `None` once the turn is counted.
pub(crate) async fn turn_refusal_in(
    tx: &mut Transaction<'_, Any>,
    request: &WakeRequest<'_>,
) -> Result<Option<String>> {
    let limits = limits_in(tx, request.team_id).await?;
    if let Some(trip) = trip_in(tx, request, limits).await? {
        return Ok(Some(trip.reason));
    }
    count_in(tx, request).await?;
    Ok(None)
}

/// The states in which a Run has ended.
const ENDED: [i64; 3] = [
    RunState::Succeeded as i64,
    RunState::Failed as i64,
    RunState::Cancelled as i64,
];

/// Releases the wakes the pair limit deferred until `run_id` ends: they are due now, and keep
/// the reason they waited. Returns how many it released. Called in the transaction that ends the
/// Run.
pub(crate) async fn release_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
    now: i64,
) -> Result<u64> {
    Ok(sqlx::query(
        "UPDATE supertag_v2_session_inputs SET release_run_id=NULL,
            not_before_ms=CASE WHEN not_before_ms>$1 THEN $1 ELSE not_before_ms END
         WHERE run_id IS NULL AND release_run_id=$2",
    )
    .bind(now)
    .bind(run_id)
    .execute(&mut **tx)
    .await?
    .rows_affected())
}

/// Releases the deferred wakes of every originating Run that has ended, for a Run that ended
/// without passing through [`release_in`], such as one its Project cancelled.
pub(crate) async fn release_ended_in(tx: &mut Transaction<'_, Any>, now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE supertag_v2_session_inputs SET release_run_id=NULL,
            not_before_ms=CASE WHEN not_before_ms>$1 THEN $1 ELSE not_before_ms END
         WHERE run_id IS NULL AND release_run_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM supertag_v2_runs t
            WHERE t.run_id=supertag_v2_session_inputs.release_run_id AND t.state IN ($2,$3,$4))",
    )
    .bind(now)
    .bind(ENDED[0])
    .bind(ENDED[1])
    .bind(ENDED[2])
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The hops and originating Run of a message the Run sends. An inbox turn, a turn that a reply
/// returned to its Session or another Session's message started, or an approval continuation of
/// one of them, continues the chain of the deepest message delivered to it; any other Run starts
/// a chain of its own.
pub(crate) async fn origin_in(
    tx: &mut Transaction<'_, Any>,
    run_id: &str,
) -> Result<(i64, String)> {
    // An approval continuation has no delivered wakes of its own: follow the decisions back to the
    // Run that asked.
    let deepest: Option<(i64, Option<String>, i64, i64)> = sqlx::query_as(
        "WITH RECURSIVE source_runs(run_id) AS (
            SELECT CAST($1 AS TEXT)
            UNION
            SELECT w.run_id FROM supertag_v2_approval_waits w
            JOIN source_runs s ON w.continuation_run_id=s.run_id
        ) SELECT w.hops,w.origin_run_id,w.created_at_ms,w.position
          FROM supertag_v2_session_inputs w
          JOIN source_runs s ON w.run_id=s.run_id
          WHERE w.conversation_id IS NOT NULL
          UNION ALL
          SELECT m.hops,m.origin_run_id,m.created_at_ms,0
          FROM supertag_v2_message_asks k
          JOIN source_runs s ON k.answer_run_id=s.run_id
          JOIN supertag_v2_messages m ON m.message_id=k.answer_message_id
          UNION ALL
          SELECT m.hops,m.origin_run_id,m.created_at_ms,0
          FROM supertag_v2_session_messages d
          JOIN source_runs s ON d.run_id=s.run_id
          JOIN supertag_v2_messages m ON m.message_id=d.message_id
          ORDER BY 1 DESC,3,4 LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((hops, origin, _, _)) = deepest else {
        return Ok((0, run_id.to_owned()));
    };
    let hops = hops + 1;
    if hops > MAX_HOPS {
        return Err(StoreError::FailedPrecondition(
            "this message would continue a chain through more than four inboxes".into(),
        ));
    }
    Ok((hops, origin.unwrap_or_else(|| run_id.to_owned())))
}

/// Tags with a wake due now that may take a new inbox turn, longest due first. A held message is
/// never due. A retired Tag takes no turns; a Tag whose inbox turn waits or is claimed (a Queued
/// or Claimed Run that reserved Tag messages) gets no second one; a Tag whose
/// Workspace changed since its last inbox turn keeps its mail pending. Only Workspace changes are
/// filtered here; `insert_run` checks the rest of the accepted policy.
pub(crate) async fn due_recipients_in(
    tx: &mut Transaction<'_, Any>,
    now: i64,
    limit: i64,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT w.tag_id FROM supertag_v2_session_inputs w
         JOIN supertag_v2_tags tag ON tag.tag_id=w.tag_id
         WHERE w.run_id IS NULL AND w.conversation_id IS NOT NULL AND w.not_before_ms<=$1
           AND tag.retired_at_ms IS NULL
           AND NOT EXISTS (SELECT 1 FROM supertag_v2_runs t
             WHERE t.tag_id=w.tag_id AND t.session_id=w.session_id AND t.state IN ($3,$4)
             AND EXISTS (SELECT 1 FROM supertag_v2_session_inputs r
               WHERE r.admitted_run_id=t.run_id AND r.conversation_id IS NOT NULL))
           AND NOT EXISTS (SELECT 1 FROM supertag_v2_runs previous
             WHERE previous.tag_id=w.tag_id
             AND previous.session_id=('inbox:' || w.tag_id)
             AND (COALESCE(previous.workspace_id,'')<>COALESCE(tag.workspace_id,'')
               OR COALESCE(previous.workspace_base_ref,'')<>COALESCE(tag.workspace_base_ref,'')
               OR (tag.workspace_base_ref IS NULL
                 AND COALESCE(previous.workspace_base_commit,'')<>COALESCE(tag.workspace_base_commit,''))))
           AND {}
         GROUP BY w.tag_id
         ORDER BY MIN(w.not_before_ms),MIN(w.created_at_ms),w.tag_id
         LIMIT $2",
        crate::maintenance::due(crate::maintenance::MAILBOX, "w.tag_id", "$1"),
    ))
    .bind(now)
    .bind(limit)
    .bind(supertag_protocol::v2::RunState::Queued as i64)
    .bind(supertag_protocol::v2::RunState::Claimed as i64)
    .fetch_all(&mut **tx)
    .await?)
}
