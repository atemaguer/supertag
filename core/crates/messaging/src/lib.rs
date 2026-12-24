//! SuperTag's messages: conversations, who is in them, what was said in which order, and which
//! recipient has which message.
//!
//! This crate owns the tables in [`TABLES`]: it alone writes them, and the Control Plane, which
//! links it, joins them only to read. It holds no policy. Its callers decide who may send, read or
//! wake whom, and pass the transaction their decision was made in, so a message is accepted, or a
//! delivery acknowledged, under the authority that was checked for it.
//!
//! - [`direct_conversation_in`] and its neighbors keep conversations, membership, cursors and
//!   messages. A
//!   conversation numbers its own messages (`seq`) in the inserting transaction, so writers to
//!   different conversations never wait on a shared counter.
//! - [`deliveries`] keeps one row for each recipient of a message, numbered in the order the
//!   recipient was sent them, and says whether it was delivered and read.
//! - [`operation_in`] and [`record_operation_in`] make a repeated send return the first send's message.
//! - [`asks`] remembers which Session waits for the reply to a message.
//! - [`artifacts`] keeps the artifacts a message refers to.
//! - [`digest`] renders a Team channel's unread posts.
//!
//! "direct" and "channel" are storage kinds only. Users and Tags see a direct conversation
//! between Tags as the Mailbox, and a Team's channel as its Workstream.
//!
//! The migrations that create the tables are the Control Plane's, since one database holds both.

pub mod artifacts;
pub mod asks;
pub mod deliveries;
pub mod digest;
mod store;

pub use store::*;

/// The tables this crate owns. Nothing else inserts into, updates, or deletes from them.
pub const TABLES: [&str; 8] = [
    "supertag_v2_conversations",
    "supertag_v2_conversation_members",
    "supertag_v2_messages",
    "supertag_v2_message_addressees",
    "supertag_v2_message_inboxes",
    "supertag_v2_message_operations",
    "supertag_v2_message_asks",
    "supertag_v2_message_artifacts",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    InvalidArgument(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("storage operation failed")]
    Storage(#[from] sqlx::Error),
    #[error("stored data is invalid")]
    Data(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidArgument(message.into())
}

/// An ID other rows name: 1 to 256 bytes without control characters.
pub(crate) fn name(kind: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(invalid(format!(
            "{kind} must contain 1–256 bytes without control characters"
        )));
    }
    Ok(())
}
