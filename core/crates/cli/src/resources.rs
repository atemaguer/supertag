//! The generic resource verbs: `supertag get KIND [ID]`, `supertag describe KIND ID`, and
//! `supertag delete KIND ID`.
//!
//! The CLI grammar is ACTION RESOURCE for verbs that apply to every resource (`get`, `describe`,
//! `watch`, `delete`, `apply`, `diff`), and RESOURCE VERB for actions only one resource has
//! (`tag put`, `run submit`, `host drain`), named by the same noun `get` takes. [`KINDS`] is the
//! one table of resource kinds: every kind is read with `get`, and the table says which kinds
//! `get` and `describe` read by ID, which `get` lists without one, which `delete` removes, and
//! which `watch` follows. A test checks the command tree against it.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, Read};

use anyhow::{Context, Result, bail, ensure};
use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::Value;
use supertag_protocol::v2::project_overviews_client::ProjectOverviewsClient;
use supertag_protocol::v2::{
    AttemptCleanup, GetRunRequest, GetTagRequest, ListRunsRequest, ListRunsResponse,
    ListWorkSessionsRequest, ListWorkSessionsResponse, Run, RunState,
};
use supertag_protocol::v2::{GetProjectOverviewRequest, GetServerInfoRequest, PrincipalRole};
use supertag_protocol::v2::{
    operator_client::OperatorClient, policy_catalog_client::PolicyCatalogClient,
    work_sessions_client::WorkSessionsClient,
};
use supertag_protocol::{MAX_MESSAGE_BYTES, negotiation::ProtocolChannel};

use crate::observe::{Output, describe_text};
use crate::{
    Connection, artifacts, auth_keys, connect_operator, enrollments, host_status, inbox, inputs,
    mailbox, memories, operator_access, organization, policy, projects, remote_workspaces, replies,
    request, runs, schedules, surface_policy, tags, teams, triggers, users, volumes, work_sessions,
    workspace_landings, workspace_mounts,
};

/// A resource kind. The singular is the canonical name; the plural is accepted too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Kind {
    #[value(alias = "tags")]
    Tag,
    #[value(alias = "runs")]
    Run,
    #[value(alias = "projects")]
    Project,
    #[value(alias = "teams")]
    Team,
    #[value(alias = "hosts")]
    Host,
    #[value(alias = "gateways")]
    Gateway,
    #[value(alias = "clients")]
    Client,
    #[value(alias = "sessions")]
    Session,
    #[value(alias = "roles")]
    Role,
    #[value(alias = "permission-sets")]
    PermissionSet,
    #[value(alias = "context-sets")]
    ContextSet,
    #[value(alias = "resource-sets")]
    ResourceSet,
    #[value(alias = "volumes")]
    Volume,
    #[value(alias = "volume-copies")]
    VolumeCopy,
    #[value(alias = "workspace-volumes")]
    WorkspaceVolume,
    #[value(alias = "workspaces")]
    Workspace,
    #[value(alias = "auth-keys")]
    AuthKey,
    #[value(alias = "users")]
    User,
    #[value(alias = "operator-tokens")]
    OperatorToken,
    #[value(alias = "artifacts")]
    Artifact,
    #[value(alias = "landings")]
    Landing,
    #[value(alias = "replies")]
    Reply,
    #[value(alias = "inputs")]
    Input,
    #[value(alias = "surface-accounts")]
    SurfaceAccount,
    #[value(alias = "surface-locations")]
    SurfaceLocation,
    #[value(alias = "role-assignments")]
    RoleAssignment,
    #[value(alias = "mailbox-grants")]
    MailboxGrant,
    #[value(alias = "messages")]
    Message,
    #[value(alias = "workstream-posts")]
    WorkstreamPost,
    #[value(alias = "approvals")]
    Approval,
    #[value(alias = "outcomes")]
    Outcome,
    #[value(alias = "questions")]
    Question,
    #[value(alias = "inbox-items")]
    InboxItem,
    #[value(alias = "schedules")]
    Schedule,
    #[value(alias = "triggers")]
    Trigger,
    #[value(alias = "memories")]
    Memory,
    #[value(alias = "orgs")]
    Org,
    #[value(alias = "servers")]
    Server,
    /// Not a resource: `get stream` answers reads of other kinds. It has a row because the
    /// grammar gives every `get` subcommand one.
    #[value(alias = "streams")]
    Stream,
    /// Not a resource: `get settled` answers whether a Tag's work has ended. It has a row for the
    /// same reason as [`Kind::Stream`].
    #[value(alias = "settlements")]
    Settled,
}

/// One row of the resource kind table. Outside `describe`'s title, the command tree carries these
/// facts itself; the grammar test checks it against the table.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct KindSpec {
    pub kind: Kind,
    /// The canonical singular name, as `get`, `describe`, `delete`, and `watch` accept it.
    pub name: &'static str,
    /// The plural, accepted wherever the singular is.
    pub plural: &'static str,
    /// The heading `describe` prints.
    pub title: &'static str,
    /// `get KIND ID` and `describe KIND ID` read one resource. Without it the kind has no
    /// operator-visible ID and is only listed.
    pub read: bool,
    /// `get KIND` without an ID lists the kind.
    pub list: bool,
    /// `delete KIND ID` exists.
    pub delete: bool,
    /// `watch KIND` follows changes to the kind.
    pub watch: bool,
}

const fn kind(
    kind: Kind,
    name: &'static str,
    plural: &'static str,
    title: &'static str,
    [read, list, delete, watch]: [bool; 4],
) -> KindSpec {
    KindSpec {
        kind,
        name,
        plural,
        title,
        read,
        list,
        delete,
        watch,
    }
}

const READ: [bool; 4] = [true, false, false, false];
const LIST: [bool; 4] = [true, true, false, false];
const LIST_DELETE: [bool; 4] = [true, true, true, false];
const LIST_WATCH: [bool; 4] = [true, true, false, true];
/// Listed only: these resources have no ID of their own to read.
const LIST_ONLY: [bool; 4] = [false, true, false, false];

/// Every resource kind the CLI reads.
pub(crate) const KINDS: &[KindSpec] = &[
    kind(Kind::Tag, "tag", "tags", "Tag", LIST_WATCH),
    kind(Kind::Run, "run", "runs", "Run", [true, true, false, true]),
    kind(Kind::Project, "project", "projects", "Project", LIST_WATCH),
    kind(
        Kind::Team,
        "team",
        "teams",
        "Team",
        [true, true, true, true],
    ),
    kind(Kind::Host, "host", "hosts", "Worker Host", LIST),
    kind(Kind::Gateway, "gateway", "gateways", "Gateway", LIST),
    kind(Kind::Client, "client", "clients", "Client", LIST),
    kind(Kind::Session, "session", "sessions", "Work Session", LIST),
    kind(Kind::Role, "role", "roles", "Role", LIST),
    kind(
        Kind::PermissionSet,
        "permission-set",
        "permission-sets",
        "Permission Set",
        LIST_DELETE,
    ),
    kind(
        Kind::ContextSet,
        "context-set",
        "context-sets",
        "Context Set",
        LIST_DELETE,
    ),
    kind(
        Kind::ResourceSet,
        "resource-set",
        "resource-sets",
        "Resource Set",
        LIST_DELETE,
    ),
    kind(Kind::Volume, "volume", "volumes", "Volume", LIST_DELETE),
    kind(
        Kind::VolumeCopy,
        "volume-copy",
        "volume-copies",
        "Volume Copy",
        LIST,
    ),
    kind(
        Kind::WorkspaceVolume,
        "workspace-volume",
        "workspace-volumes",
        "Workspace Volume",
        READ,
    ),
    kind(
        Kind::Workspace,
        "workspace",
        "workspaces",
        "Workspace",
        LIST_DELETE,
    ),
    kind(Kind::AuthKey, "auth-key", "auth-keys", "Auth Key", LIST),
    kind(Kind::User, "user", "users", "User", LIST),
    kind(
        Kind::OperatorToken,
        "operator-token",
        "operator-tokens",
        "Operator Token",
        LIST,
    ),
    kind(Kind::Artifact, "artifact", "artifacts", "Artifact", LIST),
    kind(Kind::Landing, "landing", "landings", "Landing", LIST),
    kind(Kind::Reply, "reply", "replies", "Reply", LIST),
    kind(Kind::Input, "input", "inputs", "Input", READ),
    kind(
        Kind::SurfaceAccount,
        "surface-account",
        "surface-accounts",
        "Surface Account",
        LIST,
    ),
    kind(
        Kind::SurfaceLocation,
        "surface-location",
        "surface-locations",
        "Surface Location",
        LIST_DELETE,
    ),
    kind(
        Kind::RoleAssignment,
        "role-assignment",
        "role-assignments",
        "Role Assignment",
        LIST_ONLY,
    ),
    kind(
        Kind::MailboxGrant,
        "mailbox-grant",
        "mailbox-grants",
        "Mailbox Grant",
        LIST_ONLY,
    ),
    kind(
        Kind::Message,
        "message",
        "messages",
        "Message",
        [false, true, false, true],
    ),
    kind(
        Kind::WorkstreamPost,
        "workstream-post",
        "workstream-posts",
        "Workstream Post",
        [false, true, false, true],
    ),
    kind(Kind::Approval, "approval", "approvals", "Approval", LIST),
    kind(Kind::Outcome, "outcome", "outcomes", "Outcome", READ),
    kind(Kind::Question, "question", "questions", "Question", READ),
    kind(
        Kind::InboxItem,
        "inbox-item",
        "inbox-items",
        "Inbox Item",
        [false, true, false, true],
    ),
    kind(
        Kind::Schedule,
        "schedule",
        "schedules",
        "Schedule",
        [true, true, true, true],
    ),
    kind(Kind::Trigger, "trigger", "triggers", "Trigger", LIST_DELETE),
    kind(
        Kind::Memory,
        "memory",
        "memories",
        "Memory",
        [true, true, true, false],
    ),
    kind(Kind::Org, "org", "orgs", "Organization", LIST_ONLY),
    kind(Kind::Server, "server", "servers", "Server", LIST_ONLY),
    kind(Kind::Stream, "stream", "streams", "Stream", LIST_ONLY),
    kind(
        Kind::Settled,
        "settled",
        "settlements",
        "Settled",
        LIST_ONLY,
    ),
];

pub(crate) fn spec(kind: Kind) -> &'static KindSpec {
    KINDS
        .iter()
        .find(|spec| spec.kind == kind)
        .expect("every kind has a row in KINDS")
}

/// `supertag get KIND [ID]`: one resource as JSON, or a page of them when the kind lists and no ID
/// is given.
#[derive(Subcommand)]
pub enum GetCommand {
    /// Read a Tag by its permanent ID, including after retirement, or list active Tags.
    #[command(visible_alias = "tags")]
    Tag {
        /// Tag ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: tags::ListArgs,
    },
    /// Read a Run, or list recent Runs, newest first.
    #[command(visible_alias = "runs")]
    Run {
        /// Run ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: runs::ListArgs,
    },
    /// Read one Project, or list Projects.
    #[command(visible_alias = "projects")]
    Project {
        /// Project ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: projects::ListArgs,
    },
    /// Read one Team by ID or name, or list Teams, optionally for one member Tag.
    #[command(visible_alias = "teams")]
    Team {
        /// Team ID or name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: teams::ListArgs,
    },
    /// Read one Worker Host, or list Worker Hosts and their readiness.
    #[command(visible_alias = "hosts")]
    Host {
        /// Worker Host ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: host_status::ListArgs,
    },
    /// Read one enrolled Gateway, or list them, revoked ones included.
    #[command(visible_alias = "gateways")]
    Gateway {
        /// Gateway name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: enrollments::ListArgs,
    },
    /// Read one enrolled client device, or list them, revoked ones included.
    #[command(visible_alias = "clients")]
    Client {
        /// Client name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: enrollments::ListArgs,
    },
    /// Read one Work Session, its latest Run, and its report, or list the Work Sessions started
    /// from a parent Session.
    #[command(visible_alias = "sessions")]
    Session {
        /// Work Session ID. Omit to list.
        id: Option<String>,
        /// Show the child Run associated with this report.
        #[arg(long, requires = "id")]
        report_run: Option<String>,
        #[command(flatten)]
        list: work_sessions::ListArgs,
    },
    /// Read a Role by ID or name, or list Roles.
    #[command(visible_alias = "roles")]
    Role {
        /// Role ID or name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: policy::ListArgs,
    },
    /// Read a Permission Set by ID or name, or list Permission Sets.
    #[command(visible_alias = "permission-sets")]
    PermissionSet {
        /// Permission Set ID or name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: policy::ListArgs,
    },
    /// Read a Context Set by ID or name, or list Context Sets.
    #[command(visible_alias = "context-sets")]
    ContextSet {
        /// Context Set ID or name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: policy::ListArgs,
    },
    /// Read a Resource Set by ID or name, or list Resource Sets.
    #[command(visible_alias = "resource-sets")]
    ResourceSet {
        /// Resource Set ID or name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: policy::ListArgs,
    },
    /// Read one Volume, or list registered Volumes.
    #[command(visible_alias = "volumes")]
    Volume {
        /// Volume ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: volumes::ListArgs,
    },
    /// Read one recorded artifact copy, or list them newest first, optionally for one Volume.
    #[command(visible_alias = "volume-copies")]
    VolumeCopy {
        /// Copy ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: volumes::CopyListArgs,
    },
    /// Read one Workspace data Volume.
    #[command(visible_alias = "workspace-volumes")]
    WorkspaceVolume {
        /// Workspace Volume ID.
        id: String,
    },
    /// Read one remote Workspace, or list them.
    #[command(visible_alias = "workspaces")]
    Workspace {
        /// Workspace ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: remote_workspaces::ListArgs,
    },
    /// Read one Auth Key without its secret, or list Auth Keys, revoked, expired and used ones
    /// included.
    #[command(visible_alias = "auth-keys")]
    AuthKey {
        /// Auth Key name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: auth_keys::ListArgs,
    },
    /// Read one User, or list Users: the people admitted to the Control Plane.
    #[command(visible_alias = "users")]
    User {
        /// User name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: users::ListArgs,
    },
    /// Read one Operator Token without its secret, or list them. Admin operator token only.
    #[command(visible_alias = "operator-tokens")]
    OperatorToken {
        /// Operator Token name. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: operator_access::ListArgs,
    },
    /// Read an artifact's provenance and exact file manifest, or list the artifacts a Run
    /// captured.
    #[command(visible_alias = "artifacts")]
    Artifact {
        /// Artifact ID. Omit to list with --run.
        id: Option<String>,
        #[command(flatten)]
        list: artifacts::ListArgs,
    },
    /// Read where one Session's changes landed on a remote Workspace, or list landings.
    #[command(visible_alias = "landings")]
    Landing {
        /// Landing ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: workspace_landings::ListArgs,
    },
    /// Read a connector reply, its delivery status, and its audit history, or list replies.
    #[command(visible_alias = "replies")]
    Reply {
        /// Reply ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: replies::ListArgs,
    },
    /// Read the delivery status and fallback Run of a message sent to a running Run.
    #[command(visible_alias = "inputs")]
    Input {
        /// Input ID, as `run input` printed it.
        id: String,
    },
    /// Read one verified connector account, or list them.
    #[command(visible_alias = "surface-accounts")]
    SurfaceAccount {
        /// Surface Account ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: surface_policy::AccountListArgs,
    },
    /// Read one surface location's Tag and policy, or list locations.
    #[command(visible_alias = "surface-locations")]
    SurfaceLocation {
        /// Surface Location ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: surface_policy::LocationListArgs,
    },
    /// List Role assignments.
    #[command(visible_alias = "role-assignments")]
    RoleAssignment {
        #[command(flatten)]
        list: policy::AssignmentListArgs,
    },
    /// List the incoming and outgoing direct message grants of a Tag.
    #[command(visible_alias = "mailbox-grants")]
    MailboxGrant {
        #[command(flatten)]
        list: mailbox::GrantListArgs,
    },
    /// List the messages sent to or from a Tag.
    #[command(visible_alias = "messages")]
    Message {
        #[command(flatten)]
        list: mailbox::MessageListArgs,
    },
    /// List a Team's newest Workstream posts, or those after a sequence.
    #[command(visible_alias = "workstream-posts")]
    WorkstreamPost {
        #[command(flatten)]
        list: teams::PostListArgs,
    },
    /// Read the action, resource, and exact arguments an approval requests, or list approval
    /// history.
    #[command(visible_alias = "approvals")]
    Approval {
        /// Approval ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: inbox::ApprovalListArgs,
    },
    /// Read a measured result and up to 50 recent observations.
    #[command(visible_alias = "outcomes")]
    Outcome {
        /// Use project:ID or duty:ROLE:RESPONSIBILITY.
        id: String,
    },
    /// Read the full question a Run asked.
    #[command(visible_alias = "questions")]
    Question {
        /// The ID of the Run that asked.
        id: String,
    },
    /// List the questions and work waiting for an operator.
    #[command(visible_alias = "inbox-items")]
    InboxItem {
        #[command(flatten)]
        list: inbox::ItemListArgs,
    },
    /// Read one Schedule: its next time, recurrence, missed occurrences, and latest turn, or
    /// list the Schedules that have not finished.
    #[command(visible_alias = "schedules")]
    Schedule {
        /// Schedule ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: schedules::ListArgs,
    },
    /// Read one Trigger: the Tag it wakes, its prompt, filter, and deduplication, or list them.
    #[command(visible_alias = "triggers")]
    Trigger {
        /// Trigger ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: triggers::ListArgs,
    },
    /// Read one of a Tag's memories, or list them: what its harness keeps itself (such as
    /// Claude Code's auto-memory), read from the Worker Hosts on this machine, and what Work
    /// Sessions proposed for its daily review. Each is shared or private to one person's
    /// conversation.
    #[command(visible_alias = "memories")]
    Memory {
        /// Memory ID. Omit to list.
        id: Option<String>,
        #[command(flatten)]
        list: memories::ListArgs,
    },
    /// Print the organization as a tree: the operators, each User with their personal Tag and
    /// the Tags they sponsor, the Tags with no Sponsor, and the tree of Teams, each with its
    /// lead, its member Users, its member Tags, and the Teams under it. Each Tag shows its Roles
    /// and, in a Team, its Sponsor and the rule that named them. A User sees themself and the
    /// Tags and Teams they may see.
    #[command(visible_alias = "orgs")]
    Org {
        #[command(flatten)]
        get: organization::GetArgs,
    },
    /// Print what the Control Plane is: its release, protocol, database schema and kind, and the
    /// named capabilities it serves.
    #[command(visible_alias = "servers")]
    Server,
    /// Answer reads from standard input over one connection until it ends, for programs that read
    /// often. Each line is a JSON array, ["KIND","ID"], where KIND is tag, run, project, or host.
    /// Each gets one line back, in order: {"value":RESOURCE} as `get KIND ID` prints it, or
    /// {"error":true}.
    // Hidden, so the generated CLI reference does not list it.
    #[command(alias = "streams", hide = true)]
    Stream,
    /// Print whether a Tag's work has ended, as {"settled":BOOL,"pending":NUMBER}, for programs
    /// that drain a Tag. Pending counts its Runs that are queued, claimed, running or uncertain,
    /// its ended Runs whose execution is not proven stopped, its open Work Sessions, and Runs that
    /// changed during the check. Changes nothing, and fails rather than guess. New work can still
    /// arrive afterwards: wait for consecutive settled answers.
    // Hidden, so the generated CLI reference does not list it. The argument is not named `id`
    // because this reads no resource of its own, so `describe` does not offer it.
    #[command(alias = "settlements", hide = true)]
    Settled {
        /// The Tag's permanent ID.
        tag_id: String,
    },
}

/// `supertag delete KIND ID`.
#[derive(Subcommand)]
pub enum DeleteCommand {
    /// Delete a Team and its Workstream after its Projects close.
    #[command(visible_alias = "teams")]
    Team {
        /// Team ID or name.
        id: String,
        #[command(flatten)]
        args: teams::DeleteArgs,
    },
    /// Delete an unused Permission Set.
    #[command(visible_alias = "permission-sets")]
    PermissionSet {
        /// Permission Set ID or name.
        id: String,
        #[command(flatten)]
        args: policy::DeleteArgs,
    },
    /// Delete an unused Context Set.
    #[command(visible_alias = "context-sets")]
    ContextSet {
        /// Context Set ID or name.
        id: String,
        #[command(flatten)]
        args: policy::DeleteArgs,
    },
    /// Delete an unused Resource Set.
    #[command(visible_alias = "resource-sets")]
    ResourceSet {
        /// Resource Set ID or name.
        id: String,
        #[command(flatten)]
        args: policy::DeleteArgs,
    },
    /// Remove a Volume's metadata when no reserved or verified copies depend on it.
    #[command(visible_alias = "volumes")]
    Volume {
        /// Volume ID.
        id: String,
        #[command(flatten)]
        args: volumes::DeleteArgs,
    },
    /// Delete a remote Workspace at its exact revision.
    #[command(visible_alias = "workspaces")]
    Workspace {
        /// Workspace ID.
        id: String,
        #[command(flatten)]
        args: remote_workspaces::DeleteArgs,
    },
    /// Remove a location's policy and stop new work on its connector alias.
    #[command(visible_alias = "surface-locations")]
    SurfaceLocation {
        /// Surface Location ID.
        id: String,
        #[command(flatten)]
        args: surface_policy::DeleteArgs,
    },
    /// Cancel a Schedule. A turn it already queued stays queued.
    #[command(visible_alias = "schedules")]
    Schedule {
        /// Schedule ID.
        id: String,
        #[command(flatten)]
        args: schedules::DeleteArgs,
    },
    /// Delete a Trigger and its deliveries. A turn it already queued stays queued.
    #[command(visible_alias = "triggers")]
    Trigger {
        /// Trigger ID.
        id: String,
        #[command(flatten)]
        args: triggers::DeleteArgs,
    },
    /// Delete one of a Tag's memories or proposals, or with --tag, all of a Tag's memory. To
    /// change a memory, tell the Tag.
    #[command(visible_alias = "memories")]
    Memory {
        /// Memory ID.
        #[arg(required_unless_present = "tag", conflicts_with = "tag")]
        id: Option<String>,
        #[command(flatten)]
        args: memories::DeleteArgs,
    },
}

#[derive(Args)]
pub struct DescribeArgs {
    /// The kind of resource. Only kinds read by ID can be described.
    #[arg(value_parser = readable_kind())]
    kind: Kind,
    /// The resource's ID or name.
    id: String,
    /// Print readable text, or JSON for scripts.
    #[arg(long, value_enum, default_value = "text")]
    output: Output,
}

/// Parses a kind that `get KIND ID` and `describe KIND ID` read, singular or plural.
fn readable_kind() -> impl TypedValueParser<Value = Kind> {
    PossibleValuesParser::new(
        KINDS
            .iter()
            .filter(|spec| spec.read)
            .map(|spec| PossibleValue::new(spec.name).alias(spec.plural)),
    )
    .map(|name| {
        KINDS
            .iter()
            .find(|spec| spec.name == name || spec.plural == name)
            .expect("the parser accepts only names in KINDS")
            .kind
    })
}

pub async fn get(connection: Connection, command: GetCommand) -> Result<()> {
    let (kind, id) = match command {
        GetCommand::Tag { id: Some(id), .. } => (Kind::Tag, id),
        GetCommand::Tag { id: None, list } => return print(tags::list(connection, list)).await,
        GetCommand::Run { id: Some(id), .. } => (Kind::Run, id),
        GetCommand::Run { id: None, list } => return print(runs::list(connection, list)).await,
        GetCommand::Project { id: Some(id), .. } => (Kind::Project, id),
        GetCommand::Project { id: None, list } => {
            return print(projects::list(connection, list)).await;
        }
        GetCommand::Team { id: Some(id), .. } => (Kind::Team, id),
        GetCommand::Team { id: None, list } => return print(teams::list(connection, list)).await,
        GetCommand::Host { id: Some(id), .. } => (Kind::Host, id),
        GetCommand::Host { id: None, list } => {
            return print(host_status::list(connection, list)).await;
        }
        GetCommand::Gateway { id: Some(id), .. } => (Kind::Gateway, id),
        GetCommand::Gateway { id: None, list } => {
            return print(enrollments::list(connection, PrincipalRole::Gateway, list)).await;
        }
        GetCommand::Client { id: Some(id), .. } => (Kind::Client, id),
        GetCommand::Client { id: None, list } => {
            return print(enrollments::list(connection, PrincipalRole::Client, list)).await;
        }
        GetCommand::Session {
            id: Some(id),
            report_run,
            ..
        } => {
            let (channel, token) = connect_operator(connection).await?;
            return print(work_sessions::fetch(channel, &token, id, report_run)).await;
        }
        GetCommand::Session { id: None, list, .. } => {
            return print(work_sessions::list(connection, list)).await;
        }
        GetCommand::Role { id: Some(id), .. } => (Kind::Role, id),
        GetCommand::Role { id: None, list } => {
            return print(policy::list(connection, policy::Kind::Role, list)).await;
        }
        GetCommand::PermissionSet { id: Some(id), .. } => (Kind::PermissionSet, id),
        GetCommand::PermissionSet { id: None, list } => {
            return print(policy::list(connection, policy::Kind::PermissionSet, list)).await;
        }
        GetCommand::ContextSet { id: Some(id), .. } => (Kind::ContextSet, id),
        GetCommand::ContextSet { id: None, list } => {
            return print(policy::list(connection, policy::Kind::ContextSet, list)).await;
        }
        GetCommand::ResourceSet { id: Some(id), .. } => (Kind::ResourceSet, id),
        GetCommand::ResourceSet { id: None, list } => {
            return print(policy::list(connection, policy::Kind::ResourceSet, list)).await;
        }
        GetCommand::Volume { id: Some(id), .. } => (Kind::Volume, id),
        GetCommand::Volume { id: None, list } => {
            return print(volumes::list(connection, list)).await;
        }
        GetCommand::VolumeCopy { id: Some(id), .. } => (Kind::VolumeCopy, id),
        GetCommand::VolumeCopy { id: None, list } => {
            return print(volumes::list_copies(connection, list)).await;
        }
        GetCommand::WorkspaceVolume { id } => (Kind::WorkspaceVolume, id),
        GetCommand::Workspace { id: Some(id), .. } => (Kind::Workspace, id),
        GetCommand::Workspace { id: None, list } => {
            return print(remote_workspaces::list(connection, list)).await;
        }
        GetCommand::AuthKey { id: Some(id), .. } => (Kind::AuthKey, id),
        GetCommand::AuthKey { id: None, list } => {
            return print(auth_keys::list(connection, list)).await;
        }
        GetCommand::User { id: Some(id), .. } => (Kind::User, id),
        GetCommand::User { id: None, list } => {
            return print(users::list(connection, list)).await;
        }
        GetCommand::OperatorToken { id: Some(id), .. } => (Kind::OperatorToken, id),
        GetCommand::OperatorToken { id: None, list } => {
            return print(operator_access::list(connection, list)).await;
        }
        GetCommand::Artifact { id: Some(id), .. } => (Kind::Artifact, id),
        GetCommand::Artifact { id: None, list } => {
            return print(artifacts::list(connection, list)).await;
        }
        GetCommand::Landing { id: Some(id), .. } => (Kind::Landing, id),
        GetCommand::Landing { id: None, list } => {
            return print(workspace_landings::list(connection, list)).await;
        }
        GetCommand::Reply { id: Some(id), .. } => (Kind::Reply, id),
        GetCommand::Reply { id: None, list } => {
            return print(replies::list(connection, list)).await;
        }
        GetCommand::Input { id } => (Kind::Input, id),
        GetCommand::SurfaceAccount { id: Some(id), .. } => (Kind::SurfaceAccount, id),
        GetCommand::SurfaceAccount { id: None, list } => {
            return print(surface_policy::list_accounts(connection, list)).await;
        }
        GetCommand::SurfaceLocation { id: Some(id), .. } => (Kind::SurfaceLocation, id),
        GetCommand::SurfaceLocation { id: None, list } => {
            return print(surface_policy::list_locations(connection, list)).await;
        }
        GetCommand::RoleAssignment { list } => {
            return print(policy::list_assignments(connection, list)).await;
        }
        GetCommand::MailboxGrant { list } => {
            return print(mailbox::list_grants(connection, list)).await;
        }
        GetCommand::Message { list } => {
            return print(mailbox::list_messages(connection, list)).await;
        }
        GetCommand::WorkstreamPost { list } => {
            return print(teams::list_posts(connection, list)).await;
        }
        GetCommand::Approval { id: Some(id), .. } => (Kind::Approval, id),
        GetCommand::Approval { id: None, list } => {
            return print(inbox::list_approvals(connection, list)).await;
        }
        GetCommand::Outcome { id } => (Kind::Outcome, id),
        GetCommand::Question { id } => (Kind::Question, id),
        GetCommand::InboxItem { list } => return print(inbox::list_items(connection, list)).await,
        GetCommand::Schedule { id: Some(id), .. } => (Kind::Schedule, id),
        GetCommand::Schedule { id: None, list } => {
            return print(schedules::list(connection, list)).await;
        }
        GetCommand::Trigger { id: Some(id), .. } => (Kind::Trigger, id),
        GetCommand::Trigger { id: None, list } => {
            return print(triggers::list(connection, list)).await;
        }
        GetCommand::Memory { id: Some(id), .. } => {
            return print(memories::fetch(connection, id)).await;
        }
        GetCommand::Org { get } => return organization::get(connection, get).await,
        GetCommand::Server => {
            let (channel, token) = connect_operator(connection).await?;
            let info = OperatorClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .get_server_info(request(GetServerInfoRequest {}, &token)?)
                .await?
                .into_inner();
            crate::terminal::print_json(&serde_json::json!({
                "release": info.release,
                "protocol": info.protocol,
                "schema_version": info.schema_version,
                "database": info.database,
                "capabilities": info.capabilities,
            }))?;
            return Ok(());
        }
        GetCommand::Stream => return stream(connection).await,
        GetCommand::Settled { tag_id } => {
            let (channel, token) = connect_operator(connection).await?;
            let pending = unsettled(&ControlPlaneWork { channel, token }, &tag_id).await?;
            crate::terminal::print_json(&settled_answer(pending))?;
            return Ok(());
        }
        GetCommand::Memory { id: None, list } => {
            return print(memories::list(connection, list)).await;
        }
    };
    let state = crate::local_state_of(&connection)?;
    let (channel, token) = connect_operator(connection).await?;
    let mut value = fetch(channel, &token, kind, id).await?;
    if kind == Kind::Tag {
        workspace_path(&mut value, state.as_deref());
    }
    crate::terminal::print_json(&value)?;
    Ok(())
}

/// The longest request line `get stream` accepts, without its line break.
const MAX_STREAM_REQUEST_BYTES: usize = 4096;

/// `supertag get stream`: answers each request line in turn over one connection. A request that is
/// invalid or fails gets an error line without its cause, and the next one is still answered.
/// Standard input, standard output, and local state are used on the blocking pool.
async fn stream(connection: Connection) -> Result<()> {
    let state = crate::local_state_of(&connection)?;
    let (channel, token) = connect_operator(connection).await?;
    // Standard input's buffer is shared by every lock of it, so nothing read ahead is lost
    // between requests.
    while let Some(line) =
        tokio::task::spawn_blocking(|| read_stream_line(&mut std::io::stdin().lock())).await??
    {
        let answer = match stream_request(&line) {
            Some((kind, id)) => fetch(channel.clone(), &token, kind, id)
                .await
                .ok()
                .map(|value| (kind, value)),
            None => None,
        };
        let state = state.clone();
        tokio::task::spawn_blocking(move || {
            let value = answer.map(|(kind, mut value)| {
                if kind == Kind::Tag {
                    workspace_path(&mut value, state.as_deref());
                }
                value
            });
            crate::terminal::print_json(&stream_answer(value))
        })
        .await??;
    }
    Ok(())
}

/// The next line, or `None` at the end of the input. A line over the limit is read to its end but
/// kept only far enough for [`stream_request`] to refuse it.
fn read_stream_line(input: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let limit = MAX_STREAM_REQUEST_BYTES as u64 + 1;
    let mut line = Vec::new();
    if input.by_ref().take(limit).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if line.ends_with(b"\n") {
        line.pop();
    } else if line.len() > MAX_STREAM_REQUEST_BYTES {
        let mut rest = Vec::new();
        while input.by_ref().take(limit).read_until(b'\n', &mut rest)? != 0
            && !rest.ends_with(b"\n")
        {
            rest.clear();
        }
    }
    Ok(Some(line))
}

/// The kind and ID a request line names, or `None` when it is not a valid request.
fn stream_request(line: &[u8]) -> Option<(Kind, String)> {
    if line.len() > MAX_STREAM_REQUEST_BYTES {
        return None;
    }
    let (kind, id) = serde_json::from_slice::<(String, String)>(line).ok()?;
    let kind = match kind.as_str() {
        "tag" => Kind::Tag,
        "run" => Kind::Run,
        "project" => Kind::Project,
        "host" => Kind::Host,
        _ => return None,
    };
    (!id.trim().is_empty()).then_some((kind, id))
}

fn stream_answer(value: Option<Value>) -> Value {
    match value {
        Some(value) => serde_json::json!({ "value": value }),
        None => serde_json::json!({ "error": true }),
    }
}

/// How many ended Runs `get settled` reads at once.
const SETTLED_READS: usize = 8;

/// The reads `get settled` makes, so tests can answer them.
trait WorkReads {
    /// The ID of the Tag `tag_id` names; an error when there is none.
    async fn tag(&self, tag_id: &str) -> Result<String>;
    async fn runs(&self, tag_id: &str, cursor: String) -> Result<ListRunsResponse>;
    async fn run(&self, run_id: &str) -> Result<Run>;
    async fn work_sessions(&self, tag_id: &str) -> Result<ListWorkSessionsResponse>;
}

struct ControlPlaneWork {
    channel: ProtocolChannel,
    token: String,
}

impl ControlPlaneWork {
    fn operator(&self) -> OperatorClient<ProtocolChannel> {
        OperatorClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

impl WorkReads for ControlPlaneWork {
    async fn tag(&self, tag_id: &str) -> Result<String> {
        let message = GetTagRequest {
            tag_id: tag_id.to_owned(),
        };
        let tag = self
            .operator()
            .get_tag(request(message, &self.token)?)
            .await?;
        Ok(tag.into_inner().tag_id)
    }

    async fn runs(&self, tag_id: &str, cursor: String) -> Result<ListRunsResponse> {
        let input = ListRunsRequest {
            tag_id: tag_id.to_owned(),
            limit: 100,
            cursor,
            ..Default::default()
        };
        let page = self
            .operator()
            .list_runs(request(input, &self.token)?)
            .await?;
        Ok(page.into_inner())
    }

    async fn run(&self, run_id: &str) -> Result<Run> {
        let message = GetRunRequest {
            run_id: run_id.to_owned(),
        };
        let run = self
            .operator()
            .get_run(request(message, &self.token)?)
            .await?;
        Ok(run.into_inner())
    }

    async fn work_sessions(&self, tag_id: &str) -> Result<ListWorkSessionsResponse> {
        // Without a parent Session, this lists the open ones and is refused to non-operators.
        // Its count covers every open Work Session of the Tag, so one page is enough.
        let input = ListWorkSessionsRequest {
            parent_tag_id: tag_id.to_owned(),
            limit: 1,
            ..Default::default()
        };
        let page = WorkSessionsClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
            .list(request(input, &self.token)?)
            .await?;
        Ok(page.into_inner())
    }
}

/// What a Run list says of one Run. An ended Run whose entry is unchanged stays as settled as it
/// was, because only a new Attempt can start execution again.
type RunEntry = (RunState, Option<String>);

/// Every Run of the Tag by ID, from every page. A listing that does not make sense is an error.
async fn run_entries(reads: &impl WorkReads, tag_id: &str) -> Result<BTreeMap<String, RunEntry>> {
    let mut entries = BTreeMap::new();
    let mut cursors = HashSet::new();
    let mut cursor = String::new();
    loop {
        let page = reads.runs(tag_id, cursor).await?;
        ensure!(
            !page.runs.is_empty() || page.next_cursor.is_empty(),
            "the Run list returned an empty page before its end"
        );
        for run in page.runs {
            ensure!(
                run.tag_id == tag_id,
                "the Run list returned a Run of another Tag"
            );
            let state = run.state();
            ensure!(
                state != RunState::Unspecified,
                "Run {} is in a state this CLI does not know",
                run.run_id
            );
            ensure!(
                entries
                    .insert(run.run_id.clone(), (state, run.attempt_id))
                    .is_none(),
                "the Run list returned Run {} twice",
                run.run_id
            );
        }
        if page.next_cursor.is_empty() {
            return Ok(entries);
        }
        ensure!(
            cursors.insert(page.next_cursor.clone()),
            "the Run list repeated a page"
        );
        cursor = page.next_cursor;
    }
}

fn ended(state: RunState) -> bool {
    matches!(
        state,
        RunState::Succeeded | RunState::Failed | RunState::Cancelled
    )
}

/// Whether a Run the list showed as ended still is, with its execution proven stopped or never
/// started. Only `GetRun` reports this: a cancelled Run may still be running on its host.
async fn stopped(reads: &impl WorkReads, run_id: &str, entry: &RunEntry) -> Result<bool> {
    let run = reads.run(run_id).await?;
    ensure!(run.run_id == run_id, "GetRun returned another Run");
    let cleanup = run
        .execution_report
        .as_ref()
        .map(|report| report.cleanup())
        .filter(|cleanup| *cleanup != AttemptCleanup::Unspecified)
        .with_context(|| format!("Run {run_id} does not say whether its execution stopped"))?;
    Ok((run.state(), run.attempt_id) == *entry
        && matches!(
            cleanup,
            AttemptCleanup::Confirmed | AttemptCleanup::NotStarted
        ))
}

async fn open_work_sessions(reads: &impl WorkReads, tag_id: &str) -> Result<usize> {
    let page = reads.work_sessions(tag_id).await?;
    Ok((page.open_work_sessions as usize).max(page.work_sessions.len()))
}

/// How much of the Tag's work has not ended; zero only when a second look finds the same Runs
/// and still no open Work Session.
async fn unsettled(reads: &impl WorkReads, tag_id: &str) -> Result<usize> {
    // An unknown Tag has no Runs, and an empty Tag ID lists every Tag's.
    ensure!(
        !tag_id.is_empty() && reads.tag(tag_id).await? == tag_id,
        "Tag was not found"
    );
    let before = run_entries(reads, tag_id).await?;
    let finished: Vec<_> = before.iter().filter(|(_, entry)| ended(entry.0)).collect();
    let mut pending = before.len() - finished.len();
    for chunk in finished.chunks(SETTLED_READS) {
        let checks = chunk
            .iter()
            .map(|(run_id, entry)| stopped(reads, run_id, entry));
        for stopped in futures_util::future::join_all(checks).await {
            pending += usize::from(!stopped?);
        }
    }
    pending += open_work_sessions(reads, tag_id).await?;
    if pending > 0 {
        return Ok(pending);
    }
    let after = run_entries(reads, tag_id).await?;
    let changed = after
        .iter()
        .filter(|(run_id, entry)| before.get(*run_id) != Some(*entry))
        .count();
    let missing = before
        .keys()
        .filter(|run_id| !after.contains_key(*run_id))
        .count();
    Ok(changed + missing + open_work_sessions(reads, tag_id).await?)
}

fn settled_answer(pending: usize) -> Value {
    serde_json::json!({ "settled": pending == 0, "pending": pending })
}

/// Adds the folder of the Tag's Workspace on this machine, when the command reaches the local
/// services and one of their Worker Hosts maps it.
fn workspace_path(tag: &mut Value, state: Option<&std::path::Path>) {
    let Some(state) = state else { return };
    let path = tag["workspace"]["workspace_id"]
        .as_str()
        .and_then(|id| crate::local_workspaces::paths(state).remove(id));
    if let Some(path) = path {
        tag["workspace"]["path"] = path.display().to_string().into();
    }
}

async fn print(value: impl Future<Output = Result<Value>>) -> Result<()> {
    crate::terminal::print_json(&value.await?)?;
    Ok(())
}

/// One resource as `get KIND ID` prints it.
async fn fetch(channel: ProtocolChannel, token: &str, kind: Kind, id: String) -> Result<Value> {
    match kind {
        Kind::Tag => tags::fetch(channel, token, id).await,
        Kind::Run => runs::fetch(channel, token, id).await,
        Kind::Project => projects::fetch(channel, token, id).await,
        Kind::Team => teams::fetch(channel, token, id).await,
        Kind::Host => host_status::fetch(channel, token, id).await,
        Kind::Gateway => enrollments::fetch(channel, token, PrincipalRole::Gateway, id).await,
        Kind::Client => enrollments::fetch(channel, token, PrincipalRole::Client, id).await,
        Kind::Session => work_sessions::fetch(channel, token, id, None).await,
        Kind::Role => policy::fetch(channel, token, policy::Kind::Role, id).await,
        Kind::PermissionSet => policy::fetch(channel, token, policy::Kind::PermissionSet, id).await,
        Kind::ContextSet => policy::fetch(channel, token, policy::Kind::ContextSet, id).await,
        Kind::ResourceSet => policy::fetch(channel, token, policy::Kind::ResourceSet, id).await,
        Kind::Volume => volumes::fetch(channel, token, id).await,
        Kind::VolumeCopy => volumes::fetch_copy(channel, token, id).await,
        Kind::WorkspaceVolume => workspace_mounts::fetch(channel, token, id).await,
        Kind::Workspace => remote_workspaces::fetch(channel, token, id).await,
        Kind::AuthKey => auth_keys::fetch(channel, token, id).await,
        Kind::User => users::fetch(channel, token, id).await,
        Kind::OperatorToken => operator_access::fetch(channel, token, id).await,
        Kind::Artifact => artifacts::fetch(channel, token, id).await,
        Kind::Landing => workspace_landings::fetch(channel, token, id).await,
        Kind::Reply => replies::fetch(channel, token, id).await,
        Kind::Input => inputs::fetch(channel, token, id).await,
        Kind::SurfaceAccount => surface_policy::fetch_account(channel, token, id).await,
        Kind::SurfaceLocation => surface_policy::fetch_location(channel, token, id).await,
        Kind::Approval => inbox::fetch_approval(channel, token, id).await,
        Kind::Outcome => crate::outcomes::fetch(channel, token, id).await,
        Kind::Question => inbox::fetch_question(channel, token, id).await,
        Kind::Schedule => schedules::fetch(channel, token, id).await,
        Kind::Trigger => triggers::fetch(channel, token, id).await,
        Kind::Memory => bail!("a memory is read from the Worker Hosts on this machine"),
        Kind::RoleAssignment
        | Kind::MailboxGrant
        | Kind::Message
        | Kind::WorkstreamPost
        | Kind::Org
        | Kind::Server
        | Kind::Stream
        | Kind::Settled
        | Kind::InboxItem => bail!("{} is listed, not read by ID", spec(kind).plural),
    }
}

/// Describes one resource in readable text, or as JSON. A Project is described by its overview:
/// its state, its owner's work, and what needs the operator.
pub async fn describe(connection: Connection, args: DescribeArgs) -> Result<()> {
    if args.kind == Kind::Memory {
        let value = memories::fetch(connection, args.id).await?;
        match args.output {
            Output::Json => crate::terminal::print_json(&value)?,
            Output::Text => out!("{}", describe_text("Memory", &value)),
        }
        return Ok(());
    }
    let state = crate::local_state_of(&connection)?;
    let (channel, token) = connect_operator(connection).await?;
    if args.kind == Kind::Project {
        let view = ProjectOverviewsClient::new(channel)
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
            .get_project_overview(request(
                GetProjectOverviewRequest {
                    project_id: args.id,
                    ..Default::default()
                },
                &token,
            )?)
            .await?
            .into_inner();
        match args.output {
            Output::Json => crate::terminal::print_json(&crate::project_overview::json(&view))?,
            Output::Text => out!("{}", crate::project_overview::text(&view)),
        }
        return Ok(());
    }
    let mut value = fetch(channel.clone(), &token, args.kind, args.id.clone()).await?;
    // What the Tag may do and what grants it, and how its Runs execute or why they cannot.
    if args.kind == Kind::Tag {
        let policy = crate::tag_policy::read(
            &mut OperatorClient::new(channel.clone())
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES),
            &mut PolicyCatalogClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES),
            &token,
            &args.id,
        )
        .await?;
        let (permissions, execution) = policy.describe();
        value["permissions"] = permissions;
        value["execution"] = execution;
    }
    if args.kind == Kind::Tag {
        workspace_path(&mut value, state.as_deref());
    }
    // How the Tag's memory is used, from the Worker Hosts on this machine: counts only.
    if args.kind == Kind::Tag
        && let Some(stores) = memories::local_stats(state.as_deref(), Some(&args.id)).await?
    {
        value["memory_use"] = stores;
    }
    match args.output {
        Output::Json => crate::terminal::print_json(&value)?,
        Output::Text => out!("{}", describe_text(spec(args.kind).title, &value)),
    }
    Ok(())
}

/// `supertag delete KIND NAME`. With `--dry-run` the Control Plane makes every check the deletion
/// makes, including whether something still uses the resource, and deletes nothing; the command
/// prints the change as `diff` does.
pub async fn delete(connection: Connection, command: DeleteCommand) -> Result<()> {
    let (label, dry_run) = match &command {
        DeleteCommand::Team { id, args } => (format!("Team/{id}"), args.dry_run),
        DeleteCommand::PermissionSet { id, args } => (format!("PermissionSet/{id}"), args.dry_run),
        DeleteCommand::ContextSet { id, args } => (format!("ContextSet/{id}"), args.dry_run),
        DeleteCommand::ResourceSet { id, args } => (format!("ResourceSet/{id}"), args.dry_run),
        DeleteCommand::Volume { id, args } => (format!("Volume/{id}"), args.dry_run),
        DeleteCommand::Workspace { id, args } => (format!("Workspace/{id}"), args.dry_run),
        DeleteCommand::SurfaceLocation { id, args } => {
            (format!("SurfaceLocation/{id}"), args.dry_run)
        }
        DeleteCommand::Schedule { id, args } => (format!("Schedule/{id}"), args.dry_run),
        DeleteCommand::Trigger { id, args } => (format!("Trigger/{id}"), args.dry_run),
        DeleteCommand::Memory { id, args } => (
            match (&args.tag, id) {
                (Some(tag), _) => format!("Memory/tag:{tag}"),
                (None, id) => format!("Memory/{}", id.as_deref().unwrap_or_default()),
            },
            args.dry_run,
        ),
    };
    let deleted = async {
        match command {
            DeleteCommand::Team { id, args } => teams::delete(connection, id, args).await,
            DeleteCommand::PermissionSet { id, args } => {
                policy::delete(connection, policy::Kind::PermissionSet, id, args).await
            }
            DeleteCommand::ContextSet { id, args } => {
                policy::delete(connection, policy::Kind::ContextSet, id, args).await
            }
            DeleteCommand::ResourceSet { id, args } => {
                policy::delete(connection, policy::Kind::ResourceSet, id, args).await
            }
            DeleteCommand::Volume { id, args } => volumes::delete(connection, id, args).await,
            DeleteCommand::Workspace { id, args } => {
                remote_workspaces::delete(connection, id, args).await
            }
            DeleteCommand::SurfaceLocation { id, args } => {
                surface_policy::delete_location(connection, id, args).await
            }
            DeleteCommand::Schedule { id, args } => schedules::delete(connection, id, args).await,
            DeleteCommand::Trigger { id, args } => triggers::delete(connection, id, args).await,
            DeleteCommand::Memory { id, args } => memories::delete(connection, id, args).await,
        }
    };
    if dry_run {
        deleted.await?;
        outln!("{}", dry_run_line(&label));
        return Ok(());
    }
    print(deleted).await
}

/// What `delete --dry-run` prints: the line `diff` prints for a deletion.
fn dry_run_line(label: &str) -> String {
    format!("delete {}", crate::terminal::text(label))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use supertag_protocol::v2::RunExecutionReport;

    use super::*;

    /// Lists `listings` in turn, repeating the last, two Runs to a page.
    #[derive(Default)]
    struct FakeWork {
        listings: Vec<Vec<Run>>,
        listing: Cell<usize>,
        /// Answers to the Work Session reads, in turn, then none open.
        open: RefCell<Vec<u32>>,
        /// Pages never end.
        looping: bool,
        /// `GetRun` fails.
        unreadable: bool,
    }

    impl WorkReads for FakeWork {
        async fn tag(&self, tag_id: &str) -> Result<String> {
            ensure!(tag_id == "t", "Tag was not found");
            Ok(tag_id.to_owned())
        }

        async fn runs(&self, _: &str, cursor: String) -> Result<ListRunsResponse> {
            let empty = vec![];
            let index = self.listing.get().min(self.listings.len().max(1) - 1);
            let runs = self.listings.get(index).unwrap_or(&empty);
            let start: usize = cursor.parse().unwrap_or(0);
            let end = (start + 2).min(runs.len());
            let mut next_cursor = String::new();
            if self.looping {
                next_cursor = "0".into();
            } else if end < runs.len() {
                next_cursor = end.to_string();
            } else {
                self.listing.set(self.listing.get() + 1);
            }
            // As the Control Plane does, a listing leaves the execution report out.
            let runs = runs[start..end].iter().cloned().map(|run| Run {
                execution_report: None,
                ..run
            });
            Ok(ListRunsResponse {
                runs: runs.collect(),
                next_cursor,
            })
        }

        async fn run(&self, run_id: &str) -> Result<Run> {
            ensure!(!self.unreadable, "unavailable");
            let mut runs = self.listings.iter().flatten();
            let run = runs.find(|run| run.run_id == run_id);
            run.cloned().context("Run was not found")
        }

        async fn work_sessions(&self, _: &str) -> Result<ListWorkSessionsResponse> {
            let mut open = self.open.borrow_mut();
            Ok(ListWorkSessionsResponse {
                open_work_sessions: if open.is_empty() { 0 } else { open.remove(0) },
                ..Default::default()
            })
        }
    }

    fn work_run(run_id: &str, state: RunState, cleanup: AttemptCleanup) -> Run {
        Run {
            run_id: run_id.into(),
            tag_id: "t".into(),
            state: state as i32,
            attempt_id: Some(format!("{run_id}-attempt")),
            execution_report: Some(RunExecutionReport {
                cleanup: cleanup as i32,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn done(run_id: &str) -> Run {
        work_run(run_id, RunState::Succeeded, AttemptCleanup::Confirmed)
    }

    fn listing(listings: Vec<Vec<Run>>) -> FakeWork {
        FakeWork {
            listings,
            ..Default::default()
        }
    }

    #[test]
    fn get_settled_takes_one_tag_and_answers_in_compact_json() {
        let parse = |args: &[&str]| {
            GetCommand::augment_subcommands(clap::Command::new("get")).try_get_matches_from(args)
        };
        assert!(parse(&["get", "settled", "t"]).is_ok());
        assert!(parse(&["get", "settled"]).is_err());
        assert!(parse(&["get", "settled", "t", "u"]).is_err());
        for (pending, settled) in [(0, true), (3, false)] {
            let line = crate::terminal::json(&settled_answer(pending)).unwrap();
            assert!(!line.contains([' ', '\n']), "{line}");
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap(),
                serde_json::json!({"settled": settled, "pending": pending})
            );
        }
    }

    #[tokio::test]
    async fn a_tag_whose_every_run_stopped_is_settled() {
        assert_eq!(unsettled(&listing(vec![]), "t").await.unwrap(), 0);
        let mut never_claimed = work_run("c", RunState::Cancelled, AttemptCleanup::NotStarted);
        never_claimed.attempt_id = None;
        let failed = work_run("b", RunState::Failed, AttemptCleanup::Confirmed);
        let reads = listing(vec![vec![done("a"), failed, never_claimed]]);
        assert_eq!(unsettled(&reads, "t").await.unwrap(), 0);
        assert_eq!(reads.listing.get(), 2, "the Runs are listed again");
    }

    #[tokio::test]
    async fn unfinished_runs_on_any_page_are_pending() {
        for state in [
            RunState::Queued,
            RunState::Claimed,
            RunState::Running,
            RunState::Uncertain,
        ] {
            // Even when cleanup was observed: an uncertain Run still waits for a decision.
            let mut run = work_run("z", state, AttemptCleanup::Confirmed);
            if state == RunState::Queued {
                run.attempt_id = None;
            }
            let runs = vec![done("a"), done("b"), done("c"), done("d"), run];
            let pending = unsettled(&listing(vec![runs]), "t").await.unwrap();
            assert_eq!(pending, 1, "{state:?}");
        }
    }

    #[tokio::test]
    async fn ended_runs_not_proven_stopped_are_pending() {
        let reads = listing(vec![vec![
            work_run("a", RunState::Cancelled, AttemptCleanup::Pending),
            work_run("b", RunState::Cancelled, AttemptCleanup::Unknown),
            work_run("c", RunState::Failed, AttemptCleanup::Unknown),
            work_run("d", RunState::Cancelled, AttemptCleanup::Confirmed),
        ]]);
        assert_eq!(unsettled(&reads, "t").await.unwrap(), 3);
    }

    #[tokio::test]
    async fn open_work_sessions_are_pending_on_either_look() {
        for (open, expected) in [(vec![2], 2), (vec![0, 1], 1)] {
            let reads = FakeWork {
                open: RefCell::new(open),
                ..listing(vec![vec![done("a")]])
            };
            assert_eq!(unsettled(&reads, "t").await.unwrap(), expected);
        }
    }

    #[tokio::test]
    async fn a_change_during_the_check_is_pending() {
        let mut retried = done("a");
        retried.attempt_id = Some("later".into());
        let queued = work_run("a", RunState::Queued, AttemptCleanup::NotStarted);
        for after in [
            vec![done("a"), done("b")],
            vec![retried],
            vec![queued],
            vec![],
        ] {
            let reads = listing(vec![vec![done("a")], after]);
            assert_eq!(unsettled(&reads, "t").await.unwrap(), 1);
        }
    }

    #[tokio::test]
    async fn errors_and_ambiguous_answers_are_never_settled() {
        let fails = async |reads: FakeWork, tag: &str| unsettled(&reads, tag).await.is_err();
        assert!(fails(listing(vec![]), "typo").await);
        assert!(fails(listing(vec![]), "").await);
        assert!(fails(listing(vec![vec![done("a"), done("a")]]), "t").await);

        let unknown_state = Run {
            state: 99,
            ..done("a")
        };
        let other_tag = Run {
            tag_id: "u".into(),
            ..done("a")
        };
        let no_report = Run {
            execution_report: None,
            ..done("a")
        };
        let unspecified = work_run("a", RunState::Cancelled, AttemptCleanup::Unspecified);
        for run in [unknown_state, other_tag, no_report, unspecified] {
            assert!(fails(listing(vec![vec![run]]), "t").await);
        }

        let unreadable = FakeWork {
            unreadable: true,
            ..listing(vec![vec![done("a")]])
        };
        assert!(fails(unreadable, "t").await);
        for runs in [vec![], vec![done("a")]] {
            let looping = FakeWork {
                looping: true,
                ..listing(vec![runs])
            };
            assert!(fails(looping, "t").await);
        }
    }

    #[test]
    fn get_stream_takes_no_arguments() {
        let parse = |args: &[&str]| {
            let command = GetCommand::augment_subcommands(clap::Command::new("get"));
            command.try_get_matches_from(args)
        };
        let matches = parse(&["get", "stream"]).unwrap();
        assert_eq!(matches.subcommand_name(), Some("stream"));
        assert!(parse(&["get", "stream", "t-1"]).is_err());
    }

    #[test]
    fn a_stream_request_names_one_of_four_kinds_and_an_id() {
        for (name, kind) in [
            ("tag", Kind::Tag),
            ("run", Kind::Run),
            ("project", Kind::Project),
            ("host", Kind::Host),
        ] {
            let line = format!("[\"{name}\",\"x-1\"]\r");
            assert_eq!(
                stream_request(line.as_bytes()),
                Some((kind, "x-1".to_owned()))
            );
        }
        for line in [
            "",
            "not json",
            r#"["tags","x"]"#,
            r#"["Tag","x"]"#,
            r#"[" tag","x"]"#,
            r#"["team","x"]"#,
            r#"["tag",""]"#,
            r#"["tag"," "]"#,
            r#"["tag"]"#,
            r#"["tag",1]"#,
            r#"["tag","x","y"]"#,
            r#"["tag","x"] ["tag","y"]"#,
            r#"{"kind":"tag","id":"x"}"#,
        ] {
            assert_eq!(stream_request(line.as_bytes()), None, "{line}");
        }
    }

    #[test]
    fn stream_lines_are_bounded_and_the_next_line_is_kept() {
        let request = |length: usize| {
            let frame = r#"["tag",""]"#.len();
            format!(r#"["tag","{}"]"#, "x".repeat(length - frame))
        };
        let longest = request(MAX_STREAM_REQUEST_BYTES);
        let over = request(MAX_STREAM_REQUEST_BYTES + 1);
        let far_over = request(MAX_STREAM_REQUEST_BYTES * 3);
        let input = format!("{longest}\n{over}\n{far_over}\n\n[\"run\",\"r-1\"]");
        // A small buffer, as when a pipe delivers a line in pieces.
        let mut input = std::io::BufReader::with_capacity(7, input.as_bytes());
        let mut requests = Vec::new();
        while let Some(line) = read_stream_line(&mut input).unwrap() {
            assert!(line.len() <= MAX_STREAM_REQUEST_BYTES + 1);
            requests.push(stream_request(&line).map(|(kind, _)| kind));
        }
        assert_eq!(
            requests,
            [Some(Kind::Tag), None, None, None, Some(Kind::Run)]
        );
    }

    #[test]
    fn a_stream_answer_is_one_compact_line() {
        let line = |value| crate::terminal::json(&stream_answer(value)).unwrap();
        assert_eq!(
            line(Some(serde_json::json!({"id": "a\nb"}))),
            r#"{"value":{"id":"a\nb"}}"#
        );
        assert_eq!(line(None), r#"{"error":true}"#);
    }
}
