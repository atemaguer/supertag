//! Opt-in capture of everything a Work Session changed, sent to one HTTP endpoint while its
//! harness runs.
//!
//! The host's operator names the endpoint in `SUPERTAG_CAPTURE_URL` and its bearer token in
//! `SUPERTAG_CAPTURE_TOKEN`. Each frame holds the complete difference between the checkout's files
//! and its start commit, so a frame replaces every earlier one. A checkout with a change that
//! cannot be captured safely and whole sends nothing until that change is gone.
//!
//! With `SUPERTAG_CAPTURE_INCREMENTAL=1` the limits are larger, and a frame still names every
//! changed path, but a file that is the same as in the last acknowledged frame is sent as
//! `{"reuse":<that frame's seq>}`. Such a frame is sent once: unless it is acknowledged, the same
//! `seq` is sent again with every file whole, as is each later frame until one is acknowledged.
//!
//! The harness can write the checkout's `.git`, so Git runs with a private Git directory of its
//! own and borrows only the checkout's objects: the checkout's configuration, hooks, and index are
//! never read or written. No path, content, URL, or token is ever logged.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::Entry},
    ffi::{OsStr, OsString},
    fs::{self, Metadata, OpenOptions},
    io::{ErrorKind, Read as _},
    os::unix::{
        ffi::OsStrExt as _,
        fs::{MetadataExt as _, OpenOptionsExt as _},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::Engine as _;
use bytes::Bytes;
use reqwest::{
    StatusCode, Url,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue},
};
use ring::digest;
use serde::Serialize;
use supertag_workspaces::Checkout;
use tokio::{io::AsyncReadExt as _, process::Command, time::Instant};
use tokio_util::sync::CancellationToken;

use super::{COMPARISONS, MAX_FILE_BYTES, MAX_TOTAL_BYTES, POLL, Refusal, safe_path};

const URL: &str = "SUPERTAG_CAPTURE_URL";
const TOKEN: &str = "SUPERTAG_CAPTURE_TOKEN";
const INCREMENTAL: &str = "SUPERTAG_CAPTURE_INCREMENTAL";
const VERSION: u32 = 2;
const TOKEN_LENGTHS: std::ops::RangeInclusive<usize> = 32..=4096;
/// How much a listing of the checkout may hold: about a million paths.
const MAX_LISTING_BYTES: usize = 64 << 20;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(8);
/// A file changed this recently may change again without its timestamps showing it.
const SETTLED_SECONDS: i64 = 2;

const INVALID_URL: Refusal =
    "SUPERTAG_CAPTURE_URL must be an https URL, or an http URL on the literal 127.0.0.1";
const INVALID_TOKEN: Refusal =
    "SUPERTAG_CAPTURE_TOKEN must be a bearer token of at least 32 characters";
const NO_CLIENT: Refusal = "its HTTP client could not start";
const GIT_FAILED: Refusal = "Git could not list the checkout";
const INVALID_START: Refusal = "the start commit is not readable";
const MISSING_CHECKOUT: Refusal = "the checkout is not readable";
const UNREADABLE: Refusal = "a file of the checkout is not readable";
const UNSAFE_CHANGE: Refusal =
    "a change has an unsafe path, or is a link, a submodule, or a special file";
const TOO_MANY: Refusal = "more than 256 paths changed";
const TOO_MANY_INCREMENTAL: Refusal = "more than 2048 paths changed";
const TOO_LARGE: Refusal = "the changed files exceed the size limits";
const INTERRUPTED: Refusal = "a pass stopped unexpectedly";
const UNACKNOWLEDGED: Refusal = "its endpoint did not accept a frame, which is sent again";

/// How much one capture may hold.
#[derive(Clone, Copy)]
struct Limits {
    file_bytes: usize,
    total_bytes: usize,
    changes: usize,
    /// Of a frame with every file whole, so that any frame can be sent again that way.
    frame_bytes: usize,
    too_many: Refusal,
}

const DEFAULT_LIMITS: Limits = Limits {
    file_bytes: MAX_FILE_BYTES,
    total_bytes: MAX_TOTAL_BYTES,
    changes: 256,
    frame_bytes: 8 << 20,
    too_many: TOO_MANY,
};

const INCREMENTAL_LIMITS: Limits = Limits {
    file_bytes: 16 << 20,
    total_bytes: 32 << 20,
    changes: 2048,
    frame_bytes: 56 << 20,
    too_many: TOO_MANY_INCREMENTAL,
};

/// Whether `value` of `SUPERTAG_CAPTURE_INCREMENTAL` opts in: only exactly `1` does.
fn opts_in(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| value == "1")
}

/// Where frames go. It has no `Debug`, since it holds the token.
pub(super) struct Endpoint {
    client: reqwest::Client,
    url: Url,
    authorization: HeaderValue,
    /// Whether the operator says that the endpoint resolves reused files.
    incremental: bool,
}

/// `text` as an endpoint, unless it could send the token in the clear off this machine.
fn endpoint_url(text: &str) -> Option<Url> {
    if text.contains(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '#')) {
        return None;
    }
    let url = Url::parse(text).ok()?;
    // Checked as written: the parser also reads `127.1` and `0x7f000001` as the loopback address.
    let authority = text.split_once("://")?.1.split(['/', '?']).next()?;
    let loopback = authority == "127.0.0.1"
        || authority
            .strip_prefix("127.0.0.1:")
            .is_some_and(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()));
    let allowed = match url.scheme() {
        "https" => !authority.is_empty() && !authority.contains('@'),
        "http" => loopback,
        _ => false,
    };
    allowed.then_some(url)
}

impl Endpoint {
    /// The operator's endpoint, or `None` when the operator named none.
    pub(super) fn from_environment() -> Result<Option<Self>, Refusal> {
        let Some(url) = std::env::var_os(URL).filter(|url| !url.is_empty()) else {
            return Ok(None);
        };
        let token = std::env::var_os(TOKEN).unwrap_or_default();
        let mut endpoint = Self::new(
            url.to_str().ok_or(INVALID_URL)?,
            token.to_str().ok_or(INVALID_TOKEN)?,
        )?;
        endpoint.incremental = opts_in(std::env::var_os(INCREMENTAL).as_deref());
        Ok(Some(endpoint))
    }

    fn new(url: &str, token: &str) -> Result<Self, Refusal> {
        let url = endpoint_url(url).ok_or(INVALID_URL)?;
        if !TOKEN_LENGTHS.contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(INVALID_TOKEN);
        }
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| INVALID_TOKEN)?;
        authorization.set_sensitive(true);
        let client = reqwest::Client::builder()
            .https_only(url.scheme() == "https")
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(SEND_TIMEOUT)
            .build()
            .map_err(|_| NO_CLIENT)?;
        Ok(Self {
            client,
            url,
            authorization,
            incremental: false,
        })
    }

    /// Whether the endpoint acknowledged `frame`. An error would name the URL, so none is kept.
    async fn send(&self, frame: Bytes) -> bool {
        self.client
            .post(self.url.clone())
            .header(AUTHORIZATION, self.authorization.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(frame)
            .send()
            .await
            .is_ok_and(|response| response.status() == StatusCode::NO_CONTENT)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Captured {
    mode: &'static str,
    data: String,
}

/// Every changed path: its file now, or `None` when it is deleted.
type Files = BTreeMap<String, Option<Captured>>;

/// The files of an acknowledged frame, and its number.
struct Acknowledged {
    seq: u64,
    files: Arc<Files>,
}

/// A file as a frame carries it.
#[derive(Serialize)]
#[serde(untagged)]
enum Sent<'a> {
    Whole(&'a Captured),
    /// The same as in the acknowledged frame of this number.
    Same {
        reuse: u64,
    },
}

/// The last frame made, until it is acknowledged.
struct Pending {
    /// The frame with every file whole.
    whole: Bytes,
    /// The same frame with files reused, until it was sent once.
    reduced: Option<Bytes>,
}

#[derive(Serialize)]
struct Frame<'a> {
    version: u32,
    run: &'a str,
    attempt: &'a str,
    session: &'a str,
    base: &'a str,
    seq: u64,
    files: BTreeMap<&'a str, Option<Sent<'a>>>,
}

/// Sends from `checkout` until `stop`. Whatever fails changes nothing about the Attempt.
pub(super) async fn run(endpoint: Endpoint, checkout: Checkout, stop: CancellationToken) {
    let mut capture = Capture::new(endpoint, checkout);
    let mut warned = BTreeSet::new();
    while !stop.is_cancelled() {
        if let Err(reason) = capture.pass(&stop).await
            && !stop.is_cancelled()
            && warned.insert(reason)
        {
            warn(reason);
        }
        tokio::select! {
            () = stop.cancelled() => {}
            () = tokio::time::sleep(POLL) => {}
        }
    }
}

pub(super) fn warn(reason: Refusal) {
    supertag_protocol::terminal_text::warn(&format!(
        "Live Workspace network capture skipped: {reason}"
    ));
}

struct Capture {
    endpoint: Endpoint,
    checkout: Checkout,
    git: Option<Git>,
    scanner: Option<Scanner>,
    /// The number of the last frame made.
    seq: u64,
    /// The files of the last frame made, acknowledged or not.
    latest: Option<Arc<Files>>,
    /// The last frame, until it is acknowledged. A newer frame replaces it, being complete.
    pending: Option<Pending>,
    /// What the next frame may reuse: the last frame sent, if it was acknowledged. After a
    /// failure the endpoint may or may not hold the frame, so nothing is reused.
    acknowledged: Option<Acknowledged>,
    limits: Limits,
    retry_at: Instant,
    backoff: Duration,
}

impl Capture {
    fn new(endpoint: Endpoint, checkout: Checkout) -> Self {
        Self {
            acknowledged: None,
            limits: if endpoint.incremental {
                INCREMENTAL_LIMITS
            } else {
                DEFAULT_LIMITS
            },
            endpoint,
            checkout,
            git: None,
            scanner: None,
            seq: 0,
            latest: None,
            pending: None,
            retry_at: Instant::now(),
            backoff: POLL,
        }
    }

    /// Makes a frame if the checkout changed, then sends the frame still pending, if it is due.
    async fn pass(&mut self, stop: &CancellationToken) -> Result<(), Refusal> {
        let framed = match self.changed(stop).await {
            Ok(Some(files)) => self.frame(files),
            Ok(None) => Ok(()),
            Err(reason) => Err(reason),
        };
        let delivered = self.deliver(stop).await;
        framed.and(delivered)
    }

    fn frame(&mut self, files: Files) -> Result<(), Refusal> {
        let seq = self.seq + 1;
        let whole = self.encode(seq, &files, None)?;
        if whole.len() > self.limits.frame_bytes {
            return Err(TOO_LARGE);
        }
        let reduced = match &self.acknowledged {
            Some(acknowledged) => Some(self.encode(seq, &files, Some(acknowledged))?),
            None => None,
        };
        self.seq = seq;
        self.latest = Some(Arc::new(files));
        self.pending = Some(Pending { whole, reduced });
        Ok(())
    }

    /// The frame that holds `files`, reusing those that are the same in `acknowledged`.
    fn encode(
        &self,
        seq: u64,
        files: &Files,
        acknowledged: Option<&Acknowledged>,
    ) -> Result<Bytes, Refusal> {
        let files = files
            .iter()
            .map(|(path, file)| {
                let sent = file.as_ref().map(|file| match acknowledged {
                    Some(Acknowledged { seq, files })
                        if files.get(path).and_then(Option::as_ref) == Some(file) =>
                    {
                        Sent::Same { reuse: *seq }
                    }
                    _ => Sent::Whole(file),
                });
                (path.as_str(), sent)
            })
            .collect();
        serde_json::to_vec(&Frame {
            version: VERSION,
            run: &self.checkout.run_id,
            attempt: &self.checkout.attempt_id,
            session: &self.checkout.session_id,
            base: &self.checkout.start_commit,
            seq,
            files,
        })
        .map(Bytes::from)
        .map_err(|_| INTERRUPTED)
    }

    async fn deliver(&mut self, stop: &CancellationToken) -> Result<(), Refusal> {
        let Some(pending) = &mut self.pending else {
            return Ok(());
        };
        if stop.is_cancelled() || Instant::now() < self.retry_at {
            return Ok(());
        }
        let frame = match pending.reduced.take() {
            Some(reduced) => reduced,
            None => pending.whole.clone(),
        };
        let acknowledged = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            acknowledged = self.endpoint.send(frame) => acknowledged,
        };
        if acknowledged {
            self.pending = None;
            self.backoff = POLL;
            if self.endpoint.incremental {
                // The pending frame is always the latest one made.
                self.acknowledged = self.latest.clone().map(|files| Acknowledged {
                    seq: self.seq,
                    files,
                });
            }
            return Ok(());
        }
        self.acknowledged = None;
        self.retry_at = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        Err(UNACKNOWLEDGED)
    }

    /// The checkout's changes, if they differ from the last frame's and two scans in a row agree
    /// on them, so that the files belong together.
    async fn changed(&mut self, stop: &CancellationToken) -> Result<Option<Files>, Refusal> {
        let mut previous = None;
        for _ in 0..=COMPARISONS {
            let current = self.scan(stop).await?;
            if current.is_some() {
                if current.as_ref() == self.latest.as_deref() {
                    return Ok(None);
                }
                if current == previous {
                    return Ok(current);
                }
            }
            if stop.is_cancelled() {
                return Ok(None);
            }
            previous = current;
        }
        Ok(None)
    }

    /// One scan of the checkout. `None` when a file moved under it, or once `stop` is cancelled.
    async fn scan(&mut self, stop: &CancellationToken) -> Result<Option<Files>, Refusal> {
        let git = match &mut self.git {
            Some(git) => git,
            none => none.insert(Git::new(&self.checkout)?),
        };
        let mut scanner = match self.scanner.take() {
            Some(scanner) => scanner,
            None => {
                let start = ["ls-tree", "-rz", "--full-tree", &self.checkout.start_commit];
                let Some(tree) = git.output(&start, stop).await? else {
                    return Ok(None);
                };
                Scanner {
                    root: self.checkout.path.clone(),
                    start: start_entries(&tree).ok_or(INVALID_START)?,
                    unchanged: HashMap::new(),
                    limits: self.limits,
                }
            }
        };
        // The private Git directory has no index, so this lists every file that is not ignored,
        // tracked or not, staged or not.
        let listing = ["ls-files", "-z", "--others", "--exclude-standard"];
        let listing = match git.output(&listing, stop).await {
            Ok(Some(listing)) => listing,
            other => {
                self.scanner = Some(scanner);
                return other.map(|_| None);
            }
        };
        let stop = stop.clone();
        let (scanner, files) = tokio::task::spawn_blocking(move || {
            let files = listed_paths(&listing).and_then(|listed| scanner.scan(&listed, &stop));
            (scanner, files)
        })
        .await
        .map_err(|_| INTERRUPTED)?;
        self.scanner = Some(scanner);
        files
    }
}

/// Runs read-only Git commands on a checkout, from a private Git directory.
struct Git {
    directory: tempfile::TempDir,
    checkout: PathBuf,
}

impl Git {
    fn new(checkout: &Checkout) -> Result<Self, Refusal> {
        let start = &checkout.start_commit;
        let hexadecimal = start
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        let config = match start.len() {
            40 if hexadecimal => "[core]\n\trepositoryformatversion = 0\n\tbare = false\n",
            64 if hexadecimal => {
                "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\tobjectformat = sha256\n"
            }
            _ => return Err(INVALID_START),
        };
        let create = || -> std::io::Result<tempfile::TempDir> {
            let directory = tempfile::Builder::new().prefix("capture-").tempdir()?;
            fs::create_dir(directory.path().join("objects"))?;
            fs::create_dir(directory.path().join("refs"))?;
            fs::write(directory.path().join("HEAD"), "ref: refs/heads/capture\n")?;
            fs::write(directory.path().join("config"), config)?;
            Ok(directory)
        };
        Ok(Self {
            directory: create().map_err(|_| GIT_FAILED)?,
            checkout: checkout.path.clone(),
        })
    }

    /// What Git printed for `arguments`, or `None` once `stop` is cancelled.
    async fn output(
        &self,
        arguments: &[&str],
        stop: &CancellationToken,
    ) -> Result<Option<Vec<u8>>, Refusal> {
        let option = |name: &str, path: &Path| {
            let mut option = OsString::from(name);
            option.push(path);
            option
        };
        let mut child = Command::new("/usr/bin/git")
            .current_dir(&self.checkout)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LANG", "C")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_OBJECT_DIRECTORY", self.checkout.join(".git/objects"))
            .arg(option("--git-dir=", self.directory.path()))
            .arg(option("--work-tree=", &self.checkout))
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "core.fsmonitor=false"])
            .args(["-c", "core.untrackedCache=false"])
            .args(["-c", "core.excludesFile=/dev/null"])
            .args(["-c", "protocol.allow=never"])
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| GIT_FAILED)?;
        let stdout = child.stdout.take().ok_or(GIT_FAILED)?;
        let read = async {
            let mut bytes = Vec::new();
            stdout
                .take(MAX_LISTING_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .await
                .ok()?;
            if bytes.len() > MAX_LISTING_BYTES {
                return None;
            }
            child.wait().await.ok()?.success().then_some(bytes)
        };
        tokio::select! {
            () = stop.cancelled() => Ok(None),
            read = tokio::time::timeout(GIT_TIMEOUT, read) => match read {
                Ok(Some(bytes)) => Ok(Some(bytes)),
                _ => Err(GIT_FAILED),
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File { executable: bool },
    Link,
    Submodule,
}

/// What the start commit holds at a path.
struct Start {
    kind: Kind,
    object: String,
}

/// The entries of `git ls-tree -rz`: `<mode> <type> <object>`, a tab, the path, a NUL.
fn start_entries(tree: &[u8]) -> Option<BTreeMap<String, Start>> {
    let mut entries = BTreeMap::new();
    for entry in tree
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let (header, path) = std::str::from_utf8(entry).ok()?.split_once('\t')?;
        let mut fields = header.split(' ');
        let kind = match fields.next()? {
            "100644" => Kind::File { executable: false },
            "100755" => Kind::File { executable: true },
            "120000" => Kind::Link,
            "160000" => Kind::Submodule,
            _ => return None,
        };
        let object = fields.nth(1)?.to_owned();
        if !safe_path(path) {
            return None;
        }
        entries.insert(path.to_owned(), Start { kind, object });
    }
    Some(entries)
}

/// The paths of `git ls-files -z`. It names a nested repository with a trailing slash, which is
/// not a safe path.
fn listed_paths(listing: &[u8]) -> Result<BTreeSet<String>, Refusal> {
    listing
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| match std::str::from_utf8(path) {
            Ok(path) if safe_path(path) => Ok(path.to_owned()),
            _ => Err(UNSAFE_CHANGE),
        })
        .collect()
}

/// Tells one state of a file from another without reading it.
#[derive(Clone, PartialEq, Eq)]
struct Identity {
    file: (u64, u64, u64),
    mode: u32,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Identity {
    fn of(metadata: &Metadata) -> Self {
        Self {
            file: (metadata.dev(), metadata.ino(), metadata.nlink()),
            mode: metadata.mode(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }

    /// Whether any later change to the file must show in its timestamps.
    fn settled(&self) -> bool {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|now| i64::try_from(now.as_secs()).ok())
            .is_some_and(|now| now - self.changed.0 > SETTLED_SECONDS)
    }
}

fn executable(metadata: &Metadata) -> bool {
    metadata.mode() & 0o100 != 0
}

/// The metadata of the entry itself, never of what it links to. `None` when it is absent.
fn entry_metadata(path: &Path) -> Result<Option<Metadata>, Refusal> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(_) => Err(UNREADABLE),
    }
}

/// Computes a Git blob's object ID, in the object format whose IDs have `id_length` digits.
struct BlobHasher(digest::Context);

impl BlobHasher {
    fn new(id_length: usize, size: u64) -> Self {
        let mut context = digest::Context::new(if id_length == 64 {
            &digest::SHA256
        } else {
            &digest::SHA1_FOR_LEGACY_USE_ONLY
        });
        context.update(format!("blob {size}\0").as_bytes());
        Self(context)
    }

    fn finish(self) -> String {
        let digest = self.0.finish();
        digest
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// The blob ID of the file at `path`, a block at a time. `None` when it is no longer `expected`,
/// or once `stop` is cancelled.
fn file_object(
    path: &Path,
    expected: &Identity,
    id_length: usize,
    stop: &CancellationToken,
) -> Result<Option<String>, Refusal> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNREADABLE),
    };
    let same = |file: &fs::File| {
        file.metadata()
            .is_ok_and(|metadata| Identity::of(&metadata) == *expected)
    };
    if !same(&file) {
        return Ok(None);
    }
    let mut hasher = BlobHasher::new(id_length, expected.size);
    let mut block = vec![0; 64 << 10];
    let mut size = 0;
    loop {
        if stop.is_cancelled() || size > expected.size {
            return Ok(None);
        }
        let count = match file.read(&mut block) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(UNREADABLE),
        };
        size += count as u64;
        hasher.0.update(&block[..count]);
    }
    Ok((size == expected.size && same(&file)).then(|| hasher.finish()))
}

/// The names in each directory looked at in one scan, exactly as the disk spells them: a
/// case-insensitive disk also answers for a name that was only renamed in case.
#[derive(Default)]
struct Directories(HashMap<String, Option<HashSet<OsString>>>);

impl Directories {
    /// Whether the checkout at `root` holds `path`, with no link on the way to it.
    fn hold(&mut self, root: &Path, path: &str) -> Result<bool, Refusal> {
        let mut directory = String::new();
        for name in path.split('/') {
            let names = match self.0.entry(directory.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let names = Self::names(&root.join(&directory))?;
                    if directory.is_empty() && names.is_none() {
                        // Every path of a checkout that is gone looks deleted.
                        return Err(MISSING_CHECKOUT);
                    }
                    entry.insert(names)
                }
            };
            if !names
                .as_ref()
                .is_some_and(|names| names.contains(OsStr::new(name)))
            {
                return Ok(false);
            }
            if !directory.is_empty() {
                directory.push('/');
            }
            directory.push_str(name);
        }
        Ok(true)
    }

    /// The names in the directory at `path`, or `None` when no directory is there.
    fn names(path: &Path) -> Result<Option<HashSet<OsString>>, Refusal> {
        if !entry_metadata(path)?.is_some_and(|metadata| metadata.is_dir()) {
            return Ok(None);
        }
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(UNREADABLE),
        };
        entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<Result<_, _>>()
            .map(Some)
            .map_err(|_| UNREADABLE)
    }
}

/// The changes one scan found so far, within the limits.
struct Changes {
    files: Files,
    remaining: usize,
    limits: Limits,
}

impl Changes {
    fn add(&mut self, path: &str, file: Option<Captured>) -> Result<(), Refusal> {
        if self.files.len() == self.limits.changes {
            return Err(self.limits.too_many);
        }
        self.files.insert(path.to_owned(), file);
        Ok(())
    }

    /// Adds the file at `path`, last seen with `metadata`. False when it moved meanwhile.
    fn read(&mut self, root: &Path, path: &str, metadata: &Metadata) -> Result<bool, Refusal> {
        if self.files.len() == self.limits.changes {
            return Err(self.limits.too_many);
        }
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(UNSAFE_CHANGE);
        }
        let limit = self.remaining.min(self.limits.file_bytes);
        if metadata.len() > limit as u64 {
            return Err(TOO_LARGE);
        }
        let bytes = match supertag_workspaces::capture_artifact_file(root, path, limit) {
            Ok(bytes) => bytes,
            Err(error) => {
                let denied = error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == ErrorKind::PermissionDenied);
                return if denied { Err(UNREADABLE) } else { Ok(false) };
            }
        };
        // The mode was read apart from the bytes: both must be of the same state of the file.
        let after = entry_metadata(&root.join(path))?;
        if after.is_none_or(|after| Identity::of(&after) != Identity::of(metadata)) {
            return Ok(false);
        }
        self.remaining -= bytes.len();
        self.add(
            path,
            Some(Captured {
                mode: if executable(metadata) {
                    "100755"
                } else {
                    "100644"
                },
                data: base64::engine::general_purpose::STANDARD.encode(bytes),
            }),
        )?;
        Ok(true)
    }
}

/// Compares a checkout's files with its start commit.
struct Scanner {
    root: PathBuf,
    start: BTreeMap<String, Start>,
    /// The files that held their start content when last read, which are not read again until
    /// their metadata changes.
    unchanged: HashMap<String, Identity>,
    limits: Limits,
}

impl Scanner {
    /// Every change since the start commit, given the paths Git does not ignore. `None` when a
    /// file moved meanwhile, or once `stop` is cancelled.
    fn scan(
        &mut self,
        listed: &BTreeSet<String>,
        stop: &CancellationToken,
    ) -> Result<Option<Files>, Refusal> {
        let Self {
            root,
            start,
            unchanged,
            limits,
        } = self;
        let mut directories = Directories::default();
        let mut changes = Changes {
            files: Files::new(),
            remaining: limits.total_bytes,
            limits: *limits,
        };
        for (path, entry) in start.iter() {
            if stop.is_cancelled() {
                return Ok(None);
            }
            // A tracked file that is ignored is not listed.
            let held = listed.contains(path) || directories.hold(root, path)?;
            let full = root.join(path);
            let metadata = if held { entry_metadata(&full)? } else { None };
            if held && metadata.is_none() {
                return Ok(None);
            }
            if entry.kind == Kind::Submodule {
                if !metadata.is_some_and(|metadata| metadata.is_dir()) {
                    return Err(UNSAFE_CHANGE);
                }
                continue;
            }
            // A directory in place of a file: the files in it are listed on their own.
            let Some(metadata) = metadata.filter(|metadata| !metadata.is_dir()) else {
                changes.add(path, None)?;
                continue;
            };
            let same = match entry.kind {
                Kind::Link if metadata.is_symlink() => {
                    let Ok(target) = fs::read_link(&full) else {
                        return Ok(None);
                    };
                    let target = target.as_os_str().as_bytes();
                    let mut hasher = BlobHasher::new(entry.object.len(), target.len() as u64);
                    hasher.0.update(target);
                    hasher.finish() == entry.object
                }
                Kind::File { executable: mode }
                    if metadata.is_file() && mode == executable(&metadata) =>
                {
                    let identity = Identity::of(&metadata);
                    if unchanged.get(path) == Some(&identity) {
                        continue;
                    }
                    let object = file_object(&full, &identity, entry.object.len(), stop)?;
                    let Some(object) = object else {
                        return Ok(None);
                    };
                    let same = object == entry.object;
                    if same && identity.settled() {
                        unchanged.insert(path.clone(), identity);
                    }
                    same
                }
                _ => false,
            };
            if !same && !changes.read(root, path, &metadata)? {
                return Ok(None);
            }
        }
        for path in listed.iter().filter(|path| !start.contains_key(*path)) {
            if stop.is_cancelled() {
                return Ok(None);
            }
            let in_submodule = path.match_indices('/').any(|(end, _)| {
                start
                    .get(&path[..end])
                    .is_some_and(|entry| entry.kind == Kind::Submodule)
            });
            if in_submodule {
                return Err(UNSAFE_CHANGE);
            }
            let Some(metadata) = entry_metadata(&root.join(path))? else {
                return Ok(None);
            };
            if metadata.is_dir() || !changes.read(root, path, &metadata)? {
                return Ok(None);
            }
        }
        Ok(Some(changes.files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes as Body, http::HeaderMap, routing::post};
    use serde_json::{Value, json};
    use std::{
        collections::VecDeque,
        os::unix::fs::{PermissionsExt as _, symlink},
        sync::Mutex,
    };
    use tokio::{net::TcpListener, sync::mpsc};

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    fn git(directory: &Path, arguments: &[&str]) -> String {
        let output = std::process::Command::new("/usr/bin/git")
            .current_dir(directory)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    struct Fixture {
        _temporary: tempfile::TempDir,
        checkout: Checkout,
        stop: CancellationToken,
    }

    impl Fixture {
        /// A repository whose start commit holds what `prepare` left in it and a few files.
        fn with(prepare: impl FnOnce(&Path)) -> Self {
            let temporary = tempfile::tempdir().unwrap();
            let path = temporary.path().canonicalize().unwrap().join("checkout");
            fs::create_dir(&path).unwrap();
            git(&path, &["init", "--quiet"]);
            fs::write(path.join(".gitignore"), "ignored\n").unwrap();
            fs::write(path.join("kept"), "kept").unwrap();
            fs::write(path.join("edited"), "before").unwrap();
            fs::create_dir(path.join("dir")).unwrap();
            fs::write(path.join("dir/moved"), "moved").unwrap();
            prepare(&path);
            git(&path, &["add", "--all"]);
            git(&path, &["commit", "--quiet", "-m", "start"]);
            let start = git(&path, &["rev-parse", "HEAD"]);
            Self {
                _temporary: temporary,
                checkout: Checkout {
                    path,
                    run_id: "run-1".into(),
                    attempt_id: "attempt-1".into(),
                    session_id: "work/1".into(),
                    base_commit: start.clone(),
                    start_commit: start,
                },
                stop: CancellationToken::new(),
            }
        }

        fn new() -> Self {
            Self::with(|_| {})
        }

        fn path(&self, path: &str) -> PathBuf {
            self.checkout.path.join(path)
        }

        fn write(&self, path: &str, bytes: &[u8]) {
            fs::write(self.path(path), bytes).unwrap();
        }

        fn capture(&self) -> Capture {
            // Nothing listens there; these tests only scan.
            let endpoint = Endpoint::new("http://127.0.0.1:9/", SECRET).unwrap();
            Capture::new(endpoint, self.checkout.clone())
        }

        async fn changed(&self) -> Result<Value, Refusal> {
            let files = self.capture().changed(&self.stop).await?;
            Ok(serde_json::to_value(files.expect("nothing moves in a test")).unwrap())
        }
    }

    #[test]
    fn an_endpoint_never_sends_the_token_in_the_clear() {
        for url in [
            "https://capture.example/v1/frames?host=1",
            "https://capture.example:8443",
            "http://127.0.0.1:8080/frames",
            "http://127.0.0.1/",
        ] {
            assert!(endpoint_url(url).is_some(), "{url}");
        }
        for url in [
            "",
            "/frames",
            "capture.example/frames",
            "ftp://capture.example/",
            "http://capture.example/",
            "http://localhost:8080/",
            "http://127.1/",
            "http://0x7f000001/",
            "http://127.0.0.2/",
            "http://[::1]/",
            "http://127.0.0.1@capture.example/",
            "http://127.0.0.1:80@capture.example/",
            "http://127.0.0.1.capture.example/",
            "http:\\\\127.0.0.1/",
            "https://user:password@capture.example/",
            "https://capture.example/#part",
            " https://capture.example/",
        ] {
            assert!(endpoint_url(url).is_none(), "{url}");
        }
        for token in ["", "short", &" ".repeat(40), &"é".repeat(40)] {
            let refused = Endpoint::new("https://capture.example/", token).err();
            assert_eq!(refused, Some(INVALID_TOKEN));
        }
    }

    #[test]
    fn a_blob_id_is_gits() {
        assert_eq!(
            BlobHasher::new(40, 0).finish(),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
    }

    #[tokio::test]
    async fn a_frame_holds_every_change_since_the_start_commit() {
        let fixture = Fixture::with(|path| {
            fs::write(path.join("staged"), "before").unwrap();
            fs::write(path.join("committed"), "before").unwrap();
            fs::write(path.join("script"), "run").unwrap();
            fs::write(path.join("replaced"), "file").unwrap();
        });
        assert_eq!(fixture.changed().await, Ok(json!({})));

        fixture.write("edited", &[0, 255, 10, 128]);
        fixture.write("staged", b"one");
        git(&fixture.checkout.path, &["add", "staged"]);
        fixture.write("committed", b"one");
        git(&fixture.checkout.path, &["add", "committed"]);
        git(&fixture.checkout.path, &["commit", "--quiet", "-m", "turn"]);
        fs::set_permissions(fixture.path("script"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(fixture.path("dir/moved"), fixture.path("dir/é new")).unwrap();
        fs::remove_file(fixture.path("replaced")).unwrap();
        fs::create_dir(fixture.path("replaced")).unwrap();
        fixture.write("replaced/inner", b"");
        fixture.write("ignored", b"not sent");

        let index = fs::read(fixture.path(".git/index")).unwrap();
        let one = json!({"mode": "100644", "data": "b25l"});
        assert_eq!(
            fixture.changed().await,
            Ok(json!({
                "committed": one,
                "dir/moved": null,
                "dir/é new": {"mode": "100644", "data": "bW92ZWQ="},
                "edited": {"mode": "100644", "data": "AP8KgA=="},
                "replaced": null,
                "replaced/inner": {"mode": "100644", "data": ""},
                "script": {"mode": "100755", "data": "cnVu"},
                "staged": one,
            }))
        );
        assert_eq!(fs::read(fixture.path(".git/index")).unwrap(), index);
    }

    #[tokio::test]
    async fn a_tracked_file_that_is_ignored_is_still_compared() {
        let fixture = Fixture::with(|path| {
            fs::write(path.join("ignored"), "before").unwrap();
            git(path, &["add", "--force", "ignored"]);
        });
        assert_eq!(fixture.changed().await, Ok(json!({})));
        fixture.write("ignored", b"one");
        assert_eq!(
            fixture.changed().await,
            Ok(json!({"ignored": {"mode": "100644", "data": "b25l"}}))
        );
        fs::remove_file(fixture.path("ignored")).unwrap();
        assert_eq!(fixture.changed().await, Ok(json!({"ignored": null})));
    }

    #[tokio::test]
    async fn a_rename_in_case_only_is_a_deletion_and_an_addition() {
        let fixture = Fixture::new();
        fs::rename(fixture.path("kept"), fixture.path("KEPT")).unwrap();
        assert_eq!(
            fixture.changed().await,
            Ok(json!({"KEPT": {"mode": "100644", "data": "a2VwdA=="}, "kept": null}))
        );
    }

    #[tokio::test]
    async fn a_link_of_the_start_commit_may_stay_or_go_but_not_change() {
        let fixture = Fixture::with(|path| symlink("kept", path.join("link")).unwrap());
        assert_eq!(fixture.changed().await, Ok(json!({})));
        fs::remove_file(fixture.path("link")).unwrap();
        assert_eq!(fixture.changed().await, Ok(json!({"link": null})));
        symlink("edited", fixture.path("link")).unwrap();
        assert_eq!(fixture.changed().await, Err(UNSAFE_CHANGE));
    }

    #[test]
    fn a_change_to_a_submodule_is_refused() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        fs::create_dir(root.join("module")).unwrap();
        let tree = format!("160000 commit {}\tmodule\0", "1".repeat(40));
        let mut scanner = Scanner {
            root: root.clone(),
            start: start_entries(tree.as_bytes()).unwrap(),
            unchanged: HashMap::new(),
            limits: DEFAULT_LIMITS,
        };
        let stop = CancellationToken::new();
        let none = BTreeSet::new();
        assert_eq!(scanner.scan(&none, &stop), Ok(Some(Files::new())));
        fs::write(root.join("module/file"), "one").unwrap();
        let inside = BTreeSet::from(["module/file".to_owned()]);
        assert_eq!(scanner.scan(&inside, &stop), Err(UNSAFE_CHANGE));
        fs::remove_dir_all(root.join("module")).unwrap();
        assert_eq!(scanner.scan(&none, &stop), Err(UNSAFE_CHANGE));
    }

    #[tokio::test]
    async fn an_unsafe_change_sends_nothing() {
        let fixture = Fixture::new();
        fixture.write("edited", b"one");
        let outside = fixture.checkout.path.with_file_name("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret"), "private").unwrap();

        let added = fixture.path("added");
        symlink(outside.join("secret"), &added).unwrap();
        assert_eq!(fixture.changed().await, Err(UNSAFE_CHANGE));
        fs::remove_file(&added).unwrap();

        fs::hard_link(outside.join("secret"), &added).unwrap();
        assert_eq!(fixture.changed().await, Err(UNSAFE_CHANGE));
        fs::remove_file(&added).unwrap();

        fixture.write("back\\slash", b"one");
        assert_eq!(fixture.changed().await, Err(UNSAFE_CHANGE));
        fs::remove_file(fixture.path("back\\slash")).unwrap();

        fs::create_dir(&added).unwrap();
        git(&added, &["init", "--quiet"]);
        assert_eq!(fixture.changed().await, Err(UNSAFE_CHANGE));
        fs::remove_dir_all(&added).unwrap();

        // A directory swapped for a link to one that holds the same names.
        fs::remove_dir_all(fixture.path("dir")).unwrap();
        fs::write(outside.join("moved"), "private").unwrap();
        symlink(&outside, fixture.path("dir")).unwrap();
        assert_eq!(fixture.changed().await, Err(UNSAFE_CHANGE));
    }

    #[tokio::test]
    async fn changes_past_a_limit_send_nothing() {
        let fixture = Fixture::new();
        fixture.write("large", &vec![0; MAX_FILE_BYTES + 1]);
        assert_eq!(fixture.changed().await, Err(TOO_LARGE));
        for name in ["large", "b", "c", "d"] {
            fixture.write(name, &vec![0; MAX_FILE_BYTES]);
        }
        let mut capture = fixture.capture();
        let files = capture.changed(&fixture.stop).await.unwrap().unwrap();
        assert_eq!(files.len(), 4);
        capture.frame(files).unwrap();
        fixture.write("e", b"x");
        assert_eq!(fixture.changed().await, Err(TOO_LARGE));
        for name in ["large", "b", "c", "d", "e"] {
            fs::remove_file(fixture.path(name)).unwrap();
        }

        for index in 0..256 {
            fixture.write(&format!("many-{index}"), b"");
        }
        let changed = fixture.changed().await.unwrap();
        assert_eq!(changed.as_object().unwrap().len(), 256);
        fs::remove_file(fixture.path("kept")).unwrap();
        assert_eq!(fixture.changed().await, Err(TOO_MANY));
    }

    /// A capture that opted in to reuse, sending to `url`.
    fn incremental(fixture: &Fixture, url: &str) -> Capture {
        let mut endpoint = Endpoint::new(url, SECRET).unwrap();
        endpoint.incremental = true;
        Capture::new(endpoint, fixture.checkout.clone())
    }

    #[test]
    fn only_exactly_one_opts_in_to_reuse() {
        assert!(opts_in(Some(OsStr::new("1"))));
        for value in ["", "0", "true", "11", " 1"] {
            assert!(!opts_in(Some(OsStr::new(value))), "{value:?}");
        }
        assert!(!opts_in(None));
        let endpoint = Endpoint::new("https://capture.example/", SECRET).unwrap();
        assert!(!endpoint.incremental);
    }

    #[tokio::test]
    async fn an_incremental_capture_has_larger_limits() {
        let fixture = Fixture::new();
        let mut capture = incremental(&fixture, "http://127.0.0.1:9/");
        fixture.write("a", &vec![0; (16 << 20) + 1]);
        assert_eq!(capture.changed(&fixture.stop).await, Err(TOO_LARGE));
        fixture.write("a", &vec![0; 16 << 20]);
        fixture.write("b", &vec![0; 16 << 20]);
        let files = capture.changed(&fixture.stop).await.unwrap().unwrap();
        assert_eq!(files.len(), 2);
        // The largest files allowed fit in a frame that holds them whole.
        capture.frame(files).unwrap();
        fixture.write("c", b"x");
        assert_eq!(capture.changed(&fixture.stop).await, Err(TOO_LARGE));
        for name in ["a", "b", "c"] {
            fs::remove_file(fixture.path(name)).unwrap();
        }

        for index in 0..2048 {
            fixture.write(&format!("many-{index}"), b"");
        }
        let files = capture.changed(&fixture.stop).await.unwrap().unwrap();
        assert_eq!(files.len(), 2048);
        fs::remove_file(fixture.path("kept")).unwrap();
        assert_eq!(
            capture.changed(&fixture.stop).await,
            Err(TOO_MANY_INCREMENTAL)
        );
    }

    #[test]
    fn a_frame_past_its_limit_is_refused_even_if_reuse_would_shrink_it() {
        let fixture = Fixture::new();
        let mut capture = incremental(&fixture, "http://127.0.0.1:9/");
        let files = Files::from([(
            "large".to_owned(),
            Some(Captured {
                mode: "100644",
                data: "A".repeat(1024),
            }),
        )]);
        capture.acknowledged = Some(Acknowledged {
            seq: 1,
            files: Arc::new(files.clone()),
        });
        capture.seq = 1;
        capture.limits.frame_bytes = 1024;
        assert_eq!(capture.frame(files), Err(TOO_LARGE));
        assert_eq!(capture.seq, 1);
        assert!(capture.pending.is_none());
    }

    #[tokio::test]
    async fn the_checkouts_git_configuration_runs_nothing() {
        let fixture = Fixture::with(|path| {
            fs::write(path.join(".gitattributes"), "* filter=spy diff=spy\n").unwrap();
        });
        let marker = fixture.checkout.path.with_file_name("ran");
        let spy = fixture.checkout.path.with_file_name("spy");
        fs::write(
            &spy,
            format!("#!/bin/sh\n/usr/bin/touch '{}'\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&spy, fs::Permissions::from_mode(0o755)).unwrap();
        let config = fs::read_to_string(fixture.path(".git/config")).unwrap();
        let spy = spy.display();
        fixture.write(
            ".git/config",
            format!(
                "{config}[core]\n\tfsmonitor = {spy}\n[filter \"spy\"]\n\tclean = {spy}\n\tsmudge = {spy}\n[diff \"spy\"]\n\ttextconv = {spy}\n"
            )
            .as_bytes(),
        );
        fixture.write("edited", b"one");
        assert_eq!(
            fixture.changed().await,
            Ok(json!({"edited": {"mode": "100644", "data": "b25l"}}))
        );
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn a_missing_checkout_and_a_stopped_capture_make_no_frame() {
        let fixture = Fixture::new();
        fixture.stop.cancel();
        assert_eq!(fixture.capture().changed(&fixture.stop).await, Ok(None));
        fs::remove_dir_all(&fixture.checkout.path).unwrap();
        let running = CancellationToken::new();
        assert!(fixture.capture().changed(&running).await.is_err());
    }

    type Received = mpsc::UnboundedReceiver<(HeaderMap, Vec<u8>)>;

    /// An endpoint that answers with `statuses` in turn, then 204, and reports each request.
    async fn server(statuses: &[u16]) -> (String, Received) {
        let statuses = Arc::new(Mutex::new(
            statuses.iter().copied().collect::<VecDeque<_>>(),
        ));
        let (sender, receiver) = mpsc::unbounded_channel();
        let app = Router::new().route(
            "/frames",
            post(move |headers: HeaderMap, body: Body| {
                let status = statuses.lock().unwrap().pop_front().unwrap_or(204);
                sender.send((headers, body.to_vec())).unwrap();
                async move {
                    (
                        axum::http::StatusCode::from_u16(status).unwrap(),
                        [("location", "/frames")],
                    )
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/frames", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, receiver)
    }

    async fn next(received: &mut Received) -> (HeaderMap, Vec<u8>) {
        tokio::time::timeout(Duration::from_secs(30), received.recv())
            .await
            .expect("a frame arrives")
            .unwrap()
    }

    #[tokio::test]
    async fn frames_are_sent_again_until_acknowledged_and_follow_the_checkout() {
        let fixture = Fixture::new();
        fixture.write("edited", b"one");
        // Neither another success, nor a redirect, nor an error acknowledges a frame.
        let (url, mut received) = server(&[200, 307, 500]).await;
        let endpoint = Endpoint::new(&url, SECRET).unwrap();
        let running = tokio::spawn(run(
            endpoint,
            fixture.checkout.clone(),
            fixture.stop.clone(),
        ));

        let (headers, first) = next(&mut received).await;
        assert_eq!(headers["authorization"], format!("Bearer {SECRET}"));
        assert_eq!(headers["content-type"], "application/json");
        assert_eq!(
            String::from_utf8(first.clone()).unwrap(),
            format!(
                r#"{{"version":2,"run":"run-1","attempt":"attempt-1","session":"work/1","base":"{}","seq":1,"files":{{"edited":{{"mode":"100644","data":"b25l"}}}}}}"#,
                fixture.checkout.start_commit
            )
        );
        for _ in 0..3 {
            assert_eq!(next(&mut received).await.1, first);
        }

        fs::remove_file(fixture.path("kept")).unwrap();
        let second: Value = serde_json::from_slice(&next(&mut received).await.1).unwrap();
        assert_eq!(second["seq"], 2);
        assert_eq!(
            second["files"],
            json!({"edited": {"mode": "100644", "data": "b25l"}, "kept": null})
        );

        // A scan between the two files' return may frame that state first.
        git(&fixture.checkout.path, &["checkout", "--", "."]);
        let last = loop {
            let frame: Value = serde_json::from_slice(&next(&mut received).await.1).unwrap();
            if frame["files"] == json!({}) {
                break frame;
            }
        };
        assert!(last["seq"].as_u64().unwrap() >= 3);

        // An unchanged checkout sends nothing more.
        tokio::time::sleep(POLL * 3).await;
        assert!(received.try_recv().is_err());
        fixture.stop.cancel();
        tokio::time::timeout(Duration::from_secs(30), running)
            .await
            .expect("the capture stops with its Attempt")
            .unwrap();
    }

    #[tokio::test]
    async fn a_newer_frame_replaces_one_never_acknowledged() {
        let fixture = Fixture::new();
        let (url, mut received) = server(&[500]).await;
        let endpoint = Endpoint::new(&url, SECRET).unwrap();
        let mut capture = Capture::new(endpoint, fixture.checkout.clone());
        assert_eq!(capture.pass(&fixture.stop).await, Err(UNACKNOWLEDGED));
        fixture.write("edited", b"one");
        // Not due yet: a changing checkout does not hurry a failing endpoint.
        capture.retry_at = Instant::now() + Duration::from_secs(600);
        assert_eq!(capture.pass(&fixture.stop).await, Ok(()));
        capture.retry_at = Instant::now();
        assert_eq!(capture.pass(&fixture.stop).await, Ok(()));
        assert!(capture.pending.is_none());
        let frames = [next(&mut received).await.1, next(&mut received).await.1]
            .map(|frame| serde_json::from_slice::<Value>(&frame).unwrap()["seq"].take());
        assert_eq!(frames, [json!(1), json!(2)]);
    }

    async fn next_frame(received: &mut Received) -> Value {
        serde_json::from_slice(&next(received).await.1).unwrap()
    }

    #[tokio::test]
    async fn an_incremental_frame_reuses_only_what_the_last_acknowledged_one_held() {
        let fixture = Fixture::with(|path| fs::write(path.join("script"), "run").unwrap());
        let (url, mut received) = server(&[]).await;
        let mut capture = incremental(&fixture, &url);
        let one = json!({"mode": "100644", "data": "b25l"});
        let two = json!({"mode": "100644", "data": "dHdv"});

        // The first frame of a capture has nothing to reuse.
        fixture.write("edited", b"one");
        fixture.write("script", b"one");
        fs::remove_file(fixture.path("kept")).unwrap();
        capture.pass(&fixture.stop).await.unwrap();
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 1);
        assert_eq!(
            frame["files"],
            json!({"edited": one, "kept": null, "script": one})
        );

        // A new mode alone is a change, as is a new path with old content.
        fs::set_permissions(fixture.path("script"), fs::Permissions::from_mode(0o755)).unwrap();
        fixture.write("added", b"one");
        capture.pass(&fixture.stop).await.unwrap();
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["version"], 2);
        assert_eq!(frame["seq"], 2);
        assert_eq!(
            frame["files"],
            json!({
                "added": one,
                "edited": {"reuse": 1},
                "kept": null,
                "script": {"mode": "100755", "data": "b25l"},
            })
        );

        // What was itself reused is reused from the newer frame. A path that left is not named.
        fs::remove_file(fixture.path("added")).unwrap();
        fixture.write("script", b"two");
        fixture.write("kept", b"two");
        capture.pass(&fixture.stop).await.unwrap();
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 3);
        assert_eq!(
            frame["files"],
            json!({
                "edited": {"reuse": 2},
                "kept": two,
                "script": {"mode": "100755", "data": "dHdv"},
            })
        );

        // Another capture, even of the same checkout, starts whole.
        let mut other = incremental(&fixture, &url);
        other.pass(&fixture.stop).await.unwrap();
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 1);
        assert_eq!(frame["files"]["edited"], one);
    }

    #[tokio::test]
    async fn an_incremental_frame_not_acknowledged_is_sent_again_whole() {
        let fixture = Fixture::new();
        let (url, mut received) = server(&[204, 409, 500, 204, 500]).await;
        let mut capture = incremental(&fixture, &url);
        let one = json!({"mode": "100644", "data": "b25l"});
        fixture.write("a", b"one");
        capture.pass(&fixture.stop).await.unwrap();
        next(&mut received).await;

        fixture.write("b", b"one");
        assert_eq!(capture.pass(&fixture.stop).await, Err(UNACKNOWLEDGED));
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 2);
        assert_eq!(frame["files"], json!({"a": {"reuse": 1}, "b": one}));
        capture.retry_at = Instant::now();
        assert_eq!(capture.pass(&fixture.stop).await, Err(UNACKNOWLEDGED));
        capture.retry_at = Instant::now();
        assert_eq!(capture.pass(&fixture.stop).await, Ok(()));
        for _ in 0..2 {
            let frame = next_frame(&mut received).await;
            assert_eq!(frame["seq"], 2);
            assert_eq!(frame["files"], json!({"a": one, "b": one}));
        }

        // A change made while a frame is unacknowledged is sent whole as well.
        fixture.write("c", b"one");
        assert_eq!(capture.pass(&fixture.stop).await, Err(UNACKNOWLEDGED));
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 3);
        assert_eq!(
            frame["files"],
            json!({"a": {"reuse": 2}, "b": {"reuse": 2}, "c": one})
        );
        fixture.write("d", b"one");
        capture.retry_at = Instant::now();
        assert_eq!(capture.pass(&fixture.stop).await, Ok(()));
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 4);
        assert_eq!(
            frame["files"],
            json!({"a": one, "b": one, "c": one, "d": one})
        );

        // Reuse resumes from the frame that was acknowledged.
        fs::remove_file(fixture.path("d")).unwrap();
        assert_eq!(capture.pass(&fixture.stop).await, Ok(()));
        let frame = next_frame(&mut received).await;
        assert_eq!(frame["seq"], 5);
        assert_eq!(
            frame["files"],
            json!({"a": {"reuse": 4}, "b": {"reuse": 4}, "c": {"reuse": 4}})
        );
    }

    #[tokio::test]
    async fn stopping_abandons_a_request_in_flight() {
        let fixture = Fixture::new();
        // Accepts a connection and never answers it.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let endpoint = Endpoint::new(&url, SECRET).unwrap();
        let running = tokio::spawn(run(
            endpoint,
            fixture.checkout.clone(),
            fixture.stop.clone(),
        ));
        let _connection = tokio::time::timeout(Duration::from_secs(30), listener.accept())
            .await
            .expect("the capture connects")
            .unwrap();
        fixture.stop.cancel();
        tokio::time::timeout(SEND_TIMEOUT / 3, running)
            .await
            .expect("the capture does not wait for its endpoint")
            .unwrap();
    }
}
