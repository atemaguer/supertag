//! Explicit protocol version negotiation between SuperTag services.
//!
//! Every service and operator connection negotiates before it registers, claims, forwards
//! work, or makes an operator call, and both sides refuse a peer that shares no compatible
//! version or connects in the wrong role.
//!
//! A protocol version is `MAJOR.MINOR.PATCH` ([`Version`]), and [`PROTOCOL`] is this build's.
//! It follows the wire protocol, never the release. Before 1.0.0, `0.MINOR` is the unit of
//! compatibility and PATCH counts additions and fixes; from 1.0.0, MAJOR is the unit, MINOR
//! counts additions, and PATCH counts fixes. Peers in one unit connect, and the lower of the
//! two versions is what both may use ([`Negotiated::protocol`]). A peer in another unit is
//! refused with a [`VersionMismatch`] that names both sides and the fix, not left to fail call
//! by call. `proto/protocol.lock` pairs the version with a digest of `proto/`, and a test fails
//! when they drift.
//!
//! Releases before protocol versions (SuperTag 0.3.32 and earlier) read only the legacy
//! numbering: [`LEGACY_PROTOCOL_MAJOR`], which names the compatibility unit and changes only
//! when it does, and [`LEGACY_PROTOCOL_MINOR`], frozen at the last legacy minor. A peer that
//! sends no version is such a release, and connects when it shares the legacy major.
//!
//! The answering service also says what it thinks of the connecting peer's version
//! ([`ProtocolStatus`]): current, deprecated until a sunset, or unsupported below a minimum
//! ([`VersionPolicy`]).
//!
//! A negotiated client names the selected legacy major in [`PROTOCOL_HEADER`] on every later
//! call. [`fence`] refuses a call without it, so a peer that skipped negotiation cannot reach
//! any service other than negotiation and health.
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

pub use crate::v2::ProtocolStatus;
use crate::v2::{
    NegotiateProtocolRequest, NegotiateProtocolResponse, ServiceRole,
    protocol_negotiation_client::ProtocolNegotiationClient,
    protocol_negotiation_server::{ProtocolNegotiation, ProtocolNegotiationServer},
};

/// The protocol version this build speaks.
pub const PROTOCOL: Version = Version::new(0, 4, 0);
/// The legacy major of [`PROTOCOL`]'s compatibility unit, which releases before protocol
/// versions read, and which every call names in [`PROTOCOL_HEADER`]. It changes only when the
/// unit does: `0.1` was 8, `0.2` was 9, `0.3` was 10, and `0.4` is 11.
pub const LEGACY_PROTOCOL_MAJOR: u32 = 11;
/// The legacy minor this build sends. Frozen: releases before protocol versions gate calls on
/// it, and this build serves everything they know.
pub const LEGACY_PROTOCOL_MINOR: u32 = 8;
const LEGACY_PROTOCOL_VERSIONS: &[u32] = &[LEGACY_PROTOCOL_MAJOR];
const NEGOTIATION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OFFERED_VERSIONS: usize = 32;
const MAX_BUILD_VERSION_BYTES: usize = 64;
const MAX_POLICY_TEXT_BYTES: usize = 128;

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

/// A protocol version, shown as `0.1.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Reads `MAJOR.MINOR.PATCH`, three decimal numbers without leading zeros.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            (!part.is_empty() && (part == "0" || !part.starts_with('0')))
                .then(|| part.parse::<u32>().ok())
                .flatten()
        });
        let version = Self::new(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }

    /// The unit of compatibility: `0.MINOR` before 1.0.0, and MAJOR from then on.
    pub fn unit(&self) -> (u32, u32) {
        if self.major == 0 {
            (0, self.minor)
        } else {
            (self.major, 0)
        }
    }

    /// Whether two peers on these versions connect: they share a unit.
    pub fn compatible(&self, other: &Self) -> bool {
        self.unit() == other.unit()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// A legacy protocol version, as releases before protocol versions numbered it: shown as `8.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LegacyVersion {
    pub major: u32,
    pub minor: u32,
}

impl std::fmt::Display for LegacyVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// What one side speaks: its protocol version, which a release before protocol versions lacks,
/// and its legacy majors and minor, which a release before minors lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spoken {
    pub protocol: Option<Version>,
    pub legacy: Vec<u32>,
    pub legacy_minor: Option<u32>,
}

impl Spoken {
    /// What this build speaks.
    pub fn current() -> Self {
        Self {
            protocol: Some(PROTOCOL),
            legacy: LEGACY_PROTOCOL_VERSIONS.to_vec(),
            legacy_minor: Some(LEGACY_PROTOCOL_MINOR),
        }
    }

    /// A release before protocol versions, speaking these legacy majors.
    pub fn legacy(majors: &[u32], minor: Option<u32>) -> Self {
        Self {
            protocol: None,
            legacy: majors.to_vec(),
            legacy_minor: minor,
        }
    }
}

/// `protocol 0.1.0`; for a release before protocol versions `legacy protocol 8.1`, or
/// `legacy protocols 2, 3`.
impl std::fmt::Display for Spoken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(protocol) = self.protocol {
            return write!(f, "protocol {protocol}");
        }
        let mut items = self.legacy.iter().map(u32::to_string).collect::<Vec<_>>();
        if let (Some(newest), Some(minor)) = (items.last_mut(), self.legacy_minor) {
            *newest = format!("{newest}.{minor}");
        }
        match items.len() {
            1 => write!(f, "legacy protocol {}", items[0]),
            _ => write!(f, "legacy protocols {}", items.join(", ")),
        }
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

/// Printable text from a peer, such as a release to upgrade to: control characters removed.
fn printable_text(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_POLICY_TEXT_BYTES)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The highest version both lists contain.
pub fn select_version(local: &[u32], offered: &[u32]) -> Option<u32> {
    local
        .iter()
        .copied()
        .filter(|version| offered.contains(version))
        .max()
}

/// Which peer versions a service still accepts from one role, and which it deprecates. The
/// default sets neither: every compatible version is current.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionPolicy {
    /// Peers below it are refused at connect. A release before protocol versions is below any.
    pub minimum: Option<Version>,
    /// Peers below it connect, told their version is deprecated.
    pub deprecated_below: Option<Version>,
    /// When deprecated versions stop working, in milliseconds since the Unix epoch.
    pub sunset_at_ms: Option<i64>,
    /// The release to install, such as `SuperTag 0.4.0`.
    pub upgrade_to: Option<String>,
}

impl VersionPolicy {
    /// What this policy says about a peer speaking `peer`, `None` for a release before
    /// protocol versions.
    pub fn status(&self, peer: Option<Version>) -> ProtocolStatus {
        let below = |floor: Option<Version>| {
            floor.is_some_and(|floor| peer.is_none_or(|peer| peer < floor))
        };
        if below(self.minimum) {
            ProtocolStatus::Unsupported
        } else if below(self.deprecated_below) {
            ProtocolStatus::Deprecated
        } else {
            ProtocolStatus::Current
        }
    }
}

/// Serves `Negotiate` for one service role. `accepts` names the roles that may
/// connect to this service directly.
#[derive(Clone)]
pub struct Negotiator {
    role: ServiceRole,
    accepts: &'static [ServiceRole],
    versions: &'static [u32],
    minor: u32,
    protocol: Option<Version>,
    policies: Vec<(ServiceRole, VersionPolicy)>,
}

impl Negotiator {
    pub fn new(role: ServiceRole, accepts: &'static [ServiceRole]) -> Self {
        Self {
            role,
            accepts,
            versions: LEGACY_PROTOCOL_VERSIONS,
            minor: LEGACY_PROTOCOL_MINOR,
            protocol: Some(PROTOCOL),
            policies: Vec::new(),
        }
    }

    /// Applies `policy` to peers connecting as `role`, in place of any earlier one.
    pub fn with_policy(mut self, role: ServiceRole, policy: VersionPolicy) -> Self {
        self.policies.retain(|(each, _)| *each != role);
        self.policies.push((role, policy));
        self
    }

    /// Only for tests that need a peer from another legacy protocol epoch, before protocol
    /// versions. Such a peer has no minor.
    #[doc(hidden)]
    pub fn with_versions(mut self, versions: &'static [u32]) -> Self {
        self.versions = versions;
        self.minor = 0;
        self.protocol = None;
        self
    }

    /// Only for tests that need a peer before protocol versions, on another legacy minor of
    /// this legacy major.
    #[doc(hidden)]
    pub fn with_minor(mut self, minor: u32) -> Self {
        self.minor = minor;
        self.protocol = None;
        self
    }

    /// Only for tests that need a peer on another protocol version of this unit.
    #[doc(hidden)]
    pub fn with_protocol(mut self, protocol: Version) -> Self {
        self.protocol = Some(protocol);
        self
    }

    pub fn service(self) -> ProtocolNegotiationServer<Self> {
        ProtocolNegotiationServer::new(self)
            .max_decoding_message_size(4096)
            .max_encoding_message_size(4096)
    }

    fn policy(&self, role: ServiceRole) -> Option<&VersionPolicy> {
        self.policies
            .iter()
            .find_map(|(each, policy)| (*each == role).then_some(policy))
    }

    fn spoken(&self) -> Spoken {
        Spoken {
            protocol: self.protocol,
            legacy: self.versions.to_vec(),
            legacy_minor: Some(self.minor),
        }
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
        let peer_protocol = match request.protocol.as_str() {
            "" => None,
            text => Some(Version::parse(text).ok_or_else(|| {
                Status::invalid_argument(
                    "the offered SuperTag protocol version is not MAJOR.MINOR.PATCH",
                )
            })?),
        };
        if !self.accepts.contains(&peer_role) {
            return Err(Status::permission_denied(format!(
                "a {peer} cannot connect directly to the SuperTag {local}"
            )));
        }
        let selected = select_version(self.versions, &request.protocol_versions);
        let units_differ = matches!(
            (self.protocol, peer_protocol),
            (Some(ours), Some(theirs)) if !ours.compatible(&theirs)
        );
        let Some(selected) = selected.filter(|_| !units_differ) else {
            // Clients read this server's release and versions back out of this text (see
            // `VersionMismatch::from_refusal`), as they do from every earlier release: keep
            // the `(SuperTag BUILD) speaks protocol versions [..]` part, and keep the list
            // to legacy majors, which is all those releases can read. The protocol version
            // follows in parentheses.
            let theirs = Spoken {
                protocol: peer_protocol,
                legacy: request.protocol_versions.clone(),
                legacy_minor: None,
            };
            let fix = match upgrade(&self.spoken(), &theirs) {
                Some(Upgrade::Peer) => format!("upgrade the connecting {peer}"),
                Some(Upgrade::Local) => format!("upgrade this {local}"),
                None => "run the same SuperTag release on both services".into(),
            };
            let ours = self
                .protocol
                .map(|protocol| format!(" (protocol {protocol})"))
                .unwrap_or_default();
            let offered = peer_protocol
                .map(|protocol| format!(", protocol {protocol}"))
                .unwrap_or_default();
            return Err(Status::failed_precondition(format!(
                "incompatible SuperTag protocol: this {local} (SuperTag {}) speaks protocol versions {}{ours}, but the connecting {peer} (SuperTag {build}{offered}) offered {}; {fix}",
                build_version(),
                versions(self.versions),
                versions(&request.protocol_versions),
            )));
        };
        let policy = self.policy(peer_role).cloned().unwrap_or_default();
        let status = policy.status(peer_protocol);
        let minimum = policy.minimum.map(|minimum| minimum.to_string());
        let upgrade_to = policy.upgrade_to.as_deref().and_then(printable_text);
        if status == ProtocolStatus::Unsupported {
            let theirs = peer_protocol.map_or_else(
                || "a release before protocol versions".to_owned(),
                |protocol| format!("protocol {protocol}"),
            );
            let install = upgrade_to
                .as_deref()
                .map(|release| format!(": install {release}"))
                .unwrap_or_default();
            return Err(Status::failed_precondition(format!(
                "unsupported SuperTag protocol: this {local} (SuperTag {}) accepts protocol {} or later from {peer}s, but the connecting {peer} (SuperTag {build}) speaks {theirs}; upgrade the connecting {peer}{install}",
                build_version(),
                minimum.as_deref().unwrap_or_default(),
            )));
        }
        let deprecated = status == ProtocolStatus::Deprecated;
        Ok(NegotiateProtocolResponse {
            role: self.role as i32,
            protocol_version: selected,
            protocol_versions: self.versions.to_vec(),
            build_version: build_version().into(),
            // This service's own versions. The connecting peer takes the lower of the two, as
            // this service would with the request's if it kept anything per peer.
            protocol_minor: self.minor,
            protocol: self
                .protocol
                .map(|protocol| protocol.to_string())
                .unwrap_or_default(),
            status: status as i32,
            sunset_at_ms: policy.sunset_at_ms.filter(|_| deprecated),
            minimum_version: minimum.unwrap_or_default(),
            upgrade_to: upgrade_to.filter(|_| deprecated).unwrap_or_default(),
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
    /// The peer is not a compatible SuperTag service, or refused this side. Retrying cannot help.
    Incompatible(String),
    /// The peer is a SuperTag service from a release that speaks other protocol versions.
    /// Retrying cannot help; one side must be upgraded.
    Mismatch(VersionMismatch),
    /// The peer is a Control Plane where a Gateway was expected. Retrying cannot help; the
    /// deployment's Gateway usually answers at the same URL with `/gateway` appended.
    ReachedControlPlane(ReachedControlPlane),
}

impl NegotiationError {
    /// Names where the peer was reached, such as `http://127.0.0.1:3434`, in a mismatch.
    pub fn at(self, endpoint: impl Into<String>) -> Self {
        let endpoint = Some(endpoint.into().trim_end_matches('/').to_owned());
        match self {
            Self::Mismatch(mismatch) => Self::Mismatch(VersionMismatch {
                endpoint,
                ..mismatch
            }),
            Self::ReachedControlPlane(reached) => Self::ReachedControlPlane(ReachedControlPlane {
                endpoint,
                ..reached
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
            Self::ReachedControlPlane(reached) => reached.fmt(f),
        }
    }
}

/// A Control Plane answered where a Gateway was expected.
#[derive(Clone, Debug)]
pub struct ReachedControlPlane {
    local: ServiceRole,
    endpoint: Option<String>,
}

impl std::fmt::Display for ReachedControlPlane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let local = role_name(self.local);
        match &self.endpoint {
            Some(endpoint) => write!(
                f,
                "{endpoint} is the SuperTag Control Plane's address, but this {local} needs a Gateway. Clients connect to the deployment's Gateway, typically the same URL plus /gateway: {endpoint}/gateway"
            ),
            None => write!(
                f,
                "this address is the SuperTag Control Plane's, but this {local} needs a Gateway. Clients connect to the deployment's Gateway, typically the same URL plus /gateway"
            ),
        }
    }
}

/// Which side of a version mismatch must be upgraded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Upgrade {
    Local,
    Peer,
}

/// The side whose every version is older than all of the other's, if one is: by protocol
/// version when both name one, and otherwise by legacy major.
fn upgrade(local: &Spoken, peer: &Spoken) -> Option<Upgrade> {
    if let (Some(ours), Some(theirs)) = (local.protocol, peer.protocol) {
        return match theirs.unit().cmp(&ours.unit()) {
            std::cmp::Ordering::Less => Some(Upgrade::Peer),
            std::cmp::Ordering::Greater => Some(Upgrade::Local),
            std::cmp::Ordering::Equal => None,
        };
    }
    let (local, peer) = (&local.legacy, &peer.legacy);
    let (local_max, peer_max) = (local.iter().max()?, peer.iter().max()?);
    if peer_max < local.iter().min()? {
        Some(Upgrade::Peer)
    } else if local_max < peer.iter().min()? {
        Some(Upgrade::Local)
    } else {
        None
    }
}

/// A peer that speaks no protocol version this side speaks, with what is known of its release.
#[derive(Clone, Debug)]
pub struct VersionMismatch {
    subject: String,
    peer: ServiceRole,
    endpoint: Option<String>,
    local: Spoken,
    /// The peer's release and what it speaks, when it named them. A refusal names no legacy
    /// minor.
    peer_release: Option<(String, Spoken)>,
    /// The peer's refusal, when it did not name them.
    refusal: Option<String>,
}

impl VersionMismatch {
    fn new(local: ServiceRole, peer: ServiceRole, offer: &Spoken) -> Self {
        Self {
            subject: format!("This {}", role_name(local)),
            peer,
            endpoint: None,
            local: offer.clone(),
            peer_release: None,
            refusal: None,
        }
    }

    /// Reads the peer's release and versions out of its refusal. Every SuperTag release that
    /// negotiates refuses with `... (SuperTag BUILD) speaks protocol versions [V, ...] ...`, and
    /// a release with protocol versions follows the list with ` (protocol X.Y.Z)`.
    fn from_refusal(local: ServiceRole, peer: ServiceRole, offer: &Spoken, message: &str) -> Self {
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

    /// What the peer speaks, when it named it.
    pub fn peer_spoken(&self) -> Option<&Spoken> {
        self.peer_release.as_ref().map(|(_, spoken)| spoken)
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
            self.subject, self.local
        )?;
        match &self.peer_release {
            Some((build, spoken)) => {
                write!(f, "runs SuperTag {build} ({spoken}). ")?;
                match upgrade(&self.local, spoken) {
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
fn parse_refusal(message: &str) -> Option<(String, Spoken)> {
    let (_, rest) = message.split_once("(SuperTag ")?;
    let (build, rest) = rest.split_once(") speaks protocol versions [")?;
    let (list, rest) = rest.split_once(']')?;
    let legacy = list
        .split(',')
        .map(|item| item.trim().parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    let protocol = rest
        .strip_prefix(" (protocol ")
        .and_then(|rest| rest.split_once(')'))
        .and_then(|(version, _)| Version::parse(version));
    (!legacy.is_empty() && legacy.len() <= MAX_OFFERED_VERSIONS).then(|| {
        (
            printable(build),
            Spoken {
                protocol,
                legacy,
                legacy_minor: None,
            },
        )
    })
}

impl std::error::Error for NegotiationError {}

/// `2026-12-06` for a time in milliseconds since the Unix epoch, in UTC.
fn utc_date(ms: i64) -> String {
    // Howard Hinnant's days-to-civil algorithm.
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// What a negotiation agreed, and with whom.
#[derive(Clone, Debug)]
pub struct Negotiated {
    legacy: LegacyVersion,
    peer: ServiceRole,
    peer_legacy: LegacyVersion,
    peer_build: String,
    local_legacy: LegacyVersion,
    local_protocol: Option<Version>,
    peer_protocol: Option<Version>,
    status: ProtocolStatus,
    sunset_at_ms: Option<i64>,
    minimum_version: Option<String>,
    upgrade_to: Option<String>,
    subject: String,
    endpoint: Option<String>,
}

impl Negotiated {
    /// What both sides may use in the legacy numbering: the selected legacy major, which every
    /// call names, and the lower of the two legacy minors.
    pub fn legacy(&self) -> LegacyVersion {
        self.legacy
    }

    /// The protocol version both sides may use: the lower of the two. `None` when the peer is
    /// a release before protocol versions.
    pub fn protocol(&self) -> Option<Version> {
        self.local_protocol
            .zip(self.peer_protocol)
            .map(|(ours, theirs)| ours.min(theirs))
    }

    /// The peer's own protocol version; `None` for a release before protocol versions.
    pub fn peer_protocol(&self) -> Option<Version> {
        self.peer_protocol
    }

    /// The role the peer answered as.
    pub fn peer(&self) -> ServiceRole {
        self.peer
    }

    /// The peer's own legacy version: the selected legacy major and the legacy minor its build
    /// speaks, 0 for a release before minors existed.
    pub fn peer_legacy(&self) -> LegacyVersion {
        self.peer_legacy
    }

    /// The peer's release, such as `0.3.17`; `unknown` when it named none.
    pub fn peer_build(&self) -> &str {
        &self.peer_build
    }

    /// What the peer says about this side's version: current, or deprecated. A peer from a
    /// release before statuses says nothing, which reads as current.
    pub fn status(&self) -> ProtocolStatus {
        self.status
    }

    /// When a deprecated version stops working, in milliseconds since the Unix epoch.
    pub fn sunset_at_ms(&self) -> Option<i64> {
        self.sunset_at_ms
    }

    /// The lowest protocol version the peer accepts from this side's role, when it sets one.
    pub fn minimum_version(&self) -> Option<&str> {
        self.minimum_version.as_deref()
    }

    /// The release the peer says to install, when it names one.
    pub fn upgrade_to(&self) -> Option<&str> {
        self.upgrade_to.as_deref()
    }

    /// One line for a person when the peer deprecates this side's version, such as `This CLI
    /// speaks SuperTag protocol 0.1.0, which the Gateway at https://example.com deprecates: it
    /// stops working on 2027-01-31. Install SuperTag 0.4.0.`
    pub fn deprecation(&self) -> Option<String> {
        if self.status != ProtocolStatus::Deprecated {
            return None;
        }
        let peer = role_name(self.peer);
        let at = self
            .endpoint
            .as_deref()
            .map(|endpoint| format!(" at {endpoint}"))
            .unwrap_or_default();
        let ours = self.local_protocol.map_or_else(
            || format!("legacy protocol {}", self.local_legacy),
            |protocol| format!("protocol {protocol}"),
        );
        let when = self.sunset_at_ms.map_or_else(
            || ": it may stop working in a later release".to_owned(),
            |ms| format!(": it stops working on {}", utc_date(ms)),
        );
        let fix = self.upgrade_to.as_deref().map_or_else(
            || format!("Upgrade {}.", lowercase_first(&self.subject)),
            |release| format!("Install {release}."),
        );
        Some(format!(
            "{} speaks SuperTag {ours}, which the {peer}{at} deprecates{when}. {fix}",
            self.subject
        ))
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

    /// Refuses a call that was added in legacy `minor` of this legacy major when either side is
    /// older. Only a release before protocol versions can be older: every later one serves
    /// every legacy minor. `what` names the caller in the error, such as `this command`. Check
    /// it before a call an older peer would answer `UNIMPLEMENTED`, or before relying on a
    /// field it would ignore.
    pub fn require_minor(&self, minor: u32, what: &str) -> Result<(), MinorRequired> {
        if self.legacy.minor >= minor {
            return Ok(());
        }
        let peer = role_name(self.peer);
        let at = self
            .endpoint
            .as_deref()
            .map(|endpoint| format!(" at {endpoint}"))
            .unwrap_or_default();
        let fix = match (
            self.local_legacy.minor < minor,
            self.peer_legacy.minor < minor,
        ) {
            (true, true) => "Upgrade both.".to_owned(),
            (true, false) => format!("Upgrade {}.", lowercase_first(&self.subject)),
            (false, _) => format!("Upgrade the {peer}."),
        };
        let spoken = |protocol: Option<Version>, legacy: LegacyVersion| {
            protocol.map_or_else(
                || format!("legacy protocol {legacy}"),
                |protocol| format!("protocol {protocol}"),
            )
        };
        Err(MinorRequired(format!(
            "{} (SuperTag {}) speaks SuperTag {}, but the {peer}{at} runs SuperTag {} ({}), and {what} needs legacy protocol {}.{minor}. {fix}",
            self.subject,
            build_version(),
            spoken(self.local_protocol, self.local_legacy),
            self.peer_build,
            spoken(self.peer_protocol, self.peer_legacy),
            self.legacy.major,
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
    negotiate_with(channel, role, &[expected], &Spoken::current()).await
}

/// Only for tests that need to connect as a peer from another legacy protocol epoch, before
/// protocol versions.
#[doc(hidden)]
pub async fn negotiate_versions(
    channel: Channel,
    role: ServiceRole,
    expected: ServiceRole,
    local: &[u32],
) -> Result<Negotiated, NegotiationError> {
    negotiate_with(channel, role, &[expected], &Spoken::legacy(local, None)).await
}

/// Only for tests that need to connect as a peer on another protocol version.
#[doc(hidden)]
pub async fn negotiate_as(
    channel: Channel,
    role: ServiceRole,
    expected: ServiceRole,
    offer: &Spoken,
) -> Result<Negotiated, NegotiationError> {
    negotiate_with(channel, role, &[expected], offer).await
}

/// Negotiates as `role` with a peer that must answer as one of `expected_roles`, the first of
/// which names the peer in errors.
async fn negotiate_with(
    channel: Channel,
    role: ServiceRole,
    expected_roles: &[ServiceRole],
    offer: &Spoken,
) -> Result<Negotiated, NegotiationError> {
    let local = &offer.legacy;
    let expected = expected_roles[0];
    let local_name = role_name(role);
    let expected_name = role_name(expected);
    let mut request = Request::new(NegotiateProtocolRequest {
        role: role as i32,
        protocol_versions: local.clone(),
        build_version: build_version().into(),
        protocol_minor: offer.legacy_minor.unwrap_or(0),
        protocol: offer
            .protocol
            .map(|protocol| protocol.to_string())
            .unwrap_or_default(),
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
        if peer_role == ServiceRole::ControlPlane && expected_roles.contains(&ServiceRole::Gateway)
        {
            return Err(NegotiationError::ReachedControlPlane(ReachedControlPlane {
                local: role,
                endpoint: None,
            }));
        }
        return Err(NegotiationError::Incompatible(format!(
            "this {local_name} expected a SuperTag {expected_name} but reached a {}",
            role_name(peer_role)
        )));
    }
    let peer_protocol = Version::parse(&response.protocol);
    let units_differ = matches!(
        (offer.protocol, peer_protocol),
        (Some(ours), Some(theirs)) if !ours.compatible(&theirs)
    );
    if units_differ
        || !local.contains(&response.protocol_version)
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
        mismatch.peer_release = Some((
            printable(&response.build_version),
            Spoken {
                protocol: peer_protocol,
                legacy: peer_versions,
                legacy_minor: None,
            },
        ));
        return Err(NegotiationError::Mismatch(mismatch));
    }
    let minimum_version = printable_text(&response.minimum_version);
    let upgrade_to = printable_text(&response.upgrade_to);
    let status = match response.status() {
        ProtocolStatus::Unspecified | ProtocolStatus::Current => ProtocolStatus::Current,
        ProtocolStatus::Deprecated => ProtocolStatus::Deprecated,
        ProtocolStatus::Unsupported => {
            let install = upgrade_to
                .as_deref()
                .map(|release| format!(": install {release}"))
                .unwrap_or_default();
            return Err(NegotiationError::Incompatible(format!(
                "the SuperTag {expected_name} no longer accepts this {local_name}'s protocol {}: it needs protocol {} or later; upgrade this {local_name}{install}",
                offer
                    .protocol
                    .map_or_else(|| "version".to_owned(), |protocol| protocol.to_string()),
                minimum_version.as_deref().unwrap_or("unknown"),
            )));
        }
    };
    let major = response.protocol_version;
    let local_minor = offer.legacy_minor.unwrap_or(0);
    Ok(Negotiated {
        legacy: LegacyVersion {
            major,
            minor: local_minor.min(response.protocol_minor),
        },
        peer: peer_role,
        peer_legacy: LegacyVersion {
            major,
            minor: response.protocol_minor,
        },
        peer_build: printable(&response.build_version),
        local_legacy: LegacyVersion {
            major,
            minor: local_minor,
        },
        local_protocol: offer.protocol,
        peer_protocol,
        status,
        sunset_at_ms: response
            .sunset_at_ms
            .filter(|_| status == ProtocolStatus::Deprecated),
        minimum_version,
        upgrade_to,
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
        *LEGACY_PROTOCOL_VERSIONS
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
    Ok(bind(channel, negotiated.legacy().major))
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
    let negotiated = negotiate_with(channel.clone(), role, expected, &Spoken::current()).await?;
    Ok((bind(channel, negotiated.legacy().major), negotiated))
}

/// Refuses every call that does not name a protocol version this service
/// speaks, except negotiation itself and the standard health service. Apply it
/// to a whole server with `Server::builder().layer(fence(..))`.
pub fn fence(role: ServiceRole) -> ProtocolFence {
    ProtocolFence {
        role,
        versions: LEGACY_PROTOCOL_VERSIONS,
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

    fn request(role: ServiceRole, versions: Vec<u32>, protocol: &str) -> NegotiateProtocolRequest {
        NegotiateProtocolRequest {
            role: role as i32,
            protocol_versions: versions,
            build_version: "0.1.0\u{1b}[31m".into(),
            protocol_minor: 0,
            protocol: protocol.into(),
        }
    }

    #[test]
    fn versions_read_show_and_group_into_units() {
        assert_eq!(Version::parse("0.1.0"), Some(Version::new(0, 1, 0)));
        assert_eq!(Version::parse("12.0.3"), Some(Version::new(12, 0, 3)));
        for invalid in [
            "", "0.1", "0.1.0.0", "01.1.0", "0.1.x", "0..1", "-1.0.0", " 0.1.0",
        ] {
            assert_eq!(Version::parse(invalid), None, "{invalid}");
        }
        assert_eq!(
            PROTOCOL
                .to_string()
                .parse::<String>()
                .ok()
                .and_then(|text| Version::parse(&text)),
            Some(PROTOCOL)
        );
        // Before 1.0.0, 0.MINOR is the unit; from 1.0.0, MAJOR.
        assert!(Version::new(0, 1, 0).compatible(&Version::new(0, 1, 7)));
        assert!(!Version::new(0, 1, 9).compatible(&Version::new(0, 2, 0)));
        assert!(Version::new(1, 0, 0).compatible(&Version::new(1, 4, 2)));
        assert!(!Version::new(1, 4, 2).compatible(&Version::new(2, 0, 0)));
        assert!(!Version::new(0, 9, 0).compatible(&Version::new(1, 0, 0)));
    }

    #[test]
    fn selects_the_highest_shared_version_and_names_both_sides_on_mismatch() {
        assert_eq!(select_version(&[2, 3], &[1, 2, 3]), Some(3));
        assert_eq!(select_version(&[3], &[2]), None);
        let gateway = Negotiator::new(ServiceRole::Gateway, &[ServiceRole::WorkerHost]);
        let current = PROTOCOL.to_string();
        let accepted = gateway
            .answer(&request(
                ServiceRole::WorkerHost,
                vec![2, 3, 4, 5, 6, 7, LEGACY_PROTOCOL_MAJOR],
                &current,
            ))
            .unwrap();
        assert_eq!(accepted.protocol_version, LEGACY_PROTOCOL_MAJOR);
        assert_eq!(accepted.protocol_minor, LEGACY_PROTOCOL_MINOR);
        assert_eq!(accepted.protocol, current);
        assert_eq!(accepted.status(), ProtocolStatus::Current);
        assert_eq!(accepted.sunset_at_ms, None);
        assert_eq!(accepted.minimum_version, "");
        assert_eq!(accepted.role, ServiceRole::Gateway as i32);
        let refused = gateway
            .answer(&request(ServiceRole::WorkerHost, vec![2], ""))
            .unwrap_err();
        assert_eq!(refused.code(), Code::FailedPrecondition);
        assert_eq!(
            refused.message(),
            format!(
                "incompatible SuperTag protocol: this Gateway (SuperTag {}) speaks protocol versions [{LEGACY_PROTOCOL_MAJOR}] (protocol {PROTOCOL}), but the connecting Worker Host (SuperTag 0.1.0[31m) offered [2]; upgrade the connecting Worker Host",
                build_version()
            ),
        );
        let newer = gateway
            .answer(&request(
                ServiceRole::WorkerHost,
                vec![LEGACY_PROTOCOL_MAJOR + 1],
                "",
            ))
            .unwrap_err();
        assert!(
            newer.message().ends_with("; upgrade this Gateway"),
            "{}",
            newer.message()
        );
        let wrong = gateway
            .answer(&request(ServiceRole::ControlPlane, vec![3], ""))
            .unwrap_err();
        assert_eq!(wrong.code(), Code::PermissionDenied);
        assert_eq!(
            wrong.message(),
            "a Control Plane cannot connect directly to the SuperTag Gateway"
        );
        assert_eq!(
            gateway
                .answer(&request(ServiceRole::WorkerHost, vec![3; 33], ""))
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
        assert_eq!(
            gateway
                .answer(&request(
                    ServiceRole::WorkerHost,
                    vec![LEGACY_PROTOCOL_MAJOR],
                    "8.8"
                ))
                .unwrap_err()
                .code(),
            Code::InvalidArgument
        );
    }

    #[test]
    fn a_peer_in_another_unit_is_refused_even_on_the_same_legacy_major() {
        let plane = Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::Client]);
        let next = Version::new(PROTOCOL.major, PROTOCOL.minor + 1, 0);
        let refused = plane
            .answer(&request(
                ServiceRole::Client,
                vec![LEGACY_PROTOCOL_MAJOR],
                &next.to_string(),
            ))
            .unwrap_err();
        assert_eq!(refused.code(), Code::FailedPrecondition);
        assert!(
            refused.message().ends_with("; upgrade this Control Plane"),
            "{}",
            refused.message()
        );
        assert!(
            refused.message().contains(&format!(", protocol {next})")),
            "{}",
            refused.message()
        );
        // A later patch in the same unit connects, and reads this service's own version.
        let patched = Version::new(PROTOCOL.major, PROTOCOL.minor, PROTOCOL.patch + 3);
        let accepted = plane
            .answer(&request(
                ServiceRole::Client,
                vec![LEGACY_PROTOCOL_MAJOR],
                &patched.to_string(),
            ))
            .unwrap();
        assert_eq!(accepted.protocol, PROTOCOL.to_string());
    }

    #[test]
    fn a_minimum_refuses_older_peers_and_a_deprecation_warns_them() {
        let next = Version::new(PROTOCOL.major, PROTOCOL.minor, PROTOCOL.patch + 1);
        let policy = VersionPolicy {
            minimum: Some(next),
            deprecated_below: None,
            sunset_at_ms: None,
            upgrade_to: Some("SuperTag 9.9.9\u{7}".into()),
        };
        assert_eq!(policy.status(Some(PROTOCOL)), ProtocolStatus::Unsupported);
        assert_eq!(policy.status(None), ProtocolStatus::Unsupported);
        assert_eq!(policy.status(Some(next)), ProtocolStatus::Current);
        let plane = Negotiator::new(
            ServiceRole::ControlPlane,
            &[ServiceRole::Client, ServiceRole::WorkerHost],
        )
        .with_policy(ServiceRole::Client, policy);
        let current = PROTOCOL.to_string();
        let refused = plane
            .answer(&request(
                ServiceRole::Client,
                vec![LEGACY_PROTOCOL_MAJOR],
                &current,
            ))
            .unwrap_err();
        assert_eq!(refused.code(), Code::FailedPrecondition);
        assert_eq!(
            refused.message(),
            format!(
                "unsupported SuperTag protocol: this Control Plane (SuperTag {}) accepts protocol {next} or later from operator clients, but the connecting operator client (SuperTag 0.1.0[31m) speaks protocol {PROTOCOL}; upgrade the connecting operator client: install SuperTag 9.9.9",
                build_version()
            )
        );
        // The policy names one role; others stay current.
        let host = plane
            .answer(&request(
                ServiceRole::WorkerHost,
                vec![LEGACY_PROTOCOL_MAJOR],
                &current,
            ))
            .unwrap();
        assert_eq!(host.status(), ProtocolStatus::Current);
        assert_eq!(host.minimum_version, "");

        let sunset = 1_800_000_000_000;
        let deprecating = Negotiator::new(ServiceRole::Gateway, &[ServiceRole::Client])
            .with_policy(
                ServiceRole::Client,
                VersionPolicy {
                    minimum: Some(PROTOCOL),
                    deprecated_below: Some(next),
                    sunset_at_ms: Some(sunset),
                    upgrade_to: Some("SuperTag 9.9.9".into()),
                },
            );
        let answer = deprecating
            .answer(&request(
                ServiceRole::Client,
                vec![LEGACY_PROTOCOL_MAJOR],
                &current,
            ))
            .unwrap();
        assert_eq!(answer.status(), ProtocolStatus::Deprecated);
        assert_eq!(answer.sunset_at_ms, Some(sunset));
        assert_eq!(answer.minimum_version, current);
        assert_eq!(answer.upgrade_to, "SuperTag 9.9.9");
        // A release before protocol versions is below the minimum.
        assert!(
            deprecating
                .answer(&request(
                    ServiceRole::Client,
                    vec![LEGACY_PROTOCOL_MAJOR],
                    ""
                ))
                .unwrap_err()
                .message()
                .contains("speaks a release before protocol versions")
        );
        let current_answer = deprecating
            .answer(&request(
                ServiceRole::Client,
                vec![LEGACY_PROTOCOL_MAJOR],
                &next.to_string(),
            ))
            .unwrap();
        assert_eq!(current_answer.status(), ProtocolStatus::Current);
        assert_eq!(current_answer.sunset_at_ms, None);
        assert_eq!(current_answer.upgrade_to, "");
    }

    #[test]
    fn a_deprecation_reads_as_one_line_with_its_date_and_release() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(1_800_000_000_000), "2027-01-15");
        assert_eq!(utc_date(951_782_400_000), "2000-02-29");
        let mut agreed = negotiated(LEGACY_PROTOCOL_MINOR, LEGACY_PROTOCOL_MINOR)
            .speaking_as("This CLI")
            .at("https://supertag.example.com/gateway/");
        agreed.local_protocol = Some(PROTOCOL);
        agreed.peer_protocol = Some(PROTOCOL);
        assert_eq!(agreed.deprecation(), None);
        agreed.status = ProtocolStatus::Deprecated;
        agreed.sunset_at_ms = Some(1_800_000_000_000);
        agreed.upgrade_to = Some("SuperTag 9.9.9".into());
        assert_eq!(
            agreed.deprecation().unwrap(),
            format!(
                "This CLI speaks SuperTag protocol {PROTOCOL}, which the Control Plane at https://supertag.example.com/gateway deprecates: it stops working on 2027-01-15. Install SuperTag 9.9.9."
            )
        );
        agreed.sunset_at_ms = None;
        agreed.upgrade_to = None;
        assert!(
            agreed
                .deprecation()
                .unwrap()
                .ends_with("deprecates: it may stop working in a later release. Upgrade this CLI.")
        );
    }

    #[test]
    fn reaching_a_control_plane_for_a_gateway_names_the_gateway_address() {
        let reached = NegotiationError::ReachedControlPlane(ReachedControlPlane {
            local: ServiceRole::Client,
            endpoint: None,
        })
        .at("https://supertag.example.com/");
        assert_eq!(
            reached.to_string(),
            "https://supertag.example.com is the SuperTag Control Plane's address, but this operator client needs a Gateway. Clients connect to the deployment's Gateway, typically the same URL plus /gateway: https://supertag.example.com/gateway"
        );
    }

    /// The exact refusal a SuperTag 0.3.0 Control Plane (protocol 2) sends this release.
    const RELEASED_0_3_0_REFUSAL: &str = "incompatible SuperTag protocol: this Control Plane (SuperTag 0.3.0) speaks protocol versions [2], but the connecting operator client (SuperTag 0.3.1) offered [3]; run the same SuperTag release on both services";

    /// A release before minors existed, speaking legacy protocol 3.
    fn old() -> Spoken {
        Spoken::legacy(&[3], None)
    }

    #[test]
    fn a_mismatch_names_both_releases_where_the_peer_runs_and_the_fix() {
        let older = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::Client,
            ServiceRole::ControlPlane,
            &old(),
            RELEASED_0_3_0_REFUSAL,
        ));
        let NegotiationError::Mismatch(parsed) = &older else {
            unreachable!()
        };
        assert_eq!(parsed.peer_build(), Some("0.3.0"));
        assert_eq!(parsed.peer_spoken(), Some(&Spoken::legacy(&[2], None)));
        assert_eq!(
            older
                .speaking_as("This app")
                .at("http://127.0.0.1:3434")
                .to_string(),
            "This app speaks SuperTag legacy protocol 3, but the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.3.0 (legacy protocol 2). Upgrade the Control Plane."
        );
        let newer = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::WorkerHost,
            ServiceRole::ControlPlane,
            &old(),
            "incompatible SuperTag protocol: this Control Plane (SuperTag 0.5.0) speaks protocol versions [4, 5], but ...",
        ));
        assert_eq!(
            newer.to_string(),
            "This Worker Host speaks SuperTag legacy protocol 3, but the Control Plane runs SuperTag 0.5.0 (legacy protocols 4, 5). Upgrade this Worker Host."
        );
        let unnamed = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::Client,
            ServiceRole::ControlPlane,
            &old(),
            "incompatible SuperTag protocol: no\u{7}pe.",
        ));
        assert_eq!(
            unnamed.speaking_as("This CLI").to_string(),
            "This CLI speaks SuperTag legacy protocol 3, but the Control Plane refused it: incompatible SuperTag protocol: nope. Run the same SuperTag release on both."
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
                protocol: String::new(),
            })
            .unwrap_err();
        assert_eq!(
            parse_refusal(refused.message()),
            Some((
                build_version().to_owned(),
                Spoken {
                    protocol: Some(PROTOCOL),
                    legacy: LEGACY_PROTOCOL_VERSIONS.to_vec(),
                    legacy_minor: None,
                }
            ))
        );
        assert_eq!(parse_refusal("speaks protocol versions [x]"), None);
    }

    #[test]
    fn this_build_names_its_version_and_a_peer_in_another_unit_by_its_own() {
        assert_eq!(
            Spoken::current().to_string(),
            format!("protocol {PROTOCOL}")
        );
        let next = Version::new(PROTOCOL.major, PROTOCOL.minor + 1, 0);
        let mismatch = NegotiationError::Mismatch(VersionMismatch::from_refusal(
            ServiceRole::Client,
            ServiceRole::ControlPlane,
            &Spoken::current(),
            &format!(
                "incompatible SuperTag protocol: this Control Plane (SuperTag 0.9.0) speaks protocol versions [{}] (protocol {next}), but ...",
                LEGACY_PROTOCOL_MAJOR + 1
            ),
        ));
        assert_eq!(
            mismatch
                .speaking_as("This CLI")
                .at("http://127.0.0.1:3434/")
                .to_string(),
            format!(
                "This CLI speaks SuperTag protocol {PROTOCOL}, but the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.9.0 (protocol {next}). Upgrade this CLI."
            )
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

    /// `NegotiateProtocolResponse` as SuperTag 0.3.32 declares it: legacy minors, no protocol
    /// version or status.
    #[derive(Clone, PartialEq, prost::Message)]
    struct Released0332Response {
        #[prost(enumeration = "ServiceRole", tag = "1")]
        role: i32,
        #[prost(uint32, tag = "2")]
        protocol_version: u32,
        #[prost(uint32, repeated, tag = "3")]
        protocol_versions: Vec<u32>,
        #[prost(string, tag = "4")]
        build_version: String,
        #[prost(uint32, tag = "5")]
        protocol_minor: u32,
    }

    /// What `sender` puts on the wire, as `Receiver` reads it.
    fn over_the_wire<Receiver: prost::Message + Default>(sender: &impl prost::Message) -> Receiver {
        Receiver::decode(sender.encode_to_vec().as_slice()).expect("decode")
    }

    #[test]
    fn a_0_3_17_client_is_refused_and_a_legacy_request_in_this_unit_reads_the_answer() {
        // The bytes a 0.3.17 Worker Host sends: legacy major 8 and no minor or version. Its
        // unit ended with protocol 0.1, so this build refuses it and says which side to upgrade.
        let request: NegotiateProtocolRequest = over_the_wire(&Released0317Request {
            role: ServiceRole::WorkerHost as i32,
            protocol_versions: vec![8],
            build_version: "0.3.17".into(),
        });
        assert_eq!(request.protocol_minor, 0);
        assert_eq!(request.protocol, "");
        let negotiator = Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::WorkerHost]);
        let refused = negotiator.answer(&request).unwrap_err();
        assert!(
            refused
                .message()
                .ends_with("; upgrade the connecting Worker Host"),
            "{}",
            refused.message()
        );
        // A request of the same shape that names this unit's legacy major is answered.
        let request: NegotiateProtocolRequest = over_the_wire(&Released0317Request {
            role: ServiceRole::WorkerHost as i32,
            protocol_versions: vec![LEGACY_PROTOCOL_MAJOR],
            build_version: "0.3.17".into(),
        });
        let answer = negotiator
            .answer(&request)
            .expect("this build accepts a legacy request in its unit");
        assert_eq!(answer.protocol_minor, LEGACY_PROTOCOL_MINOR);
        // A reader of the 0.3.17 shape skips the fields it does not know and accepts the answer
        // as it checks it: the selected version is its own and is one the answering service lists.
        let read: Released0317Response = over_the_wire(&answer);
        assert_eq!(
            read,
            Released0317Response {
                role: ServiceRole::ControlPlane as i32,
                protocol_version: LEGACY_PROTOCOL_MAJOR,
                protocol_versions: vec![LEGACY_PROTOCOL_MAJOR],
                build_version: build_version().into(),
            }
        );
        // A reader of the 0.3.32 shape also reads the frozen legacy minor.
        let read: Released0332Response = over_the_wire(&answer);
        assert_eq!(read.protocol_minor, LEGACY_PROTOCOL_MINOR);
    }

    #[test]
    fn this_build_offers_an_older_server_what_it_reads_and_reads_its_answer() {
        // What this build sends, as a 0.3.17 service reads it.
        let read: Released0317Request = over_the_wire(&NegotiateProtocolRequest {
            role: ServiceRole::Client as i32,
            protocol_versions: LEGACY_PROTOCOL_VERSIONS.to_vec(),
            build_version: build_version().into(),
            protocol_minor: LEGACY_PROTOCOL_MINOR,
            protocol: PROTOCOL.to_string(),
        });
        assert_eq!(read.protocol_versions, vec![LEGACY_PROTOCOL_MAJOR]);
        assert_eq!(read.role, ServiceRole::Client as i32);
        // The bytes a 0.3.32 Control Plane answers with: no version or status, which read as a
        // release before protocol versions whose answer is current.
        let answer: NegotiateProtocolResponse = over_the_wire(&Released0332Response {
            role: ServiceRole::ControlPlane as i32,
            protocol_version: 8,
            protocol_versions: vec![8],
            build_version: "0.3.32".into(),
            protocol_minor: 8,
        });
        assert_eq!(answer.protocol, "");
        assert_eq!(answer.status(), ProtocolStatus::Unspecified);
        assert_eq!(answer.sunset_at_ms, None);
        assert_eq!(answer.minimum_version, "");
    }

    fn negotiated(local_minor: u32, peer_minor: u32) -> Negotiated {
        Negotiated {
            legacy: LegacyVersion {
                major: 8,
                minor: local_minor.min(peer_minor),
            },
            peer: ServiceRole::ControlPlane,
            peer_legacy: LegacyVersion {
                major: 8,
                minor: peer_minor,
            },
            peer_build: "0.3.17".into(),
            local_legacy: LegacyVersion {
                major: 8,
                minor: local_minor,
            },
            local_protocol: None,
            peer_protocol: None,
            status: ProtocolStatus::Current,
            sunset_at_ms: None,
            minimum_version: None,
            upgrade_to: None,
            subject: "This operator client".into(),
            endpoint: None,
        }
    }

    #[test]
    fn the_agreed_version_is_the_lower_of_the_two() {
        let mut agreed = negotiated(LEGACY_PROTOCOL_MINOR, LEGACY_PROTOCOL_MINOR);
        assert_eq!(agreed.protocol(), None);
        agreed.local_protocol = Some(Version::new(0, 1, 4));
        assert_eq!(agreed.protocol(), None);
        agreed.peer_protocol = Some(Version::new(0, 1, 2));
        assert_eq!(agreed.protocol(), Some(Version::new(0, 1, 2)));
    }

    #[test]
    fn a_call_that_needs_a_newer_minor_names_both_sides_and_which_to_upgrade() {
        let agreed = negotiated(2, 1);
        assert_eq!(agreed.legacy().to_string(), "8.1");
        assert_eq!(agreed.peer_legacy().to_string(), "8.1");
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
                "This CLI (SuperTag {build}) speaks SuperTag legacy protocol 8.2, but the Control Plane at http://127.0.0.1:3434 runs SuperTag 0.3.17 (legacy protocol 8.1), and this command needs legacy protocol 8.2. Upgrade the Control Plane."
            )
        );
        assert_eq!(
            negotiated(1, 3)
                .require_minor(2, "watching Schedules")
                .unwrap_err()
                .to_string(),
            format!(
                "This operator client (SuperTag {build}) speaks SuperTag legacy protocol 8.1, but the Control Plane runs SuperTag 0.3.17 (legacy protocol 8.3), and watching Schedules needs legacy protocol 8.2. Upgrade this operator client."
            )
        );
        assert!(
            negotiated(1, 0)
                .require_minor(2, "this command")
                .unwrap_err()
                .to_string()
                .ends_with("needs legacy protocol 8.2. Upgrade both.")
        );
        // This build serves every legacy minor, so only a peer before protocol versions fails.
        let mut current = negotiated(LEGACY_PROTOCOL_MINOR, 1);
        current.local_protocol = Some(PROTOCOL);
        assert!(
            current
                .require_minor(2, "this command")
                .unwrap_err()
                .to_string()
                .contains(&format!("speaks SuperTag protocol {PROTOCOL}, but"))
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
        let operator = "/supertag.runtime.v2.Operator/GetRun";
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
        let current = LEGACY_PROTOCOL_MAJOR.to_string();
        assert!(
            fence
                .refusal(operator, &headers(Some(current.as_str())))
                .is_none()
        );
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
                &format!("incompatible SuperTag protocol: this Gateway (SuperTag {}) speaks protocol versions [{LEGACY_PROTOCOL_MAJOR}], but the call names protocol 2", build_version())
            ),
            "{}",
            old.message()
        );
        for invalid in ["02", "two", "", "4294967296"] {
            let refused = fence.refusal(operator, &headers(Some(invalid))).unwrap();
            assert!(refused.message().contains("invalid"), "{invalid}");
        }
        let mut repeated = headers(Some(current.as_str()));
        repeated.append(PROTOCOL_HEADER, "4".parse().unwrap());
        assert!(fence.refusal(operator, &repeated).is_some());
    }
}
