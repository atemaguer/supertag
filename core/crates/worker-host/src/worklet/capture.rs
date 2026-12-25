//! Opt-in capture of selected files from a Work Session's checkout while its harness runs.
//!
//! The host's operator names a private directory outside every checkout in
//! `SUPERTAG_WORKSPACE_CAPTURE_DIR`. While an Attempt executes, the Worklet looks there for
//! `<key>.request.json` and answers with `<key>.snapshot.json`, where the key is the SHA-256 of
//! the compact JSON array `[run_id, attempt_id]`. It reads only the paths the request names, never
//! follows a link, never runs Git, and never logs a path or any content. A failed capture changes
//! nothing about the Attempt.
//!
//! In a snapshot, `null` means the path was absent. A path that could not be read safely, that
//! kept changing, or that exceeds a size limit is left out.
//!
//! [`network`] is the other way to opt in: it sends every change to an HTTP endpoint.

mod network;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{ErrorKind, Read as _, Write as _},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    time::Duration,
};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use supertag_workspaces::Checkout;
use tokio_util::sync::CancellationToken;

/// Names the operator's capture directory. A Worker never inherits it.
const DIRECTORY: &str = "SUPERTAG_WORKSPACE_CAPTURE_DIR";
const VERSION: u32 = 1;
const POLL: Duration = Duration::from_millis(500);
const MAX_PATHS: usize = 64;
const MAX_FILE_BYTES: usize = 1 << 20;
const MAX_TOTAL_BYTES: usize = 4 << 20;
const MAX_REQUEST_BYTES: u64 = 512 << 10;
/// How many times a pass compares two reads of every path before it leaves out those that differ.
const COMPARISONS: usize = 3;

/// Why a pass published nothing: fixed text, so that no path or content reaches the log.
type Refusal = &'static str;

const UNTRUSTED_DIRECTORY: Refusal =
    "its directory must be an absolute, owned 0700 directory outside the checkout";
const UNTRUSTED_REQUEST: Refusal = "its request must be an owned 0600 regular file";
const INVALID_REQUEST: Refusal = "its request is malformed";
const FOREIGN_REQUEST: Refusal = "its request names another checkout";
const UNSAFE_PATHS: Refusal = "its request names unsafe, repeated, or too many paths";
const MISSING_CHECKOUT: Refusal = "the checkout is not readable";
const UNWRITTEN: Refusal = "its snapshot could not be written";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u32,
    run: String,
    session: String,
    attempt: String,
    base: String,
    paths: Vec<String>,
}

#[derive(Serialize)]
struct Snapshot<'a> {
    version: u32,
    run: &'a str,
    session: &'a str,
    attempt: &'a str,
    base: &'a str,
    files: BTreeMap<&'a str, Option<String>>,
}

/// What one read of a requested path found.
#[derive(PartialEq, Eq)]
enum Seen {
    Absent,
    File(Vec<u8>),
    /// Not a safely readable file within the limits.
    Skipped,
}

/// Captures from a Work Session's `checkout` until `stop`, in each way the operator opted in to.
pub(crate) fn start(checkout: &Checkout, stop: &CancellationToken) {
    if !checkout.session_id.starts_with("work/") {
        return;
    }
    if let Some(root) = std::env::var_os(DIRECTORY).filter(|root| !root.is_empty()) {
        let capture = Capture::new(root.into(), checkout.clone());
        tokio::spawn(run(capture, stop.clone()));
    }
    match network::Endpoint::from_environment() {
        Ok(Some(endpoint)) => {
            tokio::spawn(network::run(endpoint, checkout.clone(), stop.clone()));
        }
        Ok(None) => {}
        Err(reason) => network::warn(reason),
    }
}

async fn run(mut capture: Capture, stop: CancellationToken) {
    let mut warned = BTreeSet::new();
    while !stop.is_cancelled() {
        let pass_stop = stop.clone();
        let pass = tokio::task::spawn_blocking(move || {
            let result = capture.pass(&pass_stop);
            (capture, result)
        })
        .await;
        let Ok((returned, result)) = pass else {
            supertag_protocol::terminal_text::warn("Live Workspace capture stopped unexpectedly");
            return;
        };
        capture = returned;
        // Each reason once for an Attempt, not twice a second.
        if let Err(reason) = result
            && !stop.is_cancelled()
            && warned.insert(reason)
        {
            supertag_protocol::terminal_text::warn(&format!(
                "Live Workspace capture skipped: {reason}"
            ));
        }
        tokio::select! {
            () = stop.cancelled() => {}
            () = tokio::time::sleep(POLL) => {}
        }
    }
}

struct Capture {
    root: PathBuf,
    checkout: Checkout,
    key: String,
    /// The digest and length of the snapshot last published, which is not written again unchanged.
    published: Option<([u8; 32], u64)>,
}

fn key(run_id: &str, attempt_id: &str) -> String {
    let identity = serde_json::json!([run_id, attempt_id]).to_string();
    format!("{:x}", Sha256::digest(identity.as_bytes()))
}

fn owned(metadata: &fs::Metadata) -> bool {
    // SAFETY: geteuid has no preconditions.
    metadata.uid() == unsafe { libc::geteuid() }
}

/// The real path of the capture directory, if it is one this host may trust.
fn trusted_directory(root: &Path, checkout: &Path) -> Option<PathBuf> {
    let metadata = fs::symlink_metadata(root).ok()?;
    let real = root.canonicalize().ok()?;
    let checkout = checkout.canonicalize().ok()?;
    let trusted = root.is_absolute()
        && metadata.is_dir()
        && metadata.mode() & 0o777 == 0o700
        && owned(&metadata)
        && !real.starts_with(checkout);
    trusted.then_some(real)
}

/// The request's bytes, or `None` when there is no request.
fn read_request(path: &Path) -> Result<Option<Vec<u8>>, Refusal> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNTRUSTED_REQUEST),
    };
    let metadata = file.metadata().map_err(|_| UNTRUSTED_REQUEST)?;
    let trusted = metadata.is_file()
        && metadata.nlink() == 1
        && metadata.mode() & 0o7777 == 0o600
        && owned(&metadata);
    if !trusted {
        return Err(UNTRUSTED_REQUEST);
    }
    let mut bytes = Vec::new();
    file.take(MAX_REQUEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNTRUSTED_REQUEST)?;
    if bytes.len() as u64 > MAX_REQUEST_BYTES {
        return Err(INVALID_REQUEST);
    }
    Ok(Some(bytes))
}

/// Whether `path` is an exact relative path that stays in the checkout and out of Git's metadata.
fn safe_path(path: &str) -> bool {
    !path.contains(['\0', '\\'])
        && path.split('/').all(|part| {
            !part.is_empty() && part != "." && part != ".." && !part.eq_ignore_ascii_case(".git")
        })
}

fn safe_paths(paths: &[String]) -> bool {
    let mut distinct = BTreeSet::new();
    paths.len() <= MAX_PATHS
        && paths
            .iter()
            .all(|path| safe_path(path) && distinct.insert(path))
}

impl Capture {
    fn new(root: PathBuf, checkout: Checkout) -> Self {
        Self {
            key: key(&checkout.run_id, &checkout.attempt_id),
            root,
            checkout,
            published: None,
        }
    }

    /// Answers the current request, if there is one. Publishes nothing once `stop` is cancelled:
    /// the checkout is finalized and removed only after that.
    fn pass(&mut self, stop: &CancellationToken) -> Result<(), Refusal> {
        let Some(root) = trusted_directory(&self.root, &self.checkout.path) else {
            return Err(UNTRUSTED_DIRECTORY);
        };
        let Some(bytes) = read_request(&root.join(format!("{}.request.json", self.key)))? else {
            return Ok(());
        };
        let request = self.accept(&bytes)?;
        let Some(seen) = self.read_stable(&request.paths, stop) else {
            return Ok(());
        };
        // Every path of a checkout that is gone looks absent.
        if !fs::symlink_metadata(&self.checkout.path).is_ok_and(|metadata| metadata.is_dir()) {
            return Err(MISSING_CHECKOUT);
        }
        let files = request
            .paths
            .iter()
            .zip(seen)
            .filter_map(|(path, seen)| match seen {
                Seen::Absent => Some((path.as_str(), None)),
                Seen::File(bytes) => Some((
                    path.as_str(),
                    Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
                )),
                Seen::Skipped => None,
            })
            .collect();
        let snapshot = serde_json::to_vec(&Snapshot {
            version: VERSION,
            run: &self.checkout.run_id,
            session: &self.checkout.session_id,
            attempt: &self.checkout.attempt_id,
            base: &self.checkout.start_commit,
            files,
        })
        .map_err(|_| UNWRITTEN)?;
        self.publish(&root, &snapshot, stop)
    }

    /// The request in `bytes`, if it is well formed and names exactly this checkout.
    fn accept(&self, bytes: &[u8]) -> Result<Request, Refusal> {
        // A derived struct also reads from an array of its fields, which the contract does not.
        if bytes.trim_ascii_start().first() != Some(&b'{') {
            return Err(INVALID_REQUEST);
        }
        let request: Request = serde_json::from_slice(bytes).map_err(|_| INVALID_REQUEST)?;
        let commit = request.base.len() == 40
            && request
                .base
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if request.version != VERSION || !commit {
            return Err(INVALID_REQUEST);
        }
        if request.run != self.checkout.run_id
            || request.session != self.checkout.session_id
            || request.attempt != self.checkout.attempt_id
            || request.base != self.checkout.start_commit
        {
            return Err(FOREIGN_REQUEST);
        }
        if !safe_paths(&request.paths) {
            return Err(UNSAFE_PATHS);
        }
        Ok(request)
    }

    /// Reads every path once, within the limits. `None` once `stop` is cancelled.
    fn read(&self, paths: &[String], stop: &CancellationToken) -> Option<Vec<Seen>> {
        let mut remaining = MAX_TOTAL_BYTES;
        let mut seen = Vec::with_capacity(paths.len());
        for path in paths {
            if stop.is_cancelled() {
                return None;
            }
            let limit = remaining.min(MAX_FILE_BYTES);
            let read = supertag_workspaces::capture_artifact_file(&self.checkout.path, path, limit);
            let found = match read {
                Ok(bytes) => {
                    remaining -= bytes.len();
                    Seen::File(bytes)
                }
                Err(error) => match error.downcast_ref::<std::io::Error>() {
                    Some(error) if error.kind() == ErrorKind::NotFound => Seen::Absent,
                    _ => Seen::Skipped,
                },
            };
            seen.push(found);
        }
        Some(seen)
    }

    /// Reads every path until two reads in a row agree, so that the files belong together. A path
    /// that still changes after the last comparison is skipped.
    fn read_stable(&self, paths: &[String], stop: &CancellationToken) -> Option<Vec<Seen>> {
        let mut previous = self.read(paths, stop)?;
        for _ in 1..COMPARISONS {
            let current = self.read(paths, stop)?;
            if current == previous {
                return Some(current);
            }
            previous = current;
        }
        let mut current = self.read(paths, stop)?;
        for (current, previous) in current.iter_mut().zip(&previous) {
            if current != previous {
                *current = Seen::Skipped;
            }
        }
        Some(current)
    }

    /// Replaces the snapshot atomically. It is not synced: a snapshot describes a running harness,
    /// and the next pass writes a lost one again.
    fn publish(
        &mut self,
        root: &Path,
        snapshot: &[u8],
        stop: &CancellationToken,
    ) -> Result<(), Refusal> {
        let path = root.join(format!("{}.snapshot.json", self.key));
        let digest: [u8; 32] = Sha256::digest(snapshot).into();
        let identity = (digest, snapshot.len() as u64);
        let current = fs::symlink_metadata(&path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == identity.1);
        if current && self.published == Some(identity) {
            return Ok(());
        }
        // Created 0600, as every temporary file is.
        let mut staged = tempfile::Builder::new()
            .prefix(".capture-")
            .tempfile_in(root)
            .map_err(|_| UNWRITTEN)?;
        staged.write_all(snapshot).map_err(|_| UNWRITTEN)?;
        if stop.is_cancelled() {
            return Ok(());
        }
        staged.persist(path).map_err(|_| UNWRITTEN)?;
        self.published = Some(identity);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    const BASE: &str = "0123456789abcdef0123456789abcdef01234567";

    struct Fixture {
        _temporary: tempfile::TempDir,
        root: PathBuf,
        checkout: Checkout,
        stop: CancellationToken,
    }

    impl Fixture {
        fn new() -> Self {
            let temporary = tempfile::tempdir().unwrap();
            let real = temporary.path().canonicalize().unwrap();
            let root = real.join("captures");
            let path = real.join("checkout");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&path).unwrap();
            mode(&root, 0o700);
            Self {
                _temporary: temporary,
                root,
                checkout: Checkout {
                    path,
                    run_id: "run-1".into(),
                    attempt_id: "attempt-1".into(),
                    session_id: "work/1".into(),
                    base_commit: "f".repeat(40),
                    start_commit: BASE.into(),
                },
                stop: CancellationToken::new(),
            }
        }

        fn capture(&self) -> Capture {
            Capture::new(self.root.clone(), self.checkout.clone())
        }

        fn file(&self, kind: &str) -> PathBuf {
            self.root
                .join(format!("{}.{kind}.json", key("run-1", "attempt-1")))
        }

        fn write(&self, path: &str, bytes: &[u8]) {
            fs::write(self.checkout.path.join(path), bytes).unwrap();
        }

        fn ask(&self, request: &Value) {
            fs::write(self.file("request"), request.to_string()).unwrap();
            mode(&self.file("request"), 0o600);
        }

        fn pass(&self) -> Result<(), Refusal> {
            self.capture().pass(&self.stop)
        }

        fn files(&self) -> Value {
            let bytes = fs::read(self.file("snapshot")).unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()["files"].take()
        }
    }

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn request(paths: &[&str]) -> Value {
        json!({
            "version": 1,
            "run": "run-1",
            "session": "work/1",
            "attempt": "attempt-1",
            "base": BASE,
            "paths": paths,
        })
    }

    #[test]
    fn the_key_is_the_digest_of_the_compact_identity() {
        assert_eq!(
            key("run-1", "attempt-1"),
            format!("{:x}", Sha256::digest(br#"["run-1","attempt-1"]"#))
        );
    }

    #[test]
    fn a_snapshot_holds_exactly_the_requested_files() {
        let fixture = Fixture::new();
        fixture.write("binary", &[0, 255, 10, 128]);
        fixture.write("empty", b"");
        fixture.write("other", b"not requested");
        fixture.ask(&request(&["new/file", "binary", "empty"]));
        fixture.pass().unwrap();
        assert_eq!(
            fs::read_to_string(fixture.file("snapshot")).unwrap(),
            format!(
                r#"{{"version":1,"run":"run-1","session":"work/1","attempt":"attempt-1","base":"{BASE}","files":{{"binary":"AP8KgA==","empty":"","new/file":null}}}}"#
            )
        );
        let metadata = fs::metadata(fixture.file("snapshot")).unwrap();
        assert_eq!(metadata.mode() & 0o7777, 0o600);
        // Nothing staged is left beside the request and its snapshot.
        assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 2);
    }

    #[test]
    fn a_snapshot_follows_the_checkout_and_is_rewritten_only_on_change() {
        let fixture = Fixture::new();
        let mut capture = fixture.capture();
        fixture.ask(&request(&["file"]));
        capture.pass(&fixture.stop).unwrap();
        assert_eq!(fixture.files(), json!({"file": null}));

        fixture.write("file", b"one");
        capture.pass(&fixture.stop).unwrap();
        assert_eq!(fixture.files(), json!({"file": "b25l"}));

        let inode = || fs::metadata(fixture.file("snapshot")).unwrap().ino();
        let before = inode();
        capture.pass(&fixture.stop).unwrap();
        assert_eq!(inode(), before);

        fs::remove_file(fixture.file("snapshot")).unwrap();
        capture.pass(&fixture.stop).unwrap();
        assert_eq!(fixture.files(), json!({"file": "b25l"}));
    }

    #[test]
    fn links_and_other_unreadable_paths_are_left_out() {
        let fixture = Fixture::new();
        let outside = fixture.root.with_file_name("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret"), b"private").unwrap();
        let checkout = &fixture.checkout.path;
        symlink(outside.join("secret"), checkout.join("link")).unwrap();
        symlink(outside.join("missing"), checkout.join("dangling")).unwrap();
        symlink(&outside, checkout.join("parent")).unwrap();
        fs::hard_link(outside.join("secret"), checkout.join("hard")).unwrap();
        fs::create_dir(checkout.join("directory")).unwrap();
        fixture.write("file", b"one");
        fixture.ask(&request(&[
            "link",
            "dangling",
            "parent/secret",
            "parent/missing",
            "hard",
            "directory",
            "file",
        ]));
        fixture.pass().unwrap();
        assert_eq!(fixture.files(), json!({"file": "b25l"}));
    }

    #[test]
    fn files_past_the_size_limits_are_left_out() {
        let fixture = Fixture::new();
        fixture.write("large", &vec![0; MAX_FILE_BYTES + 1]);
        for name in ["a", "b", "c", "d"] {
            fixture.write(name, &vec![0; MAX_FILE_BYTES]);
        }
        fixture.write("past", b"x");
        fixture.ask(&request(&["large", "a", "b", "c", "d", "past"]));
        fixture.pass().unwrap();
        let files = fixture.files();
        let names: Vec<_> = files.as_object().unwrap().keys().collect();
        assert_eq!(names, ["a", "b", "c", "d"]);
    }

    #[test]
    fn a_request_must_match_the_schema_and_the_checkout() {
        let fixture = Fixture::new();
        let changed = |field: &str, value: Value| {
            let mut request = request(&["file"]);
            request[field] = value;
            request
        };
        for (request, refusal) in [
            (changed("version", json!(2)), INVALID_REQUEST),
            (changed("extra", json!(true)), INVALID_REQUEST),
            (changed("base", json!("HEAD")), INVALID_REQUEST),
            (changed("base", json!(BASE.to_uppercase())), INVALID_REQUEST),
            (
                json!([1, "run-1", "work/1", "attempt-1", BASE, ["file"]]),
                INVALID_REQUEST,
            ),
            (changed("base", json!("f".repeat(40))), FOREIGN_REQUEST),
            (changed("run", json!("run-2")), FOREIGN_REQUEST),
            (changed("session", json!("work/2")), FOREIGN_REQUEST),
            (changed("attempt", json!("attempt-2")), FOREIGN_REQUEST),
        ] {
            fixture.ask(&request);
            assert_eq!(fixture.pass(), Err(refusal), "{request}");
        }
        assert!(!fixture.file("snapshot").exists());
    }

    #[test]
    fn a_request_names_only_safe_distinct_paths() {
        let fixture = Fixture::new();
        for path in [
            "",
            "/etc/passwd",
            "../outside",
            "a/../b",
            "./a",
            "a//b",
            "a/",
            ".git/config",
            "sub/.GIT/config",
            "a\\b",
            "a\0b",
        ] {
            fixture.ask(&request(&[path]));
            assert_eq!(fixture.pass(), Err(UNSAFE_PATHS), "{path:?}");
        }
        fixture.ask(&request(&["a", "a"]));
        assert_eq!(fixture.pass(), Err(UNSAFE_PATHS));

        let names: Vec<String> = (0..=MAX_PATHS).map(|index| index.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        fixture.ask(&request(&names));
        assert_eq!(fixture.pass(), Err(UNSAFE_PATHS));
        fixture.ask(&request(&names[..MAX_PATHS]));
        assert_eq!(fixture.pass(), Ok(()));
    }

    #[test]
    fn a_request_must_be_a_private_regular_file() {
        let fixture = Fixture::new();
        assert_eq!(fixture.pass(), Ok(()), "no request asks for nothing");
        fixture.ask(&request(&["file"]));
        mode(&fixture.file("request"), 0o644);
        assert_eq!(fixture.pass(), Err(UNTRUSTED_REQUEST));

        mode(&fixture.file("request"), 0o600);
        let moved = fixture.root.join("moved");
        fs::hard_link(fixture.file("request"), &moved).unwrap();
        assert_eq!(fixture.pass(), Err(UNTRUSTED_REQUEST));
        fs::remove_file(fixture.file("request")).unwrap();
        symlink(&moved, fixture.file("request")).unwrap();
        assert_eq!(fixture.pass(), Err(UNTRUSTED_REQUEST));
        assert!(!fixture.file("snapshot").exists());
    }

    #[test]
    fn the_directory_must_be_private_and_outside_the_checkout() {
        let fixture = Fixture::new();
        let checkout = &fixture.checkout.path;
        assert_eq!(
            trusted_directory(&fixture.root, checkout),
            Some(fixture.root.clone())
        );
        let inside = checkout.join("captures");
        fs::create_dir(&inside).unwrap();
        mode(&inside, 0o700);
        let link = fixture.root.with_file_name("link");
        symlink(&fixture.root, &link).unwrap();
        for root in [inside, link, PathBuf::from("captures")] {
            assert_eq!(trusted_directory(&root, checkout), None, "{root:?}");
        }
        mode(&fixture.root, 0o750);
        assert_eq!(fixture.pass(), Err(UNTRUSTED_DIRECTORY));
    }

    #[test]
    fn a_stopped_capture_and_a_missing_checkout_publish_nothing() {
        let fixture = Fixture::new();
        fixture.ask(&request(&["file"]));
        // The directory check already fails without a checkout to compare with.
        fs::remove_dir(&fixture.checkout.path).unwrap();
        assert!(fixture.pass().is_err());
        fs::create_dir(&fixture.checkout.path).unwrap();
        fixture.stop.cancel();
        assert_eq!(fixture.pass(), Ok(()));
        assert!(!fixture.file("snapshot").exists());
    }

    #[tokio::test]
    async fn capture_answers_a_later_request_until_it_is_stopped() {
        let fixture = Fixture::new();
        let running = tokio::spawn(run(fixture.capture(), fixture.stop.clone()));
        fixture.write("file", b"one");
        // A refused request does not end the capture.
        fixture.ask(&json!({}));
        tokio::time::sleep(Duration::from_millis(50)).await;
        fixture.ask(&request(&["file"]));
        tokio::time::timeout(Duration::from_secs(30), async {
            while !fixture.file("snapshot").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("a request made while the harness runs is answered");
        assert_eq!(fixture.files(), json!({"file": "b25l"}));
        fixture.stop.cancel();
        tokio::time::timeout(Duration::from_secs(30), running)
            .await
            .expect("the capture stops with its Attempt")
            .unwrap();
    }
}
