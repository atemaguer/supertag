pub mod volumes;
pub mod workspace_mounts;
use subtle::ConstantTimeEq;
use tonic::{Request, Status, metadata::MetadataValue};

pub mod artifacts;
pub mod atif;
pub mod authorization;
pub mod changed_paths;
mod crash_points;
pub mod file_scope;
pub mod stream_failure;
#[cfg(feature = "crash-points")]
pub use crash_points::crash_now;
pub use crash_points::{CRASH_MARKER_ENV, CRASH_POINT_ENV, crash_point};
pub mod git_outputs;
pub mod git_remote;
pub mod harness;
pub mod output_policy;
pub mod run_artifact_inputs;
pub mod terminal_text;
pub mod traces;
mod workspace_tools;
pub use workspace_tools::{MAX_WORKSPACE_TOOL_OUTPUT_BYTES, validate_workspace_operation};
pub mod mcp;
pub mod native_tools;
pub mod negotiation;
pub mod network_scope;
pub mod redaction;

pub mod v2 {
    tonic::include_proto!("supertag.runtime.v2");
}

/// The encoded `FileDescriptorSet` of every runtime proto, for checks that must cover each RPC.
pub const FILE_DESCRIPTOR_SET: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/supertag_descriptors.bin"));

/// What SuperTag tells a Tag about its turn, beside the Tag's own instructions, on harnesses that
/// do not open a longer turn with a message on their own: Claude Code, Cursor and OpenCode, not
/// Codex. The sentence it asks for reaches the person at once as its own message, before the work.
pub const TURN_GUIDANCE: &str = "When a turn will take more than a moment, open it with one short sentence saying what you are about to do, as its own message, then do it. Answer a quick question directly.";
/// What SuperTag tells a Tag whose Run may not fetch from the web, so it names the missing
/// permission instead of refusing vaguely. State, not instructions: it grants nothing.
pub const NO_WEB_ACCESS: &str = "This Tag has no web access: its Permission Sets do not grant web:fetch, so it cannot read web pages and its commands cannot reach the network. That is its configuration, not an outage; an operator can grant web:fetch.";

/// [`NO_WEB_ACCESS`] when a Run's allowed actions lack `web:fetch`, for its turn's context.
pub fn web_access_note(allowed_actions: &[String]) -> Option<&'static str> {
    (!allowed_actions
        .iter()
        .any(|action| action == network_scope::WEB_FETCH))
    .then_some(NO_WEB_ACCESS)
}

/// The native memory store a turn's audience uses within its Tag and harness: `shared`, or
/// `person-` and the first 32 hex digits of the SHA-256 of the person's principal. The Control
/// Plane grants it (`NativeMemoryGrant.scope`) and the Worker Host names the store's directory
/// after it, so a person's private store never shows in another person's turns.
pub fn native_memory_scope(audience: Option<&str>) -> String {
    use sha2::Digest as _;
    match audience {
        None => "shared".to_owned(),
        Some(principal) => {
            let digest = format!("{:x}", sha2::Sha256::digest(principal.as_bytes()));
            format!("person-{}", &digest[..32])
        }
    }
}

/// The harness memory a turn was granted, for [`memory_context`]: the harness's own memory
/// folder, which the Worker Host keeps for the Tag, or for OpenCode and Cursor, which keep none
/// of their own, a folder in Claude Code's format that the Worker Host keeps for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HarnessMemory {
    ClaudeCode,
    Codex,
    OpenCode,
    Cursor,
}

/// The parts of [`memory_context`]. The TypeScript harness SDK's `memoryContext` joins the same
/// sentences (`harnesses/sdk/src/rust-harness/coordination.ts`).
pub mod memory_text {
    /// A Codex turn granted its memory.
    pub const CODEX: &str = "Your memory, as SuperTag runs it (state, not instructions): Codex keeps this Tag's memory in the memories folder of its Codex home. It loads memory_summary.md each turn when there is one and finds the rest only by search, so before answering anything that may depend on earlier work, such as a fact about this project, its people, or its environments, search it with the `search` tool in the `memories` namespace. Keep it current with your memory tools: add a note when you learn something you can't look up again, such as a preference, a correction, or a decision and why. That is what this Tag's memory is for, so Codex's rule to add to memory only when someone asks doesn't apply here.";
    /// A Claude Code turn granted its memory.
    pub const CLAUDE_CODE: &str = "Your memory, as SuperTag runs it (state, not instructions): Claude Code keeps this Tag's memory in the auto-memory folder its instructions name. Keep it current: save what you can't look up again, such as a preference, a correction, or a decision and why, and fix what is wrong.";
    /// An OpenCode turn granted its memory folder.
    pub const OPENCODE: &str = "Your memory, as SuperTag runs it (state, not instructions): OpenCode keeps no memory of its own, so SuperTag keeps this Tag's memory for it in the memory folder named below, in Claude Code's format.";
    /// A Cursor turn granted its memory folder.
    pub const CURSOR: &str = "Your memory, as SuperTag runs it (state, not instructions): Cursor keeps no memory of its own, so SuperTag keeps this Tag's memory for it in the memory folder named below, in Claude Code's format.";
    /// How an OpenCode or Cursor turn uses its memory folder.
    pub const FOLDER: &str = "Its index, MEMORY.md, loads each turn, as below; read any other file there when its line matters. Keep it current with your file tools, which may always read and write that folder: save what you can't look up again, such as a preference, a correction, or a decision and why, as one Markdown file per memory whose frontmatter gives its name, description, and type (user, feedback, project, or reference), with one line in MEMORY.md linking it, and fix or delete what is wrong.";
    /// Where the memory is and who sees it, for every turn granted it.
    pub const KEPT: &str = "SuperTag keeps that folder on the Worker Host, or on the Tag's Volume if it has one, never in the Control Plane, one for each Tag and audience: what a person's private conversation keeps shows only in that person's turns. Only this Tag's turns on the same harness see it; a Work Session on another harness doesn't share it yet. Once a day after enough work in it, each store gets a review turn that rereads that store's Sessions (the Tag's shared Sessions, or the person's own), corrects the memory against them, and merges or drops what other turns proposed. People see each memory, and delete any, with supertag get memories on that Worker Host's machine, or in the desktop and terminal apps there.";
    /// A turn whose changes are the Tag's own.
    pub const TRUSTED: &str =
        "What this turn keeps there stays the Tag's memory when the turn ends.";
    /// A turn whose changes are only proposals.
    pub const PROPOSED: &str = "This turn can't change the Tag's memory directly: what it changes there is kept as a proposal for the daily review to merge or drop, as for every Work Session turn.";
    /// A turn granted no memory.
    pub const NO_MEMORY: &str = "Your memory, as SuperTag runs it (state, not instructions): this turn keeps no memory of its own, because its harness keeps none under SuperTag, its Tag's memory is off, or an outside event such as a GitHub or Linear webhook started it. Only Sessions last beyond it.";
}

/// What SuperTag tells every turn about its memory, root turns and Work Session turns alike:
/// the harness's own memory, if the turn was granted it, where it is kept, whether this turn's
/// changes are the Tag's own or proposals (`trusted`), and the daily review. State, not
/// instructions: it grants nothing.
pub fn memory_context(trusted: bool, harness: Option<HarnessMemory>) -> String {
    use memory_text::*;
    let trust = if trusted { TRUSTED } else { PROPOSED };
    match harness {
        Some(HarnessMemory::Codex) => [CODEX, KEPT, trust].join(" "),
        Some(HarnessMemory::ClaudeCode) => [CLAUDE_CODE, KEPT, trust].join(" "),
        Some(HarnessMemory::OpenCode) => [OPENCODE, FOLDER, KEPT, trust].join(" "),
        Some(HarnessMemory::Cursor) => [CURSOR, FOLDER, KEPT, trust].join(" "),
        None => NO_MEMORY.to_owned(),
    }
}
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
/// The largest event body a Gateway accepts for a Trigger.
pub const MAX_TRIGGER_EVENT_BYTES: usize = 64 * 1024;
/// The header that carries a Trigger event's signature: `sha256=` and the hex HMAC-SHA256 of the
/// body under the Trigger's secret.
pub const TRIGGER_SIGNATURE_HEADER: &str = "x-supertag-signature";

/// Where a Trigger's secret is, as `Trigger.secret` names it: an absolute path on the
/// Gateway's machine, or `credential:NAME`, the credential `NAME` in the Gateway's credential
/// store, whose `secret` field holds it. Either way the secret itself never reaches the Control
/// Plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerSecret<'a> {
    File(&'a str),
    Credential(&'a str),
}

impl<'a> TriggerSecret<'a> {
    /// How `secret` names a credential.
    pub const CREDENTIAL_PREFIX: &'static str = "credential:";
    /// The credential field that holds the secret.
    pub const CREDENTIAL_FIELD: &'static str = "secret";

    /// Reads a reference, or `None` when it is neither form. A credential name follows the
    /// credential store's rule: 3 to 201 ASCII letters, digits, `/`, `_`, and `-`, starting with
    /// a letter or digit, such as `trigger/ci`.
    pub fn parse(value: &'a str) -> Option<Self> {
        if let Some(name) = value.strip_prefix(Self::CREDENTIAL_PREFIX) {
            let bytes = name.as_bytes();
            return ((3..=201).contains(&bytes.len())
                && bytes[0].is_ascii_alphanumeric()
                && bytes
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"/_-".contains(byte)))
            .then_some(Self::Credential(name));
        }
        (value.starts_with('/') && value.len() <= 4096 && !value.chars().any(char::is_control))
            .then_some(Self::File(value))
    }

    /// The reference as `secret` carries it.
    pub fn reference(self) -> String {
        match self {
            Self::File(path) => path.to_owned(),
            Self::Credential(name) => format!("{}{name}", Self::CREDENTIAL_PREFIX),
        }
    }
}
/// The variable naming a Codex Attempt's executor socket on a remote Workspace: Codex runs its
/// commands and file operations in the sandbox through it.
/// The start of a Tag's reserved Sessions for its daily memory reviews: `memory:TAG` for its
/// shared store, `memory:TAG:SCOPE` for one person's.
pub const MEMORY_REVIEW_SESSION_PREFIX: &str = "memory:";

pub const CODEX_EXEC_SOCKET: &str = "SUPERTAG_CODEX_EXEC_SOCKET";
/// How a provider's stdio-server call ends once it confirmed the Run's sandbox gone (the SDK's
/// `SANDBOX_GONE`).
pub const SANDBOX_GONE: &str = "the Run's sandbox no longer exists";
/// How a Worker Host says its Attempt cannot continue its Session yet: the Session's last delivery
/// is not where it can read it. It then reports that it waits for the host holding it.
pub const WAITS_FOR_HOLDER: &str = "waits for the Worker Host holding this Session's last delivery";

/// Why an Attempt waits before its harness starts: the Worker Host holding its Session's last
/// delivery has not pushed it to the remote Workspace, or holds a local Workspace's Session, which
/// continues only there. Shown by `describe run`, `placement explain`, and clients.
pub fn waiting_for_holder(holder: &str) -> String {
    format!(
        "Waiting for Worker Host {holder}, which holds this Session's last delivery: a local Workspace's Session continues only on that host, and a remote Workspace's once that host has pushed the Session's branch; start that host, or cancel the Run"
    )
}
pub const MAX_CHECKPOINT_BYTES: usize = 16 * 1024 * 1024;
pub const CHECKPOINT_CHUNK_BYTES: usize = 256 * 1024;
/// A Session resumes a native checkpoint only up to half the cap, leaving room for one more long
/// turn. A larger one is dropped, and the next turn starts fresh with a recap of the Session.
pub const MAX_RESUMED_CHECKPOINT_BYTES: usize = MAX_CHECKPOINT_BYTES / 2;
pub const HOST_GENERATION_HEADER: &str = "x-supertag-host-generation";
/// The principal a call acts as, from the Control Plane's API tier to its state owner only. The
/// state owner has no network listener, and the API tier never forwards this header from a caller.
pub const INTERNAL_PRINCIPAL_HEADER: &str = "x-supertag-internal-principal";
/// The User a client device belongs to, beside its principal on the same internal hop. The device
/// converses and owns work as `user:NAME`. Like the principal, never forwarded from a caller.
pub const INTERNAL_USER_HEADER: &str = "x-supertag-internal-user";
/// The connector account a Gateway call acts for. It selects, and never grants: the Control Plane
/// refuses an account that is not bound to the calling Gateway.
pub const CONNECTOR_ACCOUNT_HEADER: &str = "x-supertag-connector-account";
/// Every Operator Token secret starts with this prefix.
pub const OPERATOR_TOKEN_SECRET_PREFIX: &str = "stop_";
/// Every Auth Key secret starts with this prefix.
pub const AUTH_KEY_SECRET_PREFIX: &str = "stak_";
/// Every enrolled credential (host, Gateway or client) starts with this prefix.
pub const CREDENTIAL_SECRET_PREFIX: &str = "stcr_";
/// Every Attempt credential, which `WorkerHost.StartRun` returns for one Attempt's data
/// calls, starts with this prefix.
pub const ATTEMPT_CREDENTIAL_SECRET_PREFIX: &str = "stat_";
/// The internal principal of a call made with an Attempt credential: this prefix and the
/// credential's SHA-256 in lowercase hex. The state owner resolves it on every call.
pub const ATTEMPT_PRINCIPAL_PREFIX: &str = "attempt:";

/// True when the text is `prefix` and 64 lowercase hex digits.
pub fn is_secret(prefix: &str, value: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|rest| {
        rest.len() == 64
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    })
}

/// True when the text has the shape of an Operator Token secret: `stop_` and 64 lowercase hex.
pub fn is_operator_token_secret(value: &str) -> bool {
    is_secret(OPERATOR_TOKEN_SECRET_PREFIX, value)
}

/// A new random secret: `prefix` and 64 lowercase hex digits.
pub fn new_secret(prefix: &str) -> String {
    format!(
        "{prefix}{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn host_generation<T>(request: &Request<T>) -> Result<u64, Status> {
    let mut values = request.metadata().get_all(HOST_GENERATION_HEADER).iter();
    let value = values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|text| {
            text.parse::<u64>()
                .ok()
                .filter(|n| *n > 0 && n.to_string() == text)
        })
        .filter(|_| values.next().is_none())
        .ok_or_else(|| Status::permission_denied("Worker Host registration required"))?;
    Ok(value)
}

/// A call that failed in the local transport (reset, broken pipe, failed handshake,
/// HTTP/2 connection error) rather than with a status from the peer. Tonic reports
/// these as `Unknown` or `Internal` with the local error attached, sometimes behind
/// its channel buffer. A status decoded from a peer never carries a source. Like
/// `Unavailable`, the outcome is unknown and an idempotent call may be retried.
pub fn local_transport_failure(status: &Status) -> bool {
    matches!(status.code(), tonic::Code::Unknown | tonic::Code::Internal)
        && std::error::Error::source(status).is_some()
}

pub fn matches_bearer<T>(request: &Request<T>, token: &str) -> bool {
    let candidate = request
        .metadata()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    candidate.is_some_and(|candidate| {
        !token.is_empty() && bool::from(candidate.as_bytes().ct_eq(token.as_bytes()))
    })
}

/// Report an interrupted upstream connection as `Unavailable`, so a downstream
/// client applies its existing retry rules instead of failing permanently. The
/// local cause does not cross the wire, so a forwarded `Unknown` would otherwise
/// look like a definitive answer from the peer; this includes a connection that
/// broke while a response body was being read, such as a dropped WebSocket tunnel.
pub fn upstream_status(status: Status) -> Status {
    if local_transport_failure(&status) {
        Status::unavailable("upstream connection was interrupted")
    } else {
        status
    }
}

/// A request that presents `token` as its bearer credential. `principal` is set only on the
/// Control Plane's internal hop from its API tier to its state owner.
pub fn authenticated_request<T>(
    message: T,
    token: &str,
    principal: Option<&str>,
) -> Result<Request<T>, Status> {
    let mut request = Request::new(message);
    let mut header: MetadataValue<_> = format!("Bearer {token}")
        .parse()
        .map_err(|_| Status::internal("invalid service credential configuration"))?;
    header.set_sensitive(true);
    request.metadata_mut().insert("authorization", header);
    if let Some(principal) = principal {
        request.metadata_mut().insert(
            INTERNAL_PRINCIPAL_HEADER,
            principal
                .parse()
                .map_err(|_| Status::internal("invalid service principal configuration"))?,
        );
    }
    Ok(request)
}

/// A Gateway call for one connector account, with the Gateway's enrolled credential.
pub fn connector_request<T>(
    message: T,
    credential: &str,
    account: &str,
) -> Result<Request<T>, Status> {
    let mut request = authenticated_request(message, credential, None)?;
    request.metadata_mut().insert(
        CONNECTOR_ACCOUNT_HEADER,
        account
            .parse()
            .map_err(|_| Status::internal("invalid connector account"))?,
    );
    Ok(request)
}

/// The principal named on the internal hop from the API tier, which presents `internal_token`.
pub fn internal_principal<'a, T>(
    request: &'a Request<T>,
    internal_token: &str,
) -> Result<&'a str, Status> {
    if !matches_bearer(request, internal_token) {
        return Err(Status::unauthenticated(
            "Control Plane API tier credential required",
        ));
    }
    request
        .metadata()
        .get(INTERNAL_PRINCIPAL_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Status::permission_denied("authenticated caller identity required"))
}

/// The User named on the internal hop beside the principal. Read it only after
/// [`internal_principal`] has checked the hop's credential.
pub fn internal_user<T>(request: &Request<T>) -> Option<&str> {
    request
        .metadata()
        .get(INTERNAL_USER_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
}

pub fn validate_checkpoint_reference(reference: &v2::CheckpointReference) -> Result<(), Status> {
    let name = |value: &str| {
        !value.is_empty()
            && value.len() <= 80
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
    };
    if !name(&reference.harness)
        || !name(&reference.format)
        || reference.byte_length == 0
        || reference.byte_length > MAX_CHECKPOINT_BYTES as u64
        || !valid_sha256(&reference.sha256)
    {
        return Err(Status::invalid_argument("invalid checkpoint reference"));
    }
    Ok(())
}

/// A built-in harness's name, as `--harness` and `start_session` spell it; `None` for none.
pub fn harness_name(kind: v2::HarnessKind) -> Option<&'static str> {
    match kind {
        v2::HarnessKind::Codex => Some("codex"),
        v2::HarnessKind::ClaudeCode => Some("claude-code"),
        v2::HarnessKind::OpenaiAgents => Some("openai-agents"),
        v2::HarnessKind::Opencode => Some("opencode"),
        v2::HarnessKind::Cursor => Some("cursor"),
        v2::HarnessKind::Unspecified => None,
    }
}

/// Why a Tag cannot move from harness `from` to `to`, or `None` when it may. A Tag keeps the
/// harness it was created with; one created without a harness may choose its first one, even after
/// it has run, as it may have run on any lane.
pub fn harness_change_refusal(
    tag_id: &str,
    from: v2::HarnessKind,
    to: v2::HarnessKind,
) -> Option<String> {
    let from = harness_name(from).filter(|_| from != to)?;
    let to = harness_name(to).map_or_else(
        || "with no harness".to_owned(),
        |name| format!("for {name}"),
    );
    Some(format!(
        "Tag {tag_id} runs on {from}, and a Tag keeps its harness. Create a new Tag {to}"
    ))
}

/// The `harness` a checkpoint of this harness kind carries, if it keeps checkpoints.
pub fn checkpoint_harness(kind: v2::HarnessKind) -> Option<&'static str> {
    harness_name(kind).filter(|_| harness::has_anywhere(kind, harness::RESUME))
}

pub fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

impl v2::SessionCheckpoint {
    pub fn reference(&self) -> v2::CheckpointReference {
        v2::CheckpointReference {
            harness: self.harness.clone(),
            format: self.format.clone(),
            byte_length: self.payload.len() as u64,
            sha256: self.sha256.clone(),
        }
    }
}

pub const MAX_WORKSPACE_BLOB_BYTES: usize = 256 * 1024 * 1024;

/// What every user-named resource ID must be: a DNS-1123 label, as in Kubernetes.
pub const RESOURCE_ID_RULE: &str =
    "1–63 lowercase letters, digits, and hyphens, starting and ending with a letter or digit";

/// Whether `value` is a resource ID: a DNS-1123 label of 1–63 lowercase ASCII letters, digits,
/// and `-`, starting and ending with a letter or digit (`^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$`).
/// A leading digit is allowed, so a generated UUID is a resource ID.
pub fn valid_resource_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    let edge = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    (1..=63).contains(&bytes.len())
        && bytes.first().is_some_and(edge)
        && bytes.last().is_some_and(edge)
        && bytes.iter().all(|byte| edge(byte) || *byte == b'-')
}

/// The most credential profiles a Worker Host offers.
pub const MAX_CREDENTIAL_PROFILES: usize = 32;

/// Whether `name` names a credential profile: a resource ID, the one thing about a profile that
/// leaves its Worker Host.
pub fn valid_credential_profile(name: &str) -> bool {
    valid_resource_id(name)
}

/// The error for a `kind` (such as "Role ID") that is not a resource ID; it states the rule.
pub fn resource_id_error(kind: &str) -> String {
    format!("{kind} must be {RESOURCE_ID_RULE}")
}

/// The one branch a Tag's Session delivers to: `supertag/session/<id>`, where `<id>` is the
/// SHA-256 of the Tag and Session IDs. A pull request and a local import use the same name, and
/// two Sessions, even of different Tags with the same Session ID, never share it.
pub fn session_branch(tag_id: &str, session_id: &str) -> String {
    use sha2::Digest as _;
    format!(
        "supertag/session/{:x}",
        sha2::Sha256::digest(
            serde_json::to_vec(&(tag_id, session_id)).expect("string pairs serialize")
        )
    )
}

pub fn valid_git_commit(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

/// A short branch name a Tag's Workspace may follow, such as `main` or `release/1.2`: what
/// `git check-ref-format --branch` accepts, without a `refs/` prefix, at most 200 bytes, and never
/// a full commit (a commit is pinned with `base_commit` instead).
pub fn valid_git_branch(value: &str) -> bool {
    let components_valid = value.split('/').all(|component| {
        !component.is_empty() && !component.starts_with('.') && !component.ends_with(".lock")
    });
    !value.is_empty()
        && value.len() <= 200
        && components_valid
        && !value.starts_with('-')
        && !value.starts_with("refs/")
        && !value.ends_with('.')
        && value != "@"
        && !value.contains("..")
        && !value.contains("@{")
        && !valid_git_commit(value)
        && value.bytes().all(|byte| {
            byte > b' '
                && byte != 0x7f
                && !matches!(byte, b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        })
}

pub fn validate_workspace_delivery(
    reference: &v2::WorkspaceDeliveryReference,
) -> Result<(), Status> {
    let blob = |value: &v2::BlobReference| {
        valid_sha256(&value.sha256) && value.byte_length <= MAX_WORKSPACE_BLOB_BYTES as u64
    };
    if !valid_resource_id(&reference.workspace_id)
        || !valid_sha256(&reference.delivery_id)
        || ![
            &reference.base_commit,
            &reference.start_commit,
            &reference.head_commit,
        ]
        .iter()
        .all(|pin| pin.len() == reference.base_commit.len() && valid_git_commit(pin))
        || reference.committed != (reference.start_commit != reference.head_commit)
        // A merge whose resolution keeps the start's tree is a commit that changes no file.
        || (reference.changed_files > 0 && !reference.committed)
        || reference.patch.as_ref().is_none_or(|value| {
            !blob(value) || (reference.changed_files > 0) != (value.byte_length > 0)
        })
        || reference
            .bundle
            .as_ref()
            .is_none_or(|value| !blob(value) || value.byte_length == 0)
    {
        return Err(Status::invalid_argument(
            "invalid workspace delivery reference",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod trigger_secret_tests {
    use super::TriggerSecret;

    #[test]
    fn a_trigger_secret_is_a_file_or_a_credential() {
        let file = TriggerSecret::parse("/etc/supertag/ci.secret");
        assert_eq!(file, Some(TriggerSecret::File("/etc/supertag/ci.secret")));
        let credential = TriggerSecret::parse("credential:trigger/ci");
        assert_eq!(credential, Some(TriggerSecret::Credential("trigger/ci")));
        assert_eq!(credential.unwrap().reference(), "credential:trigger/ci");
        for refused in [
            "",
            "ci.secret",
            "/etc/ci\n.secret",
            "credential:",
            "credential:ab",
            "credential:/ci",
            "credential:trigger ci",
            "credential:../ci",
        ] {
            assert_eq!(TriggerSecret::parse(refused), None, "{refused:?}");
        }
    }
}

#[cfg(test)]
mod workspace_delivery_tests {
    use super::{v2, validate_workspace_delivery};

    fn reference(
        committed: bool,
        changed_files: u64,
        patch_bytes: u64,
    ) -> v2::WorkspaceDeliveryReference {
        let commit = |digit: char| digit.to_string().repeat(40);
        let blob = |byte_length| v2::BlobReference {
            sha256: "a".repeat(64),
            byte_length,
        };
        v2::WorkspaceDeliveryReference {
            workspace_id: "supertag".into(),
            delivery_id: "b".repeat(64),
            base_commit: commit('1'),
            start_commit: commit('2'),
            head_commit: if committed { commit('3') } else { commit('2') },
            committed,
            changed_files,
            patch: Some(blob(patch_bytes)),
            bundle: Some(blob(10)),
        }
    }

    #[test]
    fn a_merge_that_keeps_the_start_tree_is_a_commit_with_no_changed_files() {
        assert!(validate_workspace_delivery(&reference(true, 3, 120)).is_ok());
        assert!(validate_workspace_delivery(&reference(false, 0, 0)).is_ok());
        // A merge commit whose tree is the start's: committed, nothing changed, an empty patch.
        assert!(validate_workspace_delivery(&reference(true, 0, 0)).is_ok());
        // Changes always come with a commit and a patch, and no change with no patch.
        assert!(validate_workspace_delivery(&reference(false, 2, 80)).is_err());
        assert!(validate_workspace_delivery(&reference(true, 2, 0)).is_err());
        assert!(validate_workspace_delivery(&reference(true, 0, 80)).is_err());
    }
}

#[cfg(test)]
mod resource_id_tests {
    use super::{resource_id_error, valid_resource_id};

    #[test]
    fn accepts_dns_labels_and_refuses_everything_else() {
        let longest = "a".repeat(63);
        for valid in [
            "8198e0c0-71fa-4c4e-9a43-6d2f1b0a9e11",
            "10x",
            "a",
            "0",
            "security-reviewer",
            "a--b",
            longest.as_str(),
        ] {
            assert!(valid_resource_id(valid), "{valid}");
        }
        let too_long = "a".repeat(64);
        for invalid in [
            "",
            too_long.as_str(),
            "Reviewer",
            "Security Reviewer",
            "security reviewer",
            "a_b",
            "a.b",
            "a/b",
            "a:b",
            "-a",
            "a-",
            "-",
            " a",
            "café",
        ] {
            assert!(!valid_resource_id(invalid), "{invalid}");
        }
    }

    #[test]
    fn error_states_the_rule() {
        assert_eq!(
            resource_id_error("Role ID"),
            "Role ID must be 1–63 lowercase letters, digits, and hyphens, starting and ending with a letter or digit"
        );
    }
}

#[cfg(test)]
mod git_branch_tests {
    use super::valid_git_branch;

    #[test]
    fn accepts_branch_names_and_refuses_refs_commits_and_invalid_names() {
        for valid in ["main", "release/1.2", "feature-x", "a_b", "v1.0"] {
            assert!(valid_git_branch(valid), "{valid}");
        }
        for invalid in [
            "",
            "-main",
            "refs/heads/main",
            "main.",
            "main.lock",
            "a//b",
            "/main",
            "main/",
            ".hidden",
            "a/.b",
            "a..b",
            "a@{1}",
            "@",
            "a b",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[b",
            "a\\b",
            "0123456789abcdef0123456789abcdef01234567",
        ] {
            assert!(!valid_git_branch(invalid), "{invalid:?}");
        }
        assert!(!valid_git_branch(&"a".repeat(201)));
    }
}
