//! A Workspace's landing check: one operator-chosen shell command, such as `make check`, that
//! must pass on a Session's merge with its target before the target moves to it. Like `setup`, it
//! runs on the machine that lands, outside any harness sandbox, with only a few host variables and
//! its own temporary directory, and every process it starts ends with it.
use std::{fs::DirBuilder, os::unix::fs::DirBuilderExt, path::Path, time::Duration};

use anyhow::{Result, ensure};
use tokio_util::sync::CancellationToken;

use crate::{
    paths,
    setup::{SETUP_TIMEOUT, Shell, ShellNotStarted, shell, validate_command},
};

/// A check runs for this long unless the Workspace sets `timeout-seconds`.
pub const DEFAULT_CHECK_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// The longest a check may run.
pub const MAX_CHECK_TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60);
/// Check output kept for the Session's follow-up Task.
pub const OUTPUT_TAIL_BYTES: usize = 16 * 1024;

/// A Workspace's check command and how long it may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub command: String,
    pub timeout: Duration,
}

impl Check {
    pub fn new(command: &str, timeout: Option<Duration>) -> Result<Self> {
        validate_command(command).map_err(|_| {
            anyhow::anyhow!(
                "a Workspace check command must be 1 to {} bytes",
                crate::setup::MAX_SETUP_COMMAND_BYTES
            )
        })?;
        let timeout = timeout.unwrap_or(DEFAULT_CHECK_TIMEOUT);
        ensure!(
            !timeout.is_zero() && timeout <= MAX_CHECK_TIMEOUT,
            "a Workspace check's timeout-seconds is 1 through {}",
            MAX_CHECK_TIMEOUT.as_secs()
        );
        Ok(Self {
            command: command.to_owned(),
            timeout,
        })
    }
}

/// What a check decided about one commit.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    /// Why it failed, ending with the command's untrusted output.
    Failed(String),
}

/// Runs the Workspace's `setup`, when it has one, and then `check`, in `checkout`, a checkout of
/// the commit to judge. `scratch`, a path with no symlink in it, holds the commands' temporary
/// directory; it must not exist. The check, and only it, also sees `variables`, which say what is
/// being judged; setup sees what it sees in a Task checkout.
pub async fn run(
    checkout: &Path,
    scratch: &Path,
    setup: Option<&str>,
    check: &Check,
    variables: &[(&str, &str)],
    cancel: &CancellationToken,
) -> Result<Verdict> {
    DirBuilder::new().mode(0o700).create(scratch)?;
    let temporary = scratch.join("tmp");
    DirBuilder::new().mode(0o700).create(&temporary)?;
    let verdict = async {
        if let Some(setup) = setup {
            let ran = judge(
                checkout,
                &temporary,
                setup,
                SETUP_TIMEOUT,
                "Workspace setup",
                &[],
                cancel,
            )
            .await?;
            if ran != Verdict::Passed {
                return Ok(ran);
            }
        }
        judge(
            checkout,
            &temporary,
            &check.command,
            check.timeout,
            "The Workspace's check",
            variables,
            cancel,
        )
        .await
    }
    .await;
    paths::remove_owned_directory(scratch)?;
    verdict
}

async fn judge(
    checkout: &Path,
    temporary: &Path,
    command: &str,
    limit: Duration,
    what: &str,
    variables: &[(&str, &str)],
    cancel: &CancellationToken,
) -> Result<Verdict> {
    Ok(
        match shell(
            checkout,
            temporary,
            command,
            limit,
            OUTPUT_TAIL_BYTES,
            variables,
            cancel,
        )
        .await
        {
            Ok(Shell::Passed) => Verdict::Passed,
            Ok(Shell::TimedOut) => Verdict::Failed(format!(
                "{what} did not finish within {} seconds.",
                limit.as_secs()
            )),
            Ok(Shell::Failed { status, output }) => {
                Verdict::Failed(format!("{what} failed ({status}). Its output:\n{output}"))
            }
            Err(error) => match error.downcast::<ShellNotStarted>() {
                Ok(ShellNotStarted(reason)) => {
                    Verdict::Failed(format!("{what} could not start: {reason}"))
                }
                Err(error) => return Err(error),
            },
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_check_passes_fails_and_times_out_with_its_output() {
        let temporary = tempfile::tempdir().unwrap();
        // Scratch paths are checked component by component, so resolve macOS's `/var` alias.
        let root = temporary.path().canonicalize().unwrap();
        let directory = Holder(root);
        let checkout = directory.path().join("checkout");
        std::fs::create_dir(&checkout).unwrap();
        let cancel = CancellationToken::new();
        let passing = Check::new("test -d .", None).unwrap();
        assert_eq!(
            run(
                &checkout,
                &directory.path().join("a"),
                None,
                &passing,
                &[],
                &cancel,
            )
            .await
            .unwrap(),
            Verdict::Passed
        );
        assert!(!directory.path().join("a").exists());

        let failing = Check::new("echo lint error in src/lib.rs; exit 3", None).unwrap();
        let Verdict::Failed(reason) = run(
            &checkout,
            &directory.path().join("b"),
            None,
            &failing,
            &[],
            &cancel,
        )
        .await
        .unwrap() else {
            panic!("the check passed");
        };
        assert!(reason.contains("exit status: 3"), "{reason}");
        assert!(reason.contains("lint error in src/lib.rs"), "{reason}");

        // Setup runs first, and its failure is the check's.
        let Verdict::Failed(reason) = run(
            &checkout,
            &directory.path().join("c"),
            Some("echo cannot install; exit 1"),
            &passing,
            &[],
            &cancel,
        )
        .await
        .unwrap() else {
            panic!("the check passed");
        };
        assert!(reason.starts_with("Workspace setup failed"), "{reason}");

        let slow = Check::new("sleep 30", Some(Duration::from_millis(200))).unwrap();
        let Verdict::Failed(reason) = run(
            &checkout,
            &directory.path().join("d"),
            None,
            &slow,
            &[],
            &cancel,
        )
        .await
        .unwrap() else {
            panic!("the check passed");
        };
        assert!(reason.contains("did not finish"), "{reason}");

        // The check sees what it judges; setup, which runs the same in a Task checkout, does not.
        let told = Check::new(
            r#"test "$SUPERTAG_SESSION_ID" = work/1 && test "$SUPERTAG_CANDIDATE_COMMIT" = abc"#,
            None,
        )
        .unwrap();
        assert_eq!(
            run(
                &checkout,
                &directory.path().join("e"),
                Some(r#"test -z "${SUPERTAG_SESSION_ID+set}""#),
                &told,
                &[
                    ("SUPERTAG_SESSION_ID", "work/1"),
                    ("SUPERTAG_CANDIDATE_COMMIT", "abc"),
                ],
                &cancel,
            )
            .await
            .unwrap(),
            Verdict::Passed
        );
    }

    struct Holder(std::path::PathBuf);
    impl Holder {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    #[test]
    fn checks_are_bounded() {
        assert!(Check::new("make check", None).is_ok());
        assert!(Check::new(" ", None).is_err());
        assert!(Check::new("make check", Some(Duration::ZERO)).is_err());
        assert!(
            Check::new(
                "make check",
                Some(MAX_CHECK_TIMEOUT + Duration::from_secs(1))
            )
            .is_err()
        );
    }
}
