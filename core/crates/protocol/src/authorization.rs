//! Who may call each RPC of the runtime protocol: the one default-deny table the Control Plane's
//! authorization layer enforces, and that a Gateway reads to decide which calls it forwards.
//!
//! A method missing from the table is refused, and a test fails when any RPC in the compiled
//! descriptors lacks an entry, so a new RPC cannot ship unclassified.

/// The gRPC path prefix of the runtime protocol's services.
pub const PACKAGE: &str = "/supertag.runtime.v2.";
/// The protocol negotiation service's path prefix; it carries no credential.
pub const NEGOTIATION_PATH: &str = "/supertag.runtime.v2.ProtocolNegotiation/";
/// The gRPC health service's path prefix.
pub const HEALTH_PATH: &str = "/grpc.health.v1.Health/";

pub const ADMIN: u16 = 1;
pub const OPERATOR: u16 = 1 << 1;
pub const GATEWAY: u16 = 1 << 2;
pub const HOST: u16 = 1 << 3;
pub const CLIENT: u16 = 1 << 4;
/// No credential: protocol negotiation.
pub const OPEN: u16 = 1 << 5;
/// An Auth Key as the bearer: enrollment only.
pub const ENROLL: u16 = 1 << 6;
/// Served by the state owner to the API tier only; never on the public listener.
pub const INTERNAL: u16 = 1 << 7;
/// Served by a Worker Host or Gateway on its own listener; never by the Control Plane.
pub const PEER_LOCAL: u16 = 1 << 8;
/// An Attempt credential: the data calls of the one Attempt it names, while its lease lives.
pub const ATTEMPT: u16 = 1 << 9;

const O: u16 = OPERATOR;
const OC: u16 = OPERATOR | CLIENT;
const ANY: u16 = OPERATOR | GATEWAY | HOST | CLIENT;

/// Every RPC of the runtime protocol and who may call it on the Control Plane's public listener.
/// `*` covers every method of a service that has no exact entry. A `*` entry never admits a
/// client: each method a client may call is listed by name. See
/// contributing/auth-key-roles-design.md, section 4.
pub const TABLE: &[(&str, &str, u16)] = &[
    ("ProtocolNegotiation", "*", OPEN),
    // Operator Tokens and audit.
    ("OperatorAccess", "*", ADMIN),
    ("OperatorAccess", "ListAuditEntries", O),
    // Enrollment.
    ("Enrollments", "Enroll", ENROLL),
    ("Enrollments", "WhoAmI", ANY),
    ("Enrollments", "RotateCredential", ANY),
    ("Enrollments", "*", O),
    ("Users", "*", O),
    ("AuthKeys", "*", O),
    ("CredentialDirectory", "*", INTERNAL),
    // Fleet, configuration, recovery.
    ("Operator", "*", O),
    ("Operator", "GetTag", OC),
    // A User writes their own personal Tag's instructions, harness, and Workspace.
    ("Operator", "PutTag", OC),
    ("Operator", "ListTags", OC),
    // A User's device starts Runs for its User, in its User's own Sessions.
    ("Operator", "SubmitRun", OC),
    // The directory, cut to what the caller may see.
    ("Operator", "GetOrganization", OC),
    ("Operator", "GetRun", OC),
    ("Operator", "ListRuns", OC),
    ("Operator", "GetSessionDelivery", OC),
    ("Operator", "ListNativeUsage", OC),
    ("Operator", "ListEvents", OC),
    ("Operator", "CancelRun", OC),
    ("Placement", "*", O),
    // Moving a Session to another provider account is an operator's decision.
    ("SessionRoutes", "*", O),
    ("PolicyCatalog", "*", O),
    ("SurfacePolicyCatalog", "*", O),
    ("ManifestRelationships", "*", O),
    // Manifest field ownership and `--force-conflicts`: an operator's apply, never a client's.
    ("ManifestRelationships", "ReconcileManifestFields", O),
    ("Teams", "*", O),
    ("Teams", "GetTeam", OC),
    ("Teams", "ListTeams", OC),
    ("Mailbox", "*", O),
    ("Workspaces", "*", O),
    ("WorkspaceCredentials", "*", O),
    ("WorkspaceLandings", "*", O),
    ("WorkspaceVolumes", "*", O),
    ("ArtifactVolumes", "*", O),
    ("Spend", "*", O),
    ("Metrics", "*", O),
    // Conversations and own work. Every client method is listed by name, so a new method on
    // these services is operator-only until it is classified.
    ("Conversations", "*", O),
    ("Conversations", "ListConversations", OC),
    ("Conversations", "ListMessages", OC),
    ("Conversations", "SendMessage", OC),
    ("Conversations", "GetMessage", OC),
    ("Conversations", "MarkConversationRead", OC),
    ("Conversations", "FollowConversation", OC),
    ("Projects", "*", O),
    ("Projects", "CreateProject", OC),
    ("Projects", "GetProject", OC),
    ("Projects", "ListProjects", OC),
    ("Projects", "ListCommitReviews", OC),
    ("Projects", "PauseProject", OC),
    ("Projects", "ResumeProject", OC),
    ("Projects", "CancelProject", OC),
    ("Projects", "ReviewProject", OC),
    ("Projects", "CompleteProject", OC),
    // A client sees and changes the Schedules of its own conversations.
    ("Schedules", "*", O),
    ("Schedules", "Create", OC),
    ("Schedules", "Get", OC),
    ("Schedules", "List", OC),
    ("Schedules", "Pause", OC),
    ("Schedules", "Resume", OC),
    ("Schedules", "Delete", OC),
    ("Schedules", "Backfill", OC),
    // Gateways read a Trigger to check an event's signature, then deliver it.
    ("Triggers", "*", O),
    ("Triggers", "GetSource", O | GATEWAY),
    ("Triggers", "Publish", GATEWAY),
    ("Triggers", "Get", O | GATEWAY),
    ("Triggers", "Deliver", GATEWAY),
    // A client lists and deletes the shared notes and its own conversations' notes.
    ("Memories", "*", O),
    // A network log names the origins and paths of other people's Runs.
    ("NetworkLogs", "List", O),
    ("RunFiles", "Locate", OC),
    ("ProjectOverviews", "*", O),
    ("ProjectOverviews", "GetProjectOverview", OC),
    ("OperatorEvents", "*", O),
    ("OperatorEvents", "Watch", OC),
    ("LiveInputs", "*", O),
    ("LiveInputs", "QueueInput", OC),
    ("LiveInputs", "GetInput", OC),
    ("LiveInputs", "ResolveInput", OC),
    ("WorkSessions", "*", O),
    ("WorkSessions", "Get", OC),
    ("WorkSessions", "List", OC),
    ("WorkSessions", "Close", OC),
    ("ArtifactCatalog", "*", O),
    ("ArtifactCatalog", "Get", OC),
    ("ArtifactCatalog", "List", OC),
    ("Inbox", "*", O),
    ("Inbox", "ListItems", OC),
    ("Inbox", "GetQuestion", OC),
    ("Inbox", "AnswerQuestion", OC),
    ("Inbox", "GetApproval", OC),
    ("Inbox", "ListApprovals", OC),
    ("Inbox", "DecideApproval", OC),
    // Execution: a Worker Host's registration, claims, and leases, with its host credential.
    ("WorkerHost", "*", HOST),
    // Landings of deliveries the calling Worker Host holds.
    ("HostLandings", "*", HOST),
    // One object on the Tag's Volume, for a live Attempt of the calling Worker Host.
    ("VolumeObjects", "*", HOST),
    ("Transfers", "*", HOST),
    ("WorkspaceGitAccess", "*", HOST),
    // The artifact storage a Worker Host serves its peers from, for the host as a whole.
    ("ArtifactSources", "*", HOST),
    // A running Attempt's data calls, with the Attempt credential StartRun returned. Each names
    // that one Attempt, and none takes or changes a lease.
    ("WorkerHost", "AppendEvent", ATTEMPT),
    ("WorkerHost", "PublishText", ATTEMPT),
    ("WorkerHost", "AskQuestion", ATTEMPT),
    ("WorkerHost", "ReportAttemptUsage", ATTEMPT),
    ("WorkerHost", "ReportNetworkLog", ATTEMPT),
    ("WorkerHost", "GetAttemptHistory", ATTEMPT),
    ("WorkerHost", "GetContextPins", ATTEMPT),
    ("WorkerHost", "CommitContextResolution", ATTEMPT),
    ("WorkerHost", "ReportAttemptMilestone", ATTEMPT),
    ("WorkerHost", "GetAttemptCapabilities", ATTEMPT),
    ("AttemptInputs", "*", ATTEMPT),
    ("AttemptWorkstreams", "*", ATTEMPT),
    ("AttemptMailbox", "*", ATTEMPT),
    ("AttemptMessaging", "*", ATTEMPT),
    // A root turn reads its own Tag's Sessions and Projects.
    ("AttemptTagSessions", "*", ATTEMPT),
    ("AttemptSchedules", "*", ATTEMPT),
    ("AttemptMemory", "*", ATTEMPT),
    ("AttemptWorkSessions", "*", ATTEMPT),
    ("AttemptMcpEffects", "*", ATTEMPT),
    ("AttemptChangedPaths", "*", ATTEMPT),
    ("AttemptEffects", "*", ATTEMPT),
    // Includes a read-write Workspace copy's write-back summary.
    ("AttemptWorkspaceMounts", "*", ATTEMPT),
    ("AttemptRunFiles", "*", ATTEMPT),
    ("AttemptArtifacts", "*", ATTEMPT),
    // Surfaces.
    ("Connector", "*", GATEWAY),
    ("ReplyProgress", "*", GATEWAY),
    ("OperatorNotifications", "*", GATEWAY),
    // The state owner's directories, behind the API tier.
    ("WorkspaceDirectory", "*", INTERNAL),
    ("ArtifactDirectory", "*", INTERNAL),
    ("ArtifactVolumeDirectory", "*", INTERNAL),
    ("GitDelivery", "*", INTERNAL),
    // Served by a Worker Host to its harness adapters, or by a Gateway to operators.
    ("Harness", "*", PEER_LOCAL),
    ("HarnessArtifacts", "*", PEER_LOCAL),
    ("HarnessEffects", "*", PEER_LOCAL),
    ("HarnessMailbox", "*", PEER_LOCAL),
    ("HarnessMcp", "*", PEER_LOCAL),
    ("HarnessQuestions", "*", PEER_LOCAL),
    ("HarnessSchedules", "*", PEER_LOCAL),
    ("HarnessTagSessions", "*", PEER_LOCAL),
    ("HarnessWorkSessions", "*", PEER_LOCAL),
    ("HarnessWorkspace", "*", PEER_LOCAL),
    ("HarnessWorkstreams", "*", PEER_LOCAL),
    ("RemoteWorkspaceProvider", "*", PEER_LOCAL),
    ("WorkerArtifactTransfers", "*", PEER_LOCAL),
    ("OperatorNotificationTest", "*", PEER_LOCAL),
];

/// Who may call `service`/`method`; `None` when the table has no entry.
pub fn access(service: &str, method: &str) -> Option<u16> {
    let exact = TABLE.iter().find(|(s, m, _)| *s == service && *m == method);
    exact
        .or_else(|| TABLE.iter().find(|(s, m, _)| *s == service && *m == "*"))
        .map(|(_, _, access)| *access)
}

/// The roles allowed to call a gRPC path, by name, for diagnostics and documentation.
pub fn allowed_roles(path: &str) -> Vec<&'static str> {
    let Some((service, method)) = path.strip_prefix(PACKAGE).and_then(|p| p.split_once('/')) else {
        return vec![];
    };
    let access = access(service, method).unwrap_or(0);
    [
        (ADMIN, "admin"),
        (OPERATOR, "operator"),
        (GATEWAY, "gateway"),
        (HOST, "host"),
        (CLIENT, "client"),
        (OPEN, "unauthenticated"),
        (ENROLL, "auth-key"),
        (ATTEMPT, "attempt"),
    ]
    .into_iter()
    .filter(|(bit, _)| access & bit != 0)
    .map(|(_, name)| name)
    .collect()
}

/// Who may call a gRPC path, `None` when it names no runtime RPC in the table.
pub fn path_access(path: &str) -> Option<u16> {
    let (service, method) = path.strip_prefix(PACKAGE)?.split_once('/')?;
    access(service, method)
}

/// Whether a Gateway forwards a call on `path` from its listener to the Control Plane: protocol
/// negotiation and health, every RPC that an operator, a client, or an Auth Key (enrollment) may
/// call, and a running Attempt's data calls under its Attempt credential. Worker Host lease
/// and host operations, Gateway, internal, and peer-local RPCs are not served there. Forwarding
/// grants nothing: the Control Plane authorizes each call as its caller's own principal.
pub fn gateway_forwards(path: &str) -> bool {
    path.starts_with(NEGOTIATION_PATH)
        || path.starts_with(HEALTH_PATH)
        || path_access(path)
            .is_some_and(|access| access & (ADMIN | OPERATOR | CLIENT | ENROLL | ATTEMPT) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message as _;

    /// Every RPC in the compiled protocol descriptors has an entry, so no RPC ships unclassified.
    #[test]
    fn every_rpc_in_the_protocol_is_classified() {
        let set = prost_types::FileDescriptorSet::decode(crate::FILE_DESCRIPTOR_SET)
            .expect("compiled descriptors");
        let mut missing = vec![];
        let mut methods = 0;
        for file in &set.file {
            for service in &file.service {
                let name = service.name();
                let explicit = TABLE.iter().any(|(s, _, _)| *s == name);
                for method in &service.method {
                    methods += 1;
                    if !explicit || access(name, method.name()).is_none() {
                        missing.push(format!("{name}/{}", method.name()));
                    }
                }
            }
        }
        assert!(methods > 250, "descriptors list too few methods: {methods}");
        assert!(missing.is_empty(), "unclassified RPCs: {missing:?}");
        // No entry names a service the protocol no longer has.
        for (service, method, _) in TABLE {
            let found = set
                .file
                .iter()
                .flat_map(|file| &file.service)
                .find(|s| s.name() == *service);
            let found = found.unwrap_or_else(|| panic!("stale table entry {service}"));
            assert!(
                *method == "*" || found.method.iter().any(|m| m.name() == *method),
                "stale table entry {service}/{method}"
            );
        }
    }

    #[test]
    fn no_service_wide_entry_admits_a_client() {
        for (service, method, access) in TABLE {
            assert!(
                *method != "*" || access & CLIENT == 0,
                "{service}/* admits a client; list each client method by name"
            );
        }
    }

    #[test]
    fn the_table_matches_the_approved_role_matrix() {
        let roles = |path: &str| allowed_roles(&format!("{PACKAGE}{path}"));
        assert_eq!(roles("OperatorAccess/CreateOperatorToken"), ["admin"]);
        assert_eq!(roles("OperatorAccess/ListAuditEntries"), ["operator"]);
        // A User writes only their own personal Tag; the Control Plane checks the owner.
        assert_eq!(roles("Operator/PutTag"), ["operator", "client"]);
        assert_eq!(roles("Operator/SubmitRun"), ["operator", "client"]);
        assert_eq!(roles("Operator/ListHosts"), ["operator"]);
        assert_eq!(roles("Operator/GetTag"), ["operator", "client"]);
        assert_eq!(roles("Operator/GetTagSettlement"), ["operator"]);
        assert_eq!(roles("Conversations/SendMessage"), ["operator", "client"]);
        assert_eq!(roles("Projects/CreateProject"), ["operator", "client"]);
        assert_eq!(roles("Projects/SetLimits"), ["operator"]);
        assert_eq!(roles("Inbox/DecideApproval"), ["operator", "client"]);
        assert_eq!(roles("WorkerHost/ClaimRun"), ["host"]);
        assert_eq!(roles("WorkerHost/ReclaimAttempt"), ["host"]);
        assert_eq!(roles("WorkerHost/ReportAppliedLimits"), ["host"]);
        assert_eq!(roles("WorkerHost/ReportCleanupFailure"), ["host"]);
        assert_eq!(roles("WorkerHost/StartRun"), ["host"]);
        assert_eq!(roles("WorkerHost/RenewAttempt"), ["host"]);
        assert_eq!(roles("WorkerHost/FinishRun"), ["host"]);
        assert_eq!(roles("WorkerHost/ReportNetworkLog"), ["attempt"]);
        assert_eq!(roles("WorkerHost/AppendEvent"), ["attempt"]);
        assert_eq!(roles("WorkerHost/GetContextPins"), ["attempt"]);
        assert_eq!(roles("NetworkLogs/List"), ["operator"]);
        assert_eq!(roles("AttemptWorkspaceMounts/RecordWrites"), ["attempt"]);
        assert_eq!(roles("AttemptMailbox/SendMessage"), ["attempt"]);
        assert_eq!(roles("ArtifactSources/RegisterArtifactSource"), ["host"]);
        assert_eq!(roles("WorkspaceVolumes/Put"), ["operator"]);
        assert_eq!(
            roles("ManifestRelationships/ReconcileManifestFields"),
            ["operator"]
        );
        assert_eq!(roles("WorkerHost/GetCheckpoint"), ["host"]);
        assert_eq!(roles("HostLandings/Claim"), ["host"]);
        assert_eq!(roles("AttemptArtifacts/CommitCapture"), ["attempt"]);
        assert_eq!(roles("Transfers/CommitWorkspace"), ["host"]);
        assert_eq!(roles("Connector/AcceptEvent"), ["gateway"]);
        assert_eq!(roles("OperatorNotifications/Claim"), ["gateway"]);
        assert_eq!(roles("Enrollments/Enroll"), ["auth-key"]);
        assert_eq!(
            roles("Enrollments/RotateCredential"),
            ["operator", "gateway", "host", "client"]
        );
        assert_eq!(roles("Enrollments/RevokeEnrollment"), ["operator"]);
        assert_eq!(roles("ProtocolNegotiation/Negotiate"), ["unauthenticated"]);
        for internal in [
            "CredentialDirectory/Resolve",
            "GitDelivery/Claim",
            "Harness/Attach",
            "NoSuchService/Call",
        ] {
            assert!(roles(internal).is_empty(), "{internal}");
        }
    }

    /// An Attempt credential reaches exactly the `Attempt*` services and the data half of
    /// `WorkerHost`; a host credential reaches none of them, and nothing else admits either.
    #[test]
    fn attempt_and_host_credentials_split_the_worker_host_api() {
        let set = prost_types::FileDescriptorSet::decode(crate::FILE_DESCRIPTOR_SET)
            .expect("compiled descriptors");
        const DATA: &[&str] = &[
            "AppendEvent",
            "PublishText",
            "AskQuestion",
            "ReportAttemptUsage",
            "ReportNetworkLog",
            "GetAttemptHistory",
            "GetContextPins",
            "CommitContextResolution",
            "ReportAttemptMilestone",
            "GetAttemptCapabilities",
        ];
        for service in set.file.iter().flat_map(|file| &file.service) {
            let name = service.name();
            for method in &service.method {
                let access = access(name, method.name()).unwrap_or(0);
                let data = name.starts_with("Attempt")
                    || (name == "WorkerHost" && DATA.contains(&method.name()));
                let path = format!("{name}/{}", method.name());
                if data {
                    assert_eq!(access, ATTEMPT, "{path} is a data call");
                } else {
                    assert_eq!(access & ATTEMPT, 0, "{path} admits an Attempt credential");
                }
            }
        }
    }

    #[test]
    fn a_gateway_forwards_operator_client_enrollment_and_attempt_calls() {
        let forwards = |path: &str| gateway_forwards(&format!("{PACKAGE}{path}"));
        for path in [
            "ProtocolNegotiation/Negotiate",
            "Enrollments/Enroll",
            "Enrollments/WhoAmI",
            "Operator/PutTag",
            "NetworkLogs/List",
            "OperatorAccess/CreateOperatorToken",
            "Conversations/FollowConversation",
            "WorkerHost/AppendEvent",
            "WorkerHost/PublishText",
            "AttemptMailbox/SendMessage",
            "AttemptInputs/TakeInput",
        ] {
            assert!(forwards(path), "{path}");
        }
        assert!(gateway_forwards("/grpc.health.v1.Health/Check"));
        for path in [
            "WorkerHost/RegisterHost",
            "WorkerHost/ClaimRun",
            "WorkerHost/StartRun",
            "WorkerHost/RenewAttempt",
            "WorkerHost/FinishRun",
            "WorkerHost/GetCheckpoint",
            "HostLandings/Claim",
            "Transfers/CommitWorkspace",
            "Connector/ClaimConnector",
            "ReplyProgress/Claim",
            "OperatorNotifications/Claim",
            "CredentialDirectory/Resolve",
            "Harness/Attach",
            "NoSuchService/Call",
        ] {
            assert!(!forwards(path), "{path}");
        }
    }

    /// The forward set is exactly negotiation and the methods an operator, a client, an Auth Key or
    /// an Attempt credential may call: no method only a host credential may call is forwarded.
    #[test]
    fn a_gateway_forwards_no_host_only_method() {
        let set = prost_types::FileDescriptorSet::decode(crate::FILE_DESCRIPTOR_SET)
            .expect("compiled descriptors");
        let mut host_only = 0;
        for service in set.file.iter().flat_map(|file| &file.service) {
            for method in &service.method {
                let path = format!("{PACKAGE}{}/{}", service.name(), method.name());
                let access = access(service.name(), method.name()).unwrap_or(0);
                let forwarded = access & (OPEN | ADMIN | OPERATOR | CLIENT | ENROLL | ATTEMPT) != 0;
                assert_eq!(gateway_forwards(&path), forwarded, "{path}");
                if access & HOST != 0 && access & (OPERATOR | CLIENT) == 0 {
                    host_only += 1;
                    assert!(!gateway_forwards(&path), "{path} is a host call");
                }
            }
        }
        assert!(host_only > 20, "too few host methods checked: {host_only}");
    }
}
