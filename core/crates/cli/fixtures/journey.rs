//! `--journey`: the turns scripts/test_e2e_journeys.py drives, chosen by a prompt line.
//!
//! - `start: TITLE | INSTRUCTION` starts one Work Session on this Tag with that instruction.
//! - `edit: LINE` appends LINE to `workspace.txt` in the Run's checkout, creating it.
//! - A merge follow-up, whose prompt lists files with conflict markers, keeps both sides of each
//!   conflict and removes the markers, as its prompt asks.
//! - A check follow-up, whose prompt holds a `<check-failure>`, appends `fixed` to
//!   `workspace.txt` and answers with the failure's last line; it fails when the file has a line
//!   `crash`.
//! - A conflict notice, whose prompt opens with `This is SuperTag's notice`, or a message from
//!   another Session, whose prompt holds a `<session-message`, changes nothing and answers with
//!   the prompt, so a test can read what the Session was told.
//! - `mascc-edit: PATH FROM-TO TEXT` reads lines FROM through TO of PATH and replaces each with
//!   `TEXT N`, reporting both calls to the mascc the checkout is attached to; `mascc-probe`
//!   reports a turn's start alone. Each reports the conflicts mascc names to the Control Plane,
//!   as an adapter does, messages each Session a recorded conflict names, and answers with what
//!   mascc and the Control Plane said, as JSON.
//! - Anything else, such as a Work Session's report, changes nothing.
//!
//! With `--journey-environment=DIR`, each turn first writes the environment it received to
//! `DIR/RUN_ID.env`, so the script can check that no Workspace credential reached the harness.
use anyhow::{Context, Result, ensure};
use supertag_protocol::{
    authenticated_request,
    v2::{
        AdapterBootstrap, HarnessAttempt, HarnessStartWorkSessionRequest, MessageSessionRequest,
        ReportSessionConflictRequest, Run, harness_mailbox_client::HarnessMailboxClient,
        harness_work_sessions_client::HarnessWorkSessionsClient,
    },
};

pub fn enabled() -> bool {
    std::env::args().any(|arg| arg == "--journey")
}

/// The first prompt line that starts with `marker`, without it: a Work Session's turn carries
/// its instruction inside SuperTag's own framing.
fn directive<'a>(prompt: &'a str, marker: &str) -> Option<&'a str> {
    prompt
        .lines()
        .find_map(|line| line.trim().strip_prefix(marker))
}

pub async fn exercise(
    bootstrap: &AdapterBootstrap,
    harness_attempt: &HarnessAttempt,
    run: &Run,
) -> Result<String> {
    if let Some(directory) = std::env::args().find_map(|arg| {
        arg.strip_prefix("--journey-environment=")
            .map(std::path::PathBuf::from)
    }) {
        let received = std::env::vars_os()
            .map(|(name, value)| {
                format!("{}={}\n", name.to_string_lossy(), value.to_string_lossy())
            })
            .collect::<String>();
        std::fs::write(directory.join(format!("{}.env", run.run_id)), received)?;
    }
    if let Some(rest) = directive(&run.prompt, "start: ") {
        let (title, instruction) = rest
            .split_once(" | ")
            .context("start: TITLE | INSTRUCTION")?;
        ensure!(
            harness_attempt
                .coordination
                .as_ref()
                .is_some_and(|scope| scope.may_start_work_session),
            "this turn may not start a Work Session"
        );
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        let started = work
            .start(authenticated_request(
                HarnessStartWorkSessionRequest {
                    operation_id: format!("journey-{}", run.run_id),
                    title: title.trim().into(),
                    instruction: instruction.trim().into(),
                    harness: None,
                },
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        return Ok(format!("Started {}", started.work_session_id));
    }
    if run.prompt.contains("<check-failure>") {
        let workspace = std::env::var_os(supertag_worker_host::WORKSPACE_DIRECTORY)
            .map(std::path::PathBuf::from)
            .context("prepared workspace was not supplied")?;
        let path = workspace.join("workspace.txt");
        let before = std::fs::read_to_string(&path)?;
        // A line `crash` makes the follow-up itself fail, as a provider outage would.
        ensure!(
            !before.lines().any(|line| line == "crash"),
            "the follow-up crashed"
        );
        std::fs::write(&path, format!("{before}fixed\n"))?;
        let reported = run
            .prompt
            .split("<check-failure>")
            .nth(1)
            .and_then(|rest| rest.split("</check-failure>").next())
            .unwrap_or_default()
            .trim()
            .lines()
            .last()
            .unwrap_or_default();
        return Ok(format!("Fixed what the check reported: {reported}"));
    }
    if let Some(rest) = directive(&run.prompt, "mascc-edit: ") {
        return mascc_edit(bootstrap, run, rest).await;
    }
    if directive(&run.prompt, "mascc-probe").is_some() {
        let mut turn = MasccTurn::start(bootstrap, run).await?;
        turn.finish();
        return turn.answer();
    }
    if let Some(line) = directive(&run.prompt, "edit: ") {
        ensure!(run.workspace.is_some(), "an edit needs a bound Workspace");
        let workspace = std::env::var_os(supertag_worker_host::WORKSPACE_DIRECTORY)
            .map(std::path::PathBuf::from)
            .context("prepared workspace was not supplied")?;
        let path = workspace.join("workspace.txt");
        let before = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        std::fs::write(&path, format!("{before}{line}\n"))?;
        return Ok(line.to_owned());
    }
    if run.prompt.contains("These files have conflict markers:") {
        let workspace = std::env::var_os(supertag_worker_host::WORKSPACE_DIRECTORY)
            .map(std::path::PathBuf::from)
            .context("prepared workspace was not supplied")?;
        let mut resolved = Vec::new();
        for path in run
            .prompt
            .lines()
            .filter_map(|line| line.strip_prefix("- "))
        {
            ensure!(
                !path.starts_with('/') && !path.split('/').any(|part| part == ".."),
                "conflicting path {path} leaves the checkout"
            );
            let file = workspace.join(path);
            let text = std::fs::read_to_string(&file)?;
            let kept = text
                .lines()
                .filter(|line| {
                    !(line.starts_with("<<<<<<<")
                        || line.starts_with("=======")
                        || line.starts_with(">>>>>>>"))
                })
                .map(|line| format!("{line}\n"))
                .collect::<String>();
            ensure!(kept != text, "{path} has no conflict markers");
            std::fs::write(&file, kept)?;
            resolved.push(path.to_owned());
        }
        ensure!(!resolved.is_empty(), "the follow-up names no file");
        return Ok(format!(
            "Resolved {}, keeping both sides",
            resolved.join(", ")
        ));
    }
    if run.prompt.starts_with("This is SuperTag's notice")
        || run.prompt.contains("<session-message ")
    {
        return Ok(run.prompt.clone());
    }
    Ok("Noted".into())
}

/// A turn that reports to the mascc the Worklet attached its checkout to, as an adapter does
/// (`mascc hook --agent generic`), and answers with what mascc said: a JSON object with
/// `attached`, every `context` mascc answered, and the `conflicts` it named, as `TAG/SESSION`.
/// Each conflict is reported to the Control Plane, as the adapters do; `recorded` lists the
/// Sessions it recorded a conflict with, `messaged` each `{session, run_id}` this turn sent a
/// message to with `message_session`, and `refused` what the Control Plane refused.
struct MasccTurn {
    recorder: Option<supertag_workspaces::mascc::hook::Recorder>,
    checkout: std::path::PathBuf,
    mailbox: HarnessMailboxClient<tonic::transport::Channel>,
    token: String,
    run_id: String,
    contexts: Vec<String>,
    conflicts: Vec<String>,
    recorded: Vec<String>,
    messaged: Vec<serde_json::Value>,
    refused: Vec<String>,
    calls: u32,
}

impl MasccTurn {
    async fn start(bootstrap: &AdapterBootstrap, run: &Run) -> Result<Self> {
        use supertag_workspaces::mascc::hook::{Attachment, Recorder};
        let checkout = std::env::var_os(supertag_worker_host::WORKSPACE_DIRECTORY)
            .map(std::path::PathBuf::from)
            .context("prepared workspace was not supplied")?;
        let recorder =
            Attachment::from_environment(|name| std::env::var_os(name)).map(Recorder::new);
        let mailbox = HarnessMailboxClient::connect(bootstrap.endpoint.clone()).await?;
        let mut turn = Self {
            recorder,
            checkout,
            mailbox,
            token: bootstrap.token.clone(),
            run_id: run.run_id.clone(),
            contexts: Vec::new(),
            conflicts: Vec::new(),
            recorded: Vec::new(),
            messaged: Vec::new(),
            refused: Vec::new(),
            calls: 0,
        };
        turn.report("start", Default::default()).await;
        turn.report("prompt", Default::default()).await;
        Ok(turn)
    }

    async fn report(&mut self, name: &str, fields: supertag_workspaces::mascc::hook::Fields) {
        let Some(recorder) = self.recorder.as_mut() else {
            return;
        };
        let session = recorder.session();
        let event = supertag_workspaces::mascc::hook::event(
            name,
            &session,
            "fixture",
            &self.checkout,
            fields,
        );
        let heard = recorder.event(&event, &|line| eprintln!("{line}")).await;
        self.contexts.extend(heard.context);
        for conflict in heard.conflicts {
            self.conflicts
                .push(format!("{}/{}", conflict.tag_id, conflict.session_id));
            if let Err(error) = self.record(&conflict).await {
                self.refused.push(format!("{error:#}"));
            }
        }
    }

    /// Reports `conflict` to the Control Plane, as an adapter does, and messages the Session
    /// it records, once per Session.
    async fn record(
        &mut self,
        conflict: &supertag_workspaces::mascc::hook::Conflict,
    ) -> Result<()> {
        let request = ReportSessionConflictRequest {
            other_tag_id: conflict.tag_id.clone(),
            other_session_id: conflict.session_id.clone(),
            warning_id: conflict.id.clone(),
            path: conflict.path.clone(),
            first_line: conflict.lines.map(|(first, _)| first),
            last_line: conflict.lines.map(|(_, last)| last),
            label: conflict.label.clone(),
        };
        let response = self
            .mailbox
            .report_session_conflict(authenticated_request(request, &self.token, None)?)
            .await?
            .into_inner();
        ensure!(
            response.recorded && !response.session.is_empty(),
            "the conflict with {}/{} was not recorded",
            conflict.tag_id,
            conflict.session_id
        );
        if self.recorded.contains(&response.session) {
            return Ok(());
        }
        self.recorded.push(response.session.clone());
        let message = MessageSessionRequest {
            operation_id: format!("journey-{}-{}", self.run_id, self.recorded.len()),
            session: response.session.clone(),
            text: format!(
                "Both of us changed {}; which version keeps the lines?",
                conflict.path
            ),
        };
        let sent = self
            .mailbox
            .message_session(authenticated_request(message, &self.token, None)?)
            .await?
            .into_inner();
        self.messaged.push(serde_json::json!({
            "session": response.session,
            "run_id": sent.run_id,
        }));
        Ok(())
    }

    /// Reports one tool call, before and after `action` does it.
    async fn call(
        &mut self,
        tool: &str,
        path: &str,
        lines: (u32, u32),
        action: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        use serde_json::json;
        self.calls += 1;
        let call = format!("{}-c-{}", self.run_id, self.calls);
        let mut fields = supertag_workspaces::mascc::hook::Fields::new();
        fields.insert("call", json!(call));
        fields.insert("tool", json!(tool));
        fields.insert("name", json!(format!("{tool}_file")));
        fields.insert("paths", json!([path]));
        if tool == "read" {
            fields.insert("lines", json!([[lines.0, lines.1]]));
        }
        self.report("pre", fields.clone()).await;
        action()?;
        fields.insert("ok", json!(true));
        self.report("post", fields).await;
        self.report("batch", Default::default()).await;
        Ok(())
    }

    fn finish(&mut self) {
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.finish(&|line| eprintln!("{line}"));
        }
    }

    fn answer(&self) -> Result<String> {
        Ok(serde_json::json!({
            "attached": self.recorder.is_some(),
            "context": self.contexts,
            "conflicts": self.conflicts,
            "recorded": self.recorded,
            "messaged": self.messaged,
            "refused": self.refused,
        })
        .to_string())
    }
}

/// `mascc-edit: PATH FROM-TO TEXT`: reads lines FROM through TO of PATH in the checkout, then
/// replaces each with `TEXT N`, reporting both calls to mascc.
async fn mascc_edit(bootstrap: &AdapterBootstrap, run: &Run, rest: &str) -> Result<String> {
    let mut words = rest.trim().splitn(3, ' ');
    let (Some(path), Some(range), Some(text)) = (words.next(), words.next(), words.next()) else {
        anyhow::bail!("mascc-edit: PATH FROM-TO TEXT");
    };
    ensure!(
        !path.starts_with('/') && !path.split('/').any(|part| part == ".."),
        "{path} leaves the checkout"
    );
    let (from, to) = range.split_once('-').context("FROM-TO")?;
    let (from, to): (u32, u32) = (from.parse()?, to.parse()?);
    ensure!(1 <= from && from <= to, "FROM-TO is a range of lines");
    let mut turn = MasccTurn::start(bootstrap, run).await?;
    let file = turn.checkout.join(path);
    turn.call("read", path, (from, to), || Ok(())).await?;
    turn.call("write", path, (from, to), || {
        let before = std::fs::read_to_string(&file)?;
        let changed = before
            .lines()
            .enumerate()
            .map(|(index, line)| {
                let number = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
                if (from..=to).contains(&number) {
                    format!("{text} {number}\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect::<String>();
        std::fs::write(&file, changed)?;
        Ok(())
    })
    .await?;
    let mut stop = supertag_workspaces::mascc::hook::Fields::new();
    stop.insert("ok", serde_json::json!(true));
    turn.report("stop", stop).await;
    turn.finish();
    turn.answer()
}
