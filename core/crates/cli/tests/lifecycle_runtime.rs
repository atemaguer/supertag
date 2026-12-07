//! Native lifecycle commands through the shipped binary: `init`, `up` in the background and
//! under a service unit, `down`, `ps`, `logs`, `status`, `version`, and `config`.
#[path = "support/children.rs"]
mod children;
#[path = "../../../test-support/executables.rs"]
mod executables;
use children::reaped;
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    str::FromStr,
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, Connection, Executor, PgConnection, postgres::PgConnectOptions};
use tempfile::TempDir;
use uuid::Uuid;

const BIN: &str = env!("CARGO_BIN_EXE_supertag");
const ADAPTER: &str = env!("CARGO_BIN_EXE_supertag-fixture-adapter");
const WAIT: Duration = Duration::from_secs(30);

/// A private machine: its own HOME, PATH, and state directory.
struct Machine {
    _temp: TempDir,
    home: PathBuf,
    state: PathBuf,
    bin: PathBuf,
    extra: Vec<(String, String)>,
}

impl Machine {
    fn new() -> Result<Self> {
        let temp = TempDir::new()?;
        let home = temp.path().join("home");
        let bin = temp.path().join("bin");
        fs::create_dir_all(&home)?;
        fs::create_dir_all(&bin)?;
        Ok(Self {
            state: home.join(".supertag"),
            home,
            bin,
            _temp: temp,
            extra: Vec::new(),
        })
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = reaped(Command::new(BIN));
        command
            .args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", self.bin.display()),
            )
            .env("TMPDIR", std::env::temp_dir())
            .envs(self.extra.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .current_dir(&self.home)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(150);
        loop {
            if child.try_wait()?.is_some() {
                return Ok(child.wait_with_output()?);
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let output = child.wait_with_output()?;
                anyhow::bail!(
                    "supertag {} timed out: {}{}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn ok(&self, args: &[&str]) -> Result<String> {
        let output = self.run(args)?;
        ensure!(
            output.status.success(),
            "supertag {} failed: {}{}\nsupervisor log:\n{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            fs::read_to_string(self.state.join("logs/supervisor.log")).unwrap_or_default()
        );
        Ok(String::from_utf8(output.stdout)?)
    }

    fn fails(&self, args: &[&str]) -> Result<String> {
        let output = self.run(args)?;
        ensure!(
            !output.status.success(),
            "supertag {} unexpectedly succeeded: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stdout)
        );
        Ok(String::from_utf8(output.stderr)?)
    }

    /// Write a supertag.yaml that runs a Control Plane and one Worker Host, `laptop`, on the
    /// fixture adapter.
    fn configure(&self, adapter_args: &[&str]) -> Result<()> {
        fs::create_dir_all(&self.state)?;
        fs::set_permissions(&self.state, fs::Permissions::from_mode(0o700))?;
        write_yaml(
            &self.state.join("supertag.yaml"),
            &json!({
                "services": {
                    "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"]},
                    "laptop": {"type": "host", "adapter": ADAPTER, "adapter-args": adapter_args},
                },
            }),
        )
    }

    fn ps(&self) -> Result<Value> {
        Ok(serde_json::from_str(
            &self.ok(&["ps", "--output", "json"])?,
        )?)
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        // Never leak a background supervisor from a failed assertion.
        if let Ok(text) = fs::read_to_string(self.state.join("supervisor.json"))
            && let Ok(status) = serde_json::from_str::<Value>(&text)
            && let Some(pid) = status["pid"].as_i64()
        {
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
            let deadline = Instant::now() + WAIT;
            while alive(pid as u32) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn pids(ps: &Value) -> Vec<u32> {
    let mut pids: Vec<u32> = ps["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|service| service["pid"].as_u64().map(|pid| pid as u32))
        .collect();
    if let Some(pid) = ps["supervisor"]["pid"].as_u64() {
        pids.push(pid as u32);
    }
    pids
}

fn service<'a>(ps: &'a Value, name: &str) -> Result<&'a Value> {
    ps["services"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|service| service["service"] == name)
        .with_context(|| format!("service {name} missing from {ps}"))
}

fn wait_gone(pids: &[u32]) -> Result<()> {
    let deadline = Instant::now() + WAIT;
    while pids.iter().any(|pid| alive(*pid)) {
        ensure!(
            Instant::now() < deadline,
            "processes {pids:?} outlived supertag down"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn write_yaml(path: &Path, value: &Value) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[test]
fn background_up_runs_until_down_and_reports_through_ps_logs_status_and_version() -> Result<()> {
    let machine = Machine::new()?;
    let state = machine.state.to_str().unwrap().to_owned();
    // Nothing is set up yet, so ps names supertag init.
    let ps = machine.ok(&["ps"])?;
    assert!(
        ps.contains("SuperTag isn't set up on this machine yet") && ps.contains("supertag init"),
        "{ps}"
    );
    assert!(
        machine
            .ok(&["down"])?
            .contains("SuperTag is not running on this machine.")
    );
    machine.configure(&[])?;
    let up = ["up"];

    let started = machine.ok(&up)?;
    assert!(
        started.contains("Started SuperTag in the background"),
        "{started}"
    );
    let ps = machine.ps()?;
    assert_eq!(ps["supervisor"]["mode"], "background");
    // Even without a surface or notify destination, `up` runs the Gateway clients connect to.
    for name in ["control-plane", "gateway", "laptop"] {
        assert_eq!(service(&ps, name)?["state"], "running", "{ps}");
    }
    let host = service(&ps, "laptop")?;
    assert_eq!(host["connected"], true, "{ps}");
    assert_eq!(host["draining"], false, "{ps}");
    // The supervisor, the Control Plane, the Gateway, and the Worker Host.
    let first = pids(&ps);
    assert_eq!(first.len(), 4);
    assert!(first.iter().all(|pid| alive(*pid)));
    let text = machine.ok(&["ps"])?;
    assert!(
        text.contains("SERVICE") && text.contains("laptop") && text.contains("connected"),
        "{text}"
    );

    // An unchanged `up` leaves the running supervisor alone.
    let again = machine.ok(&up)?;
    assert!(again.contains("left alone"), "{again}");
    assert_eq!(pids(&machine.ps()?), first);

    // The operator API answers through the background services.
    let gateway = ["--state-directory", &state];
    let tag = machine.ok(&[
        &["tag", "put"][..],
        &gateway,
        &["lead", "--instructions", "Lead."],
    ]
    .concat())?;
    assert!(tag.contains("\"lead\""), "{tag}");
    let status: Value = serde_json::from_str(&machine.ok(&["status", "--output", "json"])?)?;
    assert_eq!(status["worker_hosts"][0]["id"], "laptop", "{status}");
    assert_eq!(status["tags"][0]["id"], "lead", "{status}");
    assert_eq!(status["inbox"]["items"], 0);
    let text = machine.ok(&["status"])?;
    assert!(text.starts_with("Worker Hosts\n  laptop  ready"), "{text}");
    assert!(text.contains("\nTags\n  lead  any harness\n"), "{text}");

    let version: Value = serde_json::from_str(&machine.ok(&["version", "--output", "json"])?)?;
    assert_eq!(version["cli"], env!("CARGO_PKG_VERSION"));
    assert_eq!(version["local_services"]["running"], true);
    assert_eq!(version["local_services"]["matches_cli"], true);
    let protocol = supertag_protocol::negotiation::PROTOCOL.to_string();
    assert_eq!(version["protocol"], protocol.as_str());
    let text = machine.ok(&["version"])?;
    let cli = env!("CARGO_PKG_VERSION");
    assert!(
        text.starts_with(&format!(
            "supertag {cli} (protocol {protocol})\nLocal services: {cli} (protocol {protocol}), process "
        )),
        "{text}"
    );
    assert!(
        machine
            .ok(&["--version"])?
            .contains(env!("CARGO_PKG_VERSION"))
    );

    // Each service logs to its own file; several are prefixed with their names.
    let endpoint = status_endpoint(&machine)?;
    let logs = machine.ok(&["logs"])?;
    assert!(logs.contains(&format!("supervisor | {endpoint}")), "{logs}");
    assert_eq!(machine.ok(&["logs", "supervisor"])?.trim(), endpoint);
    assert!(machine.state.join("logs/hosts/laptop.log").exists());
    assert!(
        machine
            .fails(&["logs", "nope"])?
            .contains("nope is not a service")
    );
    let mut follow = machine
        .command(&["logs", "-f", "supervisor"])
        .stdout(Stdio::piped())
        .spawn()?;
    let line = first_line(&mut follow)?;
    assert_eq!(line.trim(), endpoint);
    unsafe {
        libc::kill(follow.id() as i32, libc::SIGTERM);
    }
    ensure!(follow.wait()?.success(), "logs -f did not stop cleanly");

    // Down drains the local host, stops everything, and the next up returns it to service.
    let down = machine.ok(&["down"])?;
    assert!(down.contains("Stopped SuperTag"), "{down}");
    wait_gone(&first)?;
    assert!(machine.ok(&["ps"])?.contains("not running"));
    let version: Value = serde_json::from_str(&machine.ok(&["version", "--output", "json"])?)?;
    assert_eq!(version["local_services"]["running"], false);
    assert!(!machine.state.join("supervisor.json").exists());
    assert!(!machine.state.join("endpoint").exists());
    assert!(machine.fails(&["status"])?.contains("not running"));

    machine.ok(&up)?;
    let ps = machine.ps()?;
    assert_eq!(service(&ps, "laptop")?["draining"], false, "{ps}");
    assert!(!machine.state.join("drained-hosts").exists());
    let second = pids(&ps);
    assert!(second.iter().all(|pid| !first.contains(pid)));
    machine.ok(&["down", "--force"])?;
    wait_gone(&second)?;
    Ok(())
}

fn status_endpoint(machine: &Machine) -> Result<String> {
    let status: Value =
        serde_json::from_str(&fs::read_to_string(machine.state.join("supervisor.json"))?)?;
    Ok(status["endpoint"].as_str().context("endpoint")?.to_owned())
}

fn first_line(child: &mut Child) -> Result<String> {
    let stdout = child.stdout.take().context("stdout")?;
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = send.send(line);
    });
    Ok(receive.recv_timeout(WAIT)?)
}

/// A Worklet that does not become ready fails `up`, which names it, while the other Worker Host
/// keeps running and the supervisor retries the failing one.
#[test]
fn up_names_a_worklet_that_did_not_become_ready_and_keeps_the_others_running() -> Result<()> {
    let machine = Machine::new()?;
    // The Worklet refuses a Skill catalog that is a symlink when it starts.
    let skills = machine.home.join("skills");
    fs::create_dir_all(&skills)?;
    let linked = machine.home.join("linked-skills");
    std::os::unix::fs::symlink(&skills, &linked)?;
    fs::create_dir_all(&machine.state)?;
    fs::set_permissions(&machine.state, fs::Permissions::from_mode(0o700))?;
    write_yaml(
        &machine.state.join("supertag.yaml"),
        &json!({
            "services": {
                "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"]},
                "builder": {"type": "host", "adapter": ADAPTER},
                "broken": {"type": "host", "adapter": ADAPTER, "skills": linked},
            },
        }),
    )?;
    let output = machine.run(&["up"])?;
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    ensure!(
        !output.status.success(),
        "up succeeded with a broken Worklet: {stdout}{stderr}"
    );
    assert!(
        stderr.contains("Worklet broken did not become ready"),
        "{stdout}{stderr}"
    );
    assert!(!stderr.contains("builder"), "{stderr}");
    let ps = machine.ps()?;
    let builder = service(&ps, "builder")?;
    assert_eq!(builder["state"], "running", "{ps}");
    assert!(alive(builder["pid"].as_u64().context("builder pid")? as u32));
    assert_eq!(service(&ps, "broken")?["state"], "failing", "{ps}");
    let running = pids(&ps);
    machine.ok(&["down", "--force"])?;
    wait_gone(&running)
}

#[test]
fn configured_services_restart_on_change_render_config_and_refuse_unknown_names() -> Result<()> {
    let machine = Machine::new()?;
    fs::create_dir_all(&machine.state)?;
    fs::set_permissions(&machine.state, fs::Permissions::from_mode(0o700))?;
    let file = machine.state.join("supertag.yaml");
    let mut config = json!({
        "name": "lifecycle",
        "services": {
            "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"]},
            "builder": {"type": "host", "adapter": ADAPTER},
        },
    });
    assert!(
        machine
            .fails(&["config"])?
            .contains("supertag init writes one")
    );
    write_yaml(&file, &config)?;
    let rendered = machine.ok(&["config"])?;
    assert!(
        rendered.starts_with(&format!("# {}\n", file.canonicalize()?.display())),
        "{rendered}"
    );
    assert!(rendered.contains("name: lifecycle\n"), "{rendered}");
    assert!(rendered.contains("  builder:\n    adapter: "), "{rendered}");
    assert!(rendered.contains("    restart: \"no\"\n"), "{rendered}");
    assert!(rendered.contains("version: 1\n"), "{rendered}");
    assert_eq!(
        machine.ok(&["config", "--services"])?,
        "builder\ncontrol-plane\n"
    );

    machine.ok(&["up"])?;
    let ps = machine.ps()?;
    assert_eq!(service(&ps, "builder")?["state"], "running", "{ps}");
    assert_eq!(service(&ps, "builder")?["worker_host_id"], "builder");
    let first = pids(&ps);
    assert!(machine.ok(&["up"])?.contains("left alone"));

    // An added host starts beside the running services, which keep running.
    config["services"]["reviewer"] = json!({"type": "host", "adapter": ADAPTER});
    write_yaml(&file, &config)?;
    assert!(machine.ok(&["config", "--services"])?.contains("reviewer"));
    let added = machine.ok(&["up"])?;
    assert!(added.contains("Started Worker Host reviewer."), "{added}");
    assert!(!added.contains("Restarted"), "{added}");
    let ps = machine.ps()?;
    assert!(first.iter().all(|pid| pids(&ps).contains(pid)), "{ps}");
    assert_eq!(service(&ps, "reviewer")?["state"], "running", "{ps}");
    assert!(machine.state.join("logs/hosts/reviewer.log").exists());
    machine.ok(&["logs", "reviewer"])?;
    let second = pids(&ps);
    assert!(machine.ok(&["up", "--force"])?.contains("left alone"));

    // A Control Plane change restarts everything; --force does so without waiting.
    config["services"]["control-plane"]["time-zone"] = json!("Europe/Berlin");
    write_yaml(&file, &config)?;
    let forced = machine.ok(&["up", "--force"])?;
    assert!(forced.contains("every service restarts"), "{forced}");
    assert!(forced.contains("Started SuperTag"), "{forced}");
    wait_gone(&second)?;
    let ps = machine.ps()?;
    assert_eq!(service(&ps, "reviewer")?["state"], "running", "{ps}");

    // A host the file no longer names keeps the state the Worker Host enrolled with until it is
    // revoked; the next up then removes it.
    let reviewer_state = machine.state.join("hosts/reviewer");
    assert!(reviewer_state.join("enrollment.json").exists());
    let reviewer = service(&ps, "reviewer")?["pid"]
        .as_u64()
        .context("reviewer pid")? as u32;
    let builder = service(&ps, "builder")?["pid"]
        .as_u64()
        .context("builder pid")? as u32;
    config["services"]
        .as_object_mut()
        .context("services")?
        .remove("reviewer");
    write_yaml(&file, &config)?;
    // A removed host stops; the others keep running.
    let removed = machine.ok(&["up"])?;
    assert!(
        removed.contains("Stopped Worker Host reviewer."),
        "{removed}"
    );
    wait_gone(&[reviewer])?;
    assert!(alive(builder));
    assert!(
        removed.contains(&format!(
            "Host service reviewer is no longer in supertag.yaml, but Worker Host reviewer is still enrolled. Retire it with supertag host revoke reviewer --state-directory {};",
            machine.state.display()
        )),
        "{removed}"
    );
    assert!(reviewer_state.join("enrollment.json").exists());
    let state_arg = machine.state.to_str().context("state path")?;
    machine.ok(&["host", "revoke", "reviewer", "--state-directory", state_arg])?;
    let retired = machine.ok(&["up"])?;
    assert!(retired.contains("left alone"), "{retired}");
    assert!(
        retired.contains("Removed host service reviewer's state")
            && retired.contains("Worker Host reviewer is revoked"),
        "{retired}"
    );
    assert!(!reviewer_state.exists());
    let ps = machine.ps()?;

    // Host names never collide with the fixed services' logs.
    let mut reserved = config.clone();
    reserved["services"]["gateway"] = json!({"type": "host", "adapter": ADAPTER});
    let reserved_file = machine.home.join("reserved.yaml");
    write_yaml(&reserved_file, &reserved)?;
    assert!(
        machine
            .fails(&["config", "--file", reserved_file.to_str().unwrap()])?
            .contains("a host cannot be named gateway")
    );

    let second = pids(&ps);
    machine.ok(&["down"])?;
    wait_gone(&second)?;
    // Stopped configured services are still listed from the file.
    let ps = machine.ps()?;
    assert!(ps["supervisor"].is_null());
    assert_eq!(service(&ps, "builder")?["state"], "stopped");

    // An invalid file fails before anything starts.
    fs::write(&file, "services: {broken: {type: nope}}\n")?;
    assert!(machine.fails(&["up"])?.contains("invalid or unsupported"));
    assert!(
        machine
            .fails(&["config"])?
            .contains("invalid or unsupported")
    );
    assert!(machine.ok(&["ps"])?.contains("not running"));
    Ok(())
}

#[cfg(target_os = "macos")]
const FAKE_LAUNCHCTL: &str = r#"#!/bin/sh
# Records calls and runs a LaunchAgent's program directly instead of in the user's session.
dir="$FAKE_LAUNCHD_DIR"
echo "$*" >> "$dir/calls"
label_of() { echo "${1##*/}"; }
case "$1" in
  print)
    pid=$(cat "$dir/$(label_of "$2").pid" 2>/dev/null) || exit 113
    kill -0 "$pid" 2>/dev/null || exit 113
    ;;
  bootstrap)
    plist="$3"
    /usr/bin/plutil -lint "$plist" >/dev/null || exit 5
    label=$(/usr/bin/plutil -extract Label raw -o - "$plist") || exit 5
    out=$(/usr/bin/plutil -extract StandardOutPath raw -o - "$plist") || exit 5
    wd=$(/usr/bin/plutil -extract WorkingDirectory raw -o - "$plist") || exit 5
    p=$(/usr/bin/plutil -extract EnvironmentVariables.PATH raw -o - "$plist")
    h=$(/usr/bin/plutil -extract EnvironmentVariables.HOME raw -o - "$plist")
    m=$(/usr/bin/plutil -extract EnvironmentVariables.SUPERTAG_SUPERVISOR_MODE raw -o - "$plist")
    set --
    i=0
    while arg=$(/usr/bin/plutil -extract "ProgramArguments.$i" raw -o - "$plist" 2>/dev/null); do
      set -- "$@" "$arg"
      i=$((i + 1))
    done
    (cd "$wd" && exec env -i PATH="$p" HOME="$h" SUPERTAG_SUPERVISOR_MODE="$m" "$@") >>"$out" 2>&1 </dev/null &
    echo $! > "$dir/$label.pid"
    ;;
  bootout)
    label=$(label_of "$2")
    pid=$(cat "$dir/$label.pid" 2>/dev/null) || exit 113
    kill -TERM "$pid" 2>/dev/null
    i=0
    while kill -0 "$pid" 2>/dev/null && [ $i -lt 900 ]; do sleep 0.1; i=$((i + 1)); done
    rm -f "$dir/$label.pid"
    ;;
  *) exit 64 ;;
esac
"#;

/// Put the recording launchctl on this machine's PATH; returns where it records calls.
#[cfg(target_os = "macos")]
fn fake_launchd(machine: &mut Machine) -> Result<PathBuf> {
    let launchd = machine.home.join("fake-launchd");
    fs::create_dir_all(&launchd)?;
    let fake = machine.bin.join("launchctl");
    executables::write_executable(&fake, FAKE_LAUNCHCTL, 0o755)?;
    machine
        .extra
        .push(("FAKE_LAUNCHD_DIR".into(), launchd.to_str().unwrap().into()));
    Ok(launchd)
}

/// A private state directory holding a supertag.yaml.
#[cfg(target_os = "macos")]
fn state_with(directory: &Path, config: &Value) -> Result<PathBuf> {
    fs::create_dir_all(directory)?;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    let file = directory.join("supertag.yaml");
    write_yaml(&file, config)?;
    Ok(file)
}

#[cfg(target_os = "macos")]
#[test]
fn restart_unless_stopped_installs_a_launchd_unit_that_down_stops_and_removes() -> Result<()> {
    let mut machine = Machine::new()?;
    let launchd = fake_launchd(&mut machine)?;
    fs::create_dir_all(&machine.state)?;
    fs::set_permissions(&machine.state, fs::Permissions::from_mode(0o700))?;
    let file = machine.state.join("supertag.yaml");
    write_yaml(
        &file,
        &json!({
            "name": "unit-test",
            "services": {
                "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"], "restart": "unless-stopped"},
                "builder": {"type": "host", "adapter": ADAPTER, "restart": "unless-stopped"},
            },
        }),
    )?;
    let plist = machine
        .home
        .join("Library/LaunchAgents/ai.supertag.unit-test.plist");

    let up = machine.ok(&["up"])?;
    assert!(
        up.contains(&format!("Installed {}", plist.display())),
        "{up}"
    );
    assert!(up.contains("under its service unit"), "{up}");
    let text = fs::read_to_string(&plist)?;
    assert!(text.contains("<string>--foreground</string>"), "{text}");
    assert!(
        text.contains(&format!(
            "<string>{}</string>",
            file.canonicalize()?.display()
        )),
        "{text}"
    );
    let ps = machine.ps()?;
    assert_eq!(ps["supervisor"]["mode"], "service");
    assert_eq!(ps["supervisor"]["unit"], plist.to_str().unwrap());
    assert_eq!(service(&ps, "builder")?["state"], "running", "{ps}");
    let first = pids(&ps);
    assert!(machine.ok(&["up"])?.contains("left alone"));
    let mut status: Value =
        serde_json::from_str(&fs::read_to_string(machine.state.join("supervisor.json"))?)?;

    let down = machine.ok(&["down"])?;
    assert!(
        down.contains("Its service unit starts it again when you log in"),
        "{down}"
    );
    wait_gone(&first)?;
    assert!(
        plist.exists(),
        "down without --remove-services keeps the unit"
    );
    let calls = fs::read_to_string(launchd.join("calls"))?;
    assert!(calls.contains("bootout gui/"), "{calls}");

    // The unit runs an earlier release, as after an upgrade replaced the binary: `up` stops
    // it through launchd and starts the unit again with this build.
    let object = status.as_object_mut().context("status")?;
    object.remove("protocols");
    object.remove("protocol_minor");
    object.remove("protocol");
    object.remove("executable");
    let template = machine.home.join("old-status.json");
    fs::write(&template, serde_json::to_vec(&status)?)?;
    let mut old = old_supervisor(&machine, &template)?;
    fs::write(
        launchd.join("ai.supertag.unit-test.pid"),
        format!("{}\n", old.id()),
    )?;
    // Reap it as soon as it exits: launchctl waits for the process to be gone.
    let old = std::thread::spawn(move || old.wait());
    let upgraded = machine.ok(&["up"])?;
    ensure!(
        old.join().expect("reaper")?.success(),
        "the old supervisor did not stop cleanly"
    );
    let version = env!("CARGO_PKG_VERSION");
    let protocol = supertag_protocol::negotiation::PROTOCOL;
    assert!(
        upgraded.contains(&format!(
            "Restarted SuperTag: {version} (legacy protocol 2) → {version} (protocol {protocol})."
        )) && upgraded.contains("under its service unit"),
        "{upgraded}"
    );
    let ps = machine.ps()?;
    assert_eq!(ps["supervisor"]["mode"], "service", "{ps}");
    assert_eq!(ps["supervisor"]["matches_cli"], true, "{ps}");
    let calls = fs::read_to_string(launchd.join("calls"))?;
    assert_eq!(calls.matches("bootstrap gui/").count(), 2, "{calls}");
    let restarted = pids(&ps);
    machine.ok(&["down"])?;
    wait_gone(&restarted)?;

    let removed = machine.ok(&["down", "--remove-services"])?;
    assert!(removed.contains("Removed service unit"), "{removed}");
    assert!(!plist.exists());
    assert!(machine.ok(&["down"])?.contains("not running"));
    Ok(())
}

#[test]
fn init_checks_for_a_harness_first_then_writes_configuration_and_starts_services() -> Result<()> {
    let machine = Machine::new()?;
    let repository = machine.home.join("My Project");
    fs::create_dir_all(&repository)?;
    let git = |args: &[&str]| -> Result<()> {
        let status = Command::new("git")
            .args(args)
            .current_dir(&repository)
            .env("HOME", &machine.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdout(Stdio::null())
            .status()?;
        ensure!(status.success(), "git {args:?} failed");
        Ok(())
    };
    let init = |args: &[&str]| {
        let mut command = machine.command(&[&["init"][..], args].concat());
        command.current_dir(&repository);
        command.output()
    };

    // No harness: guidance and no side effect.
    let output = init(&["--yes"])?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("none was found"));
    assert!(!machine.state.exists());

    // A harness on PATH, but no terminal and no --yes.
    let codex = machine.bin.join("codex");
    executables::write_executable(
        &codex,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo codex-cli 0.163.0; fi\nexit 0\n",
        0o755,
    )?;
    let output = init(&[])?;
    assert!(String::from_utf8_lossy(&output.stderr).contains("needs a terminal"));
    // Outside git, or in a repository without commits, init goes on without a Workspace; with
    // no harness signed in, it still writes nothing.
    let output = init(&["--yes"])?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success()
            && stdout.contains("not a git repository, so supertag init sets up no Workspace")
            && String::from_utf8_lossy(&output.stderr)
                .contains("No harness on this machine is signed in"),
        "{output:?}"
    );
    assert!(!machine.state.join("supertag.yaml").exists());
    git(&["init", "-q", "-b", "main"])?;
    let output = init(&["--yes"])?;
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("no commits yet, so supertag init sets up no Workspace"),
        "{output:?}"
    );
    fs::write(repository.join("README.md"), "fixture\n")?;
    git(&["add", "README.md"])?;
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "first",
    ])?;
    assert!(!machine.state.exists());

    // Codex has no credential the Worker Host could use: nothing is written, and the steps say
    // how to sign in.
    let output = init(&["--yes"])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("No harness on this machine is signed in"),
        "{stderr}"
    );
    assert!(
        stderr.contains("codex -c 'cli_auth_credentials_store=\"file\"' login"),
        "{stderr}"
    );
    assert!(!machine.state.join("supertag.yaml").exists());

    // `--check --json` reports the same findings for another folder, changing nothing.
    let check = |directory: &Path| -> Result<Value> {
        let mut command = machine.command(&[
            "init",
            "--check",
            "--json",
            "--directory",
            directory.to_str().unwrap(),
        ]);
        command.current_dir(&machine.home);
        let output = command.output()?;
        ensure!(output.status.success(), "{output:?}");
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    let found = check(&repository)?;
    assert_eq!(found["version"], 1, "{found}");
    assert_eq!(found["ready"], false, "{found}");
    assert_eq!(found["repository"]["git"], true, "{found}");
    assert_eq!(found["repository"]["branch"], "main", "{found}");
    assert_eq!(found["repository"]["name"], "my-project", "{found}");
    let codex_fact = &found["harnesses"][0];
    assert_eq!(codex_fact["harness"], "codex", "{found}");
    assert_eq!(codex_fact["installed"], true, "{found}");
    assert_eq!(codex_fact["signed_in"], false, "{found}");
    assert!(
        codex_fact["fix"]
            .as_str()
            .unwrap()
            .starts_with("Codex: run codex"),
        "{found}"
    );
    let claude_fact = &found["harnesses"][1];
    assert_eq!(claude_fact["harness"], "claude-code", "{found}");
    assert_eq!(claude_fact["installed"], false, "{found}");
    assert!(claude_fact["signed_in"].is_null(), "{found}");
    assert!(claude_fact["fix"].is_string(), "{found}");
    assert_eq!(found["state"]["configured"], false, "{found}");
    // --harness checks only that one.
    let mut one = machine.command(&[
        "init",
        "--check",
        "--json",
        "--harness",
        "codex",
        "--directory",
        repository.to_str().unwrap(),
    ]);
    let one: Value = serde_json::from_slice(&one.output()?.stdout)?;
    assert_eq!(one["harnesses"].as_array().map(Vec::len), Some(1), "{one}");
    assert_eq!(one["harnesses"][0]["harness"], "codex", "{one}");
    let elsewhere = check(&machine.home)?;
    assert_eq!(elsewhere["repository"]["git"], false, "{elsewhere}");
    assert!(elsewhere["repository"]["fix"].is_string(), "{elsewhere}");
    assert!(!machine.state.join("supertag.yaml").exists());

    // A named harness must be installed and signed in. With --json, the failure is JSON too.
    let output = init(&["--yes", "--json", "--harness", "claude-code"])?;
    assert!(!output.status.success());
    let failed: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        failed["error"], "claude-code is not installed on this machine.",
        "{failed}"
    );
    assert_eq!(
        failed["fix_command"], "curl -fsSL https://claude.ai/install.sh | bash",
        "{failed}"
    );
    let output = init(&["--yes", "--json", "--harness", "codex"])?;
    let failed: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(failed["error"], "codex is not signed in.", "{failed}");
    assert!(!machine.state.join("supertag.yaml").exists());
    // A file-backed Codex login is checked without a model turn.
    fs::create_dir_all(machine.home.join(".codex"))?;
    fs::write(
        machine.home.join(".codex/auth.json"),
        r#"{"tokens":{"refresh_token":"refresh"}}"#,
    )?;

    assert_eq!(check(&repository)?["ready"], true);

    // The desktop app's apply: a named harness and folder, from anywhere, with no prompt.
    let mut apply = machine.command(&[
        "init",
        "--yes",
        "--json",
        "--harness",
        "codex",
        "--directory",
        repository.to_str().unwrap(),
    ]);
    apply.current_dir(&machine.home);
    let output = apply.output()?;
    ensure!(
        output.status.success(),
        "init failed: {}{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        fs::read_to_string(machine.state.join("logs/supervisor.log")).unwrap_or_default()
    );
    // Standard output is one JSON object; the progress a terminal would show is on standard error.
    let result: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(result["version"], 1, "{result}");
    assert_eq!(result["tag"], "lead", "{result}");
    assert_eq!(result["workspace"], "my-project", "{result}");
    assert_eq!(result["harness"], "codex", "{result}");
    assert!(
        result["control_plane"]
            .as_str()
            .is_some_and(|url| url.starts_with("http://127.0.0.1:")),
        "{result}"
    );
    let stdout = String::from_utf8(output.stderr)?;
    assert!(
        stdout.contains("Started SuperTag in the background"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Tag lead runs codex on this machine, in Workspace my-project"),
        "{stdout}"
    );
    assert_eq!(stdout.matches("  codex: signed in").count(), 1, "{stdout}");
    assert!(
        stdout.contains("Gave the lead web:fetch")
            && stdout.contains("Current Codex models need it"),
        "{stdout}"
    );
    let file = machine.state.join("supertag.yaml");
    assert_eq!(fs::metadata(&file)?.permissions().mode() & 0o777, 0o600);
    let services = machine.ok(&["config", "--services"])?;
    let names: Vec<&str> = services.lines().collect();
    assert_eq!(names.len(), 2, "{services}");
    assert!(names.contains(&"control-plane"));
    let host = names
        .iter()
        .find(|name| **name != "control-plane")
        .unwrap()
        .to_string();
    let rendered = machine.ok(&["config"])?;
    assert!(rendered.contains("      - codex\n"), "{rendered}");
    assert!(rendered.contains("    concurrency: 3\n"), "{rendered}");
    assert!(rendered.contains("action: web:fetch"), "{rendered}");
    assert!(
        rendered.contains(&format!(
            "      my-project: {}",
            repository.canonicalize()?.display()
        )) || rendered.contains("my-project: \""),
        "{rendered}"
    );

    let ps = machine.ps()?;
    assert_eq!(service(&ps, &host)?["state"], "running", "{ps}");
    let found = check(&repository)?;
    assert_eq!(found["state"]["configured"], true, "{found}");
    assert_eq!(found["state"]["repository_mapped"], true, "{found}");
    let state = machine.state.to_str().unwrap().to_owned();
    let tag: Value =
        serde_json::from_str(&machine.ok(&["get", "tag", "--state-directory", &state, "lead"])?)?;
    assert_eq!(tag["harness"], "HARNESS_KIND_CODEX", "{tag}");

    // A second init keeps the setup and leaves the running services alone.
    let first = pids(&ps);
    let output = init(&["--yes"])?;
    let again = String::from_utf8(output.stdout)?;
    assert!(again.contains("already set up"), "{again}");
    assert!(again.contains("left alone"), "{again}");
    assert_eq!(pids(&machine.ps()?), first);
    assert!(!again.contains("Added Workspace"), "{again}");

    // In a second repository, init adds it as a Workspace with a Tag of its own.
    let other = machine.home.join("Other Repo");
    fs::create_dir_all(&other)?;
    let git_in = |directory: &Path, args: &[&str]| -> Result<()> {
        let status = Command::new("git")
            .args(args)
            .current_dir(directory)
            .env("HOME", &machine.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdout(Stdio::null())
            .status()?;
        ensure!(status.success(), "git {args:?} failed");
        Ok(())
    };
    git_in(&other, &["init", "-q", "-b", "trunk"])?;
    fs::write(other.join("README.md"), "other\n")?;
    git_in(&other, &["add", "README.md"])?;
    git_in(
        &other,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "first",
        ],
    )?;
    let mut second = machine.command(&["init", "--yes"]);
    second.current_dir(&other);
    let output = second.output()?;
    let added = String::from_utf8(output.stdout)?;
    ensure!(
        output.status.success(),
        "{added}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        added.contains("Added Workspace other-repo") && added.contains("following branch trunk"),
        "{added}"
    );
    let rendered = machine.ok(&["config"])?;
    assert!(rendered.contains("      other-repo: "), "{rendered}");
    let tag: Value = serde_json::from_str(&machine.ok(&[
        "get",
        "tag",
        "--state-directory",
        &state,
        "other-repo",
    ])?)?;
    assert_eq!(tag["harness"], "HARNESS_KIND_CODEX", "{tag}");
    assert_eq!(tag["workspace"]["workspace_id"], "other-repo", "{tag}");
    assert_eq!(tag["workspace"]["ref"], "trunk", "{tag}");
    assert_eq!(tag["lead"], false, "{tag}");
    // Once mapped, init in it adds nothing more.
    let mut third = machine.command(&["init", "--yes"]);
    third.current_dir(&other);
    let again = String::from_utf8(third.output()?.stdout)?;
    assert!(!again.contains("Added Workspace"), "{again}");

    machine.ok(&["down"])?;
    wait_gone(&pids(&machine.ps()?))?;
    Ok(())
}

#[test]
fn init_sets_up_an_opencode_lead_only_with_a_sign_in_the_host_can_use() -> Result<()> {
    let machine = Machine::new()?;
    let repository = machine.home.join("app");
    fs::create_dir_all(&repository)?;
    fs::write(repository.join("README.md"), "fixture\n")?;
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "README.md"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "first",
        ][..],
    ] {
        ensure!(
            Command::new("git")
                .args(args)
                .current_dir(&repository)
                .env("HOME", &machine.home)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdout(Stdio::null())
                .status()?
                .success()
        );
    }
    // A fake OpenCode: it lists models, and its check turn copies the sign-in it was given,
    // then fails, so init stops before writing anything.
    let record = machine.home.join("record");
    fs::create_dir_all(&record)?;
    executables::write_executable(
        &machine.bin.join("opencode"),
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = models ]; then printf 'opencode/deepseek-v4.1-flash-free\\nopencode-go/glm-5.3\\nopencode-go/kimi-k3\\n'; exit 0; fi\n\
             printf '%s\\n' \"$@\" > '{0}/args'\n\
             cp \"$HOME/opencode/auth.json\" '{0}/auth.json' 2>/dev/null\n\
             exit 1\n",
            record.display()
        ),
        0o755,
    )?;
    let init = |args: &[&str]| -> Result<(Output, Value)> {
        let mut command = machine.command(&[&["init", "--yes", "--json"][..], args].concat());
        command
            .current_dir(&repository)
            .env("SUPERTAG_TEST_INIT_OPENCODE_RUNS", "1");
        let output = command.output()?;
        ensure!(!output.status.success(), "{output:?}");
        let value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        Ok((output, value))
    };
    let shown = |output: &Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };

    // --model needs --harness opencode, and a provider/model.
    let (output, _) = init(&["--model", "opencode-go/glm-5.3"])?;
    assert!(shown(&output).contains("--harness"), "{}", shown(&output));
    let (_, failed) = init(&["--harness", "codex", "--model", "opencode-go/glm-5.3"])?;
    assert_eq!(
        failed["error"], "--model chooses an OpenCode lead's model.",
        "{failed}"
    );
    let (_, failed) = init(&["--harness", "opencode", "--model", "glm-5.3"])?;
    assert_eq!(
        failed["error"], "glm-5.3 is not an OpenCode model.",
        "{failed}"
    );

    // No sign-in for the provider: stop, saying how to sign in.
    let auth = machine.home.join(".local/share/opencode/auth.json");
    fs::create_dir_all(auth.parent().unwrap())?;
    fs::write(
        &auth,
        r#"{"anthropic":{"type":"api","key":"fake-anthropic-key"},"opencode-go":{"type":"oauth","refresh":"fake-refresh"}}"#,
    )?;
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o600))?;
    let (output, failed) = init(&["--harness", "opencode", "--model", "moonshot/kimi-k3"])?;
    assert_eq!(
        failed["error"], "OpenCode has no moonshot sign-in.",
        "{failed}"
    );
    assert_eq!(failed["fix_command"], "opencode auth login", "{failed}");
    // An OAuth sign-in is refused.
    let (_, refused) = init(&["--harness", "opencode", "--model", "opencode-go/glm-5.3"])?;
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("not an API key")),
        "{refused}"
    );
    assert!(!shown(&output).contains("fake-"), "{}", shown(&output));
    assert!(!machine.state.join("supertag.yaml").exists());

    // A shared sign-in file would be refused by the host.
    fs::write(
        &auth,
        r#"{"opencode-go":{"type":"api","key":"fake-go-key"},"anthropic":{"type":"api","key":"fake-anthropic-key"}}"#,
    )?;
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o644))?;
    let (_, failed) = init(&["--harness", "opencode", "--model", "opencode-go/glm-5.3"])?;
    assert_eq!(
        failed["fix"],
        format!(
            "Run chmod 600 {}, then run supertag init again.",
            auth.display()
        ),
        "{failed}"
    );

    // With the provider's API key in the file, and no --model, init chooses a tested model and
    // checks it with only that provider's entry; the check turn's failure stops it.
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o600))?;
    let (output, failed) = init(&["--harness", "opencode"])?;
    assert_eq!(
        failed["error"], "OpenCode's check turn with opencode-go/kimi-k3 didn't succeed.",
        "{failed}"
    );
    assert!(
        failed["fix"]
            .as_str()
            .is_some_and(|fix| fix.contains("opencode run -m opencode-go/kimi-k3")),
        "{failed}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("opencode-go's API key comes from OpenCode's sign-in file"),
        "{stderr}"
    );
    assert!(!shown(&output).contains("fake-"), "{}", shown(&output));
    let copied: Value = serde_json::from_str(&fs::read_to_string(record.join("auth.json"))?)?;
    assert_eq!(
        copied,
        json!({ "opencode-go": { "type": "api", "key": "fake-go-key" } })
    );
    assert!(fs::read_to_string(record.join("args"))?.contains("opencode-go/kimi-k3"));
    assert!(!machine.state.join("supertag.yaml").exists());
    Ok(())
}

/// Starts a separate Control Plane on `database` and a fixture Worker Host.
struct SplitServices {
    children: Vec<Child>,
    endpoint: String,
    operator: String,
    _temp: TempDir,
}

impl Drop for SplitServices {
    fn drop(&mut self) {
        for child in self.children.iter_mut().rev() {
            unsafe {
                libc::kill(child.id() as i32, libc::SIGTERM);
            }
            let _ = child.wait();
        }
    }
}

fn spawn_ready(mut command: Command, log: &Path) -> Result<(Child, String)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(fs::File::create(log)?)
        .spawn()?;
    match first_line(&mut child) {
        Ok(line) if !line.trim().is_empty() => Ok((child, line.trim().to_owned())),
        _ => {
            let _ = child.kill();
            anyhow::bail!("service did not start: {}", fs::read_to_string(log)?)
        }
    }
}

impl SplitServices {
    fn start(database: &str) -> Result<Self> {
        let temp = TempDir::new()?;
        let token = || format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let enrolled =
            || supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
        let (gateway_token, operator, host) = (enrolled(), token(), enrolled());
        let base = |args: &[&str]| {
            let mut command = reaped(Command::new(BIN));
            command.args(args).env_clear().env("PATH", "/usr/bin:/bin");
            command
        };
        let mut plane = base(&["control-plane"]);
        plane
            .env("SUPERTAG_DATABASE_URL", database)
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_OPERATOR_TOKEN", &operator)
            .env("SUPERTAG_BOOTSTRAP_HOST_TOKEN", &host);
        let (plane, endpoint) = spawn_ready(plane, &temp.path().join("plane.log"))?;
        let mut children = vec![plane];
        let endpoint = format!("http://{endpoint}");
        let mut worker = base(&[
            "worklet",
            "--control-plane",
            &endpoint,
            "--adapter",
            ADAPTER,
        ]);
        worker
            .arg("--state-directory")
            .arg(temp.path().join("host"))
            .env("SUPERTAG_HOST_TOKEN", &host);
        let (worker, ready) = spawn_ready(worker, &temp.path().join("host.log"))?;
        ensure!(ready == "ready", "{ready}");
        children.push(worker);
        Ok(Self {
            children,
            endpoint,
            operator,
            _temp: temp,
        })
    }

    fn cli(&self, args: &[&str]) -> Result<String> {
        let output = reaped(Command::new(BIN))
            .args(args)
            .env_clear()
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator)
            .stdin(Stdio::null())
            .output()?;
        ensure!(
            output.status.success(),
            "supertag {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    }
}

fn exercise_status(database: &str) -> Result<()> {
    let services = SplitServices::start(database)?;
    let gateway = services.endpoint.clone();
    let temp = TempDir::new()?;
    let manifest = temp.path().join("organization.yaml");
    fs::write(
        &manifest,
        "apiVersion: supertag/v1\nkind: Tag\nmetadata: {name: owner}\nspec: {instructions: Own it.}\n---\napiVersion: supertag/v1\nkind: Objective\nmetadata: {name: ship-it}\nspec: {ownerTagId: owner, ongoing: true, outcome: Ship the fixture.}\n",
    )?;
    services.cli(&[
        "apply",
        "--gateway",
        &gateway,
        "-f",
        manifest.to_str().unwrap(),
    ])?;
    let deadline = Instant::now() + WAIT;
    let status = loop {
        let status: Value = serde_json::from_str(&services.cli(&[
            "status",
            "--gateway",
            &gateway,
            "--output",
            "json",
        ])?)?;
        if status["worker_hosts"][0]["phase"] == "ready"
            && status["objectives"]
                .as_array()
                .is_some_and(|o| !o.is_empty())
        {
            break status;
        }
        ensure!(Instant::now() < deadline, "status never settled: {status}");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(status["worker_hosts"][0]["id"], "local", "{status}");
    assert_eq!(status["tags"][0]["id"], "owner", "{status}");
    assert_eq!(status["objectives"][0]["id"], "ship-it", "{status}");
    assert_eq!(status["objectives"][0]["owner"], "owner", "{status}");
    assert_eq!(status["objectives"][0]["status"], "working", "{status}");
    let text = services.cli(&["status", "--gateway", &gateway])?;
    assert!(
        text.contains(
            "\nObjectives not finished\n  ship-it  working; owner owner; no budget; no deadline\n"
        ),
        "{text}"
    );
    // Without an operator token, status fails without echoing anything secret.
    let output = reaped(Command::new(BIN))
        .args(["status", "--gateway", &gateway])
        .env_clear()
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("SUPERTAG_OPERATOR_TOKEN"));
    Ok(())
}

#[test]
fn sqlite_status_reads_hosts_tags_objectives_and_inbox() -> Result<()> {
    let temp = TempDir::new()?;
    exercise_status(&format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("state.db").display()
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated PostgreSQL server via SUPERTAG_RUST_TEST_POSTGRES_URL_FILE"]
async fn postgres_status_reads_hosts_tags_objectives_and_inbox() -> Result<()> {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .context("set SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")?;
    let admin_url = fs::read_to_string(path)?;
    let options = PgConnectOptions::from_str(admin_url.trim())?;
    let mut admin = PgConnection::connect_with(&options).await?;
    let name = format!("supertag_rust_lifecycle_{}", Uuid::new_v4().simple());
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await?;
    let database = options.database(&name).to_url_lossy().to_string();
    let result = tokio::task::spawn_blocking(move || exercise_status(&database)).await;
    let cleanup = admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await;
    admin.close().await?;
    cleanup?;
    result.context("PostgreSQL status test panicked")?
}

#[test]
fn down_drains_running_work_and_leaves_services_running_until_forced() -> Result<()> {
    let mut machine = Machine::new()?;
    machine
        .extra
        .push(("SUPERTAG_TEST_DOWN_DRAIN_SECONDS".into(), "2".into()));
    let state = machine.state.to_str().unwrap().to_owned();
    machine.configure(&["--wait-for-cancel"])?;
    machine.ok(&["up"])?;
    machine.ok(&[
        "tag",
        "put",
        "--state-directory",
        &state,
        "lead",
        "--instructions",
        "Lead.",
    ])?;
    let task: Value = serde_json::from_str(&machine.ok(&[
        "task",
        "submit",
        "--state-directory",
        &state,
        "--tag",
        "lead",
        "--session",
        "s1",
        "Wait.",
    ])?)?;
    let deadline = Instant::now() + WAIT;
    while service(&machine.ps()?, "laptop")?["attempts"] != 1 {
        ensure!(
            Instant::now() < deadline,
            "the Task Attempt never started: {task}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let running = pids(&machine.ps()?);

    // Down drains the host, waits its bound, then refuses and leaves everything running.
    let refused = machine.fails(&["down"])?;
    assert!(
        refused.contains("still run Task Attempts: laptop (1 Task Attempts)"),
        "{refused}"
    );
    assert!(refused.contains("supertag down --force"), "{refused}");
    let ps = machine.ps()?;
    assert_eq!(pids(&ps), running);
    assert_eq!(service(&ps, "laptop")?["draining"], true, "{ps}");

    // Ctrl-C while down waits stops waiting, not the command: everything stops.
    let mut down = machine
        .command(&["down"])
        .env("SUPERTAG_TEST_DOWN_DRAIN_SECONDS", "120")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = down.stdout.take().context("stdout")?;
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = send.send(line);
        }
    });
    let waiting = lines.recv_timeout(WAIT)?;
    assert!(
        waiting.contains("Waiting for running Task Attempts") && waiting.contains("Ctrl-C"),
        "{waiting}"
    );
    unsafe {
        libc::kill(down.id() as i32, libc::SIGINT);
    }
    let output = down.wait_with_output()?;
    let text = lines.iter().collect::<Vec<_>>().join("\n");
    ensure!(
        output.status.success(),
        "interrupted down failed: {text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("Stopped waiting for laptop"), "{text}");
    assert!(text.contains("Stopped SuperTag"), "{text}");
    wait_gone(&running)?;
    // The next up returns the drained host to service, with --force passed through cleanly.
    machine.ok(&["up", "--force"])?;
    assert_eq!(service(&machine.ps()?, "laptop")?["draining"], false);
    machine.ok(&["down", "--force"])?;
    Ok(())
}

/// A changed host restarts only once its running Task Attempt finishes; the other host keeps
/// running throughout, and `--force` restarts a changed host at once.
#[test]
fn up_restarts_a_changed_host_after_its_attempts_and_leaves_the_others() -> Result<()> {
    let machine = Machine::new()?;
    let state = machine.state.to_str().unwrap().to_owned();
    fs::create_dir_all(&machine.state)?;
    fs::set_permissions(&machine.state, fs::Permissions::from_mode(0o700))?;
    let file = machine.state.join("supertag.yaml");
    let mut config = json!({
        "services": {
            "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"]},
            "laptop": {"type": "host", "adapter": ADAPTER, "adapter-args": ["--wait-for-cancel"]},
            "spare": {"type": "host", "adapter": ADAPTER, "adapter-args": ["--wait-for-cancel"], "labels": ["spare"]},
        },
    });
    write_yaml(&file, &config)?;
    machine.ok(&["up"])?;
    machine.ok(&[
        "tag",
        "put",
        "--state-directory",
        &state,
        "lead",
        "--instructions",
        "Lead.",
    ])?;
    let task: Value = serde_json::from_str(&machine.ok(&[
        "task",
        "submit",
        "--state-directory",
        &state,
        "--tag",
        "lead",
        "--session",
        "s1",
        "Wait.",
    ])?)?;
    let task_id = task["task_id"].as_str().context("task_id")?.to_owned();
    let deadline = Instant::now() + WAIT;
    let busy = loop {
        let ps = machine.ps()?;
        if let Some(busy) = ["laptop", "spare"]
            .into_iter()
            .find(|name| service(&ps, name).is_ok_and(|host| host["attempts"] == 1))
        {
            break busy;
        }
        ensure!(
            Instant::now() < deadline,
            "the Task Attempt never started: {task}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let other = if busy == "laptop" { "spare" } else { "laptop" };
    let ps = machine.ps()?;
    let busy_pid = service(&ps, busy)?["pid"].as_u64().context("pid")?;
    let other_pid = service(&ps, other)?["pid"].as_u64().context("pid")?;

    // Change the busy host: up drains it and waits for its Attempt.
    config["services"][busy]["labels"] = json!(["changed"]);
    write_yaml(&file, &config)?;
    let mut up = machine
        .command(&["up"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = up.stdout.take().context("stdout")?;
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = send.send(line);
        }
    });
    let waiting = lines.recv_timeout(WAIT)?;
    assert!(
        waiting.contains("Waiting for running Task Attempts before restarting")
            && waiting.contains(&format!("{busy} (1 Task Attempts)")),
        "{waiting}"
    );
    let ps = machine.ps()?;
    assert_eq!(service(&ps, busy)?["pid"].as_u64(), Some(busy_pid), "{ps}");
    assert_eq!(service(&ps, busy)?["attempts"], 1, "{ps}");
    machine.ok(&["task", "cancel", "--state-directory", &state, &task_id])?;
    let output = up.wait_with_output()?;
    let text = lines.iter().collect::<Vec<_>>().join("\n");
    ensure!(
        output.status.success(),
        "up failed: {text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains(&format!("Restarted Worker Host {busy}.")),
        "{text}"
    );
    let ps = machine.ps()?;
    assert_ne!(service(&ps, busy)?["pid"].as_u64(), Some(busy_pid), "{ps}");
    assert_eq!(service(&ps, busy)?["state"], "running", "{ps}");
    assert_eq!(service(&ps, busy)?["draining"], false, "{ps}");
    assert_eq!(
        service(&ps, other)?["pid"].as_u64(),
        Some(other_pid),
        "{ps}"
    );

    // --force restarts a changed host at once.
    let busy_pid = service(&ps, busy)?["pid"].as_u64().context("pid")?;
    config["services"][busy]["labels"] = json!(["forced"]);
    write_yaml(&file, &config)?;
    let forced = machine.ok(&["up", "--force"])?;
    assert!(
        forced.contains(&format!("Restarted Worker Host {busy}.")),
        "{forced}"
    );
    assert!(!forced.contains("Waiting"), "{forced}");
    let ps = machine.ps()?;
    assert_ne!(service(&ps, busy)?["pid"].as_u64(), Some(busy_pid), "{ps}");
    assert_eq!(
        service(&ps, other)?["pid"].as_u64(),
        Some(other_pid),
        "{ps}"
    );
    machine.ok(&["down", "--force"])?;
    Ok(())
}

/// A unit name shared by two state directories, one a prefix of the other, belongs to one.
#[cfg(target_os = "macos")]
#[test]
fn a_service_unit_belongs_to_exactly_one_state_directory() -> Result<()> {
    let mut machine = Machine::new()?;
    let launchd = fake_launchd(&mut machine)?;
    let config = json!({
        "services": {
            "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"], "restart": "unless-stopped"},
            "builder": {"type": "host", "adapter": ADAPTER, "restart": "unless-stopped"},
        },
    });
    // Both use the default name, so both want the unit ai.supertag.
    let dev = machine.home.join(".supertag-dev");
    let dev_arg = dev.to_str().unwrap().to_owned();
    state_with(&dev, &config)?;
    state_with(&machine.state, &config)?;
    let plist = machine.home.join("Library/LaunchAgents/ai.supertag.plist");
    machine.ok(&["up", "--state-directory", &dev_arg])?;
    let dev_ps: Value = serde_json::from_str(&machine.ok(&[
        "ps",
        "--state-directory",
        &dev_arg,
        "--output",
        "json",
    ])?)?;
    assert_eq!(dev_ps["supervisor"]["mode"], "service", "{dev_ps}");
    let running = pids(&dev_ps);

    // ~/.supertag is a prefix of ~/.supertag-dev, and still never claims its unit.
    let refused = machine.fails(&["up"])?;
    assert!(
        refused.contains("already runs SuperTag for") && refused.contains(".supertag-dev"),
        "{refused}"
    );
    // down for another state directory never stops or removes that unit.
    for args in [&["down"][..], &["down", "--remove-services"][..]] {
        let down = machine.ok(args)?;
        assert!(down.contains("left alone"), "{down}");
        assert!(down.contains("SuperTag is not running"), "{down}");
    }
    let empty = machine.home.join("empty");
    fs::create_dir_all(&empty)?;
    machine.ok(&["down", "--state-directory", empty.to_str().unwrap()])?;
    let calls = fs::read_to_string(launchd.join("calls"))?;
    assert!(!calls.contains("bootout"), "{calls}");
    assert!(plist.exists());
    assert!(running.iter().all(|pid| alive(*pid)));

    let down = machine.ok(&["down", "--remove-services", "--state-directory", &dev_arg])?;
    assert!(down.contains("Removed service unit"), "{down}");
    wait_gone(&running)?;
    assert!(!plist.exists());
    Ok(())
}

/// A service unit sees only its own environment and env_file, not this shell's.
#[cfg(target_os = "macos")]
#[test]
fn up_refuses_a_unit_that_cannot_load_the_file_and_warns_about_shell_variables() -> Result<()> {
    let mut machine = Machine::new()?;
    fake_launchd(&mut machine)?;
    machine
        .extra
        .push(("LIFECYCLE_ADAPTER".into(), ADAPTER.into()));
    state_with(
        &machine.state,
        &json!({
            "services": {
                "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"]},
                "builder": {"type": "host", "adapter": "${LIFECYCLE_ADAPTER}", "restart": "unless-stopped"},
            },
        }),
    )?;
    let plist = machine.home.join("Library/LaunchAgents/ai.supertag.plist");
    let refused = machine.fails(&["up"])?;
    assert!(
        refused.contains("${LIFECYCLE_ADAPTER} is not set") && refused.contains("env_file"),
        "{refused}"
    );
    assert!(
        !plist.exists(),
        "a unit that cannot load its file is never installed"
    );

    // From env_file the unit sees the same value as this shell: no warning.
    let env = machine.state.join(".env");
    fs::write(&env, format!("LIFECYCLE_ADAPTER={ADAPTER}\n"))?;
    fs::set_permissions(&env, fs::Permissions::from_mode(0o600))?;
    let up = machine.ok(&["up"])?;
    assert!(!up.contains("Warning"), "{up}");
    assert!(up.contains("under its service unit"), "{up}");

    // A different shell value is one the unit cannot see.
    let link = machine.bin.join("adapter-link");
    std::os::unix::fs::symlink(ADAPTER, &link)?;
    machine
        .extra
        .retain(|(name, _)| name != "LIFECYCLE_ADAPTER");
    machine
        .extra
        .push(("LIFECYCLE_ADAPTER".into(), link.to_str().unwrap().into()));
    // So is an HTTP proxy only this shell names.
    machine
        .extra
        .push(("HTTPS_PROXY".into(), "http://proxy.invalid:3128".into()));
    let again = machine.ok(&["up"])?;
    assert!(
        again.contains("Warning: the service unit")
            && again.contains("cannot see HTTPS_PROXY, LIFECYCLE_ADAPTER"),
        "{again}"
    );
    assert!(again.contains("left alone"), "{again}");
    let running = pids(&machine.ps()?);
    machine.ok(&["down", "--remove-services"])?;
    wait_gone(&running)?;
    Ok(())
}

const OLD_SUPERVISOR: &str = env!("CARGO_BIN_EXE_supertag-old-supervisor");

/// Starts a supervisor as an earlier release ran it: protocol 2, and a `supervisor.json` without
/// the build this CLI records.
fn old_supervisor(machine: &Machine, template: &Path) -> Result<Child> {
    let _ = fs::remove_file(machine.state.join("old-supervisor-stopped"));
    let mut child = reaped(Command::new(OLD_SUPERVISOR))
        .arg(&machine.state)
        .arg(template)
        .arg("2")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let line = first_line(&mut child)?;
    ensure!(
        line.trim() == "ready",
        "old supervisor did not start: {line}"
    );
    Ok(child)
}

/// Replaces the local database with one the release before the latest migration left.
fn previous_schema(machine: &Machine) -> Result<i64> {
    let directory =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../control-plane/migrations/sqlite");
    let mut migrations: Vec<PathBuf> = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    migrations.sort();
    let database = machine.state.join("runtime.sqlite3");
    for suffix in ["", "-wal", "-shm", ".lock"] {
        let _ = fs::remove_file(format!("{}{suffix}", database.display()));
    }
    // The new database has no record of the Worker Host, so it enrolls again.
    let _ = fs::remove_dir_all(machine.state.join("hosts"));
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut connection = sqlx::SqliteConnection::connect_with(
            &sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&database)
                .create_if_missing(true),
        )
        .await?;
        for migration in &migrations[..migrations.len() - 1] {
            sqlx::raw_sql(&fs::read_to_string(migration)?)
                .execute(&mut connection)
                .await?;
        }
        connection.close().await?;
        Ok::<_, anyhow::Error>(())
    })?;
    fs::set_permissions(&database, fs::Permissions::from_mode(0o600))?;
    Ok(migrations.len() as i64)
}

/// After an upgrade the running services are another build that speaks an older protocol:
/// `down` stops them without draining through their Control Plane, and `up` restarts them with
/// this build, migrating the database.
#[test]
fn down_and_up_replace_services_from_an_older_release() -> Result<()> {
    let machine = Machine::new()?;
    machine.configure(&[])?;
    let up = ["up"];
    machine.ok(&up)?;
    let mut status: Value =
        serde_json::from_str(&fs::read_to_string(machine.state.join("supervisor.json"))?)?;
    assert_eq!(status["protocols"], json!([8]), "{status}");
    assert!(status["executable"]["path"].is_string(), "{status}");
    assert_eq!(machine.ps()?["supervisor"]["matches_cli"], true);
    machine.ok(&["down", "--force"])?;
    // What SuperTag 0.3.0 recorded: the same settings, without its protocols or executable.
    let object = status.as_object_mut().context("status")?;
    object.remove("protocols");
    object.remove("protocol_minor");
    object.remove("protocol");
    object.remove("executable");
    let template = machine.home.join("old-status.json");
    fs::write(&template, serde_json::to_vec(&status)?)?;

    // `down` cannot drain through a protocol 2 Control Plane, so it stops it with a signal.
    let mut old = old_supervisor(&machine, &template)?;
    let ps = machine.ok(&["ps"])?;
    assert!(
        ps.contains("It runs a different build than this CLI; supertag up restarts it"),
        "{ps}"
    );
    let version: Value = serde_json::from_str(&machine.ok(&["version", "--output", "json"])?)?;
    assert_eq!(version["local_services"]["matches_cli"], false, "{version}");
    let down = machine.ok(&["down"])?;
    let version = env!("CARGO_PKG_VERSION");
    let protocol = supertag_protocol::negotiation::PROTOCOL;
    assert!(
        down.contains(&format!("Stopped SuperTag {version} services (legacy protocol 2) without draining through the Control Plane, because this CLI speaks protocol {protocol}.")),
        "{down}"
    );
    ensure!(
        old.wait()?.success(),
        "the old supervisor did not stop cleanly"
    );
    assert_eq!(
        fs::read_to_string(machine.state.join("old-supervisor-stopped"))?,
        "SIGTERM\n"
    );
    assert!(machine.ok(&["ps"])?.contains("not running"));
    // Nor when its Control Plane cannot be reached at all.
    let mut old = old_supervisor(&machine, &template)?;
    fs::remove_file(machine.state.join("endpoint"))?;
    let down = machine.ok(&["down", "--force"])?;
    assert!(
        down.contains(&format!("Stopped SuperTag {version} services without draining through the Control Plane, because this CLI could not reach it: local SuperTag services are not running.")),
        "{down}"
    );
    ensure!(
        old.wait()?.success(),
        "the old supervisor did not stop cleanly"
    );

    // `up` with unchanged settings restarts another build with this one, and the new Control
    // Plane migrates the database the old one left.
    let mut old = old_supervisor(&machine, &template)?;
    let latest = previous_schema(&machine)?;
    // While a Task Attempt runs, `up` waits for it, as `supertag update --wait` does, and the
    // old build keeps running until it finishes.
    let slot = machine.state.join("hosts/laptop/slots/0");
    fs::create_dir_all(&slot)?;
    fs::write(slot.join("attempt.json"), "{}")?;
    let mut waiting = machine
        .command(&up)
        .env("SUPERTAG_TEST_ATTEMPT_POLL_SECONDS", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = waiting.stdout.take().context("stdout")?;
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = send.send(line);
        }
    });
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while !seen
        .iter()
        .any(|line: &String| line.contains("Task Attempts are running"))
    {
        ensure!(Instant::now() < deadline, "up never waited: {seen:?}");
        seen.push(lines.recv_timeout(WAIT)?);
    }
    assert!(
        seen.last().unwrap().contains(&format!(
            "Task Attempts are running (1); the local services restart on SuperTag {version} when they finish."
        )),
        "{seen:?}"
    );
    std::thread::sleep(Duration::from_secs(3));
    ensure!(
        old.try_wait()?.is_none(),
        "up restarted under a running Task Attempt"
    );
    fs::remove_file(slot.join("attempt.json"))?;
    let output = waiting.wait_with_output()?;
    seen.extend(lines.iter());
    let upgraded = seen.join("\n");
    ensure!(
        output.status.success(),
        "up failed: {upgraded}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(
        old.wait()?.success(),
        "the old supervisor did not stop cleanly"
    );
    for expected in [
        format!("SuperTag {version} runs in"),
        "a different build than this CLI, so it restarts with this one.".to_owned(),
        format!("Stopped SuperTag {version} services (legacy protocol 2) without draining"),
        format!(
            "Restarted SuperTag: {version} (legacy protocol 2) → {version} (protocol {protocol})."
        ),
        "Started SuperTag in the background".to_owned(),
        format!(
            "Migrated the database schema from version {} to {latest}.",
            latest - 1
        ),
    ] {
        assert!(
            upgraded.contains(&expected),
            "missing {expected:?}: {upgraded}"
        );
    }
    assert!(!upgraded.contains("left alone"), "{upgraded}");
    let ps = machine.ps()?;
    assert_eq!(ps["supervisor"]["matches_cli"], true, "{ps}");
    // Even without a surface or notify destination, `up` runs the Gateway clients connect to.
    for name in ["control-plane", "gateway", "laptop"] {
        assert_eq!(service(&ps, name)?["state"], "running", "{ps}");
    }
    assert_eq!(service(&ps, "laptop")?["connected"], true, "{ps}");
    let running = pids(&ps);

    // This build is what runs now, so the next `up` leaves it alone.
    let again = machine.ok(&up)?;
    assert!(again.contains("left alone"), "{again}");
    assert!(!again.contains("Migrated"), "{again}");
    assert_eq!(pids(&machine.ps()?), running);
    let down = machine.ok(&["down"])?;
    assert!(down.contains("Stopped SuperTag (process"), "{down}");
    wait_gone(&running)?;

    // A release older than the database refuses it, saying why, instead of starting.
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut connection = sqlx::SqliteConnection::connect_with(
            &sqlx::sqlite::SqliteConnectOptions::new()
                .filename(machine.state.join("runtime.sqlite3")),
        )
        .await?;
        connection
            .execute("UPDATE supertag_v2_schema SET version=version+1")
            .await?;
        connection.close().await?;
        Ok::<_, anyhow::Error>(())
    })?;
    let refused = machine.fails(&up)?;
    assert!(
        refused.contains(&format!(
            "Control Plane did not report readiness: the database's schema version {} is newer than this SuperTag release ({version}) understands ({latest})",
            latest + 1
        )),
        "{refused}"
    );
    assert!(machine.ok(&["ps"])?.contains("not running"));
    Ok(())
}

#[test]
fn a_second_supervisor_refuses_to_run_beside_the_first() -> Result<()> {
    let machine = Machine::new()?;
    machine.configure(&[])?;
    machine.ok(&["up"])?;
    let before = machine.ps()?;
    let host = service(&before, "laptop")?["pid"].clone();
    // As a launchd agent starts it: the supervisor itself, not the `up` that checks first.
    let refused = machine.fails(&["up", "--foreground"])?;
    assert!(
        refused.contains("SuperTag already runs in") && refused.contains("supertag down"),
        "{refused}"
    );
    let after = machine.ps()?;
    let laptop = service(&after, "laptop")?;
    assert_eq!(laptop["pid"], host, "{after}");
    assert_eq!(laptop["connected"], true, "{after}");
    assert!(laptop["fenced"].is_null(), "{after}");
    assert_eq!(pids(&after), pids(&before));
    let running = pids(&after);
    machine.ok(&["down", "--force"])?;
    wait_gone(&running)
}

#[test]
fn a_crashed_supervisor_frees_the_state_once_its_services_stop() -> Result<()> {
    let machine = Machine::new()?;
    machine.configure(&[])?;
    machine.ok(&["up"])?;
    let ps = machine.ps()?;
    let supervisor = ps["supervisor"]["pid"].as_u64().context("supervisor pid")? as i32;
    let old = pids(&ps);
    // SAFETY: kill sends SIGKILL to the test's own supervisor process.
    assert_eq!(unsafe { libc::kill(supervisor, libc::SIGKILL) }, 0);
    // Only the supervisor is gone: its services still run and hold the state lock.
    wait_gone(&[supervisor as u32])?;
    // The next supervisor starts as soon as it may, and never while an old service runs.
    let log = machine.home.join("foreground.log");
    let mut next = machine
        .command(&["up", "--foreground"])
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log)?)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let ps = loop {
        if let Ok(ps) = machine.ps()
            && ps["supervisor"]["pid"].as_u64() == Some(u64::from(next.id()))
            && service(&ps, "laptop").is_ok_and(|host| host["state"] == "running")
        {
            break ps;
        }
        ensure!(
            next.try_wait()?.is_none(),
            "the next supervisor exited: {}",
            fs::read_to_string(&log)?
        );
        ensure!(
            Instant::now() < deadline,
            "the next supervisor never started: {}",
            fs::read_to_string(&log)?
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(old.iter().all(|pid| !alive(*pid)), "{ps}");
    let running = pids(&ps);
    // SAFETY: kill sends SIGTERM to the test's own supervisor process.
    unsafe { libc::kill(next.id() as i32, libc::SIGTERM) };
    next.wait()?;
    wait_gone(&running)
}
