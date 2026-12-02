//! The organization's directory: its people, its Tags with the person accountable for each, and
//! its Teams, in one read.
use std::collections::BTreeMap;

use sqlx::Row;
use supertag_protocol::v2::{
    Organization, OrganizationTag, OrganizationTeam, OrganizationUser, RoleAssignmentStatus,
};

use crate::{Store, store::Result};

/// At most this many Users, Tags, and Teams in one read.
const LIMIT: usize = 5_000;

impl Store {
    /// The directory as `principal` may see it. An operator sees everything. A User sees
    /// themself, the Tags they may talk to or sponsor, and the Teams made only of Tags they may
    /// talk to, as `ListTags` and `ListTeams` show them; Roles are an operator's to read.
    pub async fn organization(&self, principal: &str) -> Result<Organization> {
        crate::store::actor(principal)?;
        let operator = principal.starts_with("operator:");
        let me = principal.strip_prefix("user:");
        let mut tx = self.pool.begin().await?;
        // `None` reaches every Tag.
        let allowed = if operator {
            None
        } else {
            crate::store::client_tags_in(&mut tx, principal).await?
        };
        let reaches = |tag: &str| {
            allowed
                .as_ref()
                .is_none_or(|allowed| allowed.iter().any(|id| id == tag))
        };
        let mut truncated = false;
        let mut cut = |len: usize| {
            truncated |= len > LIMIT;
            len.min(LIMIT)
        };

        let mut users = Vec::new();
        if operator || me.is_some() {
            let rows = sqlx::query(
                "SELECT name,display_name FROM supertag_v2_users
                 WHERE removed_at_ms IS NULL AND ($1='' OR name=$1) ORDER BY name LIMIT $2",
            )
            .bind(me.unwrap_or_default())
            .bind(LIMIT as i64 + 1)
            .fetch_all(&mut *tx)
            .await?;
            for row in &rows[..cut(rows.len())] {
                users.push(OrganizationUser {
                    name: row.try_get("name")?,
                    display_name: row.try_get("display_name")?,
                });
            }
        }

        let mut roles: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if operator {
            let rows = sqlx::query(
                "SELECT a.tag_id,a.role_id FROM supertag_v2_role_assignments a
                 JOIN supertag_v2_roles r ON a.role_id=r.role_id
                 WHERE a.status=$1 AND r.status=1 ORDER BY a.tag_id,a.role_id",
            )
            .bind(RoleAssignmentStatus::Active as i64)
            .fetch_all(&mut *tx)
            .await?;
            for row in rows {
                roles
                    .entry(row.try_get("tag_id")?)
                    .or_default()
                    .push(row.try_get("role_id")?);
            }
        }

        let rows = sqlx::query(
            "SELECT tag_id,name,lead,owner_user,sponsor_user FROM supertag_v2_tags
             WHERE retired_at_ms IS NULL ORDER BY tag_id",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut tags = Vec::new();
        for row in rows {
            let tag_id: String = row.try_get("tag_id")?;
            let owner: Option<String> = row.try_get("owner_user")?;
            let sponsor = owner
                .clone()
                .or(row.try_get::<Option<String>, _>("sponsor_user")?);
            if !reaches(&tag_id) && (me.is_none() || sponsor.as_deref() != me) {
                continue;
            }
            tags.push(OrganizationTag {
                name: row
                    .try_get::<Option<String>, _>("name")?
                    .unwrap_or_else(|| tag_id.clone()),
                role_ids: roles.remove(&tag_id).unwrap_or_default(),
                owner: owner.unwrap_or_default(),
                sponsor: sponsor.unwrap_or_default(),
                lead: row.try_get::<i64, _>("lead")? != 0,
                tag_id,
            });
        }
        tags.truncate(cut(tags.len()));

        let rows = sqlx::query(
            "SELECT t.team_id,t.name,m.tag_id FROM supertag_v2_teams t
             JOIN supertag_v2_team_members m ON m.team_id=t.team_id ORDER BY t.name,m.tag_id",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut teams: Vec<OrganizationTeam> = Vec::new();
        for row in rows {
            let team_id: String = row.try_get("team_id")?;
            let member: String = row.try_get("tag_id")?;
            match teams.last_mut().filter(|team| team.team_id == team_id) {
                Some(team) => team.member_tag_ids.push(member),
                None => teams.push(OrganizationTeam {
                    team_id,
                    name: row.try_get("name")?,
                    member_tag_ids: vec![member],
                }),
            }
        }
        // As ListTeams does: a Team with a member the caller may not talk to stays hidden.
        teams.retain(|team| team.member_tag_ids.iter().all(|tag| reaches(tag)));
        teams.truncate(cut(teams.len()));
        tx.commit().await?;
        Ok(Organization {
            users,
            tags,
            teams,
            truncated,
        })
    }
}
