//! Hourly limits on admitted mail, kept in the connector's state directory.
//!
//! Mail that marks itself automatic is ignored outright. An automatic sender that does not
//! mark itself would otherwise trade messages with the Tag without end, so each conversation
//! and each sender gets a fixed number of turns an hour. The limits are constants: they bound
//! a loop, and are not a way to meter people.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// Messages one conversation may have admitted within an hour.
pub(super) const PER_THREAD: usize = 10;
/// Messages one sender may have admitted within an hour, over all conversations.
pub(super) const PER_SENDER: usize = 30;
/// Messages the whole mailbox may have admitted within an hour. It also bounds the record.
pub(super) const PER_MAILBOX: usize = 300;
const WINDOW_SECONDS: u64 = 3600;

#[derive(Deserialize, Serialize)]
struct Admitted {
    at: u64,
    event: String,
    sender: String,
    thread: String,
}

/// The record's path, and the connector account that log lines name.
pub(super) struct Limits(PathBuf, String);

impl Limits {
    /// Uses `admitted.json` inside a connector state directory that exists and is private.
    pub(super) fn open(state_directory: &Path, account: &str) -> Self {
        Self(state_directory.join("admitted.json"), account.to_owned())
    }

    /// The record, or `None` when the file is not one this code wrote: too large, or not
    /// the expected JSON. Writes are atomic, so that takes damage from outside.
    fn load(&self) -> Result<Option<Vec<Admitted>>> {
        let file = match File::open(&self.0) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Some(Vec::new()));
            }
            Err(error) => return Err(error).context("open the email admission record"),
        };
        let mut bytes = Vec::new();
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 1024 * 1024 {
            return Ok(None);
        }
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// Whether the message `event` may be admitted at `now`, in seconds since the epoch, and
    /// counts it when it may. An event already counted is allowed again without counting
    /// twice, so offering a message again after a crash or an outage costs nothing.
    pub(super) fn admit(&self, now: u64, event: &str, sender: &str, thread: &str) -> Result<bool> {
        // A damaged record must not stop the mailbox for good, so it is replaced by a new,
        // empty one: the limits start again, which costs at most one more hour's allowance.
        let mut admitted = self.load()?.unwrap_or_else(|| {
            super::log(
                &self.1,
                "the email admission record was unreadable and starts again",
            );
            Vec::new()
        });
        // An entry from the future, left by a clock that jumped ahead and came back, would
        // otherwise outlive its hour.
        admitted.retain(|entry| entry.at <= now && entry.at.saturating_add(WINDOW_SECONDS) > now);
        if admitted.iter().any(|entry| entry.event == event) {
            return Ok(true);
        }
        if admitted.len() >= PER_MAILBOX
            || admitted.iter().filter(|e| e.thread == thread).count() >= PER_THREAD
            || admitted.iter().filter(|e| e.sender == sender).count() >= PER_SENDER
        {
            return Ok(false);
        }
        admitted.push(Admitted {
            at: now,
            event: event.to_owned(),
            sender: sender.to_owned(),
            thread: thread.to_owned(),
        });
        let directory = self.0.parent().context("email state directory")?;
        let mut staged = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(staged.as_file_mut(), &admitted)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        staged.persist(&self.0)?;
        File::open(directory)?.sync_all()?;
        Ok(true)
    }
}
