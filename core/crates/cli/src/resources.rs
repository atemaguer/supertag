//! The generic resource verbs: `supertag get KIND [ID]`, `supertag describe KIND ID`, and
//! `supertag delete KIND ID`.
//!
//! The CLI grammar is ACTION RESOURCE for verbs that apply to every resource (`get`, `describe`,
//! `watch`, `delete`, `apply`, `diff`), and RESOURCE VERB for actions only one resource has
//! (`tag put`, `run submit`, `host drain`), named by the same noun `get` takes. [`KINDS`] is the
//! one table of resource kinds: every kind is read with `get`, and the table says which kinds
//! `get` and `describe` read by ID, which `get` lists without one, which `delete` removes, and
//! which `watch` follows. A test checks the command tree against it.

use std::io::{BufRead, Read};

use anyhow::{Context, Result, bail};
use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::Value;
use supertag_protocol::v2::project_overviews_client::ProjectOverviewsClient;
use supertag_protocol::v2::{
    GetProjectOverviewRequest, GetServerInfoRequest, GetTagRequest, ListHostsRequest,
    ListRunsRequest, ListWorkSessionsRequest, PrincipalRole, TagSettlement,
    work_sessions_client::WorkSessionsClient,
};
use supertag_protocol::v2::{
    operator_client::OperatorClient, policy_catalog_client::PolicyCatalogClient,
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
    /// often. Each line is a JSON array of `get` arguments: ["KIND","ID"], where KIND is tag, run,
    /// project, host, or session; ["host"]; ["run","--tag",TAG,"--limit","100"]; or
    /// ["session","--parent-tag",TAG,"--parent-session",SESSION], optionally with "--limit",NUMBER.
    /// The run and session lists may end with "--cursor",CURSOR. Each line gets one line back, in
    /// order: {"value":RESULT} as `get` prints it, or {"error":true}.
    // Hidden, so the generated CLI reference does not list it.
    #[command(alias = "streams", hide = true)]
    Stream,
    /// Print whether a Tag's work has ended, as {"settled":BOOL,"pending":NUMBER}, for programs
    /// that drain a Tag. Pending counts, whoever started them, its Runs that are queued, claimed,
    /// running or uncertain, its ended Runs whose execution is not proven stopped, and its open
    /// Work Sessions. Changes nothing, and fails rather than guess. New work can still arrive
    /// afterwards: wait for consecutive settled answers.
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
            // One count over every principal's work: this operator's lists leave some of it out,
            // so a Control Plane that cannot answer is an error, with no fallback to them.
            let settlement = OperatorClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .get_tag_settlement(request(GetTagRequest { tag_id }, &token)?)
                .await?
                .into_inner();
            crate::terminal::print_json(&settled_answer(&settlement)?)?;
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
            Some(request) => {
                let is_tag = matches!(request, StreamRequest::Read(Kind::Tag, _));
                stream_read(channel.clone(), &token, request)
                    .await
                    .ok()
                    .map(|value| (is_tag, value))
            }
            None => None,
        };
        let state = state.clone();
        tokio::task::spawn_blocking(move || {
            let value = answer.map(|(is_tag, mut value)| {
                if is_tag {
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

/// A read `get stream` makes: one resource by ID, or one page of a list.
#[derive(Debug, PartialEq)]
enum StreamRequest {
    Read(Kind, String),
    Hosts(ListHostsRequest),
    Runs(ListRunsRequest),
    WorkSessions(ListWorkSessionsRequest),
}

/// The read a request line names, or `None` when it is not a valid request. Only these argument
/// lists are accepted, in this order; nothing else of the `get` grammar is.
fn stream_request(line: &[u8]) -> Option<StreamRequest> {
    if line.len() > MAX_STREAM_REQUEST_BYTES {
        return None;
    }
    let args = serde_json::from_slice::<Vec<String>>(line).ok()?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (kind, id) = match args.as_slice() {
        // The page size `get host` defaults to.
        ["host"] => {
            return Some(StreamRequest::Hosts(ListHostsRequest {
                limit: 32,
                cursor: String::new(),
            }));
        }
        ["run", "--tag", tag, "--limit", "100", rest @ ..] => {
            return Some(StreamRequest::Runs(ListRunsRequest {
                tag_id: stream_value(tag)?,
                limit: 100,
                cursor: stream_cursor(rest)?,
                ..Default::default()
            }));
        }
        [
            "session",
            "--parent-tag",
            tag,
            "--parent-session",
            session,
            rest @ ..,
        ] => {
            // The page sizes `get session` accepts, and its default.
            let (limit, rest) = match rest {
                ["--limit", limit, rest @ ..] => (limit.parse::<u32>().ok()?, rest),
                _ => (32, rest),
            };
            if !(1..=100).contains(&limit) {
                return None;
            }
            return Some(StreamRequest::WorkSessions(ListWorkSessionsRequest {
                parent_tag_id: stream_value(tag)?,
                parent_session_id: stream_value(session)?,
                limit,
                cursor: stream_cursor(rest)?,
                ..Default::default()
            }));
        }
        ["session", id] => return Some(StreamRequest::Read(Kind::Session, stream_value(id)?)),
        ["tag", id] => (Kind::Tag, id),
        ["run", id] => (Kind::Run, id),
        ["project", id] => (Kind::Project, id),
        ["host", id] => (Kind::Host, id),
        _ => return None,
    };
    (!id.trim().is_empty()).then(|| StreamRequest::Read(kind, (*id).to_owned()))
}

/// An argument's value. A blank one could widen a list, and the CLI reads one that starts with a
/// dash as an option, so both are refused.
fn stream_value(value: &str) -> Option<String> {
    (!value.trim().is_empty() && !value.starts_with('-')).then(|| value.to_owned())
}

/// The cursor that may end a list request; empty for the first page when there is none.
fn stream_cursor(args: &[&str]) -> Option<String> {
    match args {
        [] => Some(String::new()),
        ["--cursor", cursor] => stream_value(cursor),
        _ => None,
    }
}

/// What the equivalent `get` command prints, read over the stream's own connection.
async fn stream_read(channel: ProtocolChannel, token: &str, read: StreamRequest) -> Result<Value> {
    let operator = |channel: ProtocolChannel| {
        OperatorClient::new(channel)
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    };
    Ok(match read {
        StreamRequest::Read(kind, id) => fetch(channel, token, kind, id).await?,
        StreamRequest::Hosts(input) => {
            let page = operator(channel)
                .list_hosts(request(input, token)?)
                .await?
                .into_inner();
            let hosts = page.hosts.into_iter().map(host_status::status_json);
            serde_json::json!({
                "hosts": hosts.collect::<Vec<_>>(),
                "next_cursor": page.next_cursor,
            })
        }
        StreamRequest::Runs(input) => {
            let page = operator(channel)
                .list_runs(request(input, token)?)
                .await?
                .into_inner();
            serde_json::json!({
                "runs": page.runs.iter().map(crate::run_json).collect::<Vec<_>>(),
                "next_cursor": page.next_cursor,
            })
        }
        StreamRequest::WorkSessions(input) => {
            let page = WorkSessionsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES)
                .list(request(input, token)?)
                .await?
                .into_inner();
            let sessions = page.work_sessions.iter().map(work_sessions::view);
            serde_json::json!({
                "work_sessions": sessions.collect::<Vec<_>>(),
                "next_cursor": page.next_cursor,
                "open_work_sessions": page.open_work_sessions,
                "max_work_sessions": page.max_work_sessions,
            })
        }
    })
}

fn stream_answer(value: Option<Value>) -> Value {
    match value {
        Some(value) => serde_json::json!({ "value": value }),
        None => serde_json::json!({ "error": true }),
    }
}

/// What `get settled` prints. An answer without a count is an error, never settled.
fn settled_answer(settlement: &TagSettlement) -> Result<Value> {
    let pending = settlement
        .pending
        .context("the Control Plane did not say how much work is pending")?;
    Ok(serde_json::json!({ "settled": pending == 0, "pending": pending }))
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
    use super::*;

    #[test]
    fn get_settled_takes_one_tag_and_answers_in_compact_json() {
        let parse = |args: &[&str]| {
            GetCommand::augment_subcommands(clap::Command::new("get")).try_get_matches_from(args)
        };
        assert!(parse(&["get", "settled", "t"]).is_ok());
        assert!(parse(&["get", "settled"]).is_err());
        assert!(parse(&["get", "settled", "t", "u"]).is_err());
        for (pending, settled) in [(0, true), (3, false)] {
            let settlement = TagSettlement {
                pending: Some(pending),
            };
            let line = crate::terminal::json(&settled_answer(&settlement).unwrap()).unwrap();
            assert!(!line.contains([' ', '\n']), "{line}");
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap(),
                serde_json::json!({"settled": settled, "pending": pending})
            );
        }
        assert!(settled_answer(&TagSettlement { pending: None }).is_err());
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
    fn a_stream_request_lists_hosts_runs_and_work_sessions() {
        let hosts = StreamRequest::Hosts(ListHostsRequest {
            limit: 32,
            cursor: String::new(),
        });
        let runs = |cursor: &str| {
            StreamRequest::Runs(ListRunsRequest {
                tag_id: "t".into(),
                limit: 100,
                cursor: cursor.into(),
                ..Default::default()
            })
        };
        let sessions = |limit, cursor: &str| {
            StreamRequest::WorkSessions(ListWorkSessionsRequest {
                parent_tag_id: "t".into(),
                parent_session_id: "s".into(),
                limit,
                cursor: cursor.into(),
                ..Default::default()
            })
        };
        let parent = r#""session","--parent-tag","t","--parent-session","s""#;
        for (line, expected) in [
            (r#"["host"]"#.to_owned(), hosts),
            (r#"["run","--tag","t","--limit","100"]"#.into(), runs("")),
            (
                r#"["run","--tag","t","--limit","100","--cursor","7"]"#.into(),
                runs("7"),
            ),
            (format!("[{parent}]"), sessions(32, "")),
            (format!(r#"[{parent},"--limit","1"]"#), sessions(1, "")),
            (format!(r#"[{parent},"--cursor","c"]"#), sessions(32, "c")),
            (
                format!(r#"[{parent},"--limit","100","--cursor","c"]"#),
                sessions(100, "c"),
            ),
        ] {
            assert_eq!(stream_request(line.as_bytes()), Some(expected), "{line}");
            // The equivalent command parses too.
            let args: Vec<String> = serde_json::from_str(&line).unwrap();
            let command = GetCommand::augment_subcommands(clap::Command::new("get"));
            let args = std::iter::once("get".to_owned()).chain(args);
            assert!(command.try_get_matches_from(args).is_ok(), "{line}");
        }
    }

    #[test]
    fn a_malformed_stream_list_is_refused() {
        for line in [
            "[]",
            r#"["hosts"]"#,
            r#"["host","--limit","5"]"#,
            r#"["run"]"#,
            r#"["tag"]"#,
            r#"["project"]"#,
            r#"["run","--tag","t"]"#,
            r#"["run","--tag","","--limit","100"]"#,
            r#"["run","--tag"," ","--limit","100"]"#,
            r#"["run","--tag","--session","--limit","100"]"#,
            r#"["run","--tag","t","--limit","20"]"#,
            r#"["run","--tag","t","--limit",100]"#,
            r#"["run","--limit","100","--tag","t"]"#,
            r#"["run","--tag","t","--limit","100","--cursor"]"#,
            r#"["run","--tag","t","--limit","100","--cursor",""]"#,
            r#"["run","--tag","t","--limit","100","--cursor","7","x"]"#,
            r#"["run","--tag","t","--limit","100","--session","s"]"#,
            r#"["session"]"#,
            r#"["session",""]"#,
            r#"["session","--help"]"#,
            r#"["session","x","--report-run","r"]"#,
            r#"["session","--parent-tag","t"]"#,
            r#"["session","--parent-session","s","--parent-tag","t"]"#,
            r#"["session","--parent-tag","","--parent-session","s"]"#,
            r#"["session","--parent-tag","t","--parent-session",""]"#,
            r#"["session","--parent-tag","t","--parent-session","s","--limit"]"#,
            r#"["session","--parent-tag","t","--parent-session","s","--limit","0"]"#,
            r#"["session","--parent-tag","t","--parent-session","s","--limit","101"]"#,
            r#"["session","--parent-tag","t","--parent-session","s","--limit","x"]"#,
            r#"["session","--parent-tag","t","--parent-session","s","--starter-run","r"]"#,
            r#"["session","--parent-tag","t","--parent-session","s","--cursor","c","--limit","5"]"#,
        ] {
            assert_eq!(stream_request(line.as_bytes()), None, "{line}");
        }
    }

    #[test]
    fn a_stream_request_names_one_of_five_kinds_and_an_id() {
        for (name, kind) in [
            ("tag", Kind::Tag),
            ("run", Kind::Run),
            ("project", Kind::Project),
            ("host", Kind::Host),
            ("session", Kind::Session),
        ] {
            let line = format!("[\"{name}\",\"x-1\"]\r");
            assert_eq!(
                stream_request(line.as_bytes()),
                Some(StreamRequest::Read(kind, "x-1".to_owned()))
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
            requests.push(stream_request(&line).map(|request| match request {
                StreamRequest::Read(kind, _) => kind,
                list => panic!("{list:?} is not a read by ID"),
            }));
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
