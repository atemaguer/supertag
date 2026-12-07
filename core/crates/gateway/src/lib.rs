//! The Gateway: collaboration surfaces for SuperTag.
//!
//! A Gateway receives surface events (webhooks and outbound connections), normalizes them,
//! renders and delivers replies, and sends operator notifications. It holds the surface
//! credentials, from the environment or its credential vault, and calls the Connector, reply
//! progress, and operator notification RPCs on the Control Plane's public endpoint as
//! `gateway:NAME`.
//!
//! A Gateway is also the endpoint clients connect to: the desktop app, the CLI
//! and the SDKs. It forwards their calls to the Control Plane, which authorizes each one as its
//! caller ([`client_api`]). It forwards a running Task Attempt's data calls the same way, under
//! the Attempt credential they carry. Its own gRPC service is the operator's test notification. It
//! serves no Worker Host registration, claim, or lease call: Worklets connect to the Control Plane.

pub mod client_api;
mod delivery_journal;
pub mod email;
pub mod github;
pub mod lark;
pub mod linear;
pub mod microsoft_teams;
pub mod notifications;
pub mod operator_auth;
mod ownership;
pub mod slack;
pub mod surface_setup;
pub mod triggers;

/// Whether the Control Plane settled an event it will never admit: a redelivery of the same
/// event with other content, or malformed input. Retrying cannot change the answer, so the
/// Gateway acknowledges it to the provider and notes it, because it means a provider bug or
/// tampering. Refusals a person should hear about are already answered in the thread.
pub(crate) fn settled_without_admission(surface: &str, error: &tonic::Status) -> bool {
    let settled = matches!(
        error.code(),
        tonic::Code::AlreadyExists | tonic::Code::InvalidArgument
    );
    if settled {
        // The reason can echo provider input, so control characters are dropped before it
        // reaches the log.
        let reason: String = error
            .message()
            .chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect();
        // Standard error reaches only the Gateway log.
        // terminal-safe: control characters are removed above.
        eprintln!("{surface} event acknowledged without admission: {reason}");
    }
    settled
}

/// `text` without control characters, at most 300 of them, for the Gateway log.
pub(crate) fn sanitized(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(300).collect()
}
