//! `supertag get org`: the organization as a tree of who answers for which Tag.
//!
//! Operators stand at the top. Each User holds their personal Tags and the Tags they sponsor; a
//! Tag with no Sponsor stands under the operators, who answer for it. Teams follow, each with
//! its member Tags.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::Result;
use clap::Args;
use serde_json::{Value, json};
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{GetOrganizationRequest, Organization, OrganizationTag, operator_client::OperatorClient},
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
        "lead": tag.lead,
    })
}

/// The directory as a tree: `operators.tags` are the Tags with no Sponsor, each of `users`
/// holds `personal_tags` (one, or more after a removed User's Tags moved to them) and
/// `sponsored_tags`, and each of `teams` holds its `members`. Every
/// Tag has the same fields wherever it appears.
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
    let teams: Vec<Value> = organization
        .teams
        .iter()
        .map(|team| {
            json!({
                "team_id": team.team_id,
                "name": team.name,
                "members": team.member_tag_ids.iter().map(|id| match tags.get(id.as_str()) {
                    Some(member) => tag(member),
                    None => tag(&OrganizationTag {
                        tag_id: id.clone(),
                        name: id.clone(),
                        ..Default::default()
                    }),
                }).collect::<Vec<_>>(),
            })
        })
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
            tag_line(&mut out, 4, &sponsored, Some("sponsored".into()));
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
        let (id, name) = (
            team["team_id"].as_str().unwrap_or_default(),
            team["name"].as_str().unwrap_or_default(),
        );
        if name == id {
            let _ = writeln!(out, "  {id}");
        } else {
            let _ = writeln!(out, "  {name} ({id})");
        }
        for member in list(&team["members"]) {
            let relation = match member["sponsor"].as_str() {
                Some(sponsor) => format!("Sponsor {sponsor}"),
                None => "no Sponsor".into(),
            };
            tag_line(&mut out, 4, &member, Some(relation));
        }
    }
    if tree["truncated"].as_bool().unwrap_or(false) {
        out.push_str("\nThe organization is larger than one read returns; this is its start.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use supertag_protocol::v2::{OrganizationTeam, OrganizationUser};

    use super::*;

    fn organization() -> Organization {
        let tag = |id: &str, name: &str, roles: &[&str], owner: &str, sponsor: &str, lead| {
            OrganizationTag {
                tag_id: id.into(),
                name: name.into(),
                role_ids: roles.iter().map(|role| (*role).into()).collect(),
                owner: owner.into(),
                sponsor: sponsor.into(),
                lead,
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
                tag("alice", "alice", &["personal"], "alice", "alice", false),
                tag("bob", "bob", &["personal"], "bob", "bob", false),
                tag(
                    "builder",
                    "Builder",
                    &["engineer", "reviewer"],
                    "",
                    "alice",
                    false,
                ),
                tag("lead", "lead", &["engineer"], "", "", true),
            ],
            teams: vec![OrganizationTeam {
                team_id: "platform".into(),
                name: "Platform".into(),
                member_tag_ids: vec!["builder".into(), "lead".into()],
            }],
            truncated: false,
        }
    }

    #[test]
    fn the_tree_puts_each_tag_under_its_sponsor_and_the_rest_under_the_operators() {
        let tree = tree(&organization());
        assert_eq!(
            text(&tree),
            "Operators\n  \
             alice (Alice Ng)\n    \
             alice: personal Tag; Roles personal\n    \
             builder (Builder): sponsored; Roles engineer, reviewer\n  \
             bob\n    \
             bob: personal Tag; Roles personal\n  \
             lead: no Sponsor; lead Tag; Roles engineer\n\
             \nTeams\n  \
             Platform (platform)\n    \
             builder (Builder): Sponsor alice; Roles engineer, reviewer\n    \
             lead: no Sponsor; lead Tag; Roles engineer\n"
        );
        let builder = json!({
            "tag_id": "builder",
            "name": "Builder",
            "roles": ["engineer", "reviewer"],
            "personal": false,
            "sponsor": "alice",
            "lead": false,
        });
        assert_eq!(tree["users"][0]["sponsored_tags"], json!([builder]));
        assert_eq!(tree["users"][0]["personal_tags"][0]["tag_id"], "alice");
        assert_eq!(tree["users"][1]["sponsored_tags"], json!([]));
        assert_eq!(tree["operators"]["tags"][0]["tag_id"], "lead");
        assert_eq!(tree["teams"][0]["members"][0], builder);
        assert_eq!(tree["truncated"], false);
    }

    /// A User's read names a Sponsor it does not list as a User, and a Team may name a Tag the
    /// read left out: both still appear, so no Tag is shown without who answers for it.
    #[test]
    fn a_partial_read_keeps_every_sponsor_and_member() {
        let mut partial = organization();
        partial.users.remove(0);
        partial.tags.retain(|tag| tag.tag_id != "lead");
        partial.truncated = true;
        let tree = tree(&partial);
        assert_eq!(tree["users"][0]["name"], "alice");
        assert_eq!(tree["users"][0]["display_name"], Value::Null);
        assert_eq!(tree["teams"][0]["members"][1]["tag_id"], "lead");
        assert!(text(&tree).ends_with("this is its start.\n"));
    }
}
