//! A Project's operator-directed initial Work Session.
//!
//! An operator who already knows a Project's first piece of work may leave a plan for it on the
//! Control Plane's machine. When the Project's first owner Run starts, the Control Plane starts
//! that Work Session on the Run's behalf before it answers `StartRun`. The owner's turn is
//! otherwise unchanged, except that the opening prompt of a Project an operator creates with a
//! deadline also carries the deadline-set notice. As a turn of its own, that notice would queue in
//! the owner's Session behind the turn that started the work.
//!
//! Off unless the Control Plane's environment sets `SUPERTAG_INITIAL_WORK_DIR` to an absolute path
//! with no symbolic links, naming a directory of mode 0700 that the Control Plane's user owns. A
//! Project's plan is a regular file in it, not a symbolic link, of mode 0600, with the same owner
//! and at most 64 KiB. Its name is the lowercase hex SHA-256 of the Project ID, plus `.json`. It
//! holds one JSON object with exactly these keys:
//!
//! ```json
//! {"version":1,"project":"ID","tag":"ID","host":"ID","workspace":"ID","base":"COMMIT",
//!  "outcome_sha256":"HEX","harness":"claude-code","instruction":"TEXT"}
//! ```
//!
//! - `project`, `tag`, `host`, `workspace`, and `base` must equal the Project, its owner Tag, the
//!   Worker Host starting the Run, and the Run's Workspace and base commit. A Workspace that
//!   follows a branch is refused: the Work Session would resolve the branch again, so the plan
//!   could not fix its base.
//! - `outcome_sha256` is the lowercase hex SHA-256 of the Project's stored outcome, byte for byte.
//!
//! Only the starting Run of a Project made by a create request qualifies. Later turns, Work
//! Sessions, and Projects made from a chat message or by delegation never do. Nothing in a prompt
//! or message is read here.
//!
//! The start is an ordinary [`Store::start_work_session`] under the Attempt credential `StartRun`
//! just minted, so its lease, permission, budget, placement, and capacity checks all apply. Its
//! operation ID is always `initial-work`, so a repeated start of the same Run, even by a new
//! Attempt, finds the first Work Session instead of starting another.
//!
//! No failure here fails `StartRun`: the owner's turn starts without the Work Session, and standard
//! error gets one line with the Project ID and a fixed reason, never the plan's text or path. A
//! repeated start of the Run reads the plan again. A missing plan is not reported.

use std::{
    ffi::CString,
    fs::{File, Metadata, OpenOptions},
    io::{ErrorKind, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::Row;
use supertag_protocol::{
    v2::{CreateProjectRequest, Run, StartRunResponse, StartWorkSessionRequest},
    valid_git_commit,
};

use super::{AttemptCall, HostAuthority, Store, StoreError};

const DIRECTORY_VARIABLE: &str = "SUPERTAG_INITIAL_WORK_DIR";
const OPERATION_ID: &str = "initial-work";
const TITLE: &str = "Initial work";
const HARNESS: &str = "claude-code";
/// Room for the longest instruction a Work Session takes, escaped.
const MAX_PLAN_BYTES: u64 = 64 * 1024;
/// For each of the two steps, reading the Project and starting its work. A Worker Host waits five
/// seconds for `StartRun`, so both must fit well inside that.
const TIME_LIMIT: Duration = Duration::from_millis(1_500);

/// Why no Work Session started: fixed text, safe to log.
type Refusal = &'static str;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    version: u64,
    project: String,
    tag: String,
    host: String,
    workspace: String,
    base: String,
    outcome_sha256: String,
    harness: String,
    instruction: String,
}

fn hex_sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn private(metadata: &Metadata, mode: u32) -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o7777 == mode
}

/// The plan for `project_id`, or `None` when the directory holds none.
fn read_plan(directory: &Path, project_id: &str) -> Result<Option<Plan>, Refusal> {
    const DIRECTORY: Refusal = "the plan directory is not a private directory";
    const FILE: Refusal = "the plan is not a private regular file";
    if !directory.is_absolute()
        || std::fs::canonicalize(directory).ok().as_deref() != Some(directory)
    {
        return Err(DIRECTORY);
    }
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)
        .map_err(|_| DIRECTORY)?;
    if !private(&directory.metadata().map_err(|_| DIRECTORY)?, 0o700) {
        return Err(DIRECTORY);
    }
    let name = CString::new(format!("{}.json", hex_sha256(project_id))).map_err(|_| FILE)?;
    // Opened beneath the directory just checked, so replacing its path changes nothing. A FIFO
    // does not block the open.
    // SAFETY: the descriptor is open and the name is NUL-terminated for the whole call.
    let descriptor = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if descriptor < 0 {
        return match std::io::Error::last_os_error().kind() {
            ErrorKind::NotFound => Ok(None),
            _ => Err(FILE),
        };
    }
    // SAFETY: openat just returned this open descriptor, which nothing else owns.
    let file = unsafe { File::from_raw_fd(descriptor) };
    let metadata = file.metadata().map_err(|_| FILE)?;
    if !metadata.is_file() || !private(&metadata, 0o600) {
        return Err(FILE);
    }
    let mut bytes = Vec::new();
    file.take(MAX_PLAN_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "the plan could not be read")?;
    if bytes.len() as u64 > MAX_PLAN_BYTES {
        return Err("the plan is too large");
    }
    parse(&bytes).map(Some)
}

fn parse(bytes: &[u8]) -> Result<Plan, Refusal> {
    const FORM: Refusal = "the plan does not have the expected form";
    // A derived struct also reads a JSON array of its values.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(FORM);
    }
    let plan: Plan = serde_json::from_slice(bytes).map_err(|_| FORM)?;
    if plan.version != 1 || plan.harness != HARNESS || plan.instruction.trim().is_empty() {
        return Err(FORM);
    }
    Ok(plan)
}

/// Checks that the plan names exactly the Project, Tag, Worker Host, Workspace, and commit the
/// Run has.
fn check(
    plan: &Plan,
    (project_id, outcome): (&str, &str),
    host_id: &str,
    run: &Run,
) -> Result<(), Refusal> {
    if plan.project != project_id {
        return Err("the plan names another Project");
    }
    if plan.outcome_sha256 != hex_sha256(outcome) {
        return Err("the plan names another outcome");
    }
    if plan.tag != run.tag_id {
        return Err("the plan names another Tag");
    }
    if plan.host != host_id {
        return Err("the plan names another Worker Host");
    }
    let workspace = run.workspace.as_ref().ok_or("the Run has no Workspace")?;
    if plan.workspace != workspace.workspace_id {
        return Err("the plan names another Workspace");
    }
    if !workspace.base_ref.is_empty() {
        return Err("the Workspace follows a branch instead of a commit");
    }
    if !valid_git_commit(&plan.base) || plan.base != workspace.base_commit {
        return Err("the plan names another base commit");
    }
    Ok(())
}

/// Whether an operator makes this Project directly: not by delegation, and with no conversation
/// or surface thread as its home.
fn directly_created(principal: &str, input: &CreateProjectRequest, home_run: Option<&str>) -> bool {
    principal.starts_with("operator:")
        && principal != "operator:delegation"
        && home_run.is_none()
        && input.notification_run_id.is_none()
}

/// Store errors can name other Sessions, so only their kind is logged.
fn refusal(error: StoreError) -> Refusal {
    match error {
        StoreError::InvalidArgument(_) => "the Work Session request is invalid",
        StoreError::NotFound(_) => "something the Work Session needs was not found",
        StoreError::Conflict(_) => "this Run already used the operation ID for other work",
        StoreError::FailedPrecondition(_) => {
            "a limit, placement, or permission check refused the Work Session"
        }
        StoreError::PermissionDenied => "the Run may not start a Work Session",
        StoreError::Storage(_) | StoreError::Data(_) => "a storage operation failed",
    }
}

impl Store {
    /// Starts each Project's initial Work Session from the operator's plan in `directory`; see
    /// `store/initial_work.rs`. A Store has no such directory until this sets it.
    pub fn with_initial_work_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.initial_work_dir = Some(directory.into());
        self
    }

    /// Takes the directory from `SUPERTAG_INITIAL_WORK_DIR`, when it is set.
    pub(crate) fn with_initial_work_from_environment(self) -> Self {
        match std::env::var_os(DIRECTORY_VARIABLE).filter(|value| !value.is_empty()) {
            Some(directory) => self.with_initial_work_dir(directory),
            None => self,
        }
    }

    /// Whether a new Project's opening turn carries its deadline-set notice instead of a second
    /// owner turn queued behind it: when this Store has a plan directory and an operator makes
    /// the Project directly, with no conversation or surface thread as its home.
    pub(crate) fn opens_with_deadline(
        &self,
        principal: &str,
        input: &CreateProjectRequest,
        home_run: Option<&str>,
    ) -> bool {
        self.initial_work_dir.is_some() && directly_created(principal, input, home_run)
    }

    /// Starts the initial Work Session `started`'s Run is due, if any. Call it after the start
    /// committed. It never fails the start, and reports why a plan started nothing.
    pub(super) async fn start_initial_work(
        &self,
        directory: &Path,
        host: &HostAuthority,
        started: &StartRunResponse,
    ) {
        let Some(run) = &started.run else {
            return;
        };
        let project = match tokio::time::timeout(TIME_LIMIT, self.starting_project(run)).await {
            Ok(Ok(Some(project))) => project,
            Ok(Ok(None)) => return,
            Ok(Err(_)) | Err(_) => {
                // terminal-safe: escape the identifier.
                eprintln!(
                    "Initial work for Run {:?} did not start: its Project could not be read.",
                    run.run_id
                );
                return;
            }
        };
        let credential = &started.attempt_credential;
        let work = self.start_planned_work(directory, host, run, credential, &project);
        let outcome = tokio::time::timeout(TIME_LIMIT, work)
            .await
            .unwrap_or(Err("it took too long"));
        if let Err(reason) = outcome {
            // terminal-safe: escape the identifier; the reason is fixed text.
            eprintln!(
                "Initial work for Project {:?} did not start: {reason}.",
                project.0
            );
        }
    }

    /// The ID and outcome of the Project whose starting Run `run` is, when a create request made
    /// it. A Project from a chat thread records no creator, one from a conversation records its
    /// home Run, and a delegated one is made by `operator:delegation`.
    async fn starting_project(&self, run: &Run) -> super::Result<Option<(String, String)>> {
        let row = sqlx::query(
            "SELECT project_id,outcome FROM supertag_v2_projects
             WHERE starting_run_id=$1 AND owner_tag_id=$2 AND session_id=$3
               AND created_by NOT IN ('','operator:delegation') AND home_run_id IS NULL",
        )
        .bind(&run.run_id)
        .bind(&run.tag_id)
        .bind(&run.session_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some((row.try_get("project_id")?, row.try_get("outcome")?)))
    }

    async fn start_planned_work(
        &self,
        directory: &Path,
        host: &HostAuthority,
        run: &Run,
        credential: &str,
        (project_id, outcome): &(String, String),
    ) -> Result<(), Refusal> {
        let (directory, id) = (directory.to_owned(), project_id.clone());
        let plan = tokio::task::spawn_blocking(move || read_plan(&directory, &id))
            .await
            .map_err(|_| "the plan could not be read")??;
        let Some(plan) = plan else {
            return Ok(());
        };
        check(&plan, (project_id, outcome), host.id(), run)?;
        let authority = self
            .resolve_attempt_credential(&Sha256::digest(credential.as_bytes()), AttemptCall::Data)
            .await
            .map_err(refusal)?
            .ok_or("the Attempt no longer holds its lease")?;
        Box::pin(self.start_work_session(
            &authority,
            &StartWorkSessionRequest {
                operation_id: OPERATION_ID.into(),
                title: TITLE.into(),
                instruction: plan.instruction,
                harness: Some(plan.harness),
            },
        ))
        .await
        .map_err(refusal)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use serde_json::{Value, json};
    use supertag_protocol::v2::WorkspaceSpec;

    use super::*;

    const BASE: &str = "1111111111111111111111111111111111111111";

    fn plan() -> Value {
        json!({
            "version": 1, "project": "launch", "tag": "lead", "host": "local",
            "workspace": "repo", "base": BASE, "outcome_sha256": hex_sha256("Ship it"),
            "harness": "claude-code", "instruction": "Build it",
        })
    }

    fn changed(key: &str, value: Value) -> Vec<u8> {
        let mut plan = plan();
        plan[key] = value;
        plan.to_string().into_bytes()
    }

    fn mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_plan_has_exactly_its_keys() {
        assert!(parse(plan().to_string().as_bytes()).is_ok());
        for bytes in [
            changed("version", json!(2)),
            changed("version", json!("1")),
            changed("harness", json!("codex")),
            changed("instruction", json!("  ")),
            changed("extra", json!(true)),
        ] {
            assert!(parse(&bytes).is_err());
        }
        for key in plan().as_object().unwrap().keys() {
            let mut missing = plan();
            missing.as_object_mut().unwrap().remove(key);
            assert!(parse(missing.to_string().as_bytes()).is_err(), "{key}");
        }
        let text = plan().to_string();
        let repeated = text.replacen('{', r#"{"tag":"lead","#, 1);
        assert!(parse(repeated.as_bytes()).is_err());
        assert!(parse(format!("{text}{text}").as_bytes()).is_err());
        let array = json!([
            1,
            "launch",
            "lead",
            "local",
            "repo",
            BASE,
            hex_sha256("Ship it"),
            "claude-code",
            "Build it"
        ]);
        assert!(parse(array.to_string().as_bytes()).is_err());
    }

    #[test]
    fn a_plan_matches_every_fact_of_the_run() {
        let run = |base_ref: &str| Run {
            tag_id: "lead".into(),
            workspace: Some(WorkspaceSpec {
                workspace_id: "repo".into(),
                base_commit: BASE.into(),
                base_ref: base_ref.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let project = ("launch", "Ship it");
        let good = parse(plan().to_string().as_bytes()).unwrap();
        assert_eq!(check(&good, project, "local", &run("")), Ok(()));
        assert!(check(&good, project, "local", &run("main")).is_err());
        assert!(check(&good, project, "local", &Run::default()).is_err());
        assert!(check(&good, ("launch", "Ship it\n"), "local", &run("")).is_err());
        for key in [
            "project",
            "tag",
            "host",
            "workspace",
            "base",
            "outcome_sha256",
        ] {
            let other = parse(&changed(key, json!("other"))).unwrap();
            assert!(check(&other, project, "local", &run("")).is_err(), "{key}");
        }
    }

    #[test]
    fn only_an_operators_own_request_creates_a_project_directly() {
        let plain = CreateProjectRequest::default();
        assert!(directly_created("operator:alice", &plain, None));
        for principal in ["client:alice", "user:alice", "operator:delegation"] {
            assert!(!directly_created(principal, &plain, None), "{principal}");
        }
        assert!(!directly_created("operator:alice", &plain, Some("run")));
        let threaded = CreateProjectRequest {
            notification_run_id: Some("run".into()),
            ..Default::default()
        };
        assert!(!directly_created("operator:alice", &threaded, None));
    }

    #[test]
    fn a_plan_is_read_only_from_a_private_file_in_a_private_directory() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        let directory = root.join("plans");
        std::fs::create_dir(&directory).unwrap();
        mode(&directory, 0o700);
        assert!(read_plan(&directory, "launch").unwrap().is_none());

        let file = directory.join(format!("{}.json", hex_sha256("launch")));
        std::fs::write(&file, plan().to_string()).unwrap();
        mode(&file, 0o600);
        assert!(read_plan(&directory, "launch").unwrap().is_some());
        assert!(read_plan(&directory, "other").unwrap().is_none());

        for open in [0o644, 0o640, 0o700, 0o400] {
            mode(&file, open);
            assert!(read_plan(&directory, "launch").is_err(), "{open:o}");
        }
        mode(&file, 0o600);
        for open in [0o755, 0o750, 0o1700] {
            mode(&directory, open);
            assert!(read_plan(&directory, "launch").is_err(), "{open:o}");
        }
        mode(&directory, 0o700);

        let link = root.join("link");
        symlink(&directory, &link).unwrap();
        assert!(read_plan(&link, "launch").is_err());
        assert!(read_plan(Path::new("plans"), "launch").is_err());
        assert!(read_plan(&root.join("absent"), "launch").is_err());

        let target = root.join("target.json");
        std::fs::rename(&file, &target).unwrap();
        symlink(&target, &file).unwrap();
        assert!(read_plan(&directory, "launch").is_err());
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        mode(&file, 0o600);
        assert!(read_plan(&directory, "launch").is_err());
        std::fs::remove_dir(&file).unwrap();

        std::fs::write(&file, vec![b' '; MAX_PLAN_BYTES as usize + 1]).unwrap();
        mode(&file, 0o600);
        assert_eq!(
            read_plan(&directory, "launch").unwrap_err(),
            "the plan is too large"
        );
    }
}
