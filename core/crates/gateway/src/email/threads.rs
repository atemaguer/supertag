//! What a reply needs to know about each email thread, kept in the connector's state directory.
//!
//! A reply the Control Plane hands back names only the mailbox and the thread. The recipient,
//! subject and message IDs come from here, written before the message that set them is
//! offered to the Control Plane. A reply whose thread has no record is never sent.
use super::message::valid_thread_key;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Read as _, Write as _},
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

/// The latest admitted message of one thread.
#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct Thread {
    /// The authenticated sender, and the reply's only recipient.
    pub(super) recipient: String,
    pub(super) subject: String,
    pub(super) message_id: Option<String>,
    pub(super) references: Vec<String>,
    /// The mailbox position of the message this record describes. A message at or before it
    /// never replaces the record, so reading an old message again cannot roll it back.
    pub(super) uid_validity: u32,
    pub(super) uid: u32,
}

pub(super) struct Threads(PathBuf);

impl Threads {
    /// Opens `threads/` inside a connector state directory that already exists and is private.
    pub(super) fn open(state_directory: &Path) -> Result<Self> {
        let directory = state_directory.join("threads");
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&directory)
            .context("create email thread state")?;
        Ok(Self(directory.canonicalize()?))
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        ensure!(valid_thread_key(key), "invalid email thread key");
        Ok(self.0.join(format!("{key}.json")))
    }

    /// Records the thread's latest message, unless the record already describes this message
    /// or a later one in the same mailbox generation. Either way a record is on disk, with its
    /// directory entry, on return.
    pub(super) fn save(&self, key: &str, thread: &Thread) -> Result<()> {
        let path = self.path(key)?;
        if let Ok(Some(current)) = self.load(key)
            && current.uid_validity == thread.uid_validity
            && current.uid >= thread.uid
        {
            return Ok(());
        }
        let mut staged = NamedTempFile::new_in(&self.0)?;
        serde_json::to_writer(staged.as_file_mut(), thread)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        staged.persist(path)?;
        File::open(&self.0)?.sync_all()?;
        Ok(())
    }

    pub(super) fn load(&self, key: &str) -> Result<Option<Thread>> {
        let file = match fs::File::open(self.path(key)?) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("open email thread state"),
        };
        let mut bytes = Vec::new();
        file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 64 * 1024, "email thread state is too large");
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| anyhow::anyhow!("invalid email thread state"))
    }
}
