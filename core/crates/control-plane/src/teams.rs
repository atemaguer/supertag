//! Team definitions: member Tags and Users, the lead, the Team above, wake limits, and the
//! Workstream. Mutations share the Control Plane write order.

pub(crate) mod workstreams;

use prost::Message;
use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction, any::AnyRow};
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store, StoreError,
    store::{Result, invalid, name},
};

const MAX_MEMBERS: usize = 100;
/// A root Team, its children, and their children.
const MAX_LEVELS: usize = 3;
const PAGE_LIMIT: u32 = 32;

impl Store {
    pub async fn create_team(&self, principal: &str, input: &CreateTeamRequest) -> Result<Team> {
        let _wake = self.hint_after_commit();
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        let label = team_name(&input.name)?;
        let id = team_id(if input.team_id.is_empty() {
            label
        } else {
            &input.team_id
        })?;
        let members = member_ids(&input.member_tag_ids)?;
        let users = member_users(&input.member_users)?;
        let lead = lead(&input.lead)?;
        let parent = parent(&input.parent)?;
        let wake_limits = wake_limits(input.wake_limits.as_ref())?;
        let digest = digest(
            "create",
            &CreateTeamRequest {
                wake_limits,
                operation_id: String::new(),
                team_id: id.into(),
                name: label.into(),
                member_tag_ids: members.clone(),
                parent: parent.into(),
                lead: lead.into(),
                member_users: users.clone(),
                resource_set_ids: input.resource_set_ids.clone(),
            },
        );
        let (mut tx, order) = self.write().await?;
        if let Some(prior) = replay(&mut tx, principal, &input.operation_id, &digest).await? {
            tx.rollback().await?;
            return Ok(prior);
        }
        let resource_set_ids =
            crate::policy::resource_ids_in(&mut tx, &input.resource_set_ids).await?;
        let parent = parent_id_in(&mut tx, parent).await?;
        let team = if let Some(prior) = team_by_id_in(&mut tx, id).await? {
            if prior.name != label
                || prior.member_tag_ids != members
                || prior.wake_limits != wake_limits
                || prior.parent != parent
                || prior.lead != lead
                || prior.member_users != users
                || prior.resource_set_ids != resource_set_ids
            {
                return Err(StoreError::Conflict(
                    "Team ID already exists with a different definition".into(),
                ));
            }
            prior
        } else {
            name_free(&mut tx, id, label).await?;
            validate_members(&mut tx, &members).await?;
            validate_users(&mut tx, &users).await?;
            validate_lead(&mut tx, id, lead, &members).await?;
            if !parent.is_empty() {
                place_in(&mut tx, id, &parent).await?;
            }
            let last: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(revision),0) FROM supertag_v2_team_operations WHERE team_id=$1")
                .bind(id).fetch_one(&mut *tx).await?;
            let revision = next_revision(last)?;
            let now = self.execution_now_ms();
            let (mutual, per_tag, per_project) = wake_limit_columns(wake_limits);
            let (lead_user, lead_tag) = lead_columns(lead);
            sqlx::query("INSERT INTO supertag_v2_teams (team_id,name,revision,created_at_ms,updated_at_ms,wake_mutual_limit,wake_tag_hourly_limit,wake_project_hourly_limit,parent_team_id,lead_user,lead_tag_id,resource_set_ids) VALUES ($1,$2,$3,$4,$4,$5,$6,$7,$8,$9,$10,$11)")
                .bind(id).bind(label).bind(revision).bind(now)
                .bind(mutual).bind(per_tag).bind(per_project)
                .bind((!parent.is_empty()).then_some(&parent)).bind(lead_user).bind(lead_tag)
                .bind(serde_json::to_string(&resource_set_ids)?)
                .execute(&mut *tx).await?;
            crate::resources::bind_in(&mut tx, "Team", id, &resource_set_ids).await?;
            replace_members(&mut tx, id, &members).await?;
            replace_users(&mut tx, id, &users).await?;
            // The Team's Workstream is its channel; its member Tags read it.
            crate::messages::create_team_channel_in(&mut tx, id, &members, now).await?;
            // A Tag whose home Team this became takes the Sponsor the Team gives it.
            crate::tags::follow_sponsors_in(&mut tx, None).await?;
            Team {
                wake_limits,
                team_id: id.into(),
                name: label.into(),
                member_tag_ids: members,
                revision: revision as u64,
                created_at_ms: now,
                updated_at_ms: now,
                halted_at_ms: None,
                parent,
                lead: lead.into(),
                member_users: users,
                resource_set_ids,
            }
        };
        receipt(
            &mut tx,
            principal,
            &input.operation_id,
            "create",
            &digest,
            &team,
            order,
        )
        .await?;
        tx.commit().await?;
        Ok(team)
    }

    pub async fn get_team(&self, principal: &str, reference: &str) -> Result<Team> {
        crate::store::actor(principal)?;
        let mut tx = self.pool.begin().await?;
        let team = visible_team_in(&mut tx, principal, reference).await?;
        tx.commit().await?;
        Ok(team)
    }

    /// Whether a client sees the Team now. Operators see every Team; a deleted Team is unseen.
    pub(crate) async fn client_sees_team(
        &self,
        tags: Option<&[String]>,
        team_id: &str,
    ) -> Result<bool> {
        let Some(tags) = tags else {
            return Ok(true);
        };
        let members: Vec<String> =
            sqlx::query_scalar("SELECT tag_id FROM supertag_v2_team_members WHERE team_id=$1")
                .bind(team_id)
                .fetch_all(&self.pool)
                .await?;
        Ok(!members.is_empty() && members.iter().all(|tag| tags.contains(tag)))
    }

    pub async fn list_teams(
        &self,
        principal: &str,
        input: &ListTeamsRequest,
    ) -> Result<ListTeamsResponse> {
        crate::store::actor(principal)?;
        if !input.cursor.is_empty() {
            team_name(&input.cursor)?;
        }
        let limit = if input.limit == 0 {
            PAGE_LIMIT
        } else {
            input.limit.min(PAGE_LIMIT)
        } as usize;
        let mut tx = self.pool.begin().await?;
        if !input.member_tag_id.is_empty() {
            name("member Tag ID", &input.member_tag_id)?;
            validate_members(&mut tx, std::slice::from_ref(&input.member_tag_id)).await?;
        }
        // A client whose Auth Key limits its Tags sees only Teams made entirely of those Tags.
        let allowed = crate::store::client_tags_in(&mut tx, principal).await?;
        let outside = match &allowed {
            None => String::new(),
            Some(tags) if tags.is_empty() => " AND 1=0".into(),
            Some(tags) => format!(
                " AND EXISTS (SELECT 1 FROM supertag_v2_team_members inside WHERE inside.team_id=t.team_id) AND NOT EXISTS (SELECT 1 FROM supertag_v2_team_members outside WHERE outside.team_id=t.team_id AND outside.tag_id NOT IN ({}))",
                (4..4 + tags.len())
                    .map(|index| format!("${index}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        };
        // Limit Teams before expanding their membership, keeping the entire
        // page under the public gRPC message bound with one database read.
        let sql = format!("WITH page AS (
                SELECT t.* FROM supertag_v2_teams t WHERE t.name > $1
                AND ($2='' OR EXISTS (SELECT 1 FROM supertag_v2_team_members filter WHERE filter.team_id=t.team_id AND filter.tag_id=$2)){outside}
                ORDER BY t.name LIMIT $3
            ) SELECT page.*,m.tag_id AS member_tag_id FROM page
              LEFT JOIN supertag_v2_team_members m ON m.team_id=page.team_id ORDER BY page.name,m.tag_id");
        let mut query = sqlx::query(&sql)
            .bind(&input.cursor)
            .bind(&input.member_tag_id)
            .bind(limit as i64 + 1);
        for tag in allowed.iter().flatten() {
            query = query.bind(tag);
        }
        let rows = query.fetch_all(&mut *tx).await?;
        let mut teams: Vec<Team> = Vec::new();
        let mut next_cursor = String::new();
        for row in rows {
            let id: String = row.try_get("team_id")?;
            // A Team with no member Tags has one row with none.
            let member: Option<String> = row.try_get("member_tag_id")?;
            if let Some(team) = teams.last_mut().filter(|team| team.team_id == id) {
                team.member_tag_ids.extend(member);
                continue;
            }
            if teams.len() == limit {
                next_cursor = teams.last().expect("nonempty Team page").name.clone();
                break;
            }
            let mut team = team_row(&row)?;
            team.member_tag_ids.extend(member);
            teams.push(team);
        }
        for team in &mut teams {
            team.member_tag_ids.sort_unstable();
            team.member_users = users_in(&mut tx, &team.team_id).await?;
        }
        tx.commit().await?;
        Ok(ListTeamsResponse { teams, next_cursor })
    }

    pub async fn update_team(&self, principal: &str, input: &UpdateTeamRequest) -> Result<Team> {
        let _wake = self.hint_after_commit();
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        if input.expected_revision == 0 || input.expected_revision > i64::MAX as u64 {
            return Err(invalid("a positive expected Team revision is required"));
        }
        let label = input.name.as_deref().map(team_name).transpose()?;
        let members = input
            .members
            .as_ref()
            .map(|members| member_ids(&members.tag_ids))
            .transpose()?;
        let wakes = input
            .wake_limits
            .as_ref()
            .map(|limits| wake_limits(Some(limits)))
            .transpose()?;
        let users = input
            .member_users
            .as_ref()
            .map(|users| member_users(&users.names))
            .transpose()?;
        let lead = input.lead.as_deref().map(lead).transpose()?;
        let parent = input.parent.as_deref().map(parent).transpose()?;
        if label.is_none()
            && members.is_none()
            && wakes.is_none()
            && users.is_none()
            && lead.is_none()
            && parent.is_none()
            && input.halted.is_none()
            && input.resource_sets.is_none()
        {
            return Err(invalid(
                "set at least one of Team name, members, member Users, lead, parent, Resource Sets, wake limits, or halted",
            ));
        }
        // A caller may refresh its revision before replaying an update. The
        // precondition fences a new effect, while the receipt identifies the
        // exact fields that were already accepted.
        let digest = digest(
            "update",
            &UpdateTeamRequest {
                // A present value replaces all three limits; an empty one restores the defaults.
                wake_limits: wakes.map(Option::unwrap_or_default),
                operation_id: String::new(),
                team: input.team.clone(),
                expected_revision: 0,
                name: label.map(str::to_owned),
                members: members.clone().map(|tag_ids| TeamMembers { tag_ids }),
                halted: input.halted,
                parent: parent.map(str::to_owned),
                lead: lead.map(str::to_owned),
                member_users: users.clone().map(|names| TeamUsers { names }),
                resource_sets: input.resource_sets.clone(),
            },
        );
        let (mut tx, order) = self.write().await?;
        if let Some(prior) = replay(&mut tx, principal, &input.operation_id, &digest).await? {
            tx.rollback().await?;
            return Ok(prior);
        }
        let mut team = team_by_reference_in(&mut tx, &input.team).await?;
        let parent = match parent {
            Some(parent) => Some(parent_id_in(&mut tx, parent).await?),
            None => None,
        };
        let resource_set_ids = match &input.resource_sets {
            Some(sets) => crate::policy::resource_ids_in(&mut tx, &sets.ids).await?,
            None => team.resource_set_ids.clone(),
        };
        let satisfied = label.is_none_or(|label| team.name == label)
            && resource_set_ids == team.resource_set_ids
            && members
                .as_ref()
                .is_none_or(|members| team.member_tag_ids == *members)
            && wakes.is_none_or(|wakes| team.wake_limits == wakes)
            && users
                .as_ref()
                .is_none_or(|users| team.member_users == *users)
            && lead.is_none_or(|lead| team.lead == lead)
            && parent.as_ref().is_none_or(|parent| team.parent == *parent)
            && input
                .halted
                .is_none_or(|halted| team.halted_at_ms.is_some() == halted);

        if input.expected_revision > team.revision
            || (input.expected_revision < team.revision && !satisfied)
        {
            return Err(StoreError::FailedPrecondition(
                "Team revision changed; reload before updating".into(),
            ));
        }
        if !satisfied {
            if let Some(label) = label {
                name_free(&mut tx, &team.team_id, label).await?;
                team.name = label.into();
            }
            let now = self.execution_now_ms();
            if let Some(lead) = lead {
                team.lead = lead.into();
            }
            // A Tag that leads stays a member: checked against the members as they will be.
            validate_lead(
                &mut tx,
                &team.team_id,
                &team.lead,
                members.as_ref().unwrap_or(&team.member_tag_ids),
            )
            .await?;
            if let Some(members) = members {
                validate_members(&mut tx, &members).await?;
                replace_members(&mut tx, &team.team_id, &members).await?;
                crate::messages::sync_channel_members_in(&mut tx, &team.team_id, &members, now)
                    .await?;
                team.member_tag_ids = members;
            }
            if let Some(users) = users {
                validate_users(&mut tx, &users).await?;
                replace_users(&mut tx, &team.team_id, &users).await?;
                team.member_users = users;
            }
            if let Some(parent) = parent {
                if !parent.is_empty() {
                    place_in(&mut tx, &team.team_id, &parent).await?;
                }
                team.parent = parent;
            }
            if team.resource_set_ids != resource_set_ids {
                crate::resources::bind_in(&mut tx, "Team", &team.team_id, &resource_set_ids)
                    .await?;
                team.resource_set_ids = resource_set_ids;
            }
            team.wake_limits = wakes.unwrap_or(team.wake_limits);
            team.revision = next_revision(team.revision as i64)? as u64;
            team.updated_at_ms = now;
            let (mutual, per_tag, per_project) = wake_limit_columns(team.wake_limits);
            let (lead_user, lead_tag) = lead_columns(&team.lead);
            sqlx::query("UPDATE supertag_v2_teams SET name=$1,revision=$2,updated_at_ms=$3,wake_mutual_limit=$5,wake_tag_hourly_limit=$6,wake_project_hourly_limit=$7,parent_team_id=$8,lead_user=$9,lead_tag_id=$10,resource_set_ids=$11 WHERE team_id=$4")
                .bind(&team.name).bind(team.revision as i64)
                .bind(team.updated_at_ms).bind(&team.team_id)
                .bind(mutual).bind(per_tag).bind(per_project)
                .bind((!team.parent.is_empty()).then_some(&team.parent))
                .bind(lead_user).bind(lead_tag)
                .bind(serde_json::to_string(&team.resource_set_ids)?)
                .execute(&mut *tx).await?;
            // After the members and the parent are stored: a halt reads the tree as it is now.
            match input.halted {
                Some(true) if team.halted_at_ms.is_none() => {
                    halt_in(&mut tx, &team, now).await?;
                    team.halted_at_ms = Some(now);
                }
                Some(false) if team.halted_at_ms.is_some() => {
                    resume_in(&mut tx, &team.team_id, now).await?;
                    team.halted_at_ms = None;
                }
                _ => {}
            }
            // Who leads, who is under whom, and whose home this is decide each member's Sponsor
            // at once, and the questions its Tags still wait on follow.
            crate::tags::follow_sponsors_in(&mut tx, None).await?;
        }
        receipt(
            &mut tx,
            principal,
            &input.operation_id,
            "update",
            &digest,
            &team,
            order,
        )
        .await?;
        tx.commit().await?;
        Ok(team)
    }

    pub async fn delete_team(&self, principal: &str, input: &DeleteTeamRequest) -> Result<Team> {
        let _wake = self.hint_after_commit();
        operator(principal)?;
        name("operation ID", &input.operation_id)?;
        let digest = digest("delete", input);
        let (mut tx, order) = self.write().await?;
        if input.dry_run {
            // A dry run makes every check the deletion makes, then rolls it back unrecorded.
            let team = team_by_reference_in(&mut tx, &input.team).await?;
            delete_team_in(&mut tx, &team, None, self.execution_now_ms()).await?;
            tx.rollback().await?;
            return Ok(team);
        }
        if let Some(prior) = replay(&mut tx, principal, &input.operation_id, &digest).await? {
            tx.rollback().await?;
            return Ok(prior);
        }
        let team = team_by_reference_in(&mut tx, &input.team).await?;
        delete_team_in(&mut tx, &team, None, self.execution_now_ms()).await?;
        receipt(
            &mut tx,
            principal,
            &input.operation_id,
            "delete",
            &digest,
            &team,
            order,
        )
        .await?;
        tx.commit().await?;
        Ok(team)
    }
}

/// Halts a Team. A halt reaches down the tree: for each member Tag of the Team and of the Teams
/// under it, claimed Attempts are released and running Attempts cancelled, each Task queued again
/// once its Worker Host confirms the Attempt stopped, and the Tag's open Projects are paused,
/// recording which so resuming unpauses only those. The Teams under it are not marked halted.
async fn halt_in(tx: &mut Transaction<'_, Any>, team: &Team, now: i64) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_teams SET halted_at_ms=$1 WHERE team_id=$2")
        .bind(now)
        .bind(&team.team_id)
        .execute(&mut **tx)
        .await?;
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT m.tag_id FROM supertag_v2_team_members m
         JOIN supertag_v2_teams t ON t.team_id=m.team_id
         LEFT JOIN supertag_v2_teams p ON p.team_id=t.parent_team_id
         WHERE t.team_id=$1 OR t.parent_team_id=$1 OR p.parent_team_id=$1 ORDER BY m.tag_id",
    )
    .bind(&team.team_id)
    .fetch_all(&mut **tx)
    .await?;
    for tag in &tags {
        // A claimed Attempt never started executing, so its reservation simply ends.
        sqlx::query("UPDATE supertag_v2_tasks SET state=$1, attempt_id=NULL, host_principal=NULL, host_generation=NULL, lease_token=NULL, lease_expires_at_ms=NULL, event_sequence_base=0 WHERE tag_id=$2 AND state=$3")
            .bind(TaskState::Queued as i64).bind(tag).bind(TaskState::Claimed as i64)
            .execute(&mut **tx).await?;
        // A running Attempt is cancelled as CancelTask cancels it: its Worker Host stops it.
        sqlx::query(
            "UPDATE supertag_v2_tasks SET state=$1, halt_requeue=1 WHERE tag_id=$2 AND state=$3",
        )
        .bind(TaskState::Cancelled as i64)
        .bind(tag)
        .bind(TaskState::Running as i64)
        .execute(&mut **tx)
        .await?;
        let projects: Vec<String> = sqlx::query_scalar(
            "SELECT project_id FROM supertag_v2_projects WHERE owner_tag_id=$1 AND paused_at_ms IS NULL AND status NOT IN ($2,$3) ORDER BY project_id",
        )
        .bind(tag)
        .bind(ProjectStatus::Completed as i64)
        .bind(ProjectStatus::Cancelled as i64)
        .fetch_all(&mut **tx)
        .await?;
        for project in projects {
            if crate::projects::set_paused_in(tx, &project, true, now).await? {
                sqlx::query("INSERT INTO supertag_v2_team_halted_projects (team_id,project_id) VALUES ($1,$2)")
                    .bind(&team.team_id).bind(&project).execute(&mut **tx).await?;
            }
        }
    }
    requeue_halted_in(tx, now).await
}

/// Resumes a halted Team, unpausing the Projects its halt paused. A Project whose Tag
/// another halted Team still stops stays paused, and that Team's resume unpauses it.
async fn resume_in(tx: &mut Transaction<'_, Any>, team_id: &str, now: i64) -> Result<()> {
    sqlx::query("UPDATE supertag_v2_teams SET halted_at_ms=NULL WHERE team_id=$1")
        .bind(team_id)
        .execute(&mut **tx)
        .await?;
    let projects: Vec<(String, String)> = sqlx::query_as(
        "SELECT h.project_id,o.owner_tag_id FROM supertag_v2_team_halted_projects h JOIN supertag_v2_projects o ON o.project_id=h.project_id WHERE h.team_id=$1 ORDER BY h.project_id",
    )
    .bind(team_id)
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM supertag_v2_team_halted_projects WHERE team_id=$1")
        .bind(team_id)
        .execute(&mut **tx)
        .await?;
    for (project, owner) in projects {
        let Some((other, _)) = halted_team_in(tx, &owner).await? else {
            crate::projects::set_paused_in(tx, &project, false, now).await?;
            continue;
        };
        let held: Option<String> = sqlx::query_scalar(
            "SELECT team_id FROM supertag_v2_team_halted_projects WHERE project_id=$1 LIMIT 1",
        )
        .bind(&project)
        .fetch_optional(&mut **tx)
        .await?;
        if held.is_none() {
            sqlx::query(
                "INSERT INTO supertag_v2_team_halted_projects (team_id,project_id) VALUES ($1,$2)",
            )
            .bind(&other)
            .bind(&project)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

/// The halted Team that keeps `tag_id` from starting a Task Attempt, as its ID and name: a Team
/// the Tag is a member of, or a Team above one of those. A halt is stored once, on the Team an
/// operator halted, and read here through the tree, so a Tag or Team that moves under a halted
/// Team or out from under one is stopped or freed at once.
pub(crate) async fn halted_team_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT h.team_id,h.name FROM supertag_v2_team_members m
         JOIN supertag_v2_teams t ON t.team_id=m.team_id
         LEFT JOIN supertag_v2_teams p ON p.team_id=t.parent_team_id
         JOIN supertag_v2_teams h ON h.team_id IN (t.team_id,t.parent_team_id,p.parent_team_id)
         WHERE m.tag_id=$1 AND h.halted_at_ms IS NOT NULL ORDER BY h.name,h.team_id LIMIT 1",
    )
    .bind(tag_id)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Queues again each Task whose running Attempt a halt cancelled, once its Worker Host has
/// confirmed the Attempt stopped. Messages the Attempt was given go to its next Attempt.
pub(crate) async fn requeue_halted_in(tx: &mut Transaction<'_, Any>, now: i64) -> Result<()> {
    let stopped: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT task_id,attempt_id FROM supertag_v2_tasks WHERE halt_requeue=1 AND state=$1 AND cleanup_pending=0",
    )
    .bind(TaskState::Cancelled as i64)
    .fetch_all(&mut **tx)
    .await?;
    for (task_id, attempt_id) in stopped {
        sqlx::query("UPDATE supertag_v2_tasks SET state=$1, result=NULL, attempt_id=NULL, host_principal=NULL, host_generation=NULL, lease_token=NULL, lease_expires_at_ms=NULL, cleanup_pending=0, cleanup_observed=0, cleanup_failure=NULL, event_sequence_base=0, finish_project_signal=0, halt_requeue=0 WHERE task_id=$2")
            .bind(TaskState::Queued as i64).bind(&task_id).execute(&mut **tx).await?;
        if let Some(attempt_id) = attempt_id {
            crate::session_inputs::redeliver_in(tx, &task_id, &attempt_id, now).await?;
        }
    }
    Ok(())
}

/// Deletes a Team. With `expected_revision`, refuses a Team another writer changed.
pub(crate) async fn delete_team_in(
    tx: &mut Transaction<'_, Any>,
    team: &Team,
    expected_revision: Option<u64>,
    now: i64,
) -> Result<()> {
    if expected_revision.is_some_and(|revision| revision != team.revision) {
        return Err(StoreError::Conflict("Team revision changed".into()));
    }
    let children: Vec<String> = sqlx::query_scalar(
        "SELECT team_id FROM supertag_v2_teams WHERE parent_team_id=$1 ORDER BY team_id LIMIT 10",
    )
    .bind(&team.team_id)
    .fetch_all(&mut **tx)
    .await?;
    if !children.is_empty() {
        return Err(StoreError::FailedPrecondition(format!(
            "Team {} has Teams under it ({}); move or delete them first",
            team.team_id,
            children.join(", ")
        )));
    }
    // Resuming first unpauses the Projects its halt paused, which would otherwise stay paused.
    if team.halted_at_ms.is_some() {
        resume_in(tx, &team.team_id, now).await?;
    }
    // Its membership cascades with the definition, while receipts stay audited. Its Workstream channel is archived and kept as a
    // record, as the Mailbox copies of its addressed posts are.
    crate::messages::archive_team_channel_in(tx, &team.team_id, now).await?;
    sqlx::query("DELETE FROM supertag_v2_teams WHERE team_id=$1")
        .bind(&team.team_id)
        .execute(&mut **tx)
        .await?;
    crate::tags::follow_sponsors_in(tx, None).await?;
    crate::resources::bind_in(tx, "Team", &team.team_id, &[]).await?;
    crate::apply_sets::forget(tx, "Team", &team.team_id).await
}

/// A Team by ID or name as `principal` sees it: a client whose Auth Key limits its Tags sees
/// only Teams made entirely of those Tags, and any other Team as if it did not exist.
pub(crate) async fn visible_team_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    reference: &str,
) -> Result<Team> {
    let team = team_by_reference_in(tx, reference).await?;
    if let Some(tags) = crate::store::client_tags_in(tx, principal).await?
        && (team.member_tag_ids.is_empty()
            || !team.member_tag_ids.iter().all(|tag| tags.contains(tag)))
    {
        return Err(not_found(reference));
    }
    Ok(team)
}

pub(crate) async fn team_by_reference_in(
    tx: &mut Transaction<'_, Any>,
    reference: &str,
) -> Result<Team> {
    team_name(reference)?;
    let row = sqlx::query(
        "SELECT * FROM supertag_v2_teams WHERE team_id=$1 OR name=$1
         ORDER BY CASE WHEN team_id=$1 THEN 0 ELSE 1 END LIMIT 1",
    )
    .bind(reference)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| not_found(reference))?;
    team_with_members(tx, &row).await
}

/// The answer for a Team that does not exist, or that the caller may not see, naming the Team
/// the caller asked for.
pub(crate) fn not_found(reference: &str) -> StoreError {
    StoreError::NotFound(format!("Team {reference} was not found"))
}

async fn team_by_id_in(tx: &mut Transaction<'_, Any>, id: &str) -> Result<Option<Team>> {
    let row = sqlx::query("SELECT * FROM supertag_v2_teams WHERE team_id=$1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    match row {
        Some(row) => Ok(Some(team_with_members(tx, &row).await?)),
        None => Ok(None),
    }
}

async fn team_with_members(tx: &mut Transaction<'_, Any>, row: &AnyRow) -> Result<Team> {
    let mut team = team_row(row)?;
    team.member_tag_ids = sqlx::query_scalar(
        "SELECT tag_id FROM supertag_v2_team_members WHERE team_id=$1 ORDER BY tag_id",
    )
    .bind(&team.team_id)
    .fetch_all(&mut **tx)
    .await?;
    team.member_tag_ids.sort_unstable();
    team.member_users = users_in(tx, &team.team_id).await?;
    Ok(team)
}

async fn users_in(tx: &mut Transaction<'_, Any>, team_id: &str) -> Result<Vec<String>> {
    let mut users: Vec<String> =
        sqlx::query_scalar("SELECT user_name FROM supertag_v2_team_users WHERE team_id=$1")
            .bind(team_id)
            .fetch_all(&mut **tx)
            .await?;
    users.sort_unstable();
    Ok(users)
}

fn team_row(row: &AnyRow) -> Result<Team> {
    let limit = |column: &str| -> Result<Option<u32>> {
        Ok(row
            .try_get::<Option<i64>, _>(column)?
            .map(|limit| limit as u32))
    };
    let limits = TeamWakeLimits {
        mutual_per_task: limit("wake_mutual_limit")?,
        per_tag_per_hour: limit("wake_tag_hourly_limit")?,
        per_project_per_hour: limit("wake_project_hourly_limit")?,
    };
    Ok(Team {
        wake_limits: (limits != TeamWakeLimits::default()).then_some(limits),
        team_id: row.try_get("team_id")?,
        name: row.try_get("name")?,
        member_tag_ids: Vec::new(),
        revision: row.try_get::<i64, _>("revision")? as u64,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
        halted_at_ms: row.try_get("halted_at_ms")?,
        parent: row
            .try_get::<Option<String>, _>("parent_team_id")?
            .unwrap_or_default(),
        lead: lead_text(
            row.try_get::<Option<String>, _>("lead_user")?.as_deref(),
            row.try_get::<Option<String>, _>("lead_tag_id")?.as_deref(),
        ),
        member_users: Vec::new(),
        resource_set_ids: serde_json::from_str(&row.try_get::<String, _>("resource_set_ids")?)?,
    })
}

/// A Team's lead as it is written: `user:NAME`, `tag:ID`, or empty for none.
pub(crate) fn lead_text(user: Option<&str>, tag: Option<&str>) -> String {
    match (user, tag) {
        (Some(user), _) => format!("user:{user}"),
        (None, Some(tag)) => format!("tag:{tag}"),
        (None, None) => String::new(),
    }
}

fn lead_columns(lead: &str) -> (Option<&str>, Option<&str>) {
    (lead.strip_prefix("user:"), lead.strip_prefix("tag:"))
}

/// Makes the Team's member Tags `members`. A Tag that stays keeps this Team as its home if it
/// named it; one that leaves no longer has it as its home.
async fn replace_members(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    members: &[String],
) -> Result<()> {
    let current: Vec<String> =
        sqlx::query_scalar("SELECT tag_id FROM supertag_v2_team_members WHERE team_id=$1")
            .bind(id)
            .fetch_all(&mut **tx)
            .await?;
    for former in current.iter().filter(|tag| !members.contains(tag)) {
        sqlx::query("DELETE FROM supertag_v2_team_members WHERE team_id=$1 AND tag_id=$2")
            .bind(id)
            .bind(former)
            .execute(&mut **tx)
            .await?;
    }
    for member in members.iter().filter(|tag| !current.contains(tag)) {
        sqlx::query("INSERT INTO supertag_v2_team_members (team_id,tag_id) VALUES ($1,$2)")
            .bind(id)
            .bind(member)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn replace_users(tx: &mut Transaction<'_, Any>, id: &str, users: &[String]) -> Result<()> {
    sqlx::query("DELETE FROM supertag_v2_team_users WHERE team_id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    for user in users {
        sqlx::query("INSERT INTO supertag_v2_team_users (team_id,user_name) VALUES ($1,$2)")
            .bind(id)
            .bind(user)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// A User a Team may name, as a member or as its lead: one who exists and was not removed.
async fn require_user(tx: &mut Transaction<'_, Any>, user: &str, role: &str) -> Result<()> {
    match crate::store::users::user_in(tx, user).await? {
        None => Err(StoreError::NotFound(format!("User {user} was not found"))),
        Some(found) if found.removed_at_ms.is_some() => Err(StoreError::FailedPrecondition(
            format!("User {user} was removed and cannot {role} a Team"),
        )),
        Some(_) => Ok(()),
    }
}

async fn validate_users(tx: &mut Transaction<'_, Any>, users: &[String]) -> Result<()> {
    for user in users {
        require_user(tx, user, "join").await?;
    }
    Ok(())
}

/// A lead is a User who was not removed, or one of the Team's member Tags.
async fn validate_lead(
    tx: &mut Transaction<'_, Any>,
    team_id: &str,
    lead: &str,
    members: &[String],
) -> Result<()> {
    match lead_columns(lead) {
        (Some(user), _) => require_user(tx, user, "lead").await,
        (None, Some(tag)) if !members.iter().any(|member| member == tag) => {
            Err(StoreError::FailedPrecondition(format!(
                "Tag {tag} leads Team {team_id} only as one of its members; add it as a member, or name another lead"
            )))
        }
        _ => Ok(()),
    }
}

/// The ID of the Team a request names as the parent, by ID or name; empty for none.
async fn parent_id_in(tx: &mut Transaction<'_, Any>, reference: &str) -> Result<String> {
    if reference.is_empty() {
        return Ok(String::new());
    }
    let id: Option<String> = sqlx::query_scalar(
        "SELECT team_id FROM supertag_v2_teams WHERE team_id=$1 OR name=$1
         ORDER BY CASE WHEN team_id=$1 THEN 0 ELSE 1 END LIMIT 1",
    )
    .bind(reference)
    .fetch_optional(&mut **tx)
    .await?;
    id.ok_or_else(|| StoreError::NotFound(format!("parent Team {reference} was not found")))
}

/// Checks that `team_id`, with the Teams under it, may sit under `parent`: the tree stays a
/// tree, at most [`MAX_LEVELS`] deep.
async fn place_in(tx: &mut Transaction<'_, Any>, team_id: &str, parent: &str) -> Result<()> {
    // The parent and the Teams above it, nearest first.
    let mut above = vec![parent.to_owned()];
    while above.len() <= MAX_LEVELS {
        if above.last().is_some_and(|id| id == team_id) {
            return Err(StoreError::FailedPrecondition(if above.len() == 1 {
                format!("Team {team_id} cannot be its own parent")
            } else {
                format!("Team {parent} is under Team {team_id}, so {team_id} cannot move under it")
            }));
        }
        let next: Option<String> =
            sqlx::query_scalar("SELECT parent_team_id FROM supertag_v2_teams WHERE team_id=$1")
                .bind(above.last().expect("a parent"))
                .fetch_one(&mut **tx)
                .await?;
        match next {
            Some(next) => above.push(next),
            None => break,
        }
    }
    // The levels from `team_id` down: itself, its children, and their children.
    let below: i64 = sqlx::query_scalar(
        "SELECT CAST(CASE
           WHEN EXISTS (SELECT 1 FROM supertag_v2_teams c JOIN supertag_v2_teams g
             ON g.parent_team_id=c.team_id WHERE c.parent_team_id=$1) THEN 3
           WHEN EXISTS (SELECT 1 FROM supertag_v2_teams c WHERE c.parent_team_id=$1) THEN 2
           ELSE 1 END AS BIGINT)",
    )
    .bind(team_id)
    .fetch_one(&mut **tx)
    .await?;
    if above.len() + below as usize > MAX_LEVELS {
        return Err(StoreError::FailedPrecondition(format!(
            "Teams nest at most three levels deep; Team {team_id} under Team {parent} would make {}",
            above.len() + below as usize
        )));
    }
    Ok(())
}

/// How far down the tree a Team sits: 1 at the top, 3 at the bottom; 0 for a Team that is gone.
pub(crate) async fn level_in(tx: &mut Transaction<'_, Any>, team_id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT CAST(CASE WHEN p.parent_team_id IS NOT NULL THEN 3
                     WHEN t.parent_team_id IS NOT NULL THEN 2 ELSE 1 END AS BIGINT)
         FROM supertag_v2_teams t
         LEFT JOIN supertag_v2_teams p ON p.team_id=t.parent_team_id WHERE t.team_id=$1",
    )
    .bind(team_id)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(0))
}

/// Names `team`, by ID or name, as the home Team of `tag_id`, which must be a member of it;
/// empty removes the name.
pub(crate) async fn name_home_in(
    tx: &mut Transaction<'_, Any>,
    tag_id: &str,
    team: &str,
) -> Result<()> {
    let home = if team.is_empty() {
        None
    } else {
        let team = team_by_reference_in(tx, team).await?;
        if !team.member_tag_ids.iter().any(|member| member == tag_id) {
            return Err(StoreError::FailedPrecondition(format!(
                "Tag {tag_id} is not a member of Team {}, so that cannot be its home Team",
                team.team_id
            )));
        }
        Some(team.team_id)
    };
    sqlx::query("UPDATE supertag_v2_team_members SET home=0 WHERE tag_id=$1 AND home=1")
        .bind(tag_id)
        .execute(&mut **tx)
        .await?;
    if let Some(home) = home {
        sqlx::query("UPDATE supertag_v2_team_members SET home=1 WHERE tag_id=$1 AND team_id=$2")
            .bind(tag_id)
            .bind(home)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn validate_members(tx: &mut Transaction<'_, Any>, members: &[String]) -> Result<()> {
    for member in members {
        crate::tags::require_active(tx, member).await?;
    }
    Ok(())
}

async fn name_free(tx: &mut Transaction<'_, Any>, id: &str, name: &str) -> Result<()> {
    let other: Option<String> =
        sqlx::query_scalar("SELECT team_id FROM supertag_v2_teams WHERE name=$1 AND team_id<>$2")
            .bind(name)
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    if other.is_some() {
        return Err(StoreError::Conflict("Team name already exists".into()));
    }
    Ok(())
}

fn operator(principal: &str) -> Result<()> {
    name("operator principal", principal)?;
    if principal
        .strip_prefix("operator:")
        .is_none_or(str::is_empty)
    {
        return Err(StoreError::PermissionDenied);
    }
    Ok(())
}

fn team_name(value: &str) -> Result<&str> {
    let name = value.trim();
    if name.is_empty() || name.encode_utf16().count() > 200 || value.chars().any(char::is_control) {
        return Err(invalid(
            "Team name must contain 1–200 characters without control characters",
        ));
    }
    Ok(name)
}

fn team_id(value: &str) -> Result<&str> {
    crate::store::resource_id("Team ID", value)?;
    Ok(value)
}

fn member_ids(values: &[String]) -> Result<Vec<String>> {
    let mut members = values.to_vec();
    members.sort_unstable();
    members.dedup();
    if members.len() > MAX_MEMBERS {
        return Err(invalid("a Team has at most 100 member Tags"));
    }
    for member in &members {
        crate::store::resource_id("member Tag ID", member)?;
    }
    Ok(members)
}

fn member_users(values: &[String]) -> Result<Vec<String>> {
    let mut users = values.to_vec();
    users.sort_unstable();
    users.dedup();
    if users.len() > MAX_MEMBERS {
        return Err(invalid("a Team has at most 100 member Users"));
    }
    for user in &users {
        name("member User", user)?;
    }
    Ok(users)
}

/// A lead as a request names it: `user:NAME`, `tag:ID`, or empty for none.
fn lead(value: &str) -> Result<&str> {
    match lead_columns(value) {
        (Some(user), _) => name("lead User", user)?,
        (None, Some(tag)) => crate::store::resource_id("lead Tag ID", tag)?,
        (None, None) if value.is_empty() => {}
        (None, None) => return Err(invalid("a Team lead is user:NAME or tag:ID")),
    }
    Ok(value)
}

/// A parent as a request names it: a Team ID or name, or empty for none.
fn parent(value: &str) -> Result<&str> {
    if value.is_empty() {
        return Ok(value);
    }
    team_name(value)
}

/// A Team's wake-limit overrides, each 0–1,000; no override at all is `None`.
fn wake_limits(input: Option<&TeamWakeLimits>) -> Result<Option<TeamWakeLimits>> {
    let Some(input) = input else {
        return Ok(None);
    };
    for value in [
        input.mutual_per_task,
        input.per_tag_per_hour,
        input.per_project_per_hour,
    ]
    .into_iter()
    .flatten()
    {
        if value > 1000 {
            return Err(invalid("Team wake limits must be from 0 to 1,000"));
        }
    }
    Ok((*input != TeamWakeLimits::default()).then_some(*input))
}

fn wake_limit_columns(limits: Option<TeamWakeLimits>) -> (Option<i64>, Option<i64>, Option<i64>) {
    let limits = limits.unwrap_or_default();
    (
        limits.mutual_per_task.map(i64::from),
        limits.per_tag_per_hour.map(i64::from),
        limits.per_project_per_hour.map(i64::from),
    )
}

fn next_revision(current: i64) -> Result<i64> {
    current
        .checked_add(1)
        .ok_or_else(|| StoreError::FailedPrecondition("Team revision limit reached".into()))
}

fn digest(action: &str, input: &impl Message) -> String {
    let mut hash = Sha256::new();
    hash.update(action.as_bytes());
    hash.update([0]);
    hash.update(input.encode_to_vec());
    format!("{:x}", hash.finalize())
}

async fn replay(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    operation: &str,
    digest: &str,
) -> Result<Option<Team>> {
    let row = sqlx::query("SELECT request_digest,response FROM supertag_v2_team_operations WHERE principal=$1 AND operation_id=$2")
        .bind(principal).bind(operation).fetch_optional(&mut **tx).await?;
    let Some(row) = row else {
        return Ok(None);
    };
    if row.try_get::<String, _>("request_digest")? != digest {
        return Err(StoreError::Conflict(
            "operation ID was used with a different Team request".into(),
        ));
    }
    let bytes: Vec<u8> = row.try_get("response")?;
    Team::decode(bytes.as_slice())
        .map(Some)
        .map_err(|error| sqlx::Error::Decode(Box::new(error)).into())
}

async fn receipt(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    operation: &str,
    action: &str,
    digest: &str,
    team: &Team,
    order: i64,
) -> Result<()> {
    let revision = if action == "delete" {
        next_revision(team.revision as i64)?
    } else {
        team.revision as i64
    };
    sqlx::query("INSERT INTO supertag_v2_team_operations (principal,operation_id,request_digest,team_id,action,revision,mutation_order,response) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(principal).bind(operation).bind(digest).bind(&team.team_id).bind(action)
        .bind(revision).bind(order).bind(team.encode_to_vec()).execute(&mut **tx).await?;
    Ok(())
}

impl ControlPlane {
    pub fn teams_service(&self) -> teams_server::TeamsServer<Self> {
        teams_server::TeamsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl teams_server::Teams for ControlPlane {
    async fn create_team(
        &self,
        request: Request<CreateTeamRequest>,
    ) -> std::result::Result<Response<Team>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .create_team(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn get_team(
        &self,
        request: Request<GetTeamRequest>,
    ) -> std::result::Result<Response<Team>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .get_team(&principal, &request.into_inner().team)
                .await?,
        ))
    }

    async fn list_teams(
        &self,
        request: Request<ListTeamsRequest>,
    ) -> std::result::Result<Response<ListTeamsResponse>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .list_teams(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn update_team(
        &self,
        request: Request<UpdateTeamRequest>,
    ) -> std::result::Result<Response<Team>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .update_team(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn delete_team(
        &self,
        request: Request<DeleteTeamRequest>,
    ) -> std::result::Result<Response<Team>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .delete_team(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn list_workstream_posts(
        &self,
        request: Request<ListWorkstreamPostsRequest>,
    ) -> std::result::Result<Response<ListWorkstreamPostsResponse>, Status> {
        let principal = self.principal(&request, "operator:")?;
        Ok(Response::new(
            self.store
                .list_workstream_posts(&principal, &request.into_inner())
                .await?,
        ))
    }
}

/// Halted Teams `principal` sees, halted by `as_of_ms`, oldest halt first, for the operator
/// Inbox: at most `limit`, and whether there were more.
pub(crate) async fn halted_teams_in(
    tx: &mut Transaction<'_, Any>,
    principal: &str,
    as_of_ms: i64,
    limit: usize,
) -> Result<(Vec<Team>, bool)> {
    let rows = sqlx::query(
        "SELECT * FROM supertag_v2_teams WHERE halted_at_ms IS NOT NULL AND halted_at_ms<=$1 ORDER BY halted_at_ms,team_id",
    )
    .bind(as_of_ms)
    .fetch_all(&mut **tx)
    .await?;
    let allowed = crate::store::client_tags_in(tx, principal).await?;
    let mut teams = Vec::new();
    for row in &rows {
        let team = team_with_members(tx, row).await?;
        if allowed
            .as_ref()
            .is_none_or(|tags| team.member_tag_ids.iter().all(|tag| tags.contains(tag)))
        {
            teams.push(team);
        }
    }
    let more = teams.len() > limit;
    teams.truncate(limit);
    Ok((teams, more))
}
