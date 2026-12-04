#![cfg(feature = "test-fixtures")]

use std::{
    io::Write,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::{Mutex, Once},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};

/// How long a fixture may take to reach a state it is polled for. It only bounds a hang: every
/// wait returns as soon as its condition holds. The guardian's own limits (a 2 s stop grace, then
/// a 2 s sweep) fit well inside it even when a parallel test run starves these processes.
const WAIT: Duration = Duration::from_secs(30);

/// Run the freshly built `supertag` once before any test times it. macOS checks a new binary on
/// its first exec, which takes seconds for this one and longer while a parallel build or test run
/// is checking others. Without this, that one-time check landed inside every test's deadline.
fn warm_up() {
    static WARM: Once = Once::new();
    WARM.call_once(|| {
        // Without a bootstrap frame the guardian exits at once; only the exec matters.
        let _ = spawn(
            Command::new(env!("CARGO_BIN_EXE_supertag"))
                .args(["__adapter-guardian", "--adapter", "/bin/true"])
                .process_group(0)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .and_then(|mut child| child.wait());
    });
}

/// Held while this test binary spawns a process. macOS has no `pipe2`, so std creates a child's
/// stdin pipe with `pipe` and sets close-on-exec only afterwards; a parallel test forking in that
/// window hands the write end to its own child, and the guardian then never sees the pipe close.
static SPAWN: Mutex<()> = Mutex::new(());

fn spawn(command: &mut Command) -> std::io::Result<Child> {
    let _spawning = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    command.spawn()
}

struct Guardian(Child);

impl Guardian {
    fn launch(script: &str, marker: &Path) -> Result<(Self, ChildStdin)> {
        // On macOS std creates a child's stdin pipe with pipe() and only then marks it
        // close-on-exec, so a guardian spawned meanwhile by a parallel test would inherit this
        // pipe's write end and keep it open after the test drops it. Spawn one at a time.
        static SPAWN: Mutex<()> = Mutex::new(());
        let _spawning = SPAWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        warm_up();
        let mut guardian = Self(spawn(
            Command::new(env!("CARGO_BIN_EXE_supertag"))
                .args([
                    "__adapter-guardian",
                    "--adapter",
                    "/bin/sh",
                    "--",
                    "-c",
                    script,
                    "adapter-fixture",
                ])
                .arg(marker)
                .process_group(0)
                .stdin(Stdio::piped())
                .stderr(Stdio::null()),
        )?);
        let pipe = guardian.0.stdin.take().context("guardian bootstrap pipe")?;
        Ok((guardian, pipe))
    }

    fn wait_for_exit(&mut self) -> Result<ExitStatus> {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            ensure!(Instant::now() < deadline, "guardian did not exit");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Guardian {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none()
            && let Ok(group) = i32::try_from(self.0.id())
        {
            // The fixture created a new process group for these processes.
            unsafe { libc::kill(-group, libc::SIGKILL) };
            let _ = self.0.wait();
        }
    }
}

fn write_frame(pipe: &mut ChildStdin, launch_deadline: u64) -> Result<()> {
    pipe.write_all(&1_u32.to_le_bytes())?;
    pipe.write_all(&launch_deadline.to_le_bytes())?;
    pipe.write_all(&[42])?;
    Ok(())
}

#[test]
fn closing_the_host_pipe_stops_and_reaps_the_adapter() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("pid");
    let (mut guardian, mut pipe) = Guardian::launch(
        "test \"$(cat)\" = '*' || exit 1; printf '%s\\n' \"$$\" > \"$1\"; exec sleep 60",
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;

    let deadline = Instant::now() + WAIT;
    let pid: i32 = loop {
        if let Ok(contents) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = contents.trim().parse()
        {
            break pid;
        }
        ensure!(Instant::now() < deadline, "adapter did not record its PID");
        ensure!(
            guardian.0.try_wait()?.is_none(),
            "guardian exited before adapter startup"
        );
        thread::sleep(Duration::from_millis(10));
    };
    drop(pipe);
    assert!(!guardian.wait_for_exit()?.success());
    // Signal 0 checks the fixture PID without changing process state.
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    Ok(())
}

#[test]
fn an_expired_launch_frame_cannot_start_the_adapter() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let marker = directory.path().join("adapter-started");
    let (mut guardian, mut pipe) = Guardian::launch("touch \"$1\"", &marker)?;
    // One nanosecond after the monotonic clock's origin is already elapsed.
    write_frame(&mut pipe, 1)?;
    assert!(!guardian.wait_for_exit()?.success());
    assert!(!marker.exists());
    Ok(())
}

#[test]
fn closing_the_host_pipe_allows_the_adapter_to_reap_its_native_child() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("native-pid");
    let (mut guardian, mut pipe) = Guardian::launch(
        "cat >/dev/null; sleep 60 & native=$!; trap 'kill \"$native\"; wait \"$native\"; printf reaped > \"$1.reaped\"; exit 0' TERM; printf '%s\\n' \"$native\" > \"$1\"; wait \"$native\"",
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;
    let deadline = Instant::now() + WAIT;
    let pid: i32 = loop {
        if let Ok(contents) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = contents.trim().parse()
        {
            break pid;
        }
        ensure!(Instant::now() < deadline, "native child did not start");
        thread::sleep(Duration::from_millis(10));
    };
    drop(pipe);
    assert!(!guardian.wait_for_exit()?.success());
    assert!(
        pid_file.with_extension("reaped").exists(),
        "adapter did not reap its native child before guardian exit"
    );
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    Ok(())
}

#[test]
fn an_adapter_that_ignores_termination_is_forcibly_reaped() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("adapter-pid");
    let (mut guardian, mut pipe) = Guardian::launch(
        "cat >/dev/null; trap '' TERM; printf '%s\\n' \"$$\" > \"$1\"; exec sleep 60",
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;
    let deadline = Instant::now() + WAIT;
    let pid: i32 = loop {
        if let Ok(contents) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = contents.trim().parse()
        {
            break pid;
        }
        ensure!(Instant::now() < deadline, "adapter did not start");
        thread::sleep(Duration::from_millis(10));
    };
    drop(pipe);
    assert!(!guardian.wait_for_exit()?.success());
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    Ok(())
}

#[test]
fn a_stopped_guardian_cannot_launch_after_its_host_pipe_closes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let marker = directory.path().join("adapter-started");
    let (mut guardian, mut pipe) = Guardian::launch("touch \"$1\"", &marker)?;
    let pid = i32::try_from(guardian.0.id())?;
    // SAFETY: pid is the positive PID of this test's guardian child.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
    let deadline = Instant::now() + WAIT;
    loop {
        let mut status = 0;
        // SAFETY: status is a valid out pointer and pid is this test's child.
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG | libc::WUNTRACED) };
        if waited == pid {
            assert!(libc::WIFSTOPPED(status));
            break;
        }
        assert_eq!(waited, 0);
        ensure!(Instant::now() < deadline, "guardian did not stop");
        thread::sleep(Duration::from_millis(10));
    }
    write_frame(&mut pipe, u64::MAX)?;
    drop(pipe);
    // SAFETY: the stopped child remains our own guardian.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGCONT) }, 0);
    assert!(!guardian.wait_for_exit()?.success());
    assert!(!marker.exists());
    Ok(())
}

/// Starts `sleep 60` in a new session, so it is no longer in the adapter's process group, and
/// records its PID in the file `$1` only after it has left the group.
const DETACHED_SLEEP: &str = r#"perl -MPOSIX -e 'POSIX::setsid() >= 0 or die; open(my $f, ">", "$ARGV[0].tmp") or die; print $f "$$\n"; close($f); rename("$ARGV[0].tmp", $ARGV[0]) or die; exec("sleep", "60")' "$1""#;

fn read_pid(path: &Path) -> Result<i32> {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok(contents) = std::fs::read_to_string(path)
            && let Ok(pid) = contents.trim().parse()
        {
            return Ok(pid);
        }
        ensure!(
            Instant::now() < deadline,
            "the fixture did not record a PID"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until `pid` no longer exists. Its new parent may need a moment to reap it.
fn assert_gone(pid: i32) -> Result<()> {
    let deadline = Instant::now() + WAIT;
    loop {
        // Signal 0 checks the PID without changing process state.
        if unsafe { libc::kill(pid, 0) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            // Do not leave the fixture running when the assertion fails.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            anyhow::bail!("process {pid} survived the guardian");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_descendant_that_left_the_group_is_stopped_after_the_adapter_succeeds() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("detached-pid");
    // The adapter outlives several scans, as a harness does that spawns a detached tool.
    let (mut guardian, mut pipe) = Guardian::launch(
        // It exits only after the tool has left the group, however slowly the tool starts, so the
        // guardian sees a detached process rather than a group member left running.
        &format!(
            "cat >/dev/null; {DETACHED_SLEEP} & while [ ! -s \"$1\" ]; do sleep 0.01; done; sleep 1; exit 0"
        ),
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;
    let pid = read_pid(&pid_file)?;
    // A process outside the group is not the adapter's failure to clean up.
    assert!(guardian.wait_for_exit()?.success());
    assert_gone(pid)
}

#[test]
fn a_descendant_that_left_the_group_is_stopped_when_the_host_pipe_closes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("detached-pid");
    let (mut guardian, mut pipe) = Guardian::launch(
        &format!("cat >/dev/null; {DETACHED_SLEEP} & exec sleep 60"),
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;
    // No pause for a periodic scan: the guardian records the adapter's processes before it
    // stops the adapter, so a tool that detached just before the Host left is still found.
    let pid = read_pid(&pid_file)?;
    drop(pipe);
    assert!(!guardian.wait_for_exit()?.success());
    assert_gone(pid)
}

/// A double fork orphans the detached process before any scan can see it. Only a subreaper
/// adopts it; macOS has none, so this case is Linux-only.
#[cfg(target_os = "linux")]
#[test]
fn an_orphaned_double_fork_is_stopped_after_the_adapter_exits() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("orphan-pid");
    let (mut guardian, mut pipe) = Guardian::launch(
        // The middle process waits until the detached one has left the group, then exits.
        &format!(
            "cat >/dev/null; ({DETACHED_SLEEP} & while [ ! -s \"$1\" ]; do sleep 0.01; done); exit 0"
        ),
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;
    let pid = read_pid(&pid_file)?;
    assert!(guardian.wait_for_exit()?.success());
    assert_gone(pid)
}

#[test]
fn a_group_member_left_running_fails_the_adapter_and_is_stopped() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let pid_file = directory.path().join("member-pid");
    let (mut guardian, mut pipe) = Guardian::launch(
        "cat >/dev/null; sleep 60 & printf '%s\\n' \"$!\" > \"$1\"; exit 0",
        &pid_file,
    )?;
    write_frame(&mut pipe, u64::MAX)?;
    let pid = read_pid(&pid_file)?;
    assert!(!guardian.wait_for_exit()?.success());
    assert_gone(pid)
}
