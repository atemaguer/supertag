//! Ships a Task Attempt's trace directory to the trace store, knowing no harness's format.
//!
//! The adapter's whole contract is the directory: its harness's own records land as append-only
//! JSONL files under `raw/` while the turn runs, and it writes the normalized `trace.atif.json`
//! at the end. About every 30 seconds, and once more when the Attempt ends whatever its outcome,
//! the Worker takes each raw file's new whole lines through the [`Pipeline`] and stores them as
//! the file's next segments. A segment is cut at a line boundary and holds at most 768 KiB; a
//! single longer line continues in the next segment, so a file is always its segments joined.
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde_json::Value;
use supertag_protocol::{
    atif,
    traces::{MAX_INDEX_BATCH_STEPS, MAX_SEGMENT_BYTES, NORMALIZED, RAW, raw_name, valid_raw_file},
    v2::TraceIndexStep,
};
use tonic::Status;

use super::{TraceStore, index::Entries, pipeline::Pipeline};

/// Where a trace's search index entries go: the Control Plane, which keeps the index for every
/// store. Sending the same steps again changes nothing.
#[tonic::async_trait]
pub(crate) trait Index: Send + Sync {
    async fn put(&self, steps: Vec<TraceIndexStep>, partial: bool) -> Result<(), Status>;
}

/// How often a running Attempt's new records are shipped.
const INTERVAL: Duration = Duration::from_secs(30);
/// The most new bytes of one file read in one pass, to bound what the Worker holds.
const MAX_PASS_BYTES: u64 = 16 * 1024 * 1024;
/// The largest normalized trace the Worker reads.
const MAX_NORMALIZED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 64;

/// How often to ship. A test build may shorten it with `SUPERTAG_TEST_TRACE_INTERVAL_MS`.
pub(crate) fn interval() -> Duration {
    #[cfg(feature = "test-fixtures")]
    if let Some(milliseconds) = std::env::var("SUPERTAG_TEST_TRACE_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return Duration::from_millis(milliseconds);
    }
    INTERVAL
}

/// Where one raw file's shipping stands.
#[derive(Default)]
struct Progress {
    /// The bytes of the file already cut into segments.
    offset: u64,
    /// The next segment's number.
    segment: u32,
    /// Segments cut and not yet stored, oldest first. A failed put is repeated with the same
    /// bytes, since a segment is stored once.
    waiting: VecDeque<Vec<u8>>,
}

/// What the Worker learned of the normalized trace when the Attempt ended.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Closed {
    pub(crate) normalized: bool,
    pub(crate) schema_version: String,
    pub(crate) step_count: u32,
    /// Whether anything was stored at all.
    pub(crate) stored: bool,
}

/// The normalized trace as it is stored, read once when the Attempt ended.
struct Normalized {
    step_count: u32,
    schema_version: String,
    /// The whole document: a store takes it as one object, however it sends it.
    document: Vec<u8>,
    stored: bool,
    /// Index entries not yet sent, in calls of at most [`MAX_INDEX_BATCH_STEPS`] steps, and
    /// whether they leave steps of the trace out.
    index: VecDeque<Vec<TraceIndexStep>>,
    partial: bool,
}

pub(crate) struct Shipper {
    directory: PathBuf,
    pipeline: Arc<Pipeline>,
    store: Box<dyn TraceStore>,
    /// Set when the Control Plane keeps a search index.
    index: Option<Box<dyn Index>>,
    files: BTreeMap<String, Progress>,
    /// `None` until the last pass reads it; then the adapter's normalized trace, if it left a
    /// valid one.
    normalized: Option<Option<Normalized>>,
    stored: bool,
}

/// Cuts `lines`, already through the pipeline, into segments of at most `limit` bytes at line
/// boundaries. A line longer than a segment is split across as many as it needs.
fn segments(lines: impl IntoIterator<Item = String>, limit: usize) -> Vec<Vec<u8>> {
    let mut cut = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    for line in lines {
        let mut line = line.into_bytes();
        line.push(b'\n');
        if !current.is_empty() && current.len() + line.len() > limit {
            cut.push(std::mem::take(&mut current));
        }
        if line.len() > limit {
            let mut pieces = line.chunks(limit).map(<[u8]>::to_vec).collect::<Vec<_>>();
            // The last piece may share its segment with the lines that follow.
            current = pieces.pop().unwrap_or_default();
            cut.extend(pieces);
        } else {
            current.extend(line);
        }
    }
    if !current.is_empty() {
        cut.push(current);
    }
    cut
}

/// The raw file's new bytes from `offset`, as segments, and how far they reach. Only whole
/// lines are taken, unless `last`: then what a stopped harness left of a final line goes too.
fn read(
    path: &Path,
    offset: u64,
    last: bool,
    pipeline: &Pipeline,
) -> std::io::Result<(Vec<Vec<u8>>, u64, bool)> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Ok((vec![], offset, false));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut added = Vec::new();
    file.take(MAX_PASS_BYTES).read_to_end(&mut added)?;
    // A pass that filled its limit has more to read, so it ends at a line like any other.
    let more = added.len() as u64 == MAX_PASS_BYTES;
    let taken = match added.iter().rposition(|byte| *byte == b'\n') {
        Some(end) if more || !last => end + 1,
        Some(_) => added.len(),
        // No line ended yet: wait for it, unless this is the last pass or the line alone
        // fills a pass.
        None if more || last => added.len(),
        None => 0,
    };
    let lines = added[..taken]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .map(|line| pipeline.line(line));
    Ok((
        segments(lines, MAX_SEGMENT_BYTES),
        offset + taken as u64,
        more,
    ))
}

impl Shipper {
    pub(crate) fn new(directory: PathBuf, pipeline: Pipeline, store: Box<dyn TraceStore>) -> Self {
        Self {
            directory,
            pipeline: Arc::new(pipeline),
            store,
            index: None,
            files: BTreeMap::new(),
            normalized: None,
            stored: false,
        }
    }

    /// Sends the normalized trace's search index entries to `index` in the last pass.
    pub(crate) fn with_index(mut self, index: Box<dyn Index>) -> Self {
        self.index = Some(index);
        self
    }

    /// Whether the normalized trace is stored and index entries are still to send.
    pub(crate) fn index_waiting(&self) -> bool {
        matches!(&self.normalized, Some(Some(normalized))
            if normalized.stored && !normalized.index.is_empty())
    }

    fn raw_files(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.directory.join(RAW)) else {
            return vec![];
        };
        let mut files: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| valid_raw_file(name))
            .collect();
        files.sort();
        files.truncate(MAX_FILES);
        files
    }

    /// Stores the segments `file` has waiting, oldest first.
    async fn drain(&mut self, file: &str) -> Result<(), Status> {
        let name = raw_name(file);
        while let Some(bytes) = self
            .files
            .get(file)
            .and_then(|progress| progress.waiting.front().cloned())
        {
            let segment = self.files[file].segment;
            self.store
                .put(&super::object(&name, segment, &bytes), &bytes)
                .await?;
            self.stored = true;
            let progress = self.files.get_mut(file).expect("the file's progress");
            progress.waiting.pop_front();
            progress.segment += 1;
        }
        Ok(())
    }

    /// Ships what each raw file gained since the last pass. The first failure ends the pass;
    /// the next one repeats the segment that failed.
    pub(crate) async fn ship(&mut self, last: bool) -> Result<(), Status> {
        for file in self.raw_files() {
            self.files.entry(file.clone()).or_default();
            loop {
                self.drain(&file).await?;
                let (path, offset) = (
                    self.directory.join(RAW).join(&file),
                    self.files[&file].offset,
                );
                let pipeline = self.pipeline.clone();
                let (cut, reached, more) =
                    tokio::task::spawn_blocking(move || read(&path, offset, last, &pipeline))
                        .await
                        .map_err(|_| Status::internal("trace records could not be read"))?
                        .map_err(|error| {
                            crate::failures::noted(
                                Status::internal("trace records could not be read"),
                                &error,
                            )
                        })?;
                let progress = self.files.get_mut(&file).expect("the file's progress");
                progress.offset = reached;
                progress.waiting.extend(cut);
                if !more {
                    break;
                }
            }
            self.drain(&file).await?;
        }
        Ok(())
    }

    /// The last pass, once the harness has stopped: what is left of the raw files, then the
    /// normalized trace, when the adapter left a valid one, then its search index entries.
    /// After a failure it may be called again: it stores only what is not stored yet.
    pub(crate) async fn close(&mut self) -> (Closed, Result<(), Status>) {
        let shipped = self.last_pass().await;
        let mut closed = Closed {
            stored: self.stored,
            ..Default::default()
        };
        // The normalized trace is stored once its object is, whatever became of its index.
        if let Some(Some(normalized)) = &self.normalized
            && normalized.stored
        {
            closed.normalized = true;
            closed.schema_version.clone_from(&normalized.schema_version);
            closed.step_count = normalized.step_count;
        }
        (closed, shipped)
    }

    async fn last_pass(&mut self) -> Result<(), Status> {
        self.ship(true).await?;
        if self.normalized.is_none() {
            let path = self.directory.join(NORMALIZED);
            let (pipeline, indexed) = (self.pipeline.clone(), self.index.is_some());
            let read = tokio::task::spawn_blocking(move || normalized(&path, &pipeline, indexed))
                .await
                .map_err(|_| Status::internal("the normalized trace could not be read"))?;
            self.normalized = Some(read.map(|(document, step_count, schema_version, entries)| {
                Normalized {
                    step_count,
                    schema_version,
                    document,
                    stored: false,
                    index: entries
                        .steps
                        .chunks(MAX_INDEX_BATCH_STEPS)
                        .map(<[TraceIndexStep]>::to_vec)
                        .collect(),
                    partial: entries.partial,
                }
            }));
        }
        let Some(Some(normalized)) = &mut self.normalized else {
            return Ok(());
        };
        if !normalized.stored {
            let document = &normalized.document;
            self.store
                .put(&super::object(NORMALIZED, 0, document), document)
                .await?;
            self.stored = true;
            normalized.stored = true;
        }
        // The index points into the stored trace, so its entries go last.
        if let Some(index) = &self.index {
            while let Some(steps) = normalized.index.front() {
                index.put(steps.clone(), normalized.partial).await?;
                normalized.index.pop_front();
            }
        }
        Ok(())
    }
}

/// The adapter's normalized trace through the pipeline, with its step count and schema version,
/// and when `indexed` the search index entries of what the pipeline left. `None` when the
/// adapter left none, or one that is not valid ATIF: the raw records still hold the turn.
fn normalized(
    path: &Path,
    pipeline: &Pipeline,
    indexed: bool,
) -> Option<(Vec<u8>, u32, String, Entries)> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let length = file
        .metadata()
        .ok()
        .filter(|metadata| metadata.is_file())?
        .len();
    if length > MAX_NORMALIZED_BYTES {
        crate::failures::note(
            "The normalized trace is not kept",
            &format!("it is {length} bytes, over the limit"),
        );
        return None;
    }
    let document: Value = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
    let steps = match atif::validate(&document) {
        Ok(steps) if steps > 0 => steps,
        Ok(_) => return None,
        Err(error) => {
            crate::failures::note("The normalized trace is not kept", &error);
            return None;
        }
    };
    let schema_version = document["schema_version"].as_str()?.to_owned();
    let stored = pipeline.record(document);
    let entries = if indexed {
        Entries::of(&stored)
    } else {
        Entries::default()
    };
    let stored = serde_json::to_vec(&stored).ok()?;
    if stored.len() > supertag_protocol::traces::MAX_NORMALIZED_BYTES {
        crate::failures::note(
            "The normalized trace is not kept",
            &format!("it is {} bytes, over the limit", stored.len()),
        );
        return None;
    }
    Some((stored, steps as u32, schema_version, entries))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;
    use supertag_protocol::v2::TraceObject;

    use super::*;

    /// Stored segments, by name and segment number.
    type Objects = BTreeMap<(String, u32), Vec<u8>>;

    /// A store in memory, which can be told to fail its next puts.
    #[derive(Clone, Default)]
    struct Memory {
        objects: Arc<Mutex<Objects>>,
        failures: Arc<Mutex<u32>>,
    }

    #[tonic::async_trait]
    impl TraceStore for Memory {
        async fn put(&self, object: &TraceObject, bytes: &[u8]) -> Result<(), Status> {
            let mut failures = self.failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                return Err(Status::unavailable("the store is away"));
            }
            assert!(
                supertag_protocol::traces::valid_object(object),
                "{object:?}"
            );
            let mut objects = self.objects.lock().unwrap();
            let key = (object.name.clone(), object.segment);
            match objects.get(&key) {
                Some(stored) if stored != bytes => Err(Status::already_exists("other bytes")),
                _ => {
                    objects.insert(key, bytes.to_vec());
                    Ok(())
                }
            }
        }
        async fn get(&self, _: &TraceObject) -> Result<Option<Vec<u8>>, Status> {
            unreachable!()
        }
        async fn list(&self) -> Result<Vec<TraceObject>, Status> {
            unreachable!()
        }
        async fn delete(&self) -> Result<(), Status> {
            unreachable!()
        }
    }

    impl Memory {
        fn file(&self, name: &str) -> String {
            let objects = self.objects.lock().unwrap();
            let mut joined = Vec::new();
            for (index, ((_, segment), bytes)) in objects
                .iter()
                .filter(|((stored, _), _)| stored == name)
                .enumerate()
            {
                assert_eq!(*segment as usize, index, "segments are numbered in order");
                joined.extend(bytes);
            }
            String::from_utf8(joined).unwrap()
        }
        fn segments(&self, name: &str) -> usize {
            let objects = self.objects.lock().unwrap();
            objects.keys().filter(|(stored, _)| stored == name).count()
        }
    }

    fn shipper(directory: &Path, store: &Memory) -> Shipper {
        std::fs::create_dir_all(directory.join(RAW)).unwrap();
        Shipper::new(
            directory.to_owned(),
            Pipeline::new(Arc::new(|text: &str| text.replace("hunter2", "[REDACTED]"))),
            Box::new(store.clone()),
        )
    }

    fn append(path: &Path, text: &str) {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    #[tokio::test]
    async fn new_whole_lines_ship_as_the_next_segment_and_the_last_pass_takes_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut shipper = shipper(directory.path(), &store);
        let main = directory.path().join("raw/main.jsonl");
        // Nothing yet: nothing stored.
        shipper.ship(false).await.unwrap();
        assert_eq!(store.segments("raw/main.jsonl"), 0);

        append(
            &main,
            "{\"n\":1,\"secret\":\"hunter2\"}\n{\"n\":2}\n{\"n\":3,\"par",
        );
        append(
            &directory.path().join("raw/subagent-7.jsonl"),
            "{\"child\":true}\n",
        );
        // A file that is not a raw record file is never shipped.
        append(&directory.path().join("raw/notes.txt"), "not shipped\n");
        shipper.ship(false).await.unwrap();
        assert_eq!(
            store.file("raw/main.jsonl"),
            "{\"n\":1,\"secret\":\"[REDACTED]\"}\n{\"n\":2}\n"
        );
        assert_eq!(store.file("raw/subagent-7.jsonl"), "{\"child\":true}\n");
        // No new bytes: no new segment.
        shipper.ship(false).await.unwrap();
        assert_eq!(store.segments("raw/main.jsonl"), 1);

        // The line is finished and another begins; the harness then stops mid-line.
        append(&main, "tial\":false}\n{\"n\":4,\"cut\":\"hunter2");
        shipper.ship(false).await.unwrap();
        assert_eq!(store.segments("raw/main.jsonl"), 2);
        let (closed, shipped) = shipper.close().await;
        shipped.unwrap();
        assert_eq!(store.segments("raw/main.jsonl"), 3);
        assert_eq!(
            store.file("raw/main.jsonl"),
            format!(
                "{{\"n\":1,\"secret\":\"[REDACTED]\"}}\n{{\"n\":2}}\n{{\"n\":3,\"partial\":false}}\n{}\n",
                json!("{\"n\":4,\"cut\":\"[REDACTED]")
            )
        );
        // The adapter left no normalized trace: the raw records are stored all the same.
        assert_eq!(
            closed,
            Closed {
                stored: true,
                ..Default::default()
            }
        );
        assert_eq!(store.objects.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn a_segment_holds_at_most_its_limit_and_a_longer_line_spans_several() {
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut shipper = shipper(directory.path(), &store);
        let main = directory.path().join("raw/main.jsonl");
        // Three lines of 200 KiB of text each, each cut to its 256 KiB limit or less, then one
        // line of ten such texts: over a segment by itself.
        let text = "x".repeat(200 * 1024);
        let mut expected = String::new();
        for index in 0..5 {
            let line = json!({"n": index, "output": text}).to_string();
            append(&main, &format!("{line}\n"));
            expected.push_str(&format!("{line}\n"));
        }
        let wide = json!({"outputs": vec![text.clone(); 10]}).to_string();
        append(&main, &format!("{wide}\n{{\"after\":true}}\n"));
        expected.push_str(&format!("{wide}\n{{\"after\":true}}\n"));
        shipper.ship(false).await.unwrap();
        assert_eq!(store.file("raw/main.jsonl"), expected);
        let objects = store.objects.lock().unwrap();
        assert!(objects.len() >= 5, "{}", objects.len());
        assert!(
            objects
                .values()
                .all(|bytes| bytes.len() <= MAX_SEGMENT_BYTES)
        );
        // Every segment but one inside the wide line ends at a line boundary.
        let unended = objects
            .values()
            .filter(|bytes| bytes.last() != Some(&b'\n'))
            .count();
        assert!((1..=3).contains(&unended), "{unended}");
    }

    #[tokio::test]
    async fn a_failed_put_is_repeated_with_the_same_bytes_while_more_arrives() {
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut shipper = shipper(directory.path(), &store);
        let main = directory.path().join("raw/main.jsonl");
        append(&main, "{\"n\":1}\n");
        *store.failures.lock().unwrap() = 1;
        assert_eq!(
            shipper.ship(false).await.unwrap_err().code(),
            tonic::Code::Unavailable
        );
        append(&main, "{\"n\":2}\n");
        shipper.ship(false).await.unwrap();
        // The first segment is what it was when its put failed; the new line is the second.
        assert_eq!(
            *store.objects.lock().unwrap(),
            BTreeMap::from([
                (("raw/main.jsonl".to_owned(), 0), b"{\"n\":1}\n".to_vec()),
                (("raw/main.jsonl".to_owned(), 1), b"{\"n\":2}\n".to_vec()),
            ])
        );
    }

    #[tokio::test]
    async fn the_normalized_trace_is_stored_only_when_it_is_valid_atif() {
        let trace = json!({
            "schema_version": "ATIF-v1.8",
            "agent": {"name": "fixture", "version": "1"},
            "steps": [
                {"step_id": 1, "source": "user", "message": "use hunter2"},
                {"step_id": 2, "source": "agent", "message": "x".repeat(900 * 1024)},
            ],
        });
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut shipper_one = shipper(directory.path(), &store);
        std::fs::write(directory.path().join(NORMALIZED), trace.to_string()).unwrap();
        let (closed, shipped) = shipper_one.close().await;
        shipped.unwrap();
        assert_eq!(
            closed,
            Closed {
                normalized: true,
                schema_version: "ATIF-v1.8".into(),
                step_count: 2,
                stored: true,
            }
        );
        let stored: Value = serde_json::from_str(&store.file(NORMALIZED)).unwrap();
        assert_eq!(atif::validate(&stored), Ok(2));
        assert_eq!(stored["steps"][0]["message"], "use [REDACTED]");
        // A long message is cut like any text, so the whole fits one segment here.
        assert_eq!(store.segments(NORMALIZED), 1);
        assert!(stored["steps"][1]["message"].as_str().unwrap().len() <= 256 * 1024);

        // Step IDs that do not count from 1: not ATIF, so not stored.
        for invalid in [
            json!({"schema_version": "ATIF-v1.8", "agent": {"name": "f", "version": "1"},
                   "steps": [{"step_id": 2, "source": "user", "message": "x"}]})
            .to_string(),
            "{\"schema_version\":".to_owned(),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let store = Memory::default();
            let mut shipper = shipper(directory.path(), &store);
            std::fs::write(directory.path().join(NORMALIZED), invalid).unwrap();
            let (closed, shipped) = shipper.close().await;
            shipped.unwrap();
            assert_eq!(closed, Closed::default());
            assert!(store.objects.lock().unwrap().is_empty());
        }
    }

    /// One call an index took: its steps, and whether it said the index is partial.
    type Call = (Vec<TraceIndexStep>, bool);

    /// An index in memory, which can be told to fail once it has taken some calls.
    #[derive(Clone, Default)]
    struct MemoryIndex {
        calls: Arc<Mutex<Vec<Call>>>,
        fail_after: Arc<Mutex<Option<usize>>>,
    }

    #[tonic::async_trait]
    impl Index for MemoryIndex {
        async fn put(&self, steps: Vec<TraceIndexStep>, partial: bool) -> Result<(), Status> {
            let mut fail_after = self.fail_after.lock().unwrap();
            if *fail_after == Some(self.calls.lock().unwrap().len()) {
                *fail_after = None;
                return Err(Status::unavailable("the Control Plane is away"));
            }
            assert!(!steps.is_empty() && steps.len() <= MAX_INDEX_BATCH_STEPS);
            assert!(
                steps
                    .iter()
                    .all(supertag_protocol::traces::valid_index_step)
            );
            self.calls.lock().unwrap().push((steps, partial));
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_index_entries_follow_the_stored_trace_once_each_and_hold_no_redacted_secret() {
        // 300 steps: three calls. The secret is in a message, a tool's arguments, and its output.
        let steps: Vec<Value> = (1..=300)
            .map(|id| {
                json!({
                    "step_id": id, "source": "agent", "message": format!("step {id} uses hunter2"),
                    "tool_calls": [{"tool_call_id": format!("c{id}"), "function_name": "shell",
                                    "arguments": {"command": "echo hunter2"}}],
                    "observation": {"results": [{"source_call_id": format!("c{id}"), "content": "hunter2 printed"}]},
                })
            })
            .collect();
        let trace = json!({
            "schema_version": "ATIF-v1.8",
            "agent": {"name": "fixture", "version": "1"},
            "steps": steps,
        });
        let directory = tempfile::tempdir().unwrap();
        let (store, index) = (Memory::default(), MemoryIndex::default());
        let mut shipper = shipper(directory.path(), &store).with_index(Box::new(index.clone()));
        std::fs::write(directory.path().join(NORMALIZED), trace.to_string()).unwrap();

        // The store is away: nothing is indexed before the trace it points into is stored.
        *store.failures.lock().unwrap() = 1;
        let (closed, shipped) = shipper.close().await;
        assert!(shipped.is_err() && !closed.normalized);
        assert!(index.calls.lock().unwrap().is_empty());
        assert!(!shipper.index_waiting());

        // The trace is stored and the index fails on its second call: the trace is closed as
        // normalized all the same, and the next pass sends only what was not sent.
        *index.fail_after.lock().unwrap() = Some(1);
        let (closed, shipped) = shipper.close().await;
        assert_eq!(shipped.unwrap_err().code(), tonic::Code::Unavailable);
        assert!(closed.normalized && shipper.index_waiting());
        assert_eq!(closed.step_count, 300);
        assert_eq!(index.calls.lock().unwrap().len(), 1);
        let (closed, shipped) = shipper.close().await;
        shipped.unwrap();
        assert!(closed.normalized && !shipper.index_waiting());
        let calls = index.calls.lock().unwrap().clone();
        assert_eq!(
            calls
                .iter()
                .map(|(steps, _)| steps.len())
                .collect::<Vec<_>>(),
            [
                MAX_INDEX_BATCH_STEPS,
                MAX_INDEX_BATCH_STEPS,
                300 - 2 * MAX_INDEX_BATCH_STEPS
            ]
        );
        assert!(calls.iter().all(|(_, partial)| !partial));
        let sent: Vec<&TraceIndexStep> = calls.iter().flat_map(|(steps, _)| steps).collect();
        assert_eq!(
            sent.iter().map(|step| step.step).collect::<Vec<_>>(),
            (1..=300).collect::<Vec<_>>()
        );
        assert_eq!(
            (sent[6].text.as_str(), sent[6].output.as_str()),
            (
                "step 7 uses [REDACTED]\nshell {\"command\":\"echo [REDACTED]\"}",
                "[REDACTED] printed"
            )
        );
        assert!(
            sent.iter()
                .all(|step| !step.text.contains("hunter2") && !step.output.contains("hunter2"))
        );
        // A pass after the last sends nothing again.
        let (_, shipped) = shipper.close().await;
        shipped.unwrap();
        assert_eq!(index.calls.lock().unwrap().len(), 3);
        assert_eq!(store.segments(NORMALIZED), 1);
    }

    #[tokio::test]
    async fn a_trace_without_a_normalized_form_or_a_control_plane_without_an_index_gets_no_entries()
    {
        let directory = tempfile::tempdir().unwrap();
        let (store, index) = (Memory::default(), MemoryIndex::default());
        // Raw records only: they are never parsed for the index.
        let mut raw_only = shipper(directory.path(), &store).with_index(Box::new(index.clone()));
        append(
            &directory.path().join("raw/main.jsonl"),
            "{\"message\":\"searchable words\"}\n",
        );
        let (closed, shipped) = raw_only.close().await;
        shipped.unwrap();
        assert!(closed.stored && !closed.normalized);
        assert!(index.calls.lock().unwrap().is_empty());
        // An older Control Plane names no index: the Worker derives and sends nothing.
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut unindexed = shipper(directory.path(), &store);
        let trace = json!({
            "schema_version": "ATIF-v1.8",
            "agent": {"name": "fixture", "version": "1"},
            "steps": [{"step_id": 1, "source": "user", "message": "hello"}],
        });
        std::fs::write(directory.path().join(NORMALIZED), trace.to_string()).unwrap();
        let (closed, shipped) = unindexed.close().await;
        shipped.unwrap();
        assert!(closed.normalized && !unindexed.index_waiting());
    }

    #[tokio::test]
    async fn a_last_pass_that_failed_is_repeated_and_stores_only_what_is_left() {
        let trace = json!({
            "schema_version": "ATIF-v1.8",
            "agent": {"name": "fixture", "version": "1"},
            "steps": [{"step_id": 1, "source": "user", "message": "hello"}],
        });
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut shipper = shipper(directory.path(), &store);
        append(
            &directory.path().join("raw/main.jsonl"),
            "{\"n\":1}\n{\"n\":2}\n",
        );
        std::fs::write(directory.path().join(NORMALIZED), trace.to_string()).unwrap();

        // The store is away for the raw records: nothing is stored, and nothing is claimed.
        *store.failures.lock().unwrap() = 1;
        let (closed, shipped) = shipper.close().await;
        assert_eq!(shipped.unwrap_err().code(), tonic::Code::Unavailable);
        assert_eq!(closed, Closed::default());

        // It answers for the raw records and is away again for the normalized trace.
        shipper.ship(true).await.unwrap();
        *store.failures.lock().unwrap() = 1;
        let (closed, shipped) = shipper.close().await;
        assert_eq!(shipped.unwrap_err().code(), tonic::Code::Unavailable);
        assert_eq!(
            closed,
            Closed {
                stored: true,
                ..Default::default()
            }
        );
        assert_eq!(store.file("raw/main.jsonl"), "{\"n\":1}\n{\"n\":2}\n");

        // The third try stores the normalized trace, and the raw records once.
        let (closed, shipped) = shipper.close().await;
        shipped.unwrap();
        assert_eq!(
            closed,
            Closed {
                normalized: true,
                schema_version: "ATIF-v1.8".into(),
                step_count: 1,
                stored: true,
            }
        );
        assert_eq!(store.segments("raw/main.jsonl"), 1);
        assert_eq!(store.segments(NORMALIZED), 1);
    }

    #[tokio::test]
    async fn a_normalized_trace_longer_than_a_segment_is_stored_as_one_object() {
        let steps = (1..=5)
            .map(|step| json!({"step_id": step, "source": "agent", "message": "x".repeat(200 * 1024)}))
            .collect::<Vec<_>>();
        let trace = json!({
            "schema_version": "ATIF-v1.8",
            "agent": {"name": "fixture", "version": "1"},
            "steps": steps,
        });
        let directory = tempfile::tempdir().unwrap();
        let store = Memory::default();
        let mut shipper = shipper(directory.path(), &store);
        std::fs::write(directory.path().join(NORMALIZED), trace.to_string()).unwrap();
        let (closed, shipped) = shipper.close().await;
        shipped.unwrap();
        assert!(closed.normalized);
        assert_eq!(closed.step_count, 5);
        let objects = store.objects.lock().unwrap();
        let (key, bytes) = objects.iter().next().unwrap();
        assert_eq!((objects.len(), key), (1, &(NORMALIZED.to_owned(), 0)));
        assert!(bytes.len() > MAX_SEGMENT_BYTES);
        assert_eq!(
            atif::validate(&serde_json::from_slice(bytes).unwrap()),
            Ok(5)
        );
    }
}
