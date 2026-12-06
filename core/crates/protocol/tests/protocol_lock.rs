//! Guards against changing the wire protocol without deciding whether peers from the last
//! release can still speak it. `proto/protocol.lock` pairs the current protocol version,
//! `MAJOR.MINOR.PATCH`, and its legacy major with a digest of every file under `proto/`,
//! comments and layout aside. See "Changing proto/" in AGENTS.md.
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use supertag_protocol::negotiation::{
    LEGACY_PROTOCOL_MAJOR, LEGACY_PROTOCOL_MINOR, PROTOCOL, Version,
};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn proto_files(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("read proto/") {
        let path = entry.expect("read proto/ entry").path();
        if path.is_dir() {
            proto_files(&path, files);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "proto")
        {
            files.push(path);
        }
    }
}

/// A digest of the schema under `proto/` that comment and whitespace edits leave unchanged.
fn proto_digest() -> String {
    let root = repository().join("proto");
    let mut files = Vec::new();
    proto_files(&root, &mut files);
    files.sort();
    let mut digest = Sha256::new();
    for file in files {
        let relative = file.strip_prefix(&root).unwrap().to_string_lossy();
        let text = std::fs::read_to_string(&file).expect("read a proto file");
        let schema = text
            .lines()
            .map(|line| {
                let code = line.split_once("//").map_or(line, |(code, _)| code);
                code.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        digest.update(relative.replace('\\', "/").as_bytes());
        digest.update([0]);
        digest.update(schema.as_bytes());
        digest.update([0]);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn lock_entry<'a>(lock: &'a str, key: &str) -> &'a str {
    lock.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
        .unwrap_or_else(|| panic!("proto/protocol.lock has no `{key}` line"))
        .trim()
}

#[test]
fn proto_changes_are_paired_with_a_protocol_version_decision() {
    let lock = std::fs::read_to_string(repository().join("proto/protocol.lock"))
        .expect("read proto/protocol.lock");
    let entry = lock_entry(&lock, "protocol");
    let locked = Version::parse(entry).unwrap_or_else(|| {
        panic!(
            "proto/protocol.lock names protocol `{entry}`; write it as MAJOR.MINOR.PATCH, such as 0.1.0"
        )
    });
    let legacy = lock_entry(&lock, "legacy");
    assert_eq!(
        (locked, legacy),
        (PROTOCOL, LEGACY_PROTOCOL_MAJOR.to_string().as_str()),
        "core/crates/protocol/src/negotiation.rs speaks protocol {PROTOCOL} (legacy major \
         {LEGACY_PROTOCOL_MAJOR}) but proto/protocol.lock names {locked} (legacy major {legacy}): \
         write `protocol {PROTOCOL}`, `legacy {LEGACY_PROTOCOL_MAJOR}`, and the current `sha256` \
         to proto/protocol.lock"
    );
    let (breaking, additive) = if PROTOCOL.major == 0 {
        (
            Version::new(0, PROTOCOL.minor + 1, 0),
            Version::new(0, PROTOCOL.minor, PROTOCOL.patch + 1),
        )
    } else {
        (
            Version::new(PROTOCOL.major + 1, 0, 0),
            Version::new(PROTOCOL.major, PROTOCOL.minor + 1, 0),
        )
    };
    let digest = proto_digest();
    assert_eq!(
        lock_entry(&lock, "sha256"),
        digest,
        "\n\nproto/ changed since proto/protocol.lock was written. Decide the protocol version \
         (see AGENTS.md, \"Changing proto/\"):\n\
         - Breaking, {breaking}: a peer from the last release would misread or refuse the change \
         (a removed, renamed or renumbered field, method or message; a changed type; a new \
         meaning for an old value), or would be less restricted by it, because it ignores a new \
         field that limits what a Task may do. Set PROTOCOL to {breaking} and \
         LEGACY_PROTOCOL_MAJOR to {next_legacy} in core/crates/protocol/src/negotiation.rs and \
         in each client copy, and write `legacy {next_legacy}` to proto/protocol.lock.\n\
         - Additive, {additive}: an addition a peer may ignore and stay correct and no less \
         restricted. Set PROTOCOL to {additive} there and in each client copy.\n\
         - Neither, when no release speaks {PROTOCOL} yet: that version already covers this \
         change.\n\
         Then write the version and this digest to proto/protocol.lock:\n\nsha256 {digest}\n",
        next_legacy = LEGACY_PROTOCOL_MAJOR + 1,
    );
}

/// Clients outside the Rust workspace keep their own copy of the version they speak.
#[test]
fn every_client_speaks_the_current_protocol_version() {
    for (file, declarations) in [
        (
            "sdks/typescript/src/gateway-client.ts",
            [
                format!("const PROTOCOL = \"{PROTOCOL}\";"),
                format!("const LEGACY_PROTOCOL_MAJOR = {LEGACY_PROTOCOL_MAJOR};"),
                format!("const LEGACY_PROTOCOL_MINOR = {LEGACY_PROTOCOL_MINOR};"),
            ],
        ),
        (
            "sdks/python/src/supertag/gateway_client.py",
            [
                format!("_PROTOCOL = \"{PROTOCOL}\""),
                format!("_LEGACY_PROTOCOL_MAJOR = {LEGACY_PROTOCOL_MAJOR}"),
                format!("_LEGACY_PROTOCOL_MINOR = {LEGACY_PROTOCOL_MINOR}"),
            ],
        ),
    ] {
        let text = std::fs::read_to_string(repository().join(file)).expect("read a client");
        for declaration in declarations {
            assert!(
                text.contains(&declaration),
                "{file} must declare `{declaration}` to speak the protocol this release speaks"
            );
        }
    }
}
