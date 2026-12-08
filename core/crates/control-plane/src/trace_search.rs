//! The search index of traces: a bounded full-text index of the steps of each Task Attempt's
//! normalized trace, kept in this database whichever store holds the trace itself.
//!
//! The Attempt's Worker derives a step's index text after redaction and sends it here
//! ([`Store::index_trace_steps`]); the Control Plane never reads a trace to index it. A search
//! returns pointers (Task, Task Attempt, step) with a short snippet, and its reader fetches the
//! step from the trace. Operators search every trace ([`Store::search_traces`]); a Tag's turn
//! searches the traces `read_trace` would let it read, and no others
//! ([`Store::search_tag_traces`]).
//!
//! SQLite indexes with FTS5 and PostgreSQL with a GIN index over a `simple` `tsvector`. A query
//! is plain text: no character of it reaches either engine as syntax ([`terms`]).
use sqlx::{Any, Row, any::AnyRow};
use supertag_protocol::{
    traces::{
        DEFAULT_SEARCH_HITS, MAX_INDEX_BATCH_STEPS, MAX_INDEX_BYTES, MAX_INDEXED_STEPS,
        MAX_SEARCH_HITS, MAX_SEARCH_QUERY_CHARS, MAX_SNIPPET_BYTES, index_text, valid_index_step,
    },
    v2::*,
};

use crate::{
    AttemptAccess, HostAuthority, Store, StoreError,
    policy::operator,
    store::{Result, invalid, name},
};

/// What a step's ID leaves for its place in the call that indexed it.
const IDS_PER_CALL: i64 = 4096;

/// The `tsvector` PostgreSQL indexes, as migration 0148 wrote it: a search must use this same
/// expression to use the index. ASCII punctuation becomes spaces, so a path or a dotted name is
/// indexed as its words.
const POSTGRES_VECTOR: &str = "to_tsvector('simple'::regconfig, translate(s.text, '!\"#$%&''()*+,-./:;<=>?@[' || chr(92) || ']^_`{|}~', repeat(' ', 32)))";

/// The words of `text`: its runs of letters and digits, in lower case.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// A query's terms, each the words that must be side by side in a step, in that order; every
/// term must be in the step. A term is what whitespace separates, or what double quotes
/// enclose, so `read_trace` and `"read trace"` are each one term of two words. Only letters
/// and digits survive: no input is an operator, a column name, or a syntax error.
pub(crate) fn terms(query: &str) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    for (index, part) in query.split('"').enumerate() {
        // Every second part is inside quotes; one left open runs to the end.
        if index % 2 == 1 {
            found.push(words(part).collect::<Vec<_>>());
        } else {
            found.extend(
                part.split_whitespace()
                    .map(|chunk| words(chunk).collect::<Vec<_>>()),
            );
        }
    }
    found.retain(|term| !term.is_empty());
    found
}

/// At most [`MAX_SNIPPET_BYTES`] of `text` around the first word that is one of the query's,
/// or its start. Line breaks and other control characters become spaces.
fn snippet(text: &str, terms: &[Vec<String>]) -> String {
    const MARK: &str = "…";
    const LEAD: usize = 60;
    let mut at = 0;
    let mut start = None;
    for (index, character) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        if character.is_alphanumeric() {
            start.get_or_insert(index);
            continue;
        }
        if let Some(begun) = start.take() {
            let word = text[begun..index].to_lowercase();
            if terms.iter().flatten().any(|wanted| *wanted == word) {
                at = begun;
                break;
            }
        }
    }
    let budget = MAX_SNIPPET_BYTES - 2 * MARK.len();
    let mut from = at
        .saturating_sub(LEAD)
        .min(text.len().saturating_sub(budget));
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let window = supertag_protocol::traces::cut(&text[from..], budget);
    let cut: String = window
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    format!(
        "{}{}{}",
        if from > 0 { MARK } else { "" },
        cut.trim(),
        if from + window.len() < text.len() {
            MARK
        } else {
            ""
        }
    )
}

/// What narrows a search besides its words.
#[derive(Default)]
struct Scope<'a> {
    tag: Option<&'a str>,
    session: Option<&'a str>,
    /// The only Sessions to search, as a JSON array of their IDs.
    sessions: Option<String>,
    harness: Option<&'a str>,
    since_ms: Option<i64>,
    until_ms: Option<i64>,
    /// Only steps of finished Tasks, as `read_trace` reads.
    finished: bool,
}

/// One value a search binds.
enum Bound {
    Text(String),
    Number(i64),
}

/// The `FROM` and `WHERE` of a search for `terms` in `scope`, and what it binds, in order.
fn matching(sqlite: bool, terms: &[Vec<String>], scope: &Scope) -> (String, Vec<Bound>) {
    let mut bound = Vec::new();
    let mut bind = |value: Bound| {
        bound.push(value);
        format!("${}", bound.len())
    };
    let mut conditions = Vec::new();
    if sqlite {
        // Each term is an FTS5 string, which is a phrase and never an operator. A term holds
        // only letters and digits, so none ends the string early.
        let phrases = terms
            .iter()
            .map(|term| format!("\"{}\"", term.join(" ")))
            .collect::<Vec<_>>()
            .join(" ");
        conditions.push(format!(
            "s.id IN (SELECT rowid FROM supertag_v2_trace_search WHERE supertag_v2_trace_search MATCH {})",
            bind(Bound::Text(phrases))
        ));
    } else {
        // `phraseto_tsquery` reads its argument as plain text, never as query syntax.
        for term in terms {
            conditions.push(format!(
                "{POSTGRES_VECTOR} @@ phraseto_tsquery('simple'::regconfig, {})",
                bind(Bound::Text(term.join(" ")))
            ));
        }
    }
    for (column, value) in [
        ("tag_id", scope.tag),
        ("session_id", scope.session),
        ("harness", scope.harness),
    ] {
        if let Some(value) = value {
            conditions.push(format!(
                "s.{column}={}",
                bind(Bound::Text(value.to_owned()))
            ));
        }
    }
    if let Some(sessions) = &scope.sessions {
        let listed = bind(Bound::Text(sessions.clone()));
        conditions.push(if sqlite {
            format!("s.session_id IN (SELECT value FROM json_each({listed}))")
        } else {
            format!("s.session_id IN (SELECT jsonb_array_elements_text(CAST({listed} AS jsonb)))")
        });
    }
    if let Some(since) = scope.since_ms {
        conditions.push(format!("s.indexed_at_ms>={}", bind(Bound::Number(since))));
    }
    if let Some(until) = scope.until_ms {
        conditions.push(format!("s.indexed_at_ms<{}", bind(Bound::Number(until))));
    }
    if scope.finished {
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM supertag_v2_tasks t WHERE t.task_id=s.task_id AND t.tag_id=s.tag_id AND t.state IN ({},{},{}))",
            TaskState::Succeeded as i64,
            TaskState::Failed as i64,
            TaskState::Cancelled as i64
        ));
    }
    (
        format!(
            "FROM supertag_v2_trace_steps s WHERE {}",
            conditions.join(" AND ")
        ),
        bound,
    )
}

fn bind<'q>(
    mut query: sqlx::query::Query<'q, Any, sqlx::any::AnyArguments<'q>>,
    bound: Vec<Bound>,
) -> sqlx::query::Query<'q, Any, sqlx::any::AnyArguments<'q>> {
    for value in bound {
        query = match value {
            Bound::Text(text) => query.bind(text),
            Bound::Number(number) => query.bind(number),
        };
    }
    query
}

fn sqlite(connection: &sqlx::AnyConnection) -> bool {
    connection.backend_name().eq_ignore_ascii_case("sqlite")
}

/// A search as its request states it, checked.
struct Asked<'a> {
    terms: Vec<Vec<String>>,
    limit: i64,
    before: i64,
    scope: Scope<'a>,
}

fn asked(input: &SearchTracesRequest) -> Result<Asked<'_>> {
    if input.query.chars().count() > MAX_SEARCH_QUERY_CHARS || input.query.contains('\0') {
        return Err(invalid(&format!(
            "query must be text of at most {MAX_SEARCH_QUERY_CHARS} characters"
        )));
    }
    let terms = terms(&input.query);
    if terms.is_empty() {
        return Err(invalid(
            "query needs at least one word: a run of letters or digits",
        ));
    }
    let limit = match input.limit {
        0 => DEFAULT_SEARCH_HITS,
        1..=MAX_SEARCH_HITS => input.limit,
        _ => {
            return Err(invalid(&format!(
                "limit must be an integer between 1 and {MAX_SEARCH_HITS}"
            )));
        }
    };
    let before = match input.before {
        Some(before) if before == 0 || before > i64::MAX as u64 => {
            return Err(invalid("before must be a next_before value"));
        }
        Some(before) => before as i64,
        None => i64::MAX,
    };
    let filter = |kind: &str, value: &'_ str| -> Result<()> {
        if value.is_empty() {
            Ok(())
        } else {
            name(kind, value)
        }
    };
    filter("Tag ID", &input.tag_id)?;
    filter("Session ID", &input.session_id)?;
    filter("harness", &input.harness)?;
    fn set(value: &str) -> Option<&str> {
        (!value.is_empty()).then_some(value)
    }
    Ok(Asked {
        terms,
        limit: i64::from(limit),
        before,
        scope: Scope {
            tag: set(&input.tag_id),
            session: set(&input.session_id),
            harness: set(&input.harness),
            since_ms: input.since_ms,
            until_ms: input.until_ms,
            ..Default::default()
        },
    })
}

/// One page of the steps that match, newest first, and where the next page starts.
async fn page(
    connection: &mut sqlx::AnyConnection,
    asked: &Asked<'_>,
) -> Result<SearchTracesResponse> {
    let sqlite = sqlite(connection);
    let (matching, mut bound) = matching(sqlite, &asked.terms, &asked.scope);
    bound.push(Bound::Number(asked.before));
    let before = bound.len();
    // One more than the page, to learn whether older hits remain.
    bound.push(Bound::Number(asked.limit + 1));
    // PostgreSQL must not walk the primary key and compute each row's `tsvector` on the way:
    // `+ 0` leaves it the GIN index.
    let order = if sqlite { "s.id" } else { "s.id + 0" };
    let sql = format!(
        "SELECT s.id,s.tag_id,s.session_id,s.task_id,s.attempt_id,s.trajectory_id,s.step,s.source,s.harness,s.indexed_at_ms,s.text {matching} AND s.id<${before} ORDER BY {order} DESC LIMIT ${}",
        before + 1
    );
    let rows = bind(sqlx::query(&sql), bound)
        .fetch_all(&mut *connection)
        .await?;
    let more = rows.len() as i64 > asked.limit;
    let hits = rows
        .iter()
        .take(asked.limit as usize)
        .map(|row| hit(row, &asked.terms))
        .collect::<Result<Vec<_>>>()?;
    let next_before = match rows.get(asked.limit as usize - 1) {
        Some(last) if more => Some(last.try_get::<i64, _>("id")? as u64),
        _ => None,
    };
    Ok(SearchTracesResponse { hits, next_before })
}

fn hit(row: &AnyRow, terms: &[Vec<String>]) -> Result<TraceSearchHit> {
    Ok(TraceSearchHit {
        tag_id: row.try_get("tag_id")?,
        session_id: row.try_get("session_id")?,
        task_id: row.try_get("task_id")?,
        attempt_id: row.try_get("attempt_id")?,
        trajectory_id: row.try_get("trajectory_id")?,
        step: row.try_get::<i64, _>("step")? as u32,
        source: row.try_get("source")?,
        harness: row.try_get("harness")?,
        at_ms: row.try_get("indexed_at_ms")?,
        snippet: snippet(&row.try_get::<String, _>("text")?, terms),
    })
}

impl Store {
    /// Indexes steps of a running Attempt's normalized trace for search, as its Worker derived
    /// them. Only the host that holds the Attempt's lease may, as for its segments. A step
    /// already indexed is left as it is, so a repeated call changes nothing.
    pub async fn index_trace_steps(
        &self,
        host: &HostAuthority,
        input: &IndexTraceStepsRequest,
    ) -> Result<IndexTraceStepsResponse> {
        let attempt = input
            .attempt
            .as_ref()
            .ok_or_else(|| invalid("index entries name their Attempt"))?;
        if input.steps.is_empty()
            || input.steps.len() > MAX_INDEX_BATCH_STEPS
            || !input.steps.iter().all(valid_index_step)
        {
            return Err(invalid(&format!(
                "a call indexes 1 to {MAX_INDEX_BATCH_STEPS} steps, each numbered from 1 with a source and text within the index's bounds"
            )));
        }
        let now = self.execution_now_ms();
        let (mut tx, order) = self.write().await?;
        let row = crate::store::owned(
            &mut tx,
            host,
            &attempt.task_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        crate::artifact_captures::running(&row, now)?;
        // The record names the Tag, Session, and Task: the Control Plane's own, from the Task.
        let record = sqlx::query("SELECT * FROM supertag_v2_task_traces WHERE attempt_id=$1")
            .bind(&attempt.attempt_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                StoreError::FailedPrecondition("this Attempt stored no trace to index".into())
            })?;
        let mut sql = String::from(
            "INSERT INTO supertag_v2_trace_steps (id,attempt_id,task_id,tag_id,session_id,harness,indexed_at_ms,trajectory_id,step,source,text) VALUES ",
        );
        for index in 0..input.steps.len() {
            let first = 7 + index * 5;
            sql.push_str(&format!(
                "{}(${first},$1,$2,$3,$4,$5,$6,${},${},${},${})",
                if index == 0 { "" } else { "," },
                first + 1,
                first + 2,
                first + 3,
                first + 4
            ));
        }
        sql.push_str(" ON CONFLICT (attempt_id,trajectory_id,step) DO NOTHING RETURNING id");
        let first_id = order
            .checked_mul(IDS_PER_CALL)
            .ok_or_else(|| StoreError::FailedPrecondition("the write order is too large".into()))?;
        let texts: Vec<String> = input.steps.iter().map(index_text).collect();
        let mut insert = sqlx::query(&sql)
            .bind(&attempt.attempt_id)
            .bind(record.try_get::<String, _>("task_id")?)
            .bind(record.try_get::<String, _>("tag_id")?)
            .bind(record.try_get::<String, _>("session_id")?)
            .bind(record.try_get::<String, _>("harness")?)
            .bind(now);
        for (index, (step, text)) in input.steps.iter().zip(&texts).enumerate() {
            insert = insert
                .bind(first_id + index as i64)
                .bind(&step.trajectory_id)
                .bind(i64::from(step.step))
                .bind(&step.source)
                .bind(text);
        }
        let mut steps = record.try_get::<i64, _>("indexed_steps")?;
        let mut bytes = record.try_get::<i64, _>("indexed_bytes")?;
        for inserted in insert.fetch_all(&mut *tx).await? {
            let index = (inserted.try_get::<i64, _>("id")? - first_id) as usize;
            steps += 1;
            bytes += texts.get(index).map_or(0, String::len) as i64;
        }
        if steps > i64::from(MAX_INDEXED_STEPS) || bytes > MAX_INDEX_BYTES as i64 {
            return Err(invalid(&format!(
                "a trace's index holds at most {MAX_INDEXED_STEPS} steps and {MAX_INDEX_BYTES} bytes of text"
            )));
        }
        sqlx::query(
            "UPDATE supertag_v2_task_traces SET indexed_steps=$1, indexed_bytes=$2, index_partial=$3 WHERE attempt_id=$4",
        )
        .bind(steps)
        .bind(bytes)
        .bind(i64::from(
            input.partial || record.try_get::<i64, _>("index_partial")? != 0,
        ))
        .bind(&attempt.attempt_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(IndexTraceStepsResponse {})
    }

    /// An operator's search of every indexed trace, most recently indexed first.
    pub async fn search_traces(
        &self,
        principal: &str,
        input: &SearchTracesRequest,
    ) -> Result<SearchTracesResponse> {
        operator(principal)?;
        let asked = asked(input)?;
        let mut connection = self.pool.acquire().await?;
        page(&mut connection, &asked).await
    }

    /// `search_traces`: a turn's search of the traces `read_trace` lets it read, under that
    /// one rule ([`crate::tag_sessions`]): finished Tasks of its own Tag in Sessions it may
    /// see, a Work Session's own Task its own Session alone. The Sessions it may see are
    /// decided first and the search is confined to them, so a page is never short for a hit
    /// the turn may not see, and nothing counts one.
    pub async fn search_tag_traces(
        &self,
        authority: &AttemptAccess,
        input: &SearchTracesRequest,
    ) -> Result<SearchTracesResponse> {
        let mut search = asked(input)?;
        let mut tx = self.pool.begin().await?;
        let viewer = self
            .tag_viewer_in(&mut tx, authority.host(), Some(authority.lease()), true)
            .await?;
        let tag = viewer.task.tag_id.clone();
        if search.scope.tag.is_some_and(|asked| asked != tag) {
            return Err(invalid(
                "a turn searches its own Tag's traces: leave the Tag unset",
            ));
        }
        search.scope.tag = Some(&tag);
        search.scope.finished = true;
        // The Sessions with a match, before any is shown: each is then seen or not as
        // `read_trace` would see it.
        let candidates: Vec<String> = if viewer.turn == crate::tag_sessions::Turn::Work {
            vec![viewer.task.session_id.clone()]
        } else if let Some(session) = search.scope.session {
            vec![session.to_owned()]
        } else {
            let (matching, bound) = matching(sqlite(&tx), &search.terms, &search.scope);
            let sql = format!("SELECT DISTINCT s.session_id {matching}");
            bind(sqlx::query(&sql), bound)
                .fetch_all(&mut *tx)
                .await?
                .iter()
                .map(|row| row.try_get("session_id"))
                .collect::<std::result::Result<_, _>>()?
        };
        let mut visible = Vec::new();
        for session in candidates {
            if search.scope.session.is_none_or(|asked| asked == session)
                && crate::tag_sessions::sees_session_in(&mut tx, &viewer, &session).await?
            {
                visible.push(session);
            }
        }
        if visible.is_empty() {
            return Ok(SearchTracesResponse::default());
        }
        search.scope.session = None;
        search.scope.sessions = Some(serde_json::Value::from(visible).to_string());
        let found = page(&mut tx, &search).await?;
        tx.commit().await?;
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_query_is_words_and_phrases_and_nothing_else() {
        assert_eq!(terms("Lease  token"), [term(&["lease"]), term(&["token"])]);
        // Words joined by punctuation, or inside quotes, must be side by side.
        assert_eq!(
            terms("read_trace src/main.rs \"Lease Token\""),
            [
                term(&["read", "trace"]),
                term(&["src", "main", "rs"]),
                term(&["lease", "token"]),
            ]
        );
        // A quote left open runs to the end.
        assert_eq!(terms("a \"b c"), [term(&["a"]), term(&["b", "c"])]);
        // What either engine reads as syntax is only ever a word or nothing.
        assert_eq!(
            terms("NEAR(a b) AND c* -d ^e text:f a|b !g (h) <-> & 'i' \\j"),
            [
                term(&["near", "a"]),
                term(&["b"]),
                term(&["and"]),
                term(&["c"]),
                term(&["d"]),
                term(&["e"]),
                term(&["text", "f"]),
                term(&["a", "b"]),
                term(&["g"]),
                term(&["h"]),
                term(&["i"]),
                term(&["j"]),
            ]
        );
        for wordless in ["", "   ", "\"\"", "* : & | ! ( ) \"", "\"*\""] {
            assert!(terms(wordless).is_empty(), "{wordless:?}");
        }
        assert_eq!(
            terms("Über café 東京"),
            [term(&["über"]), term(&["café"]), term(&["東京"])]
        );
    }

    #[test]
    fn no_term_can_end_an_fts5_string_or_reach_postgresql_as_syntax() {
        let hostile = "a\" OR \"b\"\"c NEAR/2 'x'); DROP TABLE t; -- {col}: *";
        let terms = terms(hostile);
        assert!(
            terms
                .iter()
                .flatten()
                .all(|word| word.chars().all(char::is_alphanumeric))
        );
        let (sql, bound) = matching(true, &terms, &Scope::default());
        // The words are bound, never written into the statement.
        assert!(!sql.contains("drop") && !sql.contains("DROP"), "{sql}");
        let Some(Bound::Text(phrases)) = bound.first() else {
            panic!("the phrases are bound first");
        };
        assert_eq!(phrases.matches('"').count(), terms.len() * 2);
        let (sql, bound) = matching(false, &terms, &Scope::default());
        assert_eq!(sql.matches("phraseto_tsquery").count(), terms.len());
        assert_eq!(bound.len(), terms.len());
        assert!(!sql.contains("drop") && !sql.contains("DROP"), "{sql}");
    }

    #[test]
    fn a_snippet_is_at_most_its_bound_around_the_first_matching_word() {
        let wanted = terms("needle");
        assert_eq!(snippet("a short\nstep", &wanted), "a short step");
        let text = format!("{} the Needle here {}", "é".repeat(400), "ü".repeat(400));
        let cut = snippet(&text, &wanted);
        assert!(cut.len() <= MAX_SNIPPET_BYTES, "{}", cut.len());
        assert!(cut.starts_with('…') && cut.ends_with('…'));
        assert!(cut.contains("the Needle here"));
        // No word of the query in the text, as when only its tool output matched past its cut:
        // the start.
        let cut = snippet(&"word ".repeat(200), &terms("absent"));
        assert!(cut.starts_with("word") && cut.ends_with('…') && cut.len() <= MAX_SNIPPET_BYTES);
        // A match near the end keeps a whole window.
        let text = format!("{} needle", "x".repeat(1000));
        let cut = snippet(&text, &wanted);
        assert!(cut.ends_with("needle") && cut.len() > MAX_SNIPPET_BYTES - 16);
        // Part of a longer word is not a match.
        assert!(snippet(&format!("{} needles", "y ".repeat(300)), &wanted).starts_with('y'));
    }
}
