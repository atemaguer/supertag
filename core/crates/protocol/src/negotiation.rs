//! Explicit protocol version negotiation between SuperTag services.
//!
//! The Rust release is an incompatible protocol epoch (design §4): there is no
//! translation for older peers. Every service and operator connection
//! negotiates before it registers, claims, forwards work, or makes an operator
//! call, and both sides refuse a peer that shares no version or connects in the
//! wrong role.
//!
//! A protocol version is `MAJOR.MINOR`. [`PROTOCOL_VERSIONS`] lists the majors this
//! build speaks; it changes whenever `proto/` changes incompatibly, and only the
//! current major is accepted before a stable release: a peer on another major is
//! refused with a [`VersionMismatch`] that names both sides and the fix, not left
//! to fail call by call. [`PROTOCOL_MINOR`] counts the additions to `proto/` since
//! the current major began. Peers on one major with different minors connect, and
//! the lower of the two is what both may use ([`Negotiated::version`]). A peer from
//! a release before minors existed sends none, which reads as 0.
//! `proto/protocol.lock` pairs the version with a digest of `proto/`, and a test
//! fails when they drift.
//!
//! A negotiated client names its selected major in [`PROTOCOL_HEADER`] on
//! every later call. [`fence`] refuses a call without it, so a peer that skipped
//! negotiation cannot reach any service other than negotiation and health.
use std::{
    task::{Context, Poll},
    time::Duration,
};

use tonic::{
    Code, Request, Response, Status,
    metadata::{Ascii, MetadataValue},
    service::{Interceptor, interceptor::InterceptedService},
    transport::Channel,
};
use tower_layer::Layer;
use tower_service::Service;

use crate::v2::{
    NegotiateProtocolRequest, NegotiateProtocolResponse, ServiceRole,
    protocol_negotiation_client::ProtocolNegotiationClient,
    protocol_negotiation_server::{ProtocolNegotiation, ProtocolNegotiationServer},
};

/// The protocol majors this build speaks, oldest first.
pub const PROTOCOL_VERSIONS: &[u32] = &[8];
/// This build's minor of its newest major: the additions to `proto/` since that major began.
pub const PROTOCOL_MINOR: u32 = 6;
const NEGOTIATION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OFFERED_VERSIONS: usize = 32;
const MAX_BUILD_VERSION_BYTES: usize = 64;

pub fn build_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn role_name(role: ServiceRole) -> &'static str {
    match role {
        ServiceRole::ControlPlane => "Control Plane",
        ServiceRole::Gateway => "Gateway",
        ServiceRole::WorkerHost => "Worker Host",
        ServiceRole::Client => "operator client",
        ServiceRole::Unspecified => "unidentified service",
    }
}

/// A protocol version, shown as `8.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl Version {
    /// The newest version this build speaks.
    pub fn current() -> Self {
        Self {
            major: *PROTOCOL_VERSIONS
                .last()
                .expect("a supported protocol version"),
            minor: PROTOCOL_MINOR,
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

fn versions(list: &[u32]) -> String {
    let items = list.iter().map(u32::to_string).collect::<Vec<_>>();
    format!("[{}]", items.join(", "))
}

fn printable(build: &str) -> String {
    let build: String = build
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(MAX_BUILD_VERSION_BYTES)
        .collect();
    if build.is_empty() {
        "unknown".into()
    } else {
        build
    }
}

/// The highest version both lists contain.
pub fn select_version(local: &[u32], offered: &[u32]) -> Option<u32> {
    local
        .iter()
        .copied()
        .filter(|version| offered.contains(version))
        .max()
}

/// Serves `Negotiate` for one service role. `accepts` names the roles that may
/// connect to this service directly.
#[derive(Clone)]
pub struct Negotiator {
    role: ServiceRole,
    accepts: &'static [ServiceRole],
    versions: &'static [u32],
    minor: u32,
}

impl Negotiator {
    pub fn new(role: ServiceRole, accepts: &'static [ServiceRole]) -> Self {
        Self {
            role,
            accepts,
            versions: PROTOCOL_VERSIONS,
            minor: PROTOCOL_MINOR,
        }
    }

    /// Only for tests that need a peer from another protocol epoch. Such a peer has no minor.
    #[doc(hidden)]
    pub fn with_versions(mut self, versions: &'static [u32]) -> Self {
        self.versions = versions;
        self.minor = 0;
        self
    }

    /// Only for tests that need a peer on another minor of this major.
    #[doc(hidden)]
    pub fn with_minor(mut self, minor: u32) -> Self {
        self.minor = minor;
        self
    }

    pub fn service(self) -> ProtocolNegotiationServer<Self> {
        ProtocolNegotiationServer::new(self)
            .max_decoding_message_size(4096)
            .max_encoding_message_size(4096)
    }

    pub fn answer(
        &self,
        request: &NegotiateProtocolRequest,
    ) -> Result<NegotiateProtocolResponse, Status> {
        let local = role_name(self.role);
        let peer_role = ServiceRole::try_from(request.role).unwrap_or(ServiceRole::Unspecified);
        let peer = role_name(peer_role);
        let build = printable(&request.build_version);
        if request.protocol_versions.len() > MAX_OFFERED_VERSIONS {
            return Err(Status::invalid_argument(
                "too many offered SuperTag protocol versions",
            ));
        }
        if !self.accepts.contains(&peer_role) {
            return Err(Status::permission_denied(format!(
                "a {peer} cannot connect directly to the SuperTag {local}"
            )));
        }
        let Some(selected) = select_version(self.versions, &request.protocol_versions) else {
            // Clients read this server's release and versions back out of this text (see
            // `VersionMismatch::from_refusal`), as they do from every earlier release: keep
            // the `(SuperTag BUILD) speaks protocol versions [..]` part, and keep the list
            // to majors, which is all those releases can read.
            let fix = match upgrade(self.versions, &request.protocol_versions) {
                Some(Upgrade::Peer) => format!("upgrade the connecting {peer}"),
                Some(Upgrade::Local) => format!("upgrade this {local}"),
                None => "run the same SuperTag release on both services".into(),
            };
            return Err(Status::failed_precondition(format!(
                "incompatible SuperTag protocol: this {local} (SuperTag {}) speaks protocol versions {}, but the connecting {peer} (SuperTag {build}) offered {}; {fix}",
                build_version(),
                versions(self.versions),
                versions(&request.protocol_versions),
            )));
        };
        Ok(NegotiateProtocolResponse {
            role: self.role as i32,
            protocol_version: selected,
            protocol_versions: self.versions.to_vec(),
            build_version: build_version().into(),
            // This service's own minor. The connecting peer takes the lower of the two, as
            // this service would with `request.protocol_minor` if it kept anything per peer.
            protocol_minor: self.minor,
        })
    }
}

#[tonic::async_trait]
impl ProtocolNegotiation for Negotiator {
    async fn negotiate(
        &self,
        request: Request<NegotiateProtocolRequest>,
    ) -> Result<Response<NegotiateProtocolResponse>, Status> {
        self.answer(request.get_ref()).map(Response::new)
    }
}

/// Why a client could not establish a compatible session with its peer.
#[derive(Debug)]
pub enum NegotiationError {
    /// The peer was unreachable or timed out; the caller may retry.
    Unavailable(Status),
    /// The peer is not a compatible SuperTag service. Retrying cannot help.
    Incompatible(String),
    /// The peer is a SuperTag service from a release that speaks other protocol versions.
    /// Retrying cannot help; one side must be upgraded.
    Mismatch(VersionMismatch),
}

impl NegotiationError {
    /// Names where the peer was reached, such as `http://127.0.0.1:3434`, in a mismatch.
    pub fn at(self, endpoint: impl Into<String>) -> Self {
        match self {
            Self::Mismatch(mismatch) => Self::Mismatch(VersionMismatch {
                endpoint: Some(endpoint.into().trim_end_matches('/').to_owned()),
                ..mismatch
            }),
            other => other,
        }
    }

    /// Names this side in a mismatch, such as `This CLI` or `This app`.
    pub fn speaking_as(self, subject: impl Into<String>) -> Self {
        match self {
            Self::Mismatch(mismatch) => Self::Mismatch(VersionMismatch {
                subject: subject.into(),
                ..mismatch
            }),
            other => other,
        }
    }
}

impl std::fmt::Display for NegotiationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(status) => write!(
                f,
                "SuperTag protocol negotiation could not reach its peer: {}",
                status.message()
            ),
            Self::Incompatible(message) => f.write_str(message),
            Self::Mismatch(mismatch) => mismatch.fmt(f),
        }
    }
}

/// Which side of a version mismatch must be upgraded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Upgrade {
    Local,
    Peer,
}

/// The side whose every version is older than all of the other's, if one is.
fn upgrade(local: &[u32], peer: &[u32]) -> Option<Upgrade> {
    let (local_max, peer_max) = (local.iter().max()?, peer.iter().max()?);
    if peer_max < local.iter().min()? {
        Some(Upgrade::Peer)
    } else if local_max < peer.iter().min()? {
        Some(Upgrade::Local)
    } else {
        None
    }
}

/// `protocol 3`, or `protocols 2, 3`. A known `minor` belongs to the newest major:
/// `protocol 8.1`.
fn spoken(list: &[u32], minor: Option<u32>) -> String {
    let mut items = list.iter().map(u32::to_string).collect::<Vec<_>>();
    if let (Some(newest), Some(minor)) = (items.last_mut(), minor) {
        *newest = format!("{newest}.{minor}");
    }
    match items.len() {
        1 => format!("protocol {}", items[0]),
        _ => format!("protocols {}", items.join(", ")),
    }
}

/// A peer that speaks no protocol version this side speaks, with what is known of its release.
#[derive(Clone, Debug)]
pub struct VersionMismatch {
    subject: String,
    peer: ServiceRole,
    endpoint: Option<String>,
    local_versions: Vec<u32>,
    /// This side's minor of its newest major.
    local_minor: Option<u32>,
    /// The peer's release and majors, when it named them. A refusal names no minor.
    peer_release: Option<(String, Vec<u32>)>,
    /// The peer's refusal, when it did not name them.
    refusal: Option<String>,
}

impl VersionMismatch {
    fn new(local: ServiceRole, peer: ServiceRole, offer: Offer<'_>) -> Self {
        Self {
            subject: format!("This {}", role_name(local)),
            peer,
            endpoint: None,
            local_versions: offer.versions.to_vec(),
            local_minor: offer.minor,
            peer_release: None,
            refusal: None,
        }
    }

    /// Reads the peer's release and versions out of its refusal. Every SuperTag release that
    /// negotiates refuses with `... (SuperTag BUILD) speaks protocol versions [V, ...] ...`.
    fn from_refusal(
        local: ServiceRole,
        peer: ServiceRole,
        offer: Offer<'_>,
        message: &str,
    ) -> Self {
        let mut mismatch = Self::new(local, peer, offer);
        match parse_refusal(message) {
            Some(release) => mismatch.peer_release = Some(release),
            None => mismatch.refusal = Some(printable_message(message)),
        }
        mismatch
    }

    /// The peer's release, when it named it.
    pub fn peer_build(&self) -> Option<&str> {
        self.peer_release.as_ref().map(|(build, _)| build.as_str())
    }

    /// The protocol majors the peer speaks, when it named them.
    pub fn peer_versions(&self) -> Option<&[u32]> {
        self.peer_release
            .as_ref()
            .map(|(_, versions)| versions.as_slice())
    }
}

impl std::fmt::Display for VersionMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let peer = role_name(self.peer);
        let at = self
            .endpoint
            .as_deref()
            .map(|endpoint| format!(" at {endpoint}"))
            .unwrap_or_default();
        write!(
            f,
            "{} speaks SuperTag {}, but the {peer}{at} ",
            self.subject,
            spoken(&self.local_versions, self.local_minor)
        )?;
        match &self.peer_release {
            Some((build, peer_versions)) => {
                write!(
                    f,
                    "runs SuperTag {build} ({}). ",
                    spoken(peer_versions, None)
                )?;
                match upgrade(&self.local_versions, peer_versions) {
                    Some(Upgrade::Peer) => write!(f, "Upgrade the {peer}."),
                    Some(Upgrade::Local) => {
                        write!(f, "Upgrade {}.", lowercase_first(&self.subject))
                    }
                    None => f.write_str("Run the same SuperTag release on both."),
                }
            }
            None => write!(
                f,
                "refused it: {}. Run the same SuperTag release on both.",
                self.refusal.as_deref().unwrap_or("no reason given")
            ),
        }
    }
}

fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn printable_message(message: &str) -> String {
    message
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect::<String>()
        .trim_end_matches(['.', ' '])
        .to_owned()
}

/// The release and versions in a negotiation refusal, if it names them.
fn parse_refusal(message: &str) -> Option<(String, Vec<u32>)> {
    let (_, rest) = message.split_once("(SuperTag ")?;
    let (build, rest) = rest.split_once(") speaks protocol versions [")?;
    let (list, _) = rest.split_once(']')?;
    let versions = list
        .split(',')
        .map(|item| item.trim().parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    (!versions.is_empty() && versions.len() <= MAX_OFFERED_VERSIONS)
        .then(|| (printable(build), versions))
}

impl std::error::Error for NegotiationError {}

/// What this side offers a peer: its majors, and its minor of the newest one. A peer from a
/// release before minors existed has none.
#[derive(Clone, Copy)]
struct Offer<'a> {
    versions: &'a [u32],
    minor: Option<u32>,
}

impl Offer<'static> {
    fn current() -> Self {
        Self {
            versions: PROTOCOL_VERSIONS,
            minor: Some(PROTOCOL_MINOR),
        }
    }
}

/// What a negotiation agreed, and with whom.
#[derive(Clone, Debug)]
pub struct Negotiated {
    version: Version,
    peer: ServiceRole,
    peer_version: Version,
    peer_build: String,
    local_version: Version,
    subject: String,
    endpoint: Option<String>,
}

impl Negotiated {
    /// What both sides may use: the selected major, and the lower of the two minors.
    pub fn version(&self) -> Version {
        self.version
    }

    /// The role the peer answered as.
    pub fn peer(&self) -> ServiceRole {
        self.peer
    }

    /// The peer's own version: the selected major and the minor its build speaks, 0 for a
    /// release before minors existed.
    pub fn peer_version(&self) -> Version {
        self.peer_version
    }

    /// The peer's release, such as `0.3.17`; `unknown` when it named none.
    pub fn peer_build(&self) -> &str {
        &self.peer_build
    }

    /// Names where the peer was reached, such as `http://127.0.0.1:3434`, in [`Self::require_minor`].
    pub fn at(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into().trim_end_matches('/').to_owned());
        self
    }

    /// Names this side in [`Self::require_minor`], such as `This CLI` or `This app`.
    pub fn speaking_as(mut self, subject: impl Into<String>) -> Self {
        self.subject = subject.into();
        self
    }

    /// Refuses a call that was added in `minor` of this major when either side is older. `what`
    /// names the caller in the error, such as `this command`. Check it before a call an older
    /// peer would answer `UNIMPLEMENTED`, or before relying on a field it would ignore.
    pub fn require_minor(&self, minor: u32, what: &str) -> Result<(), MinorRequired> {
        if self.version.minor >= minor {
            return Ok(());
        }
        let peer = role_name(self.peer);
        let at = self
            .endpoint
            .as_deref()
            .map(|endpoint| format!(" at {endpoint}"))
            .unwrap_or_default();
        let fix = match (
            self.local_version.minor < minor,
            self.peer_version.minor < minor,
        ) {
            (true, true) => "Upgrade both.".to_owned(),
            (true, false) => format!("Upgrade {}.", lowercase_first(&self.subject)),
            (false, _) => format!("Upgrade the {peer}."),
        };
        Err(MinorRequired(format!(
            "{} (SuperTag {}) speaks SuperTag protocol {}, but the {peer}{at} runs SuperTag {} (protocol {}), and {what} needs protocol {}.{minor}. {fix}",
            self.subject,
            build_version(),
            self.local_version,
            self.peer_build,
            self.peer_version,
            self.version.major,
        )))
    }
}

/// A call needs a newer minor than a negotiation agreed. Retrying cannot help; the named side
/// must be upgraded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinorRequired(String);

impl std::fmt::Display for MinorRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MinorRequired {}

/// Negotiates as `role` with a peer that must answer as `expected`.
pub async fn negotiate(
    channel: Channel,
    role: ServiceRole,
    expected: ServiceRole,
) -> Result<Negotiated, NegotiationError> {
    negotiate_with(channel, role, &[expected], Offer::current()).await
}

/// Only for tests that need to connect as a peer from another protocol epoch.
#[doc(hidden)]
pub async fn negotiate_versions(
    channel: Channel,
    role: ServiceRole,
    expected: ServiceRole,
    local: &[u32],
) -> Result<Negotiated, NegotiationError> {
    let offer = Offer {
        versions: local,
        minor: None,
    };
    negotiate_with(channel, role, &[expected], offer).await
}

/// Negotiates as `role` with a peer that must answer as one of `expected_roles`, the first of
/// which names the peer in errors.
async fn negotiate_with(
    channel: Channel,
    role: ServiceRole,
    expected_roles: &[ServiceRole],
    offer: Offer<'_>,
) -> Result<Negotiated, NegotiationError> {
    let local = offer.versions;
    let expected = expected_roles[0];
    let local_name = role_name(role);
    let expected_name = role_name(expected);
    let mut request = Request::new(NegotiateProtocolRequest {
        role: role as i32,
        protocol_versions: local.to_vec(),
        build_version: build_version().into(),
        protocol_minor: offer.minor.unwrap_or(0),
    });
    request.set_timeout(NEGOTIATION_TIMEOUT);
    let response = ProtocolNegotiationClient::new(channel)
        .max_decoding_message_size(4096)
        .max_encoding_message_size(4096)
        .negotiate(request)
        .await;
    let response = match response {
        Ok(response) => response.into_inner(),
        Err(status)
            if matches!(
                status.code(),
                Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled
            ) || crate::local_transport_failure(&status) =>
        {
            return Err(NegotiationError::Unavailable(status));
        }
        Err(status) if status.code() == Code::Unimplemented => {
            return Err(NegotiationError::Incompatible(format!(
                "incompatible SuperTag protocol: the peer does not offer SuperTag protocol negotiation, so it is not a SuperTag {expected_name} this {local_name} can use"
            )));
        }
        Err(status)
            if status.code() == Code::FailedPrecondition
                && status
                    .message()
                    .starts_with("incompatible SuperTag protocol") =>
        {
            return Err(NegotiationError::Mismatch(VersionMismatch::from_refusal(
                role,
                expected,
                offer,
                status.message(),
            )));
        }
        Err(status)
            if matches!(
                status.code(),
                Code::FailedPrecondition | Code::PermissionDenied | Code::InvalidArgument
            ) =>
        {
            return Err(NegotiationError::Incompatible(format!(
                "the SuperTag {expected_name} refused this {local_name}: {}",
                status.message()
            )));
        }
        Err(status) => {
            return Err(NegotiationError::Incompatible(format!(
                "SuperTag protocol negotiation with the {expected_name} failed: {}",
                status.message()
            )));
        }
    };
    let peer_role = ServiceRole::try_from(response.role).unwrap_or(ServiceRole::Unspecified);
    if !expected_roles.contains(&peer_role) {
        return Err(NegotiationError::Incompatible(format!(
            "this {local_name} expected a SuperTag {expected_name} but reached a {}",
            role_name(peer_role)
        )));
    }
    if !local.contains(&response.protocol_version)
        || !response
            .protocol_versions
            .contains(&response.protocol_version)
    {
        let mut mismatch = VersionMismatch::new(role, peer_role, offer);
        let mut peer_versions = response.protocol_versions;
        peer_versions.truncate(MAX_OFFERED_VERSIONS);
        if peer_versions.is_empty() {
            peer_versions.push(response.protocol_version);
        }
        mismatch.peer_release = Some((printable(&response.build_version), peer_versions));
        return Err(NegotiationError::Mismatch(mismatch));
    }
    let major = response.protocol_version;
    let local_minor = offer.minor.unwrap_or(0);
    Ok(Negotiated {
        version: Version {
            major,
            minor: local_minor.min(response.protocol_minor),
        },
        peer: peer_role,
        peer_version: Version {
            major,
            minor: response.protocol_minor,
        },
        peer_build: printable(&response.build_version),
        local_version: Version {
            major,
            minor: local_minor,
        },
        subject: format!("This {local_name}"),
        endpoint: None,
    })
}

/// The metadata header that carries a negotiated protocol major on each call.
pub const PROTOCOL_HEADER: &str = "x-supertag-protocol";
const NEGOTIATION_PATH: &str = "/supertag.runtime.v2.ProtocolNegotiation/";
const HEALTH_PATH: &str = "/grpc.health.v1.Health/";

/// Adds the negotiated protocol major to every call on a channel.
#[derive(Clone, Debug)]
pub struct ProtocolVersion(MetadataValue<Ascii>);

impl ProtocolVersion {
    pub fn new(version: u32) -> Self {
        Self(MetadataValue::from(version))
    }
}

impl Interceptor for ProtocolVersion {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        request
            .metadata_mut()
            .insert(PROTOCOL_HEADER, self.0.clone());
        Ok(request)
    }
}

/// A channel whose calls carry a negotiated protocol major.
pub type ProtocolChannel = InterceptedService<Channel, ProtocolVersion>;

/// Marks every call on `channel` with a major a negotiation selected.
pub fn bind(channel: Channel, version: u32) -> ProtocolChannel {
    InterceptedService::new(channel, ProtocolVersion::new(version))
}

/// Only for in-process tests whose fake peer does not serve negotiation.
#[doc(hidden)]
pub fn bind_current(channel: Channel) -> ProtocolChannel {
    bind(
        channel,
        *PROTOCOL_VERSIONS
            .last()
            .expect("a supported protocol version"),
    )
}

/// Negotiates as `role` with a peer that must answer as `expected`, then
/// returns the channel bound to the selected major.
pub async fn connect(
    channel: Channel,
    role: ServiceRole,
    expected: ServiceRole,
) -> Result<ProtocolChannel, NegotiationError> {
    let negotiated = negotiate(channel.clone(), role, expected).await?;
    Ok(bind(channel, negotiated.version().major))
}

/// Negotiates as `role` with a peer that may answer as any of `expected`, the first of which names
/// the peer in errors, then returns the channel bound to the selected major and what was agreed,
/// which names the peer's role.
pub async fn connect_any(
    channel: Channel,
    role: ServiceRole,
    expected: &[ServiceRole],
) -> Result<(ProtocolChannel, Negotiated), NegotiationError> {
    assert!(!expected.is_empty(), "an expected peer role is required");
    let negotiated = negotiate_with(channel.clone(), role, expected, Offer::current()).await?;
    Ok((bind(channel, negotiated.version().major), negotiated))
}

/// Refuses every call that does not name a protocol version this service
/// speaks, except negotiation itself and the standard health service. Apply it
/// to a whole server with `Server::builder().layer(fence(..))`.
pub fn fence(role: ServiceRole) -> ProtocolFence {
    ProtocolFence {
        role,
        versions: PROTOCOL_VERSIONS,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ProtocolFence {
    role: ServiceRole,
    versions: &'static [u32],
}

impl ProtocolFence {
    /// Only for tests that need a service from another protocol epoch.
    #[doc(hidden)]
    pub fn with_versions(mut self, versions: &'static [u32]) -> Self {
        self.versions = versions;
        self
    }

    /// Why a call with these path and headers is refused, if it is.
    pub fn refusal(&self, path: &str, headers: &http::HeaderMap) -> Option<Status> {
        if path.starts_with(NEGOTIATION_PATH) || path.starts_with(HEALTH_PATH) {
            return None;
        }
        let local = role_name(self.role);
        let mut values = headers.get_all(PROTOCOL_HEADER).iter();
        let Some(value) = values.next() else {
            return Some(Status::failed_precondition(format!(
                "this SuperTag {local} refuses a call that did not negotiate a protocol version: call ProtocolNegotiation.Negotiate first and send the selected version in {PROTOCOL_HEADER} on every call"
            )));
        };
        let version = value
            .to_str()
            .ok()
            .filter(|text| !text.starts_with('0') || *text == "0")
            .and_then(|text| text.parse::<u32>().ok())
            .filter(|_| values.next().is_none());
        match version {
            Some(version) if self.versions.contains(&version) => None,
            Some(version) => Some(Status::failed_precondition(format!(
                "incompatible SuperTag protocol: this {local} (SuperTag {}) speaks protocol versions {}, but the call names protocol {version}; negotiate again",
                build_version(),
                versions(self.versions),
            ))),
            None => Some(Status::failed_precondition(format!(
                "this SuperTag {local} refuses a call with an invalid {PROTOCOL_HEADER} header"
            ))),
        }
    }
}

impl<S> Layer<S> for ProtocolFence {
    type Service = FencedService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        FencedService {
            inner,
            fence: *self,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FencedService<S> {
    inner: S,
    fence: ProtocolFence,
}

type FencedFuture<R, E> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<R, E>> + Send>>;

impl<S, ReqBody, ResBody> Service<http::Request<ReqBody>> for FencedService<S>
where
    S: Service<http::Request<ReqBody>, Response = http::Response<ResBody>>,
    S::Future: Send + 'static,
    ResBody: Default + Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = FencedFuture<S::Response, S::Error>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: http::Request<ReqBody>) -> Self::Future {
        match self.fence.refusal(request.uri().path(), request.headers()) {
            Some(status) => {
                let response = status.into_http();
                Box::pin(async move { Ok(response) })
            }
            None => Box::pin(self.inner.call(request)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_highest_shared_version_and_names_both_sides_on_mismatch() {
        assert_eq!(select_version(&[2, 3], &[1, 2, 3]), Some(3));
        assert_eq!(select_version(&[3], &[2]), None);
        let gateway = Negotiator::new(ServiceRole::Gateway, &[ServiceRole::WorkerHost]);
        let request = |role: ServiceRole, versions: Vec<u32>| NegotiateProtocolRequest {
            role: role as i32,
            protocol_versions: versions,
            build_version: "0.1.0\u{1b}[31m".into(),
            protocol_minor: 0,
        };
        let accepted = gateway
            .answer(&request(ServiceRole::WorkerHost, vec![2, 3, 4, 5, 6, 7, 8]))
            .unwrap();
        assert_eq!(accepted.protocol_version, 8);
        assert_eq!(accepted.protocol_minor, PROTOCOL_MINOR);
        assert_eq!(accepted.role, ServiceRole::Gateway as i32);
        let refused = gateway
            .answer(&request(ServiceRole::WorkerHost, vec![2]))
            .unwrap_err();
        assert_eq!(refused.code(), Code::FailedPrecondition);
        assert_eq!(
            refused.message(),
            format!(
                "incompatible SuperTag protocol: this Gateway (SuperTag {}) speaks protocol versions [8], but the connecting Worker Host (SuperTag 0.1.0[31m) offered [2]; upgrade the connecting Worker Host",
                build_version()
            ),
        );
        let newer = gateway
            .answer(&request(ServiceRole::WorkerHost, vec![9]))
            .unwrap_err();
        assert!(
            newer.message().ends_with("; upgrade this Gateway"),
            "{}",
            newer.message()
        );
        let wrong = gateway
            .answer(&request(ServiceRole::ControlPlane, vec![3]))
            .unwrap_err();
        assert_eq!(wrong.code(), Code::PermissionDenied);
        assert_eq!(
            wrong.message(),
            "a Control Plane cannot connect directly to the SuperTag Gateway"
        );
        assert_eq!(
            gateway
                .answer(&request(ServiceRole::WorkerHost, vec![3; 33]))
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
    }

    /// The exact refusal a SuperTag 0.3.0 Control Plane (protocol 2) sends this release.
    const RELEASED_0_3_0_REFUSAL: &str = "incompatible SuperTag protocol: this Control Plane (SuperTag 0.3.0) speaks protocol versions [2], but the connecting operator client (SuperTag 0.3.1) offered [3]; run the same SuperTag release on both services";

    /// A release before minors existed, speaking protocol 3.
    const OLD: Offer<'static> = Offer {
        versions: &[3],
        minor: None,
    };

    #[test]
    fn a_mismatch_names_both_releases_where_the_peer_runs_and_the_fix() {
        let older = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::Client,
            ServiceRole::ControlPlane,
            OLD,
            RELEASED_0_3_0_REFUSAL,
        ));
        let NegotiationError::Mismatch(parsed) = &older else {
            unreachable!()
        };
        assert_eq!(parsed.peer_build(), Some("0.3.0"));
        assert_eq!(parsed.peer_versions(), Some(&[2][..]));
        assert_eq!(
            older
                .speaking_as("This app")
                .at("http://127.0.0.1:3434")
                .to_string(),
            "This app speaks SuperTag protocol 3, but the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.3.0 (protocol 2). Upgrade the Control Plane."
        );
        let newer = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::WorkerHost,
            ServiceRole::ControlPlane,
            OLD,
            "incompatible SuperTag protocol: this Control Plane (SuperTag 0.5.0) speaks protocol versions [4, 5], but ...",
        ));
        assert_eq!(
            newer.to_string(),
            "This Worker Host speaks SuperTag protocol 3, but the Control Plane runs SuperTag 0.5.0 (protocols 4, 5). Upgrade this Worker Host."
        );
        let unnamed = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::Client,
            ServiceRole::ControlPlane,
            OLD,
            "incompatible SuperTag protocol: no\u{7}pe.",
        ));
        assert_eq!(
            unnamed.speaking_as("This CLI").to_string(),
            "This CLI speaks SuperTag protocol 3, but the Control Plane refused it: incompatible SuperTag protocol: nope. Run the same SuperTag release on both."
        );
    }

    #[test]
    fn this_release_refuses_in_the_form_clients_read() {
        let plane = Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::Client]);
        let refused = plane
            .answer(&NegotiateProtocolRequest {
                role: ServiceRole::Client as i32,
                protocol_versions: vec![2],
                build_version: "0.3.0".into(),
                protocol_minor: 0,
            })
            .unwrap_err();
        assert_eq!(
            parse_refusal(refused.message()),
            Some((build_version().to_owned(), PROTOCOL_VERSIONS.to_vec()))
        );
        assert_eq!(parse_refusal("speaks protocol versions [x]"), None);
    }

    #[test]
    fn this_build_names_its_minor_and_a_peer_on_another_major_by_its_major() {
        assert_eq!(Version::current().to_string(), "8.6");
        let mismatch = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::Client,
            ServiceRole::ControlPlane,
            Offer::current(),
            "incompatible SuperTag protocol: this Control Plane (SuperTag 0.9.0) speaks protocol versions [9], but ...",
        ));
        assert_eq!(
            mismatch
                .speaking_as("This CLI")
                .at("http://127.0.0.1:3434/")
                .to_string(),
            "This CLI speaks SuperTag protocol 8.6, but the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.9.0 (protocol 9). Upgrade this CLI."
        );
    }

    /// `NegotiateProtocolRequest` as SuperTag 0.3.17 declares it: no `protocol_minor`.
    #[derive(Clone, PartialEq, prost::Message)]
    struct Released0317Request {
        #[prost(enumeration = "ServiceRole", tag = "1")]
        role: i32,
        #[prost(uint32, repeated, tag = "2")]
        protocol_versions: Vec<u32>,
        #[prost(string, tag = "3")]
        build_version: String,
    }

    /// `NegotiateProtocolResponse` as SuperTag 0.3.17 declares it: no `protocol_minor`.
    #[derive(Clone, PartialEq, prost::Message)]
    struct Released0317Response {
        #[prost(enumeration = "ServiceRole", tag = "1")]
        role: i32,
        #[prost(uint32, tag = "2")]
        protocol_version: u32,
        #[prost(uint32, repeated, tag = "3")]
        protocol_versions: Vec<u32>,
        #[prost(string, tag = "4")]
        build_version: String,
    }

    /// What `sender` puts on the wire, as `Receiver` reads it.
    fn over_the_wire<Receiver: prost::Message + Default>(sender: &impl prost::Message) -> Receiver {
        Receiver::decode(sender.encode_to_vec().as_slice()).expect("decode")
    }

    #[test]
    fn a_0_3_17_client_connects_to_this_build_and_reads_its_answer() {
        // The bytes a 0.3.17 Worker Host sends: major 8 and no minor field.
        let request: NegotiateProtocolRequest = over_the_wire(&Released0317Request {
            role: ServiceRole::WorkerHost as i32,
            protocol_versions: vec![8],
            build_version: "0.3.17".into(),
        });
        assert_eq!(request.protocol_minor, 0);
        let answer = Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::WorkerHost])
            .answer(&request)
            .expect("this build accepts a 0.3.17 peer");
        assert_eq!(answer.protocol_minor, PROTOCOL_MINOR);
        // 0.3.17 skips the field it does not know and accepts the answer as it checks it:
        // the selected version is its own and is one the answering service lists.
        let read: Released0317Response = over_the_wire(&answer);
        assert_eq!(
            read,
            Released0317Response {
                role: ServiceRole::ControlPlane as i32,
                protocol_version: 8,
                protocol_versions: vec![8],
                build_version: build_version().into(),
            }
        );
    }

    #[test]
    fn this_build_offers_a_0_3_17_server_what_it_reads_and_reads_its_answer_as_minor_0() {
        // What this build sends, as a 0.3.17 service reads it.
        let read: Released0317Request = over_the_wire(&NegotiateProtocolRequest {
            role: ServiceRole::Client as i32,
            protocol_versions: PROTOCOL_VERSIONS.to_vec(),
            build_version: build_version().into(),
            protocol_minor: PROTOCOL_MINOR,
        });
        assert_eq!(read.protocol_versions, vec![8]);
        assert_eq!(read.role, ServiceRole::Client as i32);
        // The bytes a 0.3.17 Control Plane answers with: no minor field.
        let answer: NegotiateProtocolResponse = over_the_wire(&Released0317Response {
            role: ServiceRole::ControlPlane as i32,
            protocol_version: 8,
            protocol_versions: vec![8],
            build_version: "0.3.17".into(),
        });
        assert_eq!(answer.protocol_minor, 0);
    }

    fn negotiated(local_minor: u32, peer_minor: u32) -> Negotiated {
        Negotiated {
            version: Version {
                major: 8,
                minor: local_minor.min(peer_minor),
            },
            peer: ServiceRole::ControlPlane,
            peer_version: Version {
                major: 8,
                minor: peer_minor,
            },
            peer_build: "0.3.17".into(),
            local_version: Version {
                major: 8,
                minor: local_minor,
            },
            subject: "This operator client".into(),
            endpoint: None,
        }
    }

    #[test]
    fn a_call_that_needs_a_newer_minor_names_both_sides_and_which_to_upgrade() {
        let agreed = negotiated(2, 1);
        assert_eq!(agreed.version().to_string(), "8.1");
        assert_eq!(agreed.peer_version().to_string(), "8.1");
        assert_eq!(agreed.require_minor(0, "this command"), Ok(()));
        assert_eq!(agreed.require_minor(1, "this command"), Ok(()));
        let build = build_version();
        assert_eq!(
            agreed
                .clone()
                .speaking_as("This CLI")
                .at("http://127.0.0.1:3434/")
                .require_minor(2, "this command")
                .unwrap_err()
                .to_string(),
            format!(
                "This CLI (SuperTag {build}) speaks SuperTag protocol 8.2, but the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.3.17 (protocol 8.1), and this command needs protocol 8.2. Upgrade the Control Plane."
            )
        );
        assert_eq!(
            negotiated(1, 3)
                .require_minor(2, "watching Schedules")
                .unwrap_err()
                .to_string(),
            format!(
                "This operator client (SuperTag {build}) speaks SuperTag protocol 8.1, but the Control Plane runs SuperTag 0.3.17 (protocol 8.3), and watching Schedules needs protocol 8.2. Upgrade this operator client."
            )
        );
        assert!(
            negotiated(1, 0)
                .require_minor(2, "this command")
                .unwrap_err()
                .to_string()
                .ends_with("needs protocol 8.2. Upgrade both.")
        );
    }

    #[test]
    fn fence_admits_negotiation_health_and_negotiated_calls_only() {
        let fence = fence(ServiceRole::Gateway);
        let headers = |value: Option<&str>| {
            let mut headers = http::HeaderMap::new();
            if let Some(value) = value {
                headers.insert(PROTOCOL_HEADER, value.parse().unwrap());
            }
            headers
        };
        let operator = "/supertag.runtime.v2.Operator/GetTask";
        assert!(
            fence
                .refusal(
                    "/supertag.runtime.v2.ProtocolNegotiation/Negotiate",
                    &headers(None)
                )
                .is_none()
        );
        assert!(
            fence
                .refusal("/grpc.health.v1.Health/Check", &headers(None))
                .is_none()
        );
        assert!(fence.refusal(operator, &headers(Some("8"))).is_none());
        let skipped = fence.refusal(operator, &headers(None)).unwrap();
        assert_eq!(skipped.code(), Code::FailedPrecondition);
        assert!(
            skipped
                .message()
                .contains("did not negotiate a protocol version"),
            "{}",
            skipped.message()
        );
        let old = fence.refusal(operator, &headers(Some("2"))).unwrap();
        assert!(
            old.message().starts_with(
                &format!("incompatible SuperTag protocol: this Gateway (SuperTag {}) speaks protocol versions [8], but the call names protocol 2", build_version())
            ),
            "{}",
            old.message()
        );
        for invalid in ["02", "two", "", "4294967296"] {
            let refused = fence.refusal(operator, &headers(Some(invalid))).unwrap();
            assert!(refused.message().contains("invalid"), "{invalid}");
        }
        let mut repeated = headers(Some("8"));
        repeated.append(PROTOCOL_HEADER, "4".parse().unwrap());
        assert!(fence.refusal(operator, &repeated).is_some());
    }
}
