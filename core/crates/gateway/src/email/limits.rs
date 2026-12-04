//! Hourly limits on admitted mail, kept in the connector's state directory.
//!
//! Mail that marks itself automatic is ignored outright. An automatic sender that does not
//! mark itself would otherwise trade messages with the Tag without end, so each conversation
//! and each sender gets a fixed number of turns an hour. The limits are constants: they bound
//! a loop, and are not a way to meter people.
use anyhow::{Context, Result, ensure};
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
const WINDOW_SECONDS: u64 = 3600;

#[derive(Deserialize, Serialize)]
struct Admitted {
    at: u64,
    event: String,
    sender: String,
    thread: String,
}

pub(super) struct Limits(PathBuf);

impl Limits {
    /// Uses `admitted.json` inside a connector state directory that exists and is private.
    pub(super) fn open(state_directory: &Path) -> Self {
        Self(state_directory.join("admitted.json"))
    }

    fn load(&self) -> Result<Vec<Admitted>> {
        let file = match File::open(&self.0) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).context("open the email admission record"),
        };
        let mut bytes = Vec::new();
        file.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 4 * 1024 * 1024,
            "the email admission record is too large"
        );
        serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid email admission record"))
    }

    /// Whether the message `event` may be admitted at `now`, in seconds since the epoch, and
    /// counts it when it may. An event already counted is allowed again without counting
    /// twice, so offering a message again after a crash or an outage costs nothing.
    pub(super) fn admit(&self, now: u64, event: &str, sender: &str, thread: &str) -> Result<bool> {
        let mut admitted = self.load()?;
        admitted.retain(|entry| entry.at.saturating_add(WINDOW_SECONDS) > now);
        if admitted.iter().any(|entry| entry.event == event) {
            return Ok(true);
        }
        if admitted.iter().filter(|e| e.thread == thread).count() >= PER_THREAD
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
