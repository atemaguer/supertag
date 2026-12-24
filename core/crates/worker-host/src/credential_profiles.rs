//! Named credential profiles: other provider accounts a Worker Host's operator lets it run
//! Claude Code Attempts under, besides the host's own sign-in.
//!
//! The operator writes a private file that names each profile, the private file holding its
//! credential, and the Tags it may serve. The host advertises only the names. For an Attempt of a
//! Session bound to a profile, the Worklet reads the file and the credential again, and hands the
//! credential to that Attempt's Worker in place of the host's own; no other Worker sees it, and the
//! host's own credentials do not change. A profile that is unknown, not allowed for the Tag, or
//! unreadable fails the Attempt before its harness starts: nothing falls back to another account.
//!
//! No reason given here names a path or repeats what a file holds: reasons reach the Control Plane.

use std::{
    collections::BTreeMap,
    io::Read as _,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use serde::Deserialize;
use supertag_protocol::{MAX_CREDENTIAL_PROFILES, v2::HarnessKind, valid_credential_profile};

/// The variables a profile's credential may be handed to Claude Code in.
const VARIABLES: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];
/// `tags: ["*"]`: every Tag the host runs.
const EVERY_TAG: &str = "*";
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_CREDENTIAL_BYTES: u64 = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    profiles: BTreeMap<String, Profile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    variable: String,
    #[serde(rename = "credential-file")]
    credential_file: PathBuf,
    tags: Vec<String>,
}

/// The credential one Attempt runs with, instead of the host's own.
#[derive(Clone)]
pub(crate) struct ProfileCredential {
    pub(crate) profile: String,
    variable: String,
    value: String,
}

impl ProfileCredential {
    /// The provider variables the Attempt's Worker is assigned: the profile's one, and no other.
    pub(crate) fn variables(&self) -> BTreeMap<String, String> {
        BTreeMap::from([(self.variable.clone(), self.value.clone())])
    }
}

impl std::fmt::Debug for ProfileCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProfileCredential")
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

/// A host's credential profiles, by the file that configures them. The file is read again for
/// each Attempt, so removing a profile or a Tag from it takes effect at once.
#[derive(Clone, Debug, Default)]
pub struct CredentialProfiles {
    file: Option<PathBuf>,
    /// The profiles offered since the host started, in name order.
    names: Vec<String>,
}

/// Reads a private file of this user, up to `limit` bytes. The reason never names it.
fn read_private(path: &Path, limit: u64) -> std::result::Result<String, &'static str> {
    let file = supertag_local_state::open_private_read(path)
        .map_err(|_| "is missing, or is not a private file of the Worker Host's user")?;
    let mut value = String::new();
    file.take(limit + 1)
        .read_to_string(&mut value)
        .map_err(|_| "cannot be read as text")?;
    if value.len() as u64 > limit {
        return Err("is too large");
    }
    Ok(value)
}

fn read_file(path: &Path) -> Result<File> {
    let text = read_private(path, MAX_FILE_BYTES)
        .map_err(|reason| anyhow::anyhow!("the credential profiles file {reason}"))?;
    // serde's own message can repeat what the file holds.
    let file: File = serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("the credential profiles file is not in its format"))?;
    ensure!(
        file.version == 1,
        "the credential profiles file has an unsupported version"
    );
    ensure!(
        file.profiles.len() <= MAX_CREDENTIAL_PROFILES,
        "the credential profiles file names more than {MAX_CREDENTIAL_PROFILES} profiles"
    );
    ensure!(
        file.profiles
            .keys()
            .all(|name| valid_credential_profile(name)),
        "a credential profile's name is 1 to 63 lowercase letters, digits, and hyphens, starting with a letter or digit"
    );
    for (name, profile) in &file.profiles {
        ensure!(
            VARIABLES.contains(&profile.variable.as_str())
                || (cfg!(target_os = "macos")
                    && profile.variable == "CLAUDE_SECURESTORAGE_CONFIG_DIR"),
            "credential profile {name}: variable must be one of {}",
            if cfg!(target_os = "macos") {
                format!("{}, CLAUDE_SECURESTORAGE_CONFIG_DIR", VARIABLES.join(", "))
            } else {
                VARIABLES.join(", ")
            }
        );
        ensure!(
            profile.credential_file.is_absolute(),
            "credential profile {name}: credential-file must be an absolute path"
        );
        ensure!(
            !profile.tags.is_empty()
                && profile
                    .tags
                    .iter()
                    .all(|tag| tag == EVERY_TAG || supertag_protocol::valid_resource_id(tag)),
            "credential profile {name}: tags must list the Tag IDs it may serve, or \"*\" for every Tag this host runs"
        );
    }
    Ok(file)
}

fn read_credential(profile: &Profile) -> std::result::Result<String, &'static str> {
    #[cfg(target_os = "macos")]
    if profile.variable == "CLAUDE_SECURESTORAGE_CONFIG_DIR" {
        use std::os::unix::fs::MetadataExt;
        let path = &profile.credential_file;
        let metadata = path.symlink_metadata().map_err(|_| "is inaccessible")?;
        if !metadata.is_dir()
            || metadata.mode() & 0o077 != 0
            || path.canonicalize().ok().as_ref() != Some(path)
            || metadata.uid()
                != std::fs::metadata(std::env::var_os("HOME").ok_or("has no home")?)
                    .map_err(|_| "has no home")?
                    .uid()
        {
            return Err("must be a private owned directory without symlinks");
        }
        return path
            .to_str()
            .map(String::from)
            .ok_or("requires a UTF-8 directory");
    }
    let text = read_private(&profile.credential_file, MAX_CREDENTIAL_BYTES)?;
    let value = text.trim();
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err("does not hold one credential");
    }
    Ok(value.to_owned())
}

impl CredentialProfiles {
    /// Reads the profiles a host offers for `harness`, with a warning for each one left out because
    /// its credential could not be read. A file that is not in its format is an error.
    pub fn load(path: Option<PathBuf>, harness: HarnessKind) -> Result<(Self, Vec<String>)> {
        let Some(path) = path else {
            return Ok(Default::default());
        };
        ensure!(
            harness == HarnessKind::ClaudeCode,
            "credential profiles are supported only by the claude-code harness"
        );
        let file = read_file(&path)?;
        let mut names = Vec::new();
        let mut warnings = Vec::new();
        for (name, profile) in &file.profiles {
            match read_credential(profile) {
                Ok(_) => names.push(name.clone()),
                Err(reason) => warnings.push(format!(
                    "Credential profile {name} is not offered: its credential file {reason}"
                )),
            }
        }
        let profiles = Self {
            file: Some(path),
            names,
        };
        Ok((profiles, warnings))
    }

    /// The names this host advertises.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The credential an Attempt of `tag` bound to `name` runs with, read now, or why the host
    /// may not run it.
    pub(crate) fn resolve(
        &self,
        name: &str,
        tag: &str,
    ) -> std::result::Result<ProfileCredential, String> {
        let refused = |reason: &str| format!("Credential profile {name} {reason}");
        if !valid_credential_profile(name) {
            return Err("The Run names an invalid credential profile".into());
        }
        let Some(path) = &self.file else {
            return Err(refused("is not configured on this Worker Host"));
        };
        let file = read_file(path)
            .map_err(|_| refused("cannot be read from this Worker Host's configuration"))?;
        let Some(profile) = file.profiles.get(name) else {
            return Err(refused("is not configured on this Worker Host"));
        };
        if !profile
            .tags
            .iter()
            .any(|allowed| allowed == EVERY_TAG || allowed == tag)
        {
            return Err(refused("is not authorized for this Tag"));
        }
        let value = read_credential(profile).map_err(|reason| {
            refused(&format!("is misconfigured: its credential file {reason}"))
        })?;
        Ok(ProfileCredential {
            profile: name.to_owned(),
            variable: profile.variable.clone(),
            value,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    const CANARY: &str = "canary-profile-secret";

    fn write(path: &Path, text: &str, mode: u32) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn configure(directory: &Path, tags: &str) -> PathBuf {
        let credential = directory.join("backup.token");
        write(&credential, &format!("{CANARY}\n"), 0o600);
        let file = directory.join("profiles.json");
        write(
            &file,
            &format!(
                r#"{{"version":1,"profiles":{{"backup":{{"variable":"CLAUDE_CODE_OAUTH_TOKEN","credential-file":{:?},"tags":{tags}}}}}}}"#,
                credential
            ),
            0o600,
        );
        file
    }

    fn load(file: &Path) -> (CredentialProfiles, Vec<String>) {
        CredentialProfiles::load(Some(file.to_owned()), HarnessKind::ClaudeCode).unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keychain_profile_requires_a_private_canonical_directory() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let mut profile = Profile {
            variable: "CLAUDE_SECURESTORAGE_CONFIG_DIR".into(),
            credential_file: dir.clone(),
            tags: vec!["lead".into()],
        };
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(read_credential(&profile).unwrap(), dir.to_str().unwrap());
        let link = dir.join("alias");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        profile.credential_file = link;
        assert!(read_credential(&profile).is_err());
        profile.credential_file = dir.clone();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read_credential(&profile).is_err());
    }

    #[test]
    fn an_authorized_profile_replaces_every_provider_variable() {
        let directory = tempfile::tempdir().unwrap();
        let (profiles, warnings) = load(&configure(directory.path(), r#"["lead"]"#));
        assert!(warnings.is_empty());
        assert_eq!(profiles.names(), ["backup"]);
        let credential = profiles.resolve("backup", "lead").unwrap();
        assert_eq!(
            credential.variables(),
            BTreeMap::from([("CLAUDE_CODE_OAUTH_TOKEN".to_owned(), CANARY.to_owned())])
        );
        assert!(!format!("{credential:?}").contains(CANARY));
        assert!(!format!("{profiles:?}").contains(CANARY));
    }

    #[test]
    fn a_profile_that_is_unknown_unauthorized_or_unreadable_is_refused_without_a_path() {
        let directory = tempfile::tempdir().unwrap();
        let file = configure(directory.path(), r#"["lead"]"#);
        let (profiles, _) = load(&file);
        let mut refusals = vec![
            CredentialProfiles::default()
                .resolve("backup", "lead")
                .unwrap_err(),
            profiles.resolve("other", "lead").unwrap_err(),
            profiles.resolve("backup", "stranger").unwrap_err(),
            profiles.resolve("../backup", "lead").unwrap_err(),
        ];
        let credential = directory.path().join("backup.token");
        // Readable by others.
        write(&credential, CANARY, 0o644);
        refusals.push(profiles.resolve("backup", "lead").unwrap_err());
        // Not one credential.
        write(&credential, &format!("{CANARY} {CANARY}"), 0o600);
        refusals.push(profiles.resolve("backup", "lead").unwrap_err());
        write(&credential, "", 0o600);
        refusals.push(profiles.resolve("backup", "lead").unwrap_err());
        std::fs::remove_file(&credential).unwrap();
        refusals.push(profiles.resolve("backup", "lead").unwrap_err());
        // A Tag removed from the file, or a file broken since, is refused at the next Attempt.
        configure(directory.path(), r#"["other"]"#);
        refusals.push(profiles.resolve("backup", "lead").unwrap_err());
        write(&file, &format!("{{{CANARY}"), 0o600);
        refusals.push(profiles.resolve("backup", "lead").unwrap_err());
        for refusal in refusals {
            assert!(!refusal.contains(CANARY), "{refusal}");
            assert!(
                !refusal.contains(directory.path().to_str().unwrap()),
                "{refusal}"
            );
        }
    }

    #[test]
    fn a_host_offers_only_profiles_whose_credential_it_can_read() {
        let directory = tempfile::tempdir().unwrap();
        let file = configure(directory.path(), r#"["*"]"#);
        std::fs::remove_file(directory.path().join("backup.token")).unwrap();
        let (profiles, warnings) = load(&file);
        assert!(profiles.names().is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(!warnings[0].contains(directory.path().to_str().unwrap()));
    }

    #[test]
    fn a_malformed_file_is_an_error_that_repeats_nothing_from_it() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("profiles.json");
        for text in [
            format!("{{\"version\":1,\"profiles\":{{\"backup\":\"{CANARY}\"}}}}"),
            format!("{{\"version\":1,\"profiles\":{{}},\"{CANARY}\":1}}"),
            r#"{"version":2,"profiles":{}}"#.into(),
            r#"{"version":1,"profiles":{"Backup":{"variable":"ANTHROPIC_API_KEY","credential-file":"/x","tags":["*"]}}}"#.into(),
            r#"{"version":1,"profiles":{"backup":{"variable":"PATH","credential-file":"/x","tags":["*"]}}}"#.into(),
            r#"{"version":1,"profiles":{"backup":{"variable":"ANTHROPIC_API_KEY","credential-file":"x","tags":["*"]}}}"#.into(),
            r#"{"version":1,"profiles":{"backup":{"variable":"ANTHROPIC_API_KEY","credential-file":"/x","tags":[]}}}"#.into(),
        ] {
            write(&file, &text, 0o600);
            let error =
                CredentialProfiles::load(Some(file.clone()), HarnessKind::ClaudeCode).unwrap_err();
            let error = format!("{error:#}");
            assert!(!error.contains(CANARY), "{error}");
            assert!(!error.contains(file.to_str().unwrap()), "{error}");
        }
        assert!(CredentialProfiles::load(Some(file), HarnessKind::Codex).is_err());
    }
}
