use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::v2::{
    PermissionSet, ProjectStatus, PutTagRequest, RetireTagResponse, RoleAssignmentStatus, RunState,
    Tag, TagSettlement,
};
use tokio_stream::StreamExt;

use crate::{
    Store, StoreError,
    store::{Result, invalid, name},
};

/// SQL for the ID of a Tag's home Team, given SQL for the Tag's ID: its only Team, or the one
/// membership marked `home` among several. NULL for a Tag in no Team, and for one in several
/// with none marked.
macro_rules! home_team_sql {
    ($tag_id:literal) => {
        concat!(
            "(SELECT CASE WHEN COUNT(*)=1 THEN MIN(st_home.team_id)
              ELSE MIN(CASE WHEN st_home.home=1 THEN st_home.team_id END) END
              FROM supertag_v2_team_members st_home WHERE st_home.tag_id=",
            $tag_id,
            ")"
        )
    };
}
pub(crate) use home_team_sql;

/// SQL for the nearest Team a User leads, walking up from a Tag's home Team through the three
/// levels a tree has, given what to select from it and SQL for the Tag's ID. A Team a Tag
/// leads, or that has no lead, is passed over. NULL when no Team on the way has a User as lead.
macro_rules! team_lead_sql {
    ($select:literal, $tag_id:literal) => {
        concat!(
            "(SELECT ",
            $select,
            " FROM supertag_v2_teams st_h
              LEFT JOIN supertag_v2_teams st_p ON st_p.team_id=st_h.parent_team_id
              LEFT JOIN supertag_v2_teams st_g ON st_g.team_id=st_p.parent_team_id
              WHERE st_h.team_id=",
            crate::tags::home_team_sql!($tag_id),
            ")"
        )
    };
}
pub(crate) use team_lead_sql;

/// SQL for the User who is the Tag's Sponsor through its Teams, given SQL for the Tag's ID.
macro_rules! team_sponsor_sql {
    ($tag_id:literal) => {
        crate::tags::team_lead_sql!(
            "COALESCE(st_h.lead_user,st_p.lead_user,st_g.lead_user)",
            $tag_id
        )
    };
}
pub(crate) use team_sponsor_sql;

/// SQL for the Team whose lead [`team_sponsor_sql`] finds.
macro_rules! sponsor_team_sql {
    ($tag_id:literal) => {
        crate::tags::team_lead_sql!(
            "CASE WHEN st_h.lead_user IS NOT NULL THEN st_h.team_id
                  WHEN st_p.lead_user IS NOT NULL THEN st_p.team_id
                  WHEN st_g.lead_user IS NOT NULL THEN st_g.team_id END",
            $tag_id
        )
    };
}
pub(crate) use sponsor_team_sql;

/// SQL for the User accountable for the Tag in the row `tag`, the rule of
/// [`effective_sponsor_in`]: its owner, else the Sponsor an operator named, else the nearest
/// User who leads its home Team or a Team above it. NULL when only operators answer for it.
pub(crate) const SPONSOR_SQL: &str = concat!(
    "COALESCE(tag.owner_user,tag.sponsor_user,",
    team_sponsor_sql!("tag.tag_id"),
    ")"
);

pub(crate) fn validate_display_name(value: &str) -> Result<()> {
    name("Tag name", value)?;
    if value.trim() != value {
        return Err(invalid("Tag name must not start or end with whitespace"));
    }
    Ok(())
}

pub(crate) fn ensure_active(row: &AnyRow, tag_id: &str) -> Result<()> {
    if row.try_get::<Option<i64>, _>("retired_at_ms")?.is_some() {
        return Err(StoreError::FailedPrecondition(format!(
            "Tag {tag_id} is retired"
        )));
    }
    Ok(())
}

pub(crate) async fn require_active(tx: &mut Transaction<'_, Any>, tag_id: &str) -> Result<()> {
    let row = sqlx::query("SELECT retired_at_ms FROM supertag_v2_tags WHERE tag_id=$1")
        .bind(tag_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| missing(tag_id))?;
    ensure_active(&row, tag_id)
}

pub(crate) async fn active_name_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    requested: Option<&str>,
) -> Result<String> {
    let row = sqlx::query("SELECT name,retired_at_ms FROM supertag_v2_tags WHERE tag_id=$1")
        .bind(tag_id)
        .fetch_optional(&mut **tx)
        .await?;
    let prior = if let Some(row) = row {
        ensure_active(&row, tag_id)?;
        row.try_get::<Option<String>, _>("name")?
    } else {
        None
    };
    let selected = requested.or(prior.as_deref()).unwrap_or(tag_id);
    let occupied: Option<String> = sqlx::query_scalar(
        "SELECT tag_id FROM supertag_v2_tags
         WHERE retired_at_ms IS NULL AND COALESCE(name,tag_id)=$1 AND tag_id<>$2",
    )
    .bind(selected)
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?;
    if occupied.is_some() {
        return Err(StoreError::Conflict(format!(
            "Tag name {selected} is already in use"
        )));
    }
    Ok(selected.into())
}

pub(crate) fn tag_from_row(row: &AnyRow) -> Result<Tag> {
    let tag_id: String = row.try_get("tag_id")?;
    let (permission_set_ids, context_set_ids) = crate::policy::tag_sets_from_row(row)?;
    Ok(Tag {
        harness_support: None,
        permission_set_ids,
        context_set_ids,
        resource_set_ids: serde_json::from_str(&row.try_get::<String, _>("resource_set_ids")?)?,
        name: row
            .try_get::<Option<String>, _>("name")?
            .unwrap_or_else(|| tag_id.clone()),
        tag_id,
        instructions: row.try_get("instructions")?,
        allowed_actions: serde_json::from_str(&row.try_get::<String, _>("allowed_actions")?)?,
        revision: row.try_get::<i64, _>("revision")? as u64,
        workspace: crate::workspaces::workspace_from_row(row)?,
        harness_kind: row.try_get::<i64, _>("harness_kind")? as i32,
        approval_rules: crate::store::approval_rules_from_row(row)?,
        execution: crate::store::tag_execution_from_row(row)?,
        retired_at_ms: row.try_get("retired_at_ms")?,
        runs_on: serde_json::from_str(&row.try_get::<String, _>("runs_on")?)?,
        lead: row.try_get::<i64, _>("lead")? != 0,
        max_work_sessions: row.try_get::<i64, _>("max_work_sessions")? as u32,
        work_session_harness: row.try_get("work_session_harness")?,
        // Only Tag reads count them.
        open_work_sessions: row
            .try_get::<i64, _>("open_work_sessions")
            .map_or(0, |open| open as u32),
        memory: row.try_get::<i64, _>("memory")? != 0,
        memory_reviewed_at_ms: row.try_get("memory_reviewed_at_ms")?,
        attention: None,
        start_rate: crate::start_rates::from_row(row)?,
        starts_in_window: 0,
        native_memory: vec![],
        idle_projects: vec![],
        volume: row
            .try_get::<Option<String>, _>("volume")?
            .unwrap_or_default(),
        owner: row
            .try_get::<Option<String>, _>("owner_user")?
            .unwrap_or_default(),
        sponsor: row
            .try_get::<Option<String>, _>("sponsor_user")?
            .unwrap_or_default(),
        // Only Tag reads find it.
        home_team: row
            .try_get::<Option<String>, _>("home_team")
            .ok()
            .flatten()
            .unwrap_or_default(),
    })
}

/// The Sponsor a Tag being written has: as requested, else as it was. A named Sponsor is a
/// User who was not removed, and a personal Tag takes none, because its owner is its Sponsor.
/// The caller moves the questions the Tag still waits on: see [`follow_sponsors_in`].
pub(crate) async fn sponsor_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    requested: Option<String>,
) -> Result<Option<String>> {
    let current: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT owner_user,sponsor_user FROM supertag_v2_tags WHERE tag_id=$1")
            .bind(tag_id)
            .fetch_optional(&mut **tx)
            .await?;
    let (owner, sponsor) = current.unwrap_or_default();
    let Some(requested) = requested.filter(|requested| Some(requested) != sponsor.as_ref()) else {
        return Ok(sponsor);
    };
    if requested.is_empty() {
        return Ok(None);
    }
    name("Sponsor", &requested)?;
    if let Some(owner) = owner {
        return Err(StoreError::FailedPrecondition(format!(
            "Tag {tag_id} is {owner}'s personal Tag, so {owner} is its Sponsor"
        )));
    }
    match crate::store::users::user_in(tx, &requested).await? {
        None => Err(StoreError::NotFound(format!(
            "User {requested} was not found"
        ))),
        Some(user) if user.removed_at_ms.is_some() => Err(StoreError::FailedPrecondition(format!(
            "User {requested} was removed and cannot sponsor a Tag"
        ))),
        Some(_) => Ok(Some(requested)),
    }
}

/// The User accountable for a Tag, by the first rule that names one: a personal Tag's owner;
/// the Sponsor an operator named; the User who leads the Tag's home Team; the User who leads
/// the nearest Team above it. A Team that a Tag leads, or that has no lead, is passed over: no
/// Tag is ever accountable for another. `None` when only operators answer for it.
pub(crate) async fn effective_sponsor_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>(&format!(
        "SELECT {SPONSOR_SQL} FROM supertag_v2_tags tag WHERE tag.tag_id=$1"
    ))
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?
    .flatten())
}

/// The ID of a Tag's home Team: its only Team, or the one named among several. `None` for a
/// Tag in no Team, and for one in several with none named.
pub(crate) async fn home_team_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar::<_, Option<String>>(concat!("SELECT ", home_team_sql!("$1")))
            .bind(tag_id)
            .fetch_one(&mut **tx)
            .await?,
    )
}

/// Sends the waiting questions that Tags asked their Sponsor to the Sponsor each Tag has now:
/// those of `tag_id`, or of every Tag. A question whose Tag has no Sponsor now stays with the
/// person it asked, and with the operators.
pub(crate) async fn follow_sponsors_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: Option<&str>,
) -> Result<()> {
    // An empty recipient is an operator-only duty question, never a Sponsor question.
    sqlx::query(&format!(
        "UPDATE supertag_v2_project_questions SET recipient_user=({current})
         WHERE recipient_user<>'' AND answer_run_id IS NULL
         AND ({current})<>recipient_user
         AND ($1='' OR run_id IN (SELECT run_id FROM supertag_v2_runs WHERE tag_id=$1))",
        current = format_args!(
            "SELECT {SPONSOR_SQL} FROM supertag_v2_runs run
             JOIN supertag_v2_tags tag ON tag.tag_id=run.tag_id
             WHERE run.run_id=supertag_v2_project_questions.run_id"
        )
    ))
    .bind(tag_id.unwrap_or_default())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Whether a Tag being written is the lead: as requested, else as it was. Refuses a second
/// active lead, naming the current one.
pub(crate) async fn lead_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    requested: Option<bool>,
) -> Result<bool> {
    let lead = match requested {
        Some(lead) => lead,
        None => sqlx::query_scalar::<_, i64>("SELECT lead FROM supertag_v2_tags WHERE tag_id=$1")
            .bind(tag_id)
            .fetch_optional(&mut **tx)
            .await?
            .is_some_and(|lead| lead != 0),
    };
    if lead {
        let current: Option<String> = sqlx::query_scalar(
            "SELECT tag_id FROM supertag_v2_tags
             WHERE lead=1 AND retired_at_ms IS NULL AND tag_id<>$1",
        )
        .bind(tag_id)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(current) = current {
            return Err(StoreError::FailedPrecondition(format!(
                "Tag {current} is already the lead Tag; clear its lead before making {tag_id} the lead"
            )));
        }
    }
    Ok(lead)
}

fn missing(tag_id: &str) -> StoreError {
    StoreError::NotFound(format!("Tag {tag_id} was not found"))
}

/// A Tag as GetTag and ListTags read it: with its open Work Sessions.
pub(crate) const READ: &str = concat!(
    "t.*, (SELECT COUNT(*) FROM supertag_v2_work_sessions w
    WHERE w.parent_tag_id=t.tag_id AND w.closed_at_ms IS NULL) AS open_work_sessions, ",
    home_team_sql!("t.tag_id"),
    " AS home_team FROM supertag_v2_tags t"
);

impl Store {
    /// Writes a Tag for `principal`. An operator writes any Tag. A User writes only their own
    /// personal Tag, and only how it works: its instructions, harness, model settings,
    /// Workspace (one its hosts map, not a cataloged remote one or new Volume copies), and
    /// display name. What it may do (actions, approval rules, Roles, its own Sets, placement,
    /// and the rest) keeps its current value, and asking to change it is refused: the operator
    /// grants, the owner configures.
    pub async fn put_tag_as(&self, principal: &str, mut input: PutTagRequest) -> Result<Tag> {
        if principal.starts_with("operator:") {
            crate::store::enrollments_operator(principal)
                .map_err(|_| StoreError::PermissionDenied)?;
            return self.put_tag_spec(input).await;
        }
        let user = principal
            .strip_prefix("user:")
            .ok_or(StoreError::PermissionDenied)?;
        name("Tag ID", &input.tag_id)?;
        let (mut tx, _) = self.write().await?;
        let current = sqlx::query(&format!("SELECT {READ} WHERE t.tag_id=$1"))
            .bind(&input.tag_id)
            .fetch_optional(&mut *tx)
            .await?
            .as_ref()
            .map(tag_from_row)
            .transpose()?
            .filter(|tag| tag.owner == user)
            // Creating a Tag, or writing anyone else's, is an operator's. The refusal is the same
            // whether or not the Tag exists, so it reveals no Tag.
            .ok_or(StoreError::PermissionDenied)?;
        let changes = |set: bool, differs: bool| set && differs;
        if changes(
            !input.allowed_actions.is_empty(),
            input.allowed_actions != current.allowed_actions,
        ) || changes(
            !input.approval_rules.is_empty(),
            input.approval_rules != current.approval_rules,
        ) || input.lead.is_some_and(|lead| lead != current.lead)
            || input
                .max_work_sessions
                .is_some_and(|max| max != current.max_work_sessions)
            || input
                .work_session_harness
                .as_ref()
                .is_some_and(|value| value != &current.work_session_harness)
            || input.memory.is_some_and(|memory| memory != current.memory)
            || changes(
                input.start_rate.is_some(),
                input.start_rate != current.start_rate,
            )
            || input
                .volume
                .as_ref()
                .is_some_and(|volume| volume != &current.volume)
            || input
                .sponsor
                .as_ref()
                .is_some_and(|sponsor| sponsor != &current.sponsor)
            || input
                .home_team
                .as_ref()
                .is_some_and(|home| home != &current.home_team)
            || input
                .permission_sets
                .as_ref()
                .is_some_and(|sets| sets.ids != current.permission_set_ids)
            || input
                .context_sets
                .as_ref()
                .is_some_and(|sets| sets.ids != current.context_set_ids)
            || input
                .resource_sets
                .as_ref()
                .is_some_and(|sets| sets.ids != current.resource_set_ids)
        {
            return Err(StoreError::PermissionDenied);
        }
        // An owner may move their Tag between Workspaces their own hosts map, but reaching a
        // cataloged remote Workspace, whose git credentials its hosts receive, or changing which
        // Volumes it copies in or which Workspaces it references, is an operator's grant.
        let current_workspace = current.workspace.as_ref();
        if let Some(next) = input.workspace.as_ref() {
            let moved = current_workspace.is_none_or(|now| now.workspace_id != next.workspace_id);
            if moved
                && crate::remote_workspaces::catalog_in(&mut tx, &next.workspace_id)
                    .await?
                    .is_some()
            {
                return Err(StoreError::PermissionDenied);
            }
        }
        let mounts = |spec: Option<&supertag_protocol::v2::WorkspaceSpec>| {
            spec.map(|spec| spec.mounts.clone()).unwrap_or_default()
        };
        if mounts(input.workspace.as_ref()) != mounts(current_workspace) {
            return Err(StoreError::PermissionDenied);
        }
        // So is reading another Workspace beside its own.
        let references = |spec: Option<&supertag_protocol::v2::WorkspaceSpec>| {
            spec.map(|spec| spec.references.clone()).unwrap_or_default()
        };
        if references(input.workspace.as_ref()) != references(current_workspace) {
            return Err(StoreError::PermissionDenied);
        }
        input.allowed_actions = current.allowed_actions;
        input.approval_rules = current.approval_rules;
        input.lead = Some(current.lead);
        input.max_work_sessions = Some(current.max_work_sessions);
        input.work_session_harness = Some(current.work_session_harness);
        input.memory = Some(current.memory);
        input.start_rate = current.start_rate;
        input.volume = Some(current.volume);
        input.sponsor = None;
        input.home_team = None;
        input.permission_sets = None;
        input.context_sets = None;
        input.resource_sets = None;
        let tag = Self::put_tag_in(&mut tx, input).await?;
        tx.commit().await?;
        Ok(tag)
    }

    pub async fn get_tag(&self, tag_id: &str) -> Result<Tag> {
        name("Tag ID", tag_id)?;
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(&format!("SELECT {READ} WHERE t.tag_id=$1"))
            .bind(tag_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| missing(tag_id))?;
        let mut tag = tag_from_row(&row)?;
        let now = self.execution_now_ms();
        tag.attention = Some(crate::attention::summary_in(&mut tx, tag_id, now).await?);
        tag.starts_in_window = crate::start_rates::in_window_in(&mut tx, tag_id, now).await?;
        tx.commit().await?;
        Ok(tag)
    }

    /// How much of a Tag's work has not ended, across every principal: no audience filter applies,
    /// so callers must be operators, and only the count leaves here. Work Sessions count for the
    /// Tag that started them; their Runs, always on that same Tag, count as its Runs do.
    pub async fn tag_settlement(&self, tag_id: &str) -> Result<TagSettlement> {
        name("Tag ID", tag_id)?;
        let mut tx = self.pool.begin().await?;
        // One statement, so PostgreSQL also reads the Tag, its Runs and its Work Sessions from
        // one snapshot: work moving from one to the other is never missed. Any state that is not
        // an ended one is pending.
        let pending: i64 = sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM supertag_v2_runs r WHERE r.tag_id=t.tag_id
                      AND (r.state NOT IN ($2,$3,$4) OR r.cleanup_pending<>0))
                  + (SELECT COUNT(*) FROM supertag_v2_work_sessions w
                      WHERE w.parent_tag_id=t.tag_id AND w.closed_at_ms IS NULL)
             FROM supertag_v2_tags t WHERE t.tag_id=$1",
        )
        .bind(tag_id)
        .bind(RunState::Succeeded as i64)
        .bind(RunState::Failed as i64)
        .bind(RunState::Cancelled as i64)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| missing(tag_id))?;
        tx.commit().await?;
        Ok(TagSettlement {
            pending: Some(pending as u64),
        })
    }

    /// What `tag`'s harness supports and which of its settings it cannot honor.
    pub async fn harness_support(
        &self,
        tag: &Tag,
    ) -> Result<Option<supertag_protocol::v2::HarnessSupport>> {
        let mut tx = self.pool.begin().await?;
        let support =
            crate::harness_support::of_tag_in(&mut tx, tag, self.execution_now_ms()).await?;
        tx.rollback().await?;
        Ok(support)
    }

    pub async fn retire_tag(&self, tag_id: &str, dry_run: bool) -> Result<RetireTagResponse> {
        name("Tag ID", tag_id)?;
        let (mut tx, _) = self.write().await?;
        let row = sqlx::query("SELECT * FROM supertag_v2_tags WHERE tag_id=$1")
            .bind(tag_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| missing(tag_id))?;
        let mut response = RetireTagResponse {
            tag: Some(tag_from_row(&row)?),
            ..Default::default()
        };
        if response
            .tag
            .as_ref()
            .is_some_and(|tag| tag.retired_at_ms.is_some())
        {
            tx.rollback().await?;
            return Ok(response);
        }

        response.blockers = blockers(&mut tx, tag_id).await?;
        if !dry_run && !response.blockers.is_empty() {
            return Err(StoreError::FailedPrecondition(format!(
                "Tag {tag_id} is in use by {}",
                response.blockers.join(", ")
            )));
        }
        let counts = sqlx::query(
            "SELECT
             (SELECT COUNT(*) FROM supertag_v2_surface_locations l
               JOIN supertag_v2_managed_connector_aliases a USING (connector_account_id)
               WHERE a.tag_id=$1) AS locations,
             (SELECT COUNT(*) FROM supertag_v2_host_tags WHERE tag_id=$1) AS hosts,
             (SELECT COUNT(*) FROM supertag_v2_mailbox_grants
               WHERE sender_tag_id=$1 OR recipient_tag_id=$1) AS grants,
             (SELECT COUNT(*) FROM supertag_v2_role_assignments
               WHERE tag_id=$1 AND status=$2) AS roles",
        )
        .bind(tag_id)
        .bind(RoleAssignmentStatus::Active as i64)
        .fetch_one(&mut *tx)
        .await?;
        response.surface_locations = counts.try_get::<i64, _>("locations")? as u64;
        response.host_bindings = counts.try_get::<i64, _>("hosts")? as u64;
        response.mailbox_grants = counts.try_get::<i64, _>("grants")? as u64;
        response.role_assignments = counts.try_get::<i64, _>("roles")? as u64;
        if dry_run {
            tx.rollback().await?;
            return Ok(response);
        }
        let row = retire_unused_in(&mut tx, tag_id, self.execution_now_ms()).await?;
        response.tag = Some(tag_from_row(&row)?);
        tx.commit().await?;
        Ok(response)
    }
}

/// Retires an unused Tag after its blockers were checked, removing what binds it.
async fn retire_unused_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    now_ms: i64,
) -> Result<AnyRow> {
    // Alias ownership and exact ingress receipts remain available for replay.
    sqlx::query(
        "DELETE FROM supertag_v2_surface_locations WHERE connector_account_id IN
         (SELECT connector_account_id FROM supertag_v2_managed_connector_aliases WHERE tag_id=$1)",
    )
    .bind(tag_id)
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM supertag_v2_host_tags WHERE tag_id=$1")
        .bind(tag_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "DELETE FROM supertag_v2_mailbox_grants WHERE sender_tag_id=$1 OR recipient_tag_id=$1",
    )
    .bind(tag_id)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE supertag_v2_role_assignments SET status=$1,revision=revision+1
         WHERE tag_id=$2 AND status=$3",
    )
    .bind(RoleAssignmentStatus::Inactive as i64)
    .bind(tag_id)
    .bind(RoleAssignmentStatus::Active as i64)
    .execute(&mut **tx)
    .await?;
    // The next active holder can take future events. Recheck previous work first.
    for role_id in sqlx::query_scalar::<_, String>(
        "SELECT role_id FROM supertag_v2_role_assignments WHERE tag_id=$1 ORDER BY role_id",
    )
    .bind(tag_id)
    .fetch_all(&mut **tx)
    .await?
    {
        crate::duty_limits::reconcile_in(tx, &role_id, now_ms).await?;
    }
    let row = sqlx::query(
        "UPDATE supertag_v2_tags SET retired_at_ms=$1,revision=revision+1
         WHERE tag_id=$2 RETURNING *",
    )
    .bind(now_ms)
    .bind(tag_id)
    .fetch_one(&mut **tx)
    .await?;
    crate::resources::bind_in(tx, "Tag", tag_id, &[]).await?;
    crate::apply_sets::forget(tx, "Tag", tag_id).await?;
    sqlx::query("DELETE FROM supertag_v2_event_grants WHERE tag_id=$1")
        .bind(tag_id)
        .execute(&mut **tx)
        .await?;
    crate::schedules::retire_tag_in(tx, tag_id, now_ms).await?;
    crate::memories::retire_reviews_in(tx, tag_id).await?;
    Ok(row)
}

/// The revision of an active Tag; a retired or missing Tag has none.
pub(crate) async fn active_revision_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<Option<u64>> {
    let revision: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM supertag_v2_tags WHERE tag_id=$1 AND retired_at_ms IS NULL",
    )
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(revision.map(|value| value as u64))
}

/// Retires an active, unused Tag at `expected_revision` for `apply_set`, as
/// `retire_tag` does. Retiring removes the Tag's Host scopes, Mailbox grants
/// and Role assignments, so it is also in use while any of them was made by
/// someone other than `apply_set`.
pub(crate) async fn retire_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    expected_revision: u64,
    now_ms: i64,
    apply_set: &str,
) -> Result<()> {
    if active_revision_in(tx, tag_id).await? != Some(expected_revision) {
        return Err(StoreError::Conflict("Tag revision changed".into()));
    }
    let mut blockers = blockers(tx, tag_id).await?;
    // Pruning never removes a Surface location the apply set did not remove itself.
    let location: Option<String> = sqlx::query_scalar(
        "SELECT l.location_id FROM supertag_v2_surface_locations l
         JOIN supertag_v2_managed_connector_aliases a USING (connector_account_id)
         WHERE a.tag_id=$1 ORDER BY l.location_id LIMIT 1",
    )
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(location) = location {
        blockers.push(format!("Surface location {location}"));
    }
    blockers.extend(foreign_bindings(tx, tag_id, apply_set).await?);
    if !blockers.is_empty() {
        return Err(StoreError::FailedPrecondition(format!(
            "Tag {tag_id} is in use by {}",
            blockers.join(", ")
        )));
    }
    retire_unused_in(tx, tag_id, now_ms).await?;
    Ok(())
}

/// What retiring the Tag would remove that `apply_set` did not make: Host
/// scopes, grants letting it message another Tag, and grants and Role
/// assignments on it that the set's manifest relationships do not own at
/// their current version.
async fn foreign_bindings(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    apply_set: &str,
) -> Result<Vec<String>> {
    let mut reasons = Vec::new();
    let owned = sqlx::query(
        "SELECT kind,related_id,observed_version FROM supertag_v2_manifest_relationships
         WHERE tag_id=$1 AND manager=$2",
    )
    .bind(tag_id)
    .bind(apply_set)
    .fetch_all(&mut **tx)
    .await?
    .iter()
    .map(|row| -> Result<(String, String, String)> {
        Ok((
            row.try_get("kind")?,
            row.try_get("related_id")?,
            row.try_get("observed_version")?,
        ))
    })
    .collect::<Result<std::collections::BTreeSet<_>>>()?;
    let hosts: Vec<String> = sqlx::query_scalar(
        "SELECT host_id FROM supertag_v2_host_tags WHERE tag_id=$1 ORDER BY host_id LIMIT 10",
    )
    .bind(tag_id)
    .fetch_all(&mut **tx)
    .await?;
    reasons.extend(hosts.into_iter().map(|host| format!("Host {host} (scope)")));
    let recipients: Vec<String> = sqlx::query_scalar(
        "SELECT recipient_tag_id FROM supertag_v2_mailbox_grants
         WHERE sender_tag_id=$1 ORDER BY recipient_tag_id LIMIT 10",
    )
    .bind(tag_id)
    .fetch_all(&mut **tx)
    .await?;
    reasons.extend(
        recipients
            .into_iter()
            .map(|recipient| format!("Tag {recipient} (accepts messages from it)")),
    );
    let grants = sqlx::query(
        "SELECT sender_tag_id,granted_by,granted_at_ms FROM supertag_v2_mailbox_grants
         WHERE recipient_tag_id=$1 ORDER BY sender_tag_id",
    )
    .bind(tag_id)
    .fetch_all(&mut **tx)
    .await?;
    for row in grants {
        let sender: String = row.try_get("sender_tag_id")?;
        let version = format!(
            "{}:{}",
            row.try_get::<String, _>("granted_by")?,
            row.try_get::<i64, _>("granted_at_ms")?
        );
        if !owned.contains(&("acceptsMessagesFrom".into(), sender.clone(), version)) {
            reasons.push(format!(
                "a Mailbox grant from Tag {sender} not made by apply set {apply_set}"
            ));
        }
    }
    let assignments = sqlx::query(
        "SELECT role_id,assignment_id,revision FROM supertag_v2_role_assignments
         WHERE tag_id=$1 AND status=$2 ORDER BY role_id",
    )
    .bind(tag_id)
    .bind(RoleAssignmentStatus::Active as i64)
    .fetch_all(&mut **tx)
    .await?;
    for row in assignments {
        let role: String = row.try_get("role_id")?;
        let version = format!(
            "{}:{}",
            row.try_get::<String, _>("assignment_id")?,
            row.try_get::<i64, _>("revision")?
        );
        if !owned.contains(&("roles".into(), role.clone(), version)) {
            reasons.push(format!(
                "a Role {role} assignment not made by apply set {apply_set}"
            ));
        }
    }
    Ok(reasons)
}

async fn blockers(tx: &mut Transaction<'_, Any>, tag_id: &str) -> Result<Vec<String>> {
    // Bound the response even when a Tag is used by a large organization.
    let mut reasons = sqlx::query_scalar(
        "SELECT reason FROM (
           SELECT 'open Run ' || t.run_id AS reason
           FROM supertag_v2_runs t
           WHERE (t.state IN ($2,$3,$4,$5) OR t.cleanup_pending<>0) AND
             (t.tag_id=$1 OR EXISTS (SELECT 1 FROM supertag_v2_work_sessions w
              WHERE w.latest_run_id=t.run_id AND w.parent_tag_id=$1))
           UNION ALL
           SELECT 'Project ' || project_id || ' (owner)'
           FROM supertag_v2_projects o WHERE owner_tag_id=$1 AND status NOT IN ($6,$7)
           UNION ALL
           SELECT 'Team ' || team_id || ' (member)' FROM supertag_v2_team_members WHERE tag_id=$1
         ) refs ORDER BY reason LIMIT 10",
    )
    .bind(tag_id)
    .bind(RunState::Queued as i64)
    .bind(RunState::Claimed as i64)
    .bind(RunState::Running as i64)
    .bind(RunState::Uncertain as i64)
    .bind(ProjectStatus::Completed as i64)
    .bind(ProjectStatus::Cancelled as i64)
    .fetch_all(&mut **tx)
    .await?;
    if reasons.len() < 10 {
        let approver = format!("tag:{tag_id}");
        let mut sets = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT payload FROM supertag_v2_permission_sets ORDER BY set_id",
        )
        .fetch(&mut **tx);
        while let Some(payload) = sets.next().await {
            let set: PermissionSet = crate::policy::decode(&payload?)?;
            if set.approvers.contains(&approver) {
                reasons.push(format!("Permission Set {} (approver)", set.name));
                if reasons.len() == 10 {
                    break;
                }
            }
        }
    }
    Ok(reasons)
}
