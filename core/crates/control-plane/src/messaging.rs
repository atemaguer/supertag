//! Tests of `supertag-messaging` on the Control Plane's migrated schema, and of the boundary
//! between the two crates.
mod digest_tests;
mod tests;

use std::path::Path;

/// `supertag-messaging` alone writes its tables: a statement anywhere else that inserts into,
/// updates, or deletes from one would keep a second path to the same rows.
#[test]
fn only_the_messaging_crate_writes_its_tables() {
    fn check(directory: &Path, violations: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path, violations);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                continue;
            }
            // One space between words, so a statement split over lines reads the same.
            let source = std::fs::read_to_string(&path).unwrap();
            let words = source.split_whitespace().collect::<Vec<_>>().join(" ");
            for table in supertag_messaging::TABLES {
                for statement in ["INSERT INTO", "UPDATE", "DELETE FROM"] {
                    for (at, _) in words.match_indices(&format!("{statement} {table}")) {
                        let end = at + statement.len() + 1 + table.len();
                        let next = words[end..].chars().next().unwrap_or(' ');
                        if !(next.is_alphanumeric() || next == '_') {
                            violations.push(format!("{}: {statement} {table}", path.display()));
                        }
                    }
                }
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut violations = Vec::new();
    for name in ["control-plane", "api", "cli", "gateway", "worker-host"] {
        check(&crates.join(name).join("src"), &mut violations);
    }
    assert!(violations.is_empty(), "{violations:#?}");
}
