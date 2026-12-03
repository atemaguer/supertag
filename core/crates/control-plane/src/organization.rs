//! The organization's directory: its people, its Tags with the person accountable for each, and
//! its Teams, in one read.
use std::collections::BTreeMap;

use sqlx::Row;
use supertag_protocol::v2::{
    Organization, OrganizationTag, OrganizationTeam, OrganizationUser, RoleAssignmentStatus,
    SponsorSource,
};

use crate::{Store, store::Result};

/// At most this many Users, Tags, and Teams in one read.
const LIMIT: usize = 5_000;

impl Store {
    /// The directory as `principal` may see it. An operator sees everything. A User sees
    /// themself, the Tags they may talk to or sponsor, the Teams made only of Tags they may talk
    /// to, as `ListTags` and `ListTeams` show them, and the Teams with no member Tags that they
    /// lead or are a member of; Roles are an operator's to read.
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

        let rows = sqlx::query(concat!(
            "SELECT tag.tag_id,tag.name,tag.lead,tag.owner_user,tag.sponsor_user,",
            crate::tags::home_team_sql!("tag.tag_id"),
            " AS home_team,",
            crate::tags::team_sponsor_sql!("tag.tag_id"),
            " AS team_sponsor,",
            crate::tags::sponsor_team_sql!("tag.tag_id"),
            " AS sponsor_team FROM supertag_v2_tags tag
             WHERE tag.retired_at_ms IS NULL ORDER BY tag.tag_id"
        ))
        .fetch_all(&mut *tx)
        .await?;
        let mut tags = Vec::new();
        for row in rows {
            let tag_id: String = row.try_get("tag_id")?;
            let owner: Option<String> = row.try_get("owner_user")?;
            // The order of `crate::tags::effective_sponsor_in`.
            let (sponsor, source, sponsor_team) = if let Some(owner) = owner.clone() {
                (Some(owner), SponsorSource::Owner, None)
            } else if let Some(named) = row.try_get::<Option<String>, _>("sponsor_user")? {
                (Some(named), SponsorSource::Named, None)
            } else if let Some(lead) = row.try_get::<Option<String>, _>("team_sponsor")? {
                (
                    Some(lead),
                    SponsorSource::TeamLead,
                    row.try_get::<Option<String>, _>("sponsor_team")?,
                )
            } else {
                (None, SponsorSource::Unspecified, None)
            };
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
                home_team: row
                    .try_get::<Option<String>, _>("home_team")?
                    .unwrap_or_default(),
                sponsor_source: source as i32,
                sponsor_team: sponsor_team.unwrap_or_default(),
                tag_id,
            });
        }
        tags.truncate(cut(tags.len()));

        let rows = sqlx::query(
            "SELECT t.team_id,t.name,t.parent_team_id,t.lead_user,t.lead_tag_id,t.halted_at_ms,m.tag_id
             FROM supertag_v2_teams t
             LEFT JOIN supertag_v2_team_members m ON m.team_id=t.team_id ORDER BY t.name,m.tag_id",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut teams: Vec<OrganizationTeam> = Vec::new();
        for row in rows {
            let team_id: String = row.try_get("team_id")?;
            // A Team with no member Tags has one row with none.
            let member: Option<String> = row.try_get("tag_id")?;
            match teams.last_mut().filter(|team| team.team_id == team_id) {
                Some(team) => team.member_tag_ids.extend(member),
                None => teams.push(OrganizationTeam {
                    team_id,
                    name: row.try_get("name")?,
                    member_tag_ids: member.into_iter().collect(),
                    parent: row
                        .try_get::<Option<String>, _>("parent_team_id")?
                        .unwrap_or_default(),
                    lead: crate::teams::lead_text(
                        row.try_get::<Option<String>, _>("lead_user")?.as_deref(),
                        row.try_get::<Option<String>, _>("lead_tag_id")?.as_deref(),
                    ),
                    member_users: Vec::new(),
                    halted_at_ms: row.try_get("halted_at_ms")?,
                    stopped_by: String::new(),
                }),
            }
        }
        let rows = sqlx::query(
            "SELECT team_id,user_name FROM supertag_v2_team_users ORDER BY team_id,user_name",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut member_users: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in rows {
            member_users
                .entry(row.try_get("team_id")?)
                .or_default()
                .push(row.try_get("user_name")?);
        }
        // Read before any Team is hidden: a halt above reaches a Team whoever may see it.
        let above: BTreeMap<String, (String, bool)> = teams
            .iter()
            .map(|team| {
                (
                    team.team_id.clone(),
                    (team.parent.clone(), team.halted_at_ms.is_some()),
                )
            })
            .collect();
        for team in &mut teams {
            team.member_users = member_users.remove(&team.team_id).unwrap_or_default();
            // The nearest halted Team above; the tree is at most three levels deep.
            let mut parent = team.parent.as_str();
            for _ in 0..2 {
                let Some((next, halted)) = above.get(parent) else {
                    break;
                };
                if *halted {
                    team.stopped_by = parent.to_owned();
                    break;
                }
                parent = next;
            }
        }
        // As ListTeams does: a Team with a member Tag the caller may not talk to stays hidden.
        // A Team with no member Tags is an operator's to see, and that of the Users it names:
        // its lead and its member Users.
        teams.retain(|team| {
            operator
                || if team.member_tag_ids.is_empty() {
                    me.is_some_and(|me| {
                        team.lead.strip_prefix("user:") == Some(me)
                            || team.member_users.iter().any(|user| user == me)
                    })
                } else {
                    team.member_tag_ids.iter().all(|tag| reaches(tag))
                }
        });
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
