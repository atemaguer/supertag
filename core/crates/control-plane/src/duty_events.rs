//! One dispatch path for scheduled checks, signed events and monitoring exceptions.
use crate::{
    StoreError,
    session_inputs::{self, InputKind, NewInput},
    store::{Result, insert_duty_run, invalid, next_order, resource_id},
};
use sqlx::{Acquire, Any, Transaction};
use supertag_protocol::v2::Run;
use uuid::Uuid;

pub(crate) fn target<'a>(
    role: &'a Option<String>,
    responsibility: &'a Option<String>,
    tag: &str,
    project: Option<&str>,
) -> Result<Option<(&'a str, &'a str)>> {
    match (role.as_deref(), responsibility.as_deref()) {
        (None, None) => Ok(None),
        (Some(role), Some(id)) if tag.is_empty() && project.is_none() => {
            resource_id("Role ID", role)?;
            resource_id("responsibility ID", id)?;
            Ok(Some((role, id)))
        }
        _ => Err(invalid(
            "a duty needs both role_id and responsibility_id and cannot also name a Tag or Project",
        )),
    }
}

pub(crate) async fn initial_holder_in(
    tx: &mut Transaction<'_, Any>,
    (role, id): (&str, &str),
) -> Result<String> {
    crate::standing_projects::holder_in(tx, role, id)
        .await?
        .ok_or_else(|| {
            StoreError::FailedPrecondition(format!("duty {role}/{id} has no available holder"))
        })
}

/// Each event gets its own Session, so a reassignment cannot leak an earlier
/// holder's conversation or combine unrelated events into one model turn.
pub(crate) async fn queue_in(
    tx: &mut Transaction<'_, Any>,
    role: &str,
    id: &str,
    source: &str,
    prompt: &str,
    now: i64,
) -> Result<Option<Run>> {
    let Some(tag) = crate::standing_projects::holder_in(tx, role, id).await? else {
        return Ok(None);
    };
    if !crate::duty_limits::available_in(tx, role, id, &tag, now).await? {
        return Ok(None);
    }
    let session = format!("trigger/duty/{}", Uuid::new_v4());
    let order = next_order(tx).await?;
    let prompt = format!(
        "Role {role}, duty {id}. Record routine results in your reply. For an exception that needs a person, use ask with the duty, evidence and one question for an operator, then end the turn. A reply alone stays on this Run.\n{prompt}"
    );
    // Admission may find that the holder's harness cannot enforce a cost
    // limit. Leave no orphan Task and let the other Schedules proceed.
    let mut admission = tx.begin().await?;
    let accepted = async {
        let mut run = Box::pin(insert_duty_run(
            &mut admission,
            order,
            &tag,
            &session,
            &prompt,
            role,
            id,
        ))
        .await?;
        crate::duty_limits::record_in(&mut admission, role, id, &tag, &mut run, now).await?;
        Ok(run)
    }
    .await;
    let run = match accepted {
        Ok(run) => {
            admission.commit().await?;
            run
        }
        Err(StoreError::FailedPrecondition(_)) => {
            admission.rollback().await?;
            crate::duty_limits::audit_in(tx, role, id, &tag, None, false, now).await?;
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let kind = match source.split('/').next() {
        Some("schedule") => InputKind::ScheduleFire,
        Some("trigger") => InputKind::SurfaceEvent,
        _ => InputKind::Notice,
    };
    let requester = source.replace('/', ":");
    session_inputs::admit_in(
        tx,
        &run,
        NewInput {
            kind,
            source_key: session_inputs::key(&["duty", role, id, source]),
            requester: &requester,
            audience: "",
        },
        now,
    )
    .await?;
    Ok(Some(run))
}
