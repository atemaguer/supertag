//! What every part of the trace store shares: the names of a Task Attempt's trace objects, where
//! a Volume or a Worker Host keeps them, and the organization's choice of store.
//!
//! A harness adapter leaves its harness's own session records as JSONL files under `raw/` of the
//! Attempt's trace directory ([`DIRECTORY`]) and the normalized trace as `trace.atif.json`
//! ([`crate::atif`]). The Worker ships each raw file as ordered segments while it grows (a file
//! is its segments joined in order), and the normalized trace whole when the harness stops.
use sha2::{Digest, Sha256};

use crate::v2::{TraceBackend, TraceObject, TraceStore};

/// The protocol minor that added traces: an older Control Plane assigns no trace store.
pub const MINOR: u32 = 7;
/// The variable naming the Attempt's trace directory to its harness adapter.
pub const DIRECTORY: &str = "SUPERTAG_TRACE_DIRECTORY";
/// The normalized trace's object name, and its file name in the trace directory.
pub const NORMALIZED: &str = "trace.atif.json";
/// The directory, and object name prefix, of the harness's own records.
pub const RAW: &str = "raw";
/// The most bytes one segment holds, so that it fits an ordinary Control Plane call.
pub const MAX_SEGMENT_BYTES: usize = 768 * 1024;
/// The largest normalized trace a store keeps, as one object.
pub const MAX_NORMALIZED_BYTES: usize = 32 * 1024 * 1024;
/// The most segments one file has: 768 KiB each, so about 3 GiB.
pub const MAX_SEGMENTS: u32 = 4096;

/// The search index: a bounded full-text index of the normalized trace's steps, which the Worker
/// derives after redaction and the Control Plane keeps in its database for every store. Both
/// sides enforce these bounds.
///
/// The most bytes the index keeps of one step's message, reasoning, and tool call names and
/// arguments together.
pub const MAX_INDEX_TEXT_BYTES: usize = 4 * 1024;
/// The most bytes the index keeps of one step's tool output.
pub const MAX_INDEX_OUTPUT_BYTES: usize = 512;
/// The most steps of one trace the index holds: the first ones, its subagents' after its own.
pub const MAX_INDEXED_STEPS: u32 = 2_000;
/// The most index text one trace has in all.
pub const MAX_INDEX_BYTES: usize = 1024 * 1024;
/// The most steps one `IndexTraceSteps` call carries: under 1 MiB at the per-step bounds.
pub const MAX_INDEX_BATCH_STEPS: usize = 128;
/// The longest subagent trajectory ID a step is indexed under.
pub const MAX_INDEX_TRAJECTORY_BYTES: usize = 128;
/// A search: its query's most characters, its hits by default and at most, and the most bytes
/// of a hit's snippet.
pub const MAX_SEARCH_QUERY_CHARS: usize = 200;
pub const DEFAULT_SEARCH_HITS: u32 = 20;
pub const MAX_SEARCH_HITS: u32 = 50;
pub const MAX_SNIPPET_BYTES: usize = 240;

/// The start of `text` within `limit` bytes, cut on a character boundary.
pub fn cut(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Whether `step` is an index entry a Control Plane keeps: a step number from 1, a known
/// source, text within its bounds and not empty, and no NUL, which PostgreSQL text cannot hold.
pub fn valid_index_step(step: &crate::v2::TraceIndexStep) -> bool {
    step.step >= 1
        && matches!(step.source.as_str(), "system" | "user" | "agent")
        && step.trajectory_id.len() <= MAX_INDEX_TRAJECTORY_BYTES
        && !step.trajectory_id.chars().any(char::is_control)
        && step.text.len() <= MAX_INDEX_TEXT_BYTES
        && step.output.len() <= MAX_INDEX_OUTPUT_BYTES
        && step.text.len() + step.output.len() > 0
        && !step.text.contains('\0')
        && !step.output.contains('\0')
}

/// The text the index keeps of `step`: its text, then its tool output on a line of its own.
pub fn index_text(step: &crate::v2::TraceIndexStep) -> String {
    match (step.text.is_empty(), step.output.is_empty()) {
        (_, true) => step.text.clone(),
        (true, false) => step.output.clone(),
        (false, false) => format!("{}\n{}", step.text, step.output),
    }
}

/// Whether `file` may name a raw record file: `NAME.jsonl`, of letters, digits, `.`, `-`, and
/// `_`, starting with a letter or digit.
pub fn valid_raw_file(file: &str) -> bool {
    file.len() <= 96
        && file.strip_suffix(".jsonl").is_some_and(|stem| {
            stem.starts_with(|first: char| first.is_ascii_alphanumeric())
                && stem
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        })
}

/// The object name of a raw record file.
pub fn raw_name(file: &str) -> String {
    format!("{RAW}/{file}")
}

/// Whether `name` is a trace object's: `raw/<file>.jsonl` or `trace.atif.json`.
pub fn valid_name(name: &str) -> bool {
    name == NORMALIZED || name.strip_prefix("raw/").is_some_and(valid_raw_file)
}

/// Whether `object` is one a store accepts: a raw segment of at most 768 KiB, or the whole
/// normalized trace, of at most 32 MiB, as segment 0; with a valid digest.
pub fn valid_object(object: &TraceObject) -> bool {
    let (segments, bytes) = if object.name == NORMALIZED {
        (1, MAX_NORMALIZED_BYTES)
    } else {
        (MAX_SEGMENTS, MAX_SEGMENT_BYTES)
    };
    valid_name(&object.name)
        && object.segment < segments
        && (1..=bytes as u64).contains(&object.byte_length)
        && crate::valid_sha256(&object.sha256)
}

/// Where a Volume or a Worker Host keeps one Attempt's trace objects. Hashing keeps Tag and
/// Session IDs out of object keys.
pub fn key_prefix(tag_id: &str, session_id: &str, attempt_id: &str) -> String {
    format!(
        "tags/{:x}/sessions/{:x}/traces/{attempt_id}",
        Sha256::digest(tag_id.as_bytes()),
        Sha256::digest(session_id.as_bytes())
    )
}

/// The key of one object under its trace's prefix: `raw/<file>.<segment>.jsonl`, or
/// `trace.atif.json`.
pub fn object_key(prefix: &str, name: &str, segment: u32) -> String {
    match name.strip_suffix(".jsonl") {
        Some(stem) => format!("{prefix}/{stem}.{segment}.jsonl"),
        None => format!("{prefix}/{name}"),
    }
}

/// The Control Plane's `--traces` setting: `database`, `host`, or `volume=NAME`.
pub fn parse_store(setting: &str) -> Result<TraceStore, String> {
    let store = |backend: TraceBackend, volume: &str| TraceStore {
        backend: backend.into(),
        volume_id: volume.to_owned(),
        // The Control Plane that assigns the store says whether it keeps a search index.
        search_index: false,
    };
    match setting.split_once('=') {
        None if setting == "database" => Ok(store(TraceBackend::Database, "")),
        None if setting == "host" => Ok(store(TraceBackend::Host, "")),
        Some(("volume", volume)) if crate::valid_resource_id(volume) => {
            Ok(store(TraceBackend::Volume, volume))
        }
        _ => Err(format!(
            "traces must be database, host, or volume=NAME, not {setting:?}"
        )),
    }
}

/// How people name a store: `database`, `host`, or `volume NAME`.
pub fn describe_store(backend: TraceBackend, volume_id: &str) -> String {
    match backend {
        TraceBackend::Database => "database".into(),
        TraceBackend::Host => "host".into(),
        TraceBackend::Volume => format!("volume {volume_id}"),
        TraceBackend::Unspecified => "none".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_names_are_raw_jsonl_files_or_the_normalized_trace() {
        for name in [
            "trace.atif.json",
            "raw/main.jsonl",
            "raw/2026-12-04-rollout_a.b.jsonl",
        ] {
            assert!(valid_name(name), "{name}");
        }
        for name in [
            "",
            "trace.json",
            "raw/.jsonl",
            "raw/.hidden.jsonl",
            "raw/a/b.jsonl",
            "raw/../x.jsonl",
            "raw/main.json",
            "main.jsonl",
            "raw/a b.jsonl",
        ] {
            assert!(!valid_name(name), "{name}");
        }
        let object = TraceObject {
            name: "raw/main.jsonl".into(),
            segment: 0,
            byte_length: 5,
            sha256: "a".repeat(64),
        };
        assert!(valid_object(&object));
        for bad in [
            TraceObject {
                segment: MAX_SEGMENTS,
                ..object.clone()
            },
            TraceObject {
                byte_length: 0,
                ..object.clone()
            },
            TraceObject {
                byte_length: MAX_SEGMENT_BYTES as u64 + 1,
                ..object.clone()
            },
            TraceObject {
                sha256: "abc".into(),
                ..object.clone()
            },
            // The normalized trace is one object.
            TraceObject {
                name: NORMALIZED.into(),
                segment: 1,
                ..object.clone()
            },
            TraceObject {
                name: NORMALIZED.into(),
                byte_length: MAX_NORMALIZED_BYTES as u64 + 1,
                ..object.clone()
            },
        ] {
            assert!(!valid_object(&bad), "{bad:?}");
        }
        assert!(valid_object(&TraceObject {
            name: NORMALIZED.into(),
            byte_length: MAX_NORMALIZED_BYTES as u64,
            ..object
        }));
    }

    #[test]
    fn index_text_is_cut_on_a_character_and_an_entry_is_checked_against_its_bounds() {
        assert_eq!(cut("héllo", 2), "h");
        assert_eq!(cut("héllo", 3), "hé");
        assert_eq!(cut("abc", 10), "abc");
        let step = crate::v2::TraceIndexStep {
            trajectory_id: String::new(),
            step: 1,
            source: "agent".into(),
            text: "x".repeat(MAX_INDEX_TEXT_BYTES),
            output: "y".repeat(MAX_INDEX_OUTPUT_BYTES),
        };
        assert!(valid_index_step(&step));
        for bad in [
            crate::v2::TraceIndexStep {
                step: 0,
                ..step.clone()
            },
            crate::v2::TraceIndexStep {
                source: "tool".into(),
                ..step.clone()
            },
            crate::v2::TraceIndexStep {
                text: "x".repeat(MAX_INDEX_TEXT_BYTES + 1),
                ..step.clone()
            },
            crate::v2::TraceIndexStep {
                output: "y".repeat(MAX_INDEX_OUTPUT_BYTES + 1),
                ..step.clone()
            },
            crate::v2::TraceIndexStep {
                text: String::new(),
                output: String::new(),
                ..step.clone()
            },
            crate::v2::TraceIndexStep {
                text: "a\0b".into(),
                ..step.clone()
            },
            crate::v2::TraceIndexStep {
                trajectory_id: "t".repeat(MAX_INDEX_TRAJECTORY_BYTES + 1),
                ..step.clone()
            },
        ] {
            assert!(!valid_index_step(&bad), "{bad:?}");
        }
        // A whole batch at the bounds fits one message.
        let batch = MAX_INDEX_BATCH_STEPS
            * (MAX_INDEX_TEXT_BYTES + MAX_INDEX_OUTPUT_BYTES + MAX_INDEX_TRAJECTORY_BYTES + 64);
        assert!(batch < crate::MAX_MESSAGE_BYTES - 64 * 1024, "{batch}");
    }

    #[test]
    fn keys_put_the_segment_before_the_extension_under_hashed_tag_and_session() {
        let prefix = key_prefix("tag", "session", "attempt-1");
        assert!(prefix.starts_with("tags/") && prefix.ends_with("/traces/attempt-1"));
        assert!(!prefix.contains("session/") && !prefix.contains("tag/"));
        assert_eq!(object_key("p", "raw/main.jsonl", 3), "p/raw/main.3.jsonl");
        assert_eq!(object_key("p", NORMALIZED, 0), "p/trace.atif.json");
        // Volume object keys have at most 8 segments.
        assert_eq!(
            object_key(&prefix, "raw/main.jsonl", 0).split('/').count(),
            8
        );
    }

    #[test]
    fn the_store_setting_is_database_host_or_a_named_volume() {
        assert_eq!(
            parse_store("database").unwrap().backend(),
            TraceBackend::Database
        );
        assert_eq!(parse_store("host").unwrap().backend(), TraceBackend::Host);
        let volume = parse_store("volume=vault").unwrap();
        assert_eq!(
            (volume.backend(), volume.volume_id.as_str()),
            (TraceBackend::Volume, "vault")
        );
        for bad in [
            "",
            "s3",
            "volume",
            "volume=",
            "volume=Not Valid",
            "database=x",
        ] {
            assert!(parse_store(bad).is_err(), "{bad}");
        }
        assert_eq!(
            describe_store(TraceBackend::Volume, "vault"),
            "volume vault"
        );
    }
}
