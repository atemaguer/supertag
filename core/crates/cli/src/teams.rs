use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::Code;
use uuid::Uuid;

use crate::{Connection, connect_operator, request};

#[derive(Subcommand)]
pub enum TeamCommand {
    /// Create a Team from existing Tags.
    Create {
        team_id: String,
        /// Display name. Defaults to the Team ID.
        #[arg(long)]
        name: Option<String>,
        /// Member Tag ID. Repeat for each member.
        #[arg(long, required = true)]
        member: Vec<String>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Replace the selected fields of a Team.
    Update {
        team: String,
        /// New display name.
        #[arg(long)]
        name: Option<String>,
        /// Replace the members with these Tag IDs. Repeat for each member.
        #[arg(long)]
        member: Vec<String>,
        /// The revision you last read. If given, the change is refused when the resource has changed since.
        #[arg(long)]
        expected_revision: Option<u64>,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Halt a Team: its Tags start no Task Attempt, their running Attempts stop and run again after resume, and their open Objectives pause.
    Halt {
        /// The Team, by ID or name.
        team: String,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
    /// Resume a halted Team, unpausing only the Objectives its halt paused.
    Resume {
        /// The Team, by ID or name.
        team: String,
        /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
        #[arg(long)]
        operation_id: Option<String>,
    },
}

// Options for `supertag get teams`.
#[derive(Args)]
pub struct ListArgs {
    /// Only Teams this Tag belongs to.
    #[arg(long, default_value = "", conflicts_with = "id")]
    member: String,
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 32, conflicts_with = "id")]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "", conflicts_with = "id")]
    cursor: String,
}

// Options for `supertag get workstream-posts`: the newest posts of one Team's Workstream, or
// those after a sequence.
#[derive(Args)]
pub struct PostListArgs {
    /// The Team whose Workstream to read, by ID or name.
    #[arg(long)]
    team: String,
    /// Continue after this post sequence instead of reading the newest posts.
    #[arg(long)]
    after_sequence: Option<u64>,
    /// Most entries to return on one page.
    #[arg(long, default_value_t = 16)]
    limit: u32,
    /// Continue from the cursor the previous page returned.
    #[arg(long, default_value = "")]
    cursor: String,
}

// Options for `supertag delete team`.
#[derive(Args)]
pub struct DeleteArgs {
    /// Idempotency key: a retry with the same key returns the first result instead of acting twice. Defaults to a new key.
    #[arg(long)]
    operation_id: Option<String>,
    /// Check the deletion and show what it would remove, without deleting anything.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

fn client(channel: ProtocolChannel) -> teams_client::TeamsClient<ProtocolChannel> {
    teams_client::TeamsClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

pub(crate) async fn fetch(channel: ProtocolChannel, token: &str, team: String) -> Result<Value> {
    Ok(team_json(get(&mut client(channel), token, team).await?))
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let page = client(channel)
        .list_teams(request(
            ListTeamsRequest {
                member_tag_id: args.member,
                limit: args.limit,
                cursor: args.cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(
        json!({ "teams": page.teams.into_iter().map(team_json).collect::<Vec<_>>(), "next_cursor": page.next_cursor }),
    )
}

/// Deletes a Team and its Workstream after its Objectives close.
pub(crate) async fn list_posts(connection: Connection, args: PostListArgs) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let page = client(channel)
        .list_workstream_posts(request(
            ListWorkstreamPostsRequest {
                team: args.team,
                after_sequence: args.after_sequence,
                limit: args.limit,
                cursor: args.cursor,
            },
            &token,
        )?)
        .await?
        .into_inner();
    Ok(
        json!({ "posts": page.posts.into_iter().map(post_json).collect::<Vec<_>>(), "next_cursor": page.next_cursor }),
    )
}

pub(crate) async fn delete(
    connection: Connection,
    team: String,
    args: DeleteArgs,
) -> Result<Value> {
    let (channel, token) = connect_operator(connection).await?;
    let input = DeleteTeamRequest {
        team,
        operation_id: operation(args.operation_id),
        dry_run: args.dry_run,
    };
    Ok(team_json(
        client(channel)
            .delete_team(request(input, &token)?)
            .await?
            .into_inner(),
    ))
}

pub async fn run(connection: Connection, command: TeamCommand) -> Result<()> {
    let (channel, token) = connect_operator(connection).await?;
    let mut client = client(channel);
    let output = match command {
        TeamCommand::Create {
            team_id,
            name,
            member,
            operation_id,
        } => {
            let name = name.unwrap_or_else(|| team_id.clone());
            let input = CreateTeamRequest {
                wake_limits: None,
                team_id,
                name,
                member_tag_ids: member,
                operation_id: operation(operation_id),
            };
            team_json(
                client
                    .create_team(request(input, &token)?)
                    .await?
                    .into_inner(),
            )
        }
        TeamCommand::Update {
            team,
            name,
            member,
            expected_revision,
            operation_id,
        } => {
            ensure!(
                name.is_some() || !member.is_empty(),
                "set at least one of --name or --member"
            );
            let mut input = UpdateTeamRequest {
                wake_limits: None,
                operation_id: operation(operation_id),
                team,
                expected_revision: expected_revision.unwrap_or_default(),
                name,
                members: (!member.is_empty()).then_some(TeamMembers { tag_ids: member }),
                halted: None,
            };
            let observed = if expected_revision.is_none() {
                let current = get(&mut client, &token, input.team.clone()).await?;
                input.expected_revision = current.revision;
                input.team = current.team_id.clone();
                Some(current)
            } else {
                None
            };
            let outcome = client.update_team(request(input.clone(), &token)?).await;
            let updated = match (outcome, observed) {
                (Err(error), Some(before)) if error.code() == Code::FailedPrecondition => {
                    let current = get(&mut client, &token, input.team.clone()).await?;
                    if !unchanged_fields(&input, &before, &current) {
                        return Err(error.into());
                    }
                    input.expected_revision = current.revision;
                    client.update_team(request(input, &token)?).await?
                }
                (outcome, _) => outcome?,
            };
            team_json(updated.into_inner())
        }
        TeamCommand::Halt { team, operation_id } => {
            set_halted(&mut client, &token, team, true, operation(operation_id)).await?
        }
        TeamCommand::Resume { team, operation_id } => {
            set_halted(&mut client, &token, team, false, operation(operation_id)).await?
        }
    };
    crate::terminal::print_json(&output)?;
    Ok(())
}

/// Halts or resumes a Team at its current revision, rereading it once if another change landed
/// in between: a halt does not depend on the Team's other fields.
async fn set_halted(
    client: &mut teams_client::TeamsClient<ProtocolChannel>,
    token: &str,
    team: String,
    halted: bool,
    operation_id: String,
) -> Result<Value> {
    let mut retried = false;
    loop {
        let current = get(client, token, team.clone()).await?;
        let input = UpdateTeamRequest {
            operation_id: operation_id.clone(),
            team: current.team_id,
            expected_revision: current.revision,
            halted: Some(halted),
            ..Default::default()
        };
        match client.update_team(request(input, token)?).await {
            Err(error) if error.code() == Code::FailedPrecondition && !retried => retried = true,
            outcome => return Ok(team_json(outcome?.into_inner())),
        }
    }
}

async fn get(
    client: &mut teams_client::TeamsClient<ProtocolChannel>,
    token: &str,
    team: String,
) -> Result<Team> {
    Ok(client
        .get_team(request(GetTeamRequest { team }, token)?)
        .await?
        .into_inner())
}

fn unchanged_fields(request: &UpdateTeamRequest, before: &Team, current: &Team) -> bool {
    (request.name.is_none() || before.name == current.name)
        && (request.members.is_none() || before.member_tag_ids == current.member_tag_ids)
}

fn operation(value: Option<String>) -> String {
    value.unwrap_or_else(|| Uuid::new_v4().to_string())
}

pub(crate) fn team_json(team: Team) -> Value {
    json!({
        "team_id": team.team_id,
        "name": team.name,
        "member_tag_ids": team.member_tag_ids,
        // Each absent limit is the default: 3 mutual wakes per Task, 20 per Tag and 60 per
        // Objective per hour.
        "wake_limits": team.wake_limits.map(|limits| json!({
            "mutual_per_task": limits.mutual_per_task,
            "per_tag_per_hour": limits.per_tag_per_hour,
            "per_objective_per_hour": limits.per_objective_per_hour,
        })),
        "revision": team.revision,
        "created_at_ms": team.created_at_ms,
        "updated_at_ms": team.updated_at_ms,
        "halted_at_ms": team.halted_at_ms,
    })
}

fn post_json(post: WorkstreamPost) -> Value {
    json!({
        "post_id": post.post_id,
        "team_id": post.team_id,
        "author_tag_id": post.author_tag_id,
        "to_tag_ids": post.to_tag_ids,
        "body": post.body,
        "source_task_id": post.source_task_id,
        "sequence": post.sequence,
        "created_at_ms": post.created_at_ms,
    })
}
