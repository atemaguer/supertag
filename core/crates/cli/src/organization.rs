//! `supertag get org`: the organization as a tree of who answers for which Tag.
//!
//! Operators stand at the top. Each User holds their personal Tags and the Tags they sponsor; a
//! Tag with no Sponsor stands under the operators, who answer for it. Teams follow as their own
//! tree, each under the Team above it, with its lead, its member Users, and its member Tags.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::Result;
use clap::Args;
use serde_json::{Value, json};
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        GetOrganizationRequest, Organization, OrganizationTag, OrganizationTeam, SponsorSource,
        operator_client::OperatorClient,
    },
};

use crate::observe::Output;
use crate::{Connection, connect_operator, request};

// Options for `supertag get org`.
#[derive(Args)]
pub struct GetArgs {
    /// Print the tree as text, or one JSON object.
    #[arg(long, value_enum, default_value = "text")]
    output: Output,
}

pub(crate) async fn get(connection: Connection, args: GetArgs) -> Result<()> {
    let (channel, token) = connect_operator(connection).await?;
    let organization = OperatorClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
        .get_organization(request(GetOrganizationRequest {}, &token)?)
        .await?
        .into_inner();
    let tree = tree(&organization);
    match args.output {
        Output::Json => crate::terminal::print_json(&tree)?,
        Output::Text => out!("{}", text(&tree)),
    }
    Ok(())
}

fn tag(tag: &OrganizationTag) -> Value {
    json!({
        "tag_id": tag.tag_id,
        "name": tag.name,
        "roles": tag.role_ids,
        "personal": !tag.owner.is_empty(),
        "sponsor": (!tag.sponsor.is_empty()).then_some(&tag.sponsor),
        "sponsor_source": match tag.sponsor_source() {
            SponsorSource::Owner => Some("owner"),
            SponsorSource::Named => Some("named"),
            SponsorSource::TeamLead => Some("team_lead"),
            SponsorSource::Unspecified => None,
        },
        "sponsor_team": (!tag.sponsor_team.is_empty()).then_some(&tag.sponsor_team),
        "home_team": (!tag.home_team.is_empty()).then_some(&tag.home_team),
        "lead": tag.lead,
    })
}

/// A Team with its members and, under `teams`, the Teams below it.
fn team(
    team: &OrganizationTeam,
    tags: &BTreeMap<&str, &OrganizationTag>,
    below: &BTreeMap<&str, Vec<&OrganizationTeam>>,
) -> Value {
    json!({
        "team_id": team.team_id,
        "name": team.name,
        "parent": (!team.parent.is_empty()).then_some(&team.parent),
        "lead": (!team.lead.is_empty()).then_some(&team.lead),
        "member_users": team.member_users,
        "halted_at_ms": team.halted_at_ms,
        "stopped_by": (!team.stopped_by.is_empty()).then_some(&team.stopped_by),
        "members": team.member_tag_ids.iter().map(|id| match tags.get(id.as_str()) {
            Some(member) => tag(member),
            None => tag(&OrganizationTag {
                tag_id: id.clone(),
                name: id.clone(),
                ..Default::default()
            }),
        }).collect::<Vec<_>>(),
        "teams": below
            .get(team.team_id.as_str())
            .into_iter()
            .flatten()
            .map(|child| self::team(child, tags, below))
            .collect::<Vec<_>>(),
    })
}

/// The directory as a tree: `operators.tags` are the Tags with no Sponsor, each of `users`
/// holds `personal_tags` (one, or more after a removed User's Tags moved to them) and
/// `sponsored_tags`, and `teams` are the Teams at the top, each with its `lead`, its
/// `member_users`, its `members` (Tags), and the `teams` under it. A halted Team has
/// `halted_at_ms`, and a Team a halt above it stops names that Team in `stopped_by`. A Team whose parent the read
/// left out stands at the top. Every Tag has the same fields wherever it appears.
fn tree(organization: &Organization) -> Value {
    let tags: BTreeMap<&str, &OrganizationTag> = organization
        .tags
        .iter()
        .map(|tag| (tag.tag_id.as_str(), tag))
        .collect();
    // Every User the caller sees, and every Sponsor a visible Tag names.
    let mut users: BTreeMap<&str, Option<&str>> = organization
        .users
        .iter()
        .map(|user| (user.name.as_str(), Some(user.display_name.as_str())))
        .collect();
    for tag in &organization.tags {
        if !tag.sponsor.is_empty() {
            users.entry(&tag.sponsor).or_insert(None);
        }
    }
    let users: Vec<Value> = users
        .into_iter()
        .map(|(name, display_name)| {
            let held = |personal: bool| {
                organization
                    .tags
                    .iter()
                    .filter(move |tag| tag.sponsor == name && tag.owner.is_empty() != personal)
                    .map(tag)
            };
            json!({
                "name": name,
                "display_name": display_name,
                "personal_tags": held(true).collect::<Vec<_>>(),
                "sponsored_tags": held(false).collect::<Vec<_>>(),
            })
        })
        .collect();
    let seen: std::collections::BTreeSet<&str> = organization
        .teams
        .iter()
        .map(|team| team.team_id.as_str())
        .collect();
    let mut below: BTreeMap<&str, Vec<&OrganizationTeam>> = BTreeMap::new();
    let mut top = Vec::new();
    for team in &organization.teams {
        if seen.contains(team.parent.as_str()) && team.parent != team.team_id {
            below.entry(team.parent.as_str()).or_default().push(team);
        } else {
            top.push(team);
        }
    }
    let teams: Vec<Value> = top
        .into_iter()
        .map(|root| team(root, &tags, &below))
        .collect();
    json!({
        "operators": {
            "tags": organization
                .tags
                .iter()
                .filter(|tag| tag.sponsor.is_empty())
                .map(tag)
                .collect::<Vec<_>>(),
        },
        "users": users,
        "teams": teams,
        "truncated": organization.truncated,
    })
}

/// One Tag's line: its ID, its display name when that differs, what it is, and its Roles.
fn tag_line(out: &mut String, indent: usize, tag: &Value, relation: Option<String>) {
    let id = tag["tag_id"].as_str().unwrap_or_default();
    let mut line = format!("{:indent$}{id}", "");
    if let Some(name) = tag["name"].as_str().filter(|name| *name != id) {
        let _ = write!(line, " ({name})");
    }
    let roles: Vec<&str> = tag["roles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let facts: Vec<String> = relation
        .into_iter()
        .chain(
            tag["lead"]
                .as_bool()
                .unwrap_or(false)
                .then(|| "lead Tag".to_owned()),
        )
        .chain((!roles.is_empty()).then(|| format!("Roles {}", roles.join(", "))))
        .collect();
    if !facts.is_empty() {
        let _ = write!(line, ": {}", facts.join("; "));
    }
    let _ = writeln!(out, "{line}");
}

/// Who answers for a Tag and by which rule, as a Team's member line says it.
fn sponsor_text(tag: &Value) -> String {
    let Some(sponsor) = tag["sponsor"].as_str() else {
        return "no Sponsor".into();
    };
    match (tag["sponsor_source"].as_str(), tag["sponsor_team"].as_str()) {
        (Some("owner"), _) => format!("Sponsor {sponsor} (owner)"),
        (Some("named"), _) => format!("Sponsor {sponsor} (named)"),
        (Some("team_lead"), Some(team)) => format!("Sponsor {sponsor} (lead of {team})"),
        _ => format!("Sponsor {sponsor}"),
    }
}

/// One Team: its line, its member Tags, then the Teams under it, each two columns deeper.
fn team_text(out: &mut String, indent: usize, team: &Value) {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let (id, name) = (
        team["team_id"].as_str().unwrap_or_default(),
        team["name"].as_str().unwrap_or_default(),
    );
    let mut line = format!("{:indent$}{}", "", if name == id { id } else { name });
    if name != id {
        let _ = write!(line, " ({id})");
    }
    let lead = team["lead"].as_str();
    let _ = match lead.map(|lead| lead.split_once(':').unwrap_or(("", lead))) {
        Some(("tag", tag)) => write!(line, ": lead Tag {tag}"),
        Some((_, user)) => write!(line, ": lead {user}"),
        None => write!(line, ": no lead"),
    };
    let users: Vec<String> = list(&team["member_users"])
        .iter()
        .filter_map(|user| user.as_str().map(str::to_owned))
        .collect();
    if !users.is_empty() {
        let _ = write!(line, "; Users {}", users.join(", "));
    }
    // A halt reaches the Teams under the halted one, which say which Team stops them.
    if !team["halted_at_ms"].is_null() {
        line.push_str("; halted");
    }
    if let Some(above) = team["stopped_by"].as_str() {
        let _ = write!(line, "; stopped by {above}");
    }
    let _ = writeln!(out, "{line}");
    for member in list(&team["members"]) {
        let mut relation = sponsor_text(&member);
        if lead
            == Some(&format!(
                "tag:{}",
                member["tag_id"].as_str().unwrap_or_default()
            ))
        {
            relation.push_str("; leads the Team");
        }
        // A membership that is not the Tag's home is a dotted line.
        match member["home_team"].as_str() {
            Some(home) if home == id => {}
            Some(home) => {
                let _ = write!(relation, "; home Team {home}");
            }
            None => relation.push_str("; no home Team"),
        }
        tag_line(out, indent + 2, &member, Some(relation));
    }
    for below in list(&team["teams"]) {
        team_text(out, indent + 2, &below);
    }
}

fn text(tree: &Value) -> String {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut out = String::from("Operators\n");
    for user in list(&tree["users"]) {
        let name = user["name"].as_str().unwrap_or_default();
        match user["display_name"]
            .as_str()
            .filter(|display| *display != name)
        {
            Some(display) => {
                let _ = writeln!(out, "  {name} ({display})");
            }
            None => {
                let _ = writeln!(out, "  {name}");
            }
        }
        for personal in list(&user["personal_tags"]) {
            tag_line(&mut out, 4, &personal, Some("personal Tag".into()));
        }
        for sponsored in list(&user["sponsored_tags"]) {
            let relation = match sponsored["sponsor_team"].as_str() {
                Some(team) => format!("sponsored as lead of {team}"),
                None => "sponsored".into(),
            };
            tag_line(&mut out, 4, &sponsored, Some(relation));
        }
    }
    for unsponsored in list(&tree["operators"]["tags"]) {
        tag_line(&mut out, 2, &unsponsored, Some("no Sponsor".into()));
    }
    let teams = list(&tree["teams"]);
    if !teams.is_empty() {
        out.push_str("\nTeams\n");
    }
    for team in teams {
        team_text(&mut out, 2, &team);
    }
    if tree["truncated"].as_bool().unwrap_or(false) {
        out.push_str("\nThe organization is larger than one read returns; this is its start.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use supertag_protocol::v2::OrganizationUser;

    use super::*;

    fn organization() -> Organization {
        let tag = |id: &str, name: &str, roles: &[&str], owner: &str, lead| OrganizationTag {
            tag_id: id.into(),
            name: name.into(),
            role_ids: roles.iter().map(|role| (*role).into()).collect(),
            owner: owner.into(),
            sponsor: owner.into(),
            sponsor_source: if owner.is_empty() {
                SponsorSource::Unspecified
            } else {
                SponsorSource::Owner
            } as i32,
            lead,
            ..Default::default()
        };
        // How a shared Tag's Sponsor was found, and its home Team.
        let placed = |mut tag: OrganizationTag, sponsor: &str, team: &str, home: &str| {
            tag.sponsor = sponsor.into();
            tag.sponsor_source = match (sponsor.is_empty(), team.is_empty()) {
                (true, _) => SponsorSource::Unspecified,
                (false, true) => SponsorSource::Named,
                (false, false) => SponsorSource::TeamLead,
            } as i32;
            tag.sponsor_team = team.into();
            tag.home_team = home.into();
            tag
        };
        let team =
            |id: &str, name: &str, parent: &str, lead: &str, users: &[&str], tags: &[&str]| {
                OrganizationTeam {
                    team_id: id.into(),
                    name: name.into(),
                    member_tag_ids: tags.iter().map(|tag| (*tag).into()).collect(),
                    parent: parent.into(),
                    lead: lead.into(),
                    member_users: users.iter().map(|user| (*user).into()).collect(),
                    ..Default::default()
                }
            };
        Organization {
            users: vec![
                OrganizationUser {
                    name: "alice".into(),
                    display_name: "Alice Ng".into(),
                },
                OrganizationUser {
                    name: "bob".into(),
                    display_name: "bob".into(),
                },
            ],
            tags: vec![
                tag("alice", "alice", &["personal"], "alice", false),
                tag("bob", "bob", &["personal"], "bob", false),
                placed(
                    tag("builder", "Builder", &["engineer", "reviewer"], "", false),
                    "bob",
                    "",
                    "platform",
                ),
                placed(tag("lead", "lead", &["engineer"], "", true), "", "", "apps"),
                placed(
                    tag("planner", "planner", &[], "", false),
                    "alice",
                    "eng",
                    "platform",
                ),
                placed(
                    tag("scout", "scout", &[], "", false),
                    "alice",
                    "eng",
                    "platform",
                ),
            ],
            // In name order, as the Control Plane returns them: a Team may come before its parent.
            teams: vec![
                team("apps", "Apps", "eng", "", &[], &["lead", "scout"]),
                team(
                    "eng",
                    "Engineering",
                    "",
                    "user:alice",
                    &["alice", "bob"],
                    &[],
                ),
                team(
                    "platform",
                    "Platform",
                    "eng",
                    "tag:planner",
                    &[],
                    &["builder", "planner", "scout"],
                ),
            ],
            truncated: false,
        }
    }

    #[test]
    fn the_tree_puts_each_tag_under_its_sponsor_and_each_team_under_its_parent() {
        let tree = tree(&organization());
        assert_eq!(
            text(&tree),
            "Operators\n  \
             alice (Alice Ng)\n    \
             alice: personal Tag; Roles personal\n    \
             planner: sponsored as lead of eng\n    \
             scout: sponsored as lead of eng\n  \
             bob\n    \
             bob: personal Tag; Roles personal\n    \
             builder (Builder): sponsored; Roles engineer, reviewer\n  \
             lead: no Sponsor; lead Tag; Roles engineer\n\
             \nTeams\n  \
             Engineering (eng): lead alice; Users alice, bob\n    \
             Apps (apps): no lead\n      \
             lead: no Sponsor; lead Tag; Roles engineer\n      \
             scout: Sponsor alice (lead of eng); home Team platform\n    \
             Platform (platform): lead Tag planner\n      \
             builder (Builder): Sponsor bob (named); Roles engineer, reviewer\n      \
             planner: Sponsor alice (lead of eng); leads the Team\n      \
             scout: Sponsor alice (lead of eng)\n"
        );
        let builder = json!({
            "tag_id": "builder",
            "name": "Builder",
            "roles": ["engineer", "reviewer"],
            "personal": false,
            "sponsor": "bob",
            "sponsor_source": "named",
            "sponsor_team": null,
            "home_team": "platform",
            "lead": false,
        });
        assert_eq!(tree["users"][1]["sponsored_tags"], json!([builder]));
        assert_eq!(tree["users"][0]["personal_tags"][0]["tag_id"], "alice");
        assert_eq!(
            tree["users"][0]["personal_tags"][0]["sponsor_source"],
            "owner"
        );
        assert_eq!(tree["users"][0]["sponsored_tags"][0]["tag_id"], "planner");
        assert_eq!(
            tree["users"][0]["sponsored_tags"][0]["sponsor_source"],
            "team_lead"
        );
        assert_eq!(tree["users"][0]["sponsored_tags"][0]["sponsor_team"], "eng");
        assert_eq!(tree["operators"]["tags"][0]["tag_id"], "lead");
        assert_eq!(tree["operators"]["tags"][0]["sponsor_source"], Value::Null);
        // One Team at the top, holding the two under it.
        assert_eq!(tree["teams"].as_array().unwrap().len(), 1);
        let eng = &tree["teams"][0];
        assert_eq!(eng["team_id"], "eng");
        assert_eq!(eng["parent"], Value::Null);
        assert_eq!(eng["lead"], "user:alice");
        assert_eq!(eng["member_users"], json!(["alice", "bob"]));
        assert_eq!(eng["members"], json!([]));
        assert_eq!(eng["teams"][0]["team_id"], "apps");
        assert_eq!(eng["teams"][0]["lead"], Value::Null);
        let platform = &eng["teams"][1];
        assert_eq!(platform["parent"], "eng");
        assert_eq!(platform["lead"], "tag:planner");
        assert_eq!(platform["members"][0], builder);
        assert_eq!(platform["teams"], json!([]));
        assert_eq!(eng["halted_at_ms"], Value::Null);
        assert_eq!(platform["stopped_by"], Value::Null);
        assert_eq!(tree["truncated"], false);
    }

    /// A halted Team says so, and each Team under it names the halted Team that stops it.
    #[test]
    fn the_tree_marks_a_halted_team_and_the_teams_it_stops() {
        let mut halted = organization();
        halted.tags.clear();
        halted.users.clear();
        for team in &mut halted.teams {
            team.member_tag_ids.clear();
            match team.team_id.as_str() {
                "eng" => team.halted_at_ms = Some(7),
                "apps" => {
                    team.halted_at_ms = Some(9);
                    team.stopped_by = "eng".into();
                }
                _ => team.stopped_by = "eng".into(),
            }
        }
        let tree = tree(&halted);
        assert_eq!(
            text(&tree),
            "Operators\n\nTeams\n  \
             Engineering (eng): lead alice; Users alice, bob; halted\n    \
             Apps (apps): no lead; halted; stopped by eng\n    \
             Platform (platform): lead Tag planner; stopped by eng\n"
        );
        let eng = &tree["teams"][0];
        assert_eq!(eng["halted_at_ms"], 7);
        assert_eq!(eng["stopped_by"], Value::Null);
        assert_eq!(eng["teams"][0]["halted_at_ms"], 9);
        assert_eq!(eng["teams"][1]["halted_at_ms"], Value::Null);
        assert_eq!(eng["teams"][1]["stopped_by"], "eng");
    }

    /// A User's read names a Sponsor it does not list as a User, a Team may name a Tag the
    /// read left out, and a Team's parent may be left out: all still appear, so no Tag is shown
    /// without who answers for it and no Team is lost.
    #[test]
    fn a_partial_read_keeps_every_sponsor_member_and_team() {
        let mut partial = organization();
        partial.users.remove(0);
        partial.tags.retain(|tag| tag.tag_id != "lead");
        partial.teams.retain(|team| team.team_id != "eng");
        partial.truncated = true;
        let tree = tree(&partial);
        assert_eq!(tree["users"][0]["name"], "alice");
        assert_eq!(tree["users"][0]["display_name"], Value::Null);
        assert_eq!(tree["teams"][0]["team_id"], "apps");
        assert_eq!(tree["teams"][0]["parent"], "eng");
        assert_eq!(tree["teams"][0]["members"][0]["tag_id"], "lead");
        assert_eq!(tree["teams"][1]["team_id"], "platform");
        assert!(text(&tree).ends_with("this is its start.\n"));
    }
}
