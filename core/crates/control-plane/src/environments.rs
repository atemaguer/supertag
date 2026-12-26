//! Operators enroll a dedicated host with an environment label and work-only Tag grants.
//! Only enrollment grants register an environment. Reported labels confer no authority.
use crate::{
    StoreError,
    store::{Result, invalid},
};
use sqlx::{Any, Transaction};
use std::collections::BTreeSet;
use supertag_protocol::v2::Run;

pub(crate) fn selector(value: Option<&str>) -> Result<(Option<&str>, Option<&str>)> {
    // An older Control Plane rejects an unknown harness. It must never silently
    // discard a requested environment and dispatch to general compute.
    let Some((h, e)) = value.and_then(|s| s.split_once('@')) else {
        return Ok((value, None));
    };
    if e.is_empty()
        || e.len() > 48
        || !e.starts_with(|c: char| c.is_ascii_lowercase())
        || !e
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(invalid("invalid Work Session environment"));
    }
    Ok(((!h.is_empty()).then_some(h), Some(e)))
}

pub(crate) async fn resolve(tx: &mut Transaction<'_, Any>, tag: &str, env: &str) -> Result<String> {
    let rows:Vec<(String,String)>=sqlx::query_as("SELECT h.host_id,h.granted_labels FROM supertag_v2_hosts h JOIN supertag_v2_host_tags t ON h.host_id=t.host_id WHERE h.revoked_at_ms IS NULL AND t.tag_id=$1 AND t.work_sessions_only=1")
 .bind(tag).fetch_all(&mut **tx).await?;
    let mut found = None;
    for (id, raw) in rows {
        let grants: Vec<String> = serde_json::from_str(&raw)?;
        if grants.contains(&format!("environment:{env}")) && found.replace(id).is_some() {
            return Err(StoreError::FailedPrecondition(
                "ambiguous Work Session environment".into(),
            ));
        }
    }
    found.ok_or_else(|| {
        StoreError::FailedPrecondition("environment unavailable for this Tag".into())
    })
}

pub(crate) async fn binding(
    tx: &mut Transaction<'_, Any>,
    run: &Run,
) -> Result<Option<(String, String)>> {
    if !run.session_id.starts_with("work/") {
        return Ok(None);
    }
    Ok(sqlx::query_as("SELECT environment,environment_host FROM supertag_v2_work_sessions WHERE tag_id=$1 AND work_session_id=$2 AND environment IS NOT NULL")
 .bind(&run.tag_id).bind(&run.session_id).fetch_optional(&mut **tx).await?)
}

pub(crate) fn matches(
    binding: Option<&(String, String)>,
    host: &str,
    labels: &BTreeSet<String>,
) -> bool {
    let dedicated = labels.iter().any(|l| l.starts_with("environment:"));
    match binding {
        None => !dedicated,
        Some((env, id)) => {
            host == id
                && labels.contains(&format!("environment:{env}"))
                && labels
                    .iter()
                    .filter_map(|s| s.strip_prefix("environment-mcp:"))
                    .all(|m| labels.contains(&format!("mcp:{m}")))
        }
    }
}
