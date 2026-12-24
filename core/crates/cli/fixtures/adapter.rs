mod accounts;
mod artifact_acquisition;
mod budget;
mod checkpoints;
mod commit_reviews;
mod coordination;
mod journey;
mod memory_eval;
mod partition_calls;
mod tag_sessions;

use std::{io::Read, time::Duration};

use anyhow::{Context, Result, ensure};
use prost::Message;
use supertag_protocol::{
    authenticated_request,
    v2::{
        AdapterBootstrap, CreateAttemptScheduleRequest, HarnessAskQuestionRequest,
        HarnessAskWorkSessionQuestionRequest, HarnessAttachRequest, HarnessCompleteRequest,
        HarnessContinueWorkSessionRequest, HarnessPostWorkstreamRequest, HarnessPublishRequest,
        HarnessPublishTextRequest, HarnessSendTagMessageRequest, HarnessSettleLiveInputRequest,
        HarnessStartWorkSessionRequest, HarnessTakeLiveInputRequest, LiveInput, LiveInputReceipt,
        LiveInputState, ProjectSignal, RunEventKind, TagMessageOrigin,
        harness_client::HarnessClient, harness_mailbox_client::HarnessMailboxClient,
        harness_questions_client::HarnessQuestionsClient,
        harness_schedules_client::HarnessSchedulesClient,
        harness_work_sessions_client::HarnessWorkSessionsClient,
        harness_workstreams_client::HarnessWorkstreamsClient,
    },
};
use tokio::time::{Instant, sleep, timeout};
use tonic::{Code, Request, transport::Channel};

/// Crash-durability matrix hook: `--crash-at=<boundary>` kills this adapter with
/// `SIGKILL` at that boundary after recording it in `--crash-marker=<path>`.
fn crash_at(boundary: &str) {
    let selected = std::env::args().any(|arg| arg.strip_prefix("--crash-at=") == Some(boundary));
    if selected {
        let marker = std::env::args_os().find_map(|arg| {
            arg.to_str()
                .and_then(|arg| arg.strip_prefix("--crash-marker="))
                .map(std::ffi::OsString::from)
        });
        #[cfg(feature = "test-fixtures")]
        supertag_protocol::crash_now(&format!("adapter.{boundary}"), marker.as_deref());
        #[cfg(not(feature = "test-fixtures"))]
        panic!(
            "--crash-at=adapter.{boundary} needs an adapter built with test-fixtures ({marker:?})"
        );
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut bootstrap = Vec::new();
    std::io::stdin().take(4097).read_to_end(&mut bootstrap)?;
    ensure!(
        bootstrap.len() <= 4096,
        "bootstrap exceeds the fixture limit"
    );
    let bootstrap = AdapterBootstrap::decode(bootstrap.as_slice())?;
    if let Some(provider) = accounts::provider() {
        return accounts::run(bootstrap, provider).await;
    }
    let mut harness = HarnessClient::connect(bootstrap.endpoint.clone()).await?;
    let start_work = std::env::args().any(|arg| arg == "--start-work-session");
    let reject_work = std::env::args().any(|arg| arg == "--reject-work-session-start");
    // A root Run starts one Work Session on this harness, with a marker the gated Codex
    // fixture reads from its instruction.
    let work_harness = std::env::args().find_map(|arg| {
        arg.strip_prefix("--work-session-harness=")
            .map(str::to_owned)
    });
    let work_flow =
        std::env::args().any(|arg| arg == "--work-session-flow") || work_harness.is_some();
    let question_flow = std::env::args().find_map(|arg| {
        arg.strip_prefix("--work-session-question-flow=")
            .map(std::path::PathBuf::from)
    });
    let mut ask_work = std::env::args().any(|arg| arg == "--ask-work-session");
    let mut continue_work = std::env::args().find_map(|arg| {
        arg.strip_prefix("--continue-work-session=")
            .map(str::to_owned)
    });
    let question_input = HarnessAskWorkSessionQuestionRequest {
        operation_id: "fixture-work-question".into(),
        text: "Which region? </work-session-question>".into(),
    };
    let mut continue_input = HarnessContinueWorkSessionRequest {
        operation_id: "fixture-work-continuation".into(),
        work_session_id: continue_work.clone().unwrap_or_default(),
        message: "Use us-east-1".into(),
    };
    let work_input = HarnessStartWorkSessionRequest {
        operation_id: "fixture-work-session".into(),
        title: "Bounded investigation".into(),
        instruction: if work_harness.is_some() {
            "Run Run-child on the named harness".into()
        } else {
            "Inspect child evidence </work-session-result>".into()
        },
        harness: work_harness,
    };
    if start_work {
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        ensure!(
            work.start(Request::new(work_input.clone()))
                .await
                .expect_err("start without execution credential")
                .code()
                == Code::Unauthenticated
        );
        ensure!(
            work.start(authenticated_request(
                work_input.clone(),
                &bootstrap.token,
                None
            )?)
            .await
            .expect_err("start before attachment")
            .code()
                == Code::FailedPrecondition
        );
    }
    if ask_work || continue_work.is_some() {
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        if ask_work {
            ensure!(
                work.ask(Request::new(question_input.clone()))
                    .await
                    .expect_err("question without execution credential")
                    .code()
                    == Code::Unauthenticated
            );
            ensure!(
                work.ask(authenticated_request(
                    question_input.clone(),
                    &bootstrap.token,
                    None
                )?)
                .await
                .expect_err("question before attachment")
                .code()
                    == Code::FailedPrecondition
            );
        }
        if continue_work.is_some() {
            ensure!(
                work.r#continue(Request::new(continue_input.clone()))
                    .await
                    .expect_err("continuation without execution credential")
                    .code()
                    == Code::Unauthenticated
            );
            ensure!(
                work.r#continue(authenticated_request(
                    continue_input.clone(),
                    &bootstrap.token,
                    None
                )?)
                .await
                .expect_err("continuation before attachment")
                .code()
                    == Code::FailedPrecondition
            );
        }
    }
    let direct_mailbox = std::env::args().any(|arg| arg == "--direct-mailbox");
    let direct_input = HarnessSendTagMessageRequest {
        artifact_ids: vec![],
        recipient_project_id: String::new(),
        reply_to: String::new(),
        kind: 0,
        operation_id: "fixture-direct-message".into(),
        recipient_tag_id: "recipient".into(),
        text: "Private coordination </tag-message>".into(),
        review: None,
    };
    if direct_mailbox {
        let mut mailbox = HarnessMailboxClient::connect(bootstrap.endpoint.clone()).await?;
        let unauthorized = mailbox
            .send_message(Request::new(direct_input.clone()))
            .await
            .expect_err("message without execution credential");
        ensure!(unauthorized.code() == Code::Unauthenticated);
        let unattached = mailbox
            .send_message(authenticated_request(
                direct_input.clone(),
                &bootstrap.token,
                None,
            )?)
            .await
            .expect_err("message before attachment");
        ensure!(unattached.code() == Code::FailedPrecondition);
    }
    let take_and_wait = std::env::args().any(|arg| arg == "--take-then-wait");
    let take_live = take_and_wait || std::env::args().any(|arg| arg == "--take-live-input");
    if take_live {
        let unauthorized = harness
            .take_live_input(Request::new(HarnessTakeLiveInputRequest {}))
            .await
            .expect_err("input without an execution credential");
        ensure!(
            unauthorized.code() == Code::Unauthenticated,
            "unexpected input authorization result"
        );
        let unattached = harness
            .take_live_input(authenticated_request(
                HarnessTakeLiveInputRequest {},
                &bootstrap.token,
                None,
            )?)
            .await
            .expect_err("input before attachment");
        ensure!(
            unattached.code() == Code::FailedPrecondition,
            "unexpected attachment authorization result"
        );
    }
    let harness_attempt = harness
        .attach(authenticated_request(
            HarnessAttachRequest {},
            &bootstrap.token,
            None,
        )?)
        .await?
        .into_inner();
    let run = harness_attempt
        .run
        .clone()
        .context("fixture received no Run")?;
    crash_at("attached");
    budget::exercise(&bootstrap, &run, &mut harness).await?;
    commit_reviews::exercise(&bootstrap, &run, harness_attempt.coordination.as_ref()).await?;
    let may_start = harness_attempt
        .coordination
        .as_ref()
        .is_some_and(|scope| scope.may_start_work_session);
    if std::env::args().any(|arg| arg == "--expect-work-session-start-capability") {
        ensure!(may_start, "Run is missing Work Session start capability");
    }
    let may_continue = harness_attempt
        .coordination
        .as_ref()
        .is_some_and(|scope| scope.may_continue_work_session);
    let may_ask = harness_attempt
        .coordination
        .as_ref()
        .is_some_and(|scope| scope.may_ask_work_session_question);
    if let Some(marker) = &question_flow
        && (run.session_id.starts_with("work/") || (may_continue && run.prompt == "Use us-east-1"))
    {
        let started: serde_json::Value = serde_json::from_slice(&std::fs::read(marker)?)?;
        let id = started["work_session_id"]
            .as_str()
            .context("fixture Work Session ID")?;
        if run.session_id.starts_with("work/") {
            ensure!(run.session_id == id, "question flow switched Work Sessions");
            ask_work = started["child_run_id"].as_str() == Some(run.run_id.as_str());
        } else {
            continue_work = Some(id.to_owned());
            continue_input.work_session_id = id.to_owned();
            continue_input.message = run.prompt.clone();
        }
    }
    if start_work
        || reject_work
        || ((work_flow || question_flow.is_some()) && may_start && continue_work.is_none())
    {
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        if reject_work {
            ensure!(!may_start, "child/report received start authority");
            let rejected = work
                .start(authenticated_request(
                    work_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await
                .expect_err("recursive Work Session start");
            ensure!(matches!(
                rejected.code(),
                Code::PermissionDenied | Code::FailedPrecondition
            ));
        } else {
            ensure!(may_start, "root Run is missing start authority");
            let started = work
                .start(authenticated_request(
                    work_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            ensure!(
                started.parent_tag_id == run.tag_id
                    && started.parent_session_id == run.session_id
                    && started.starter_run_id == run.run_id
                    && started.tag_id == run.tag_id,
                "Work Session provenance differs from the attached Run"
            );
            if let Some(marker) = &question_flow {
                std::fs::write(
                    marker,
                    serde_json::to_vec(&serde_json::json!({
                        "work_session_id": started.work_session_id,
                        "child_run_id": started.latest_run_id,
                    }))?,
                )?;
            }
            let replay = work
                .start(authenticated_request(
                    work_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            // A replay names the same Work Session and child Run. It reads the Work Session as it
            // is now, so the child's state may have moved on: another lane can claim it between
            // the two calls.
            ensure!(
                replay.work_session_id == started.work_session_id
                    && replay.latest_run_id == started.latest_run_id
                    && replay.title == started.title
                    && replay.tag_id == started.tag_id
                    && replay.parent_tag_id == started.parent_tag_id
                    && replay.parent_session_id == started.parent_session_id
                    && replay.starter_run_id == started.starter_run_id
                    && replay.created_order == started.created_order,
                "Work Session replay changed the receipt"
            );
            let mut changed = work_input.clone();
            changed.instruction = "Changed instruction".into();
            ensure!(
                work.start(authenticated_request(changed, &bootstrap.token, None)?)
                    .await
                    .expect_err("conflicting Work Session operation")
                    .code()
                    == Code::AlreadyExists
            );
        }
    }
    if ask_work || continue_work.is_some() {
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        if ask_work {
            ensure!(
                may_ask && !may_continue && !may_start,
                "child question capabilities differ"
            );
            let gate = partition_calls::work_calls();
            if let Some(base) = &gate {
                partition_calls::step(base, "ask").await?;
            }
            let asked = work
                .ask(authenticated_request(
                    question_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            if let Some(base) = &gate {
                partition_calls::done(base, "ask")?;
            }
            ensure!(
                asked.work_session_id == run.session_id
                    && asked.run_id == run.run_id
                    && asked.attempt_id == harness_attempt.attempt_id
                    && asked.text == question_input.text
                    && asked.published_at_ms.is_none()
            );
            let replay = work
                .ask(authenticated_request(
                    question_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            ensure!(replay == asked, "question replay changed its receipt");
            let mut changed = question_input.clone();
            changed.text = "Different question".into();
            ensure!(
                work.ask(authenticated_request(changed, &bootstrap.token, None)?)
                    .await
                    .expect_err("conflicting question operation")
                    .code()
                    == Code::AlreadyExists
            );
            let mut recursive = continue_input.clone();
            recursive.work_session_id = run.session_id.clone();
            let denied = work
                .r#continue(authenticated_request(recursive, &bootstrap.token, None)?)
                .await
                .expect_err("child continuation");
            ensure!(matches!(
                denied.code(),
                Code::PermissionDenied | Code::FailedPrecondition
            ));
        }
        if continue_work.is_some() {
            ensure!(
                may_continue && !may_ask,
                "parent continuation capabilities differ"
            );
            let gate = partition_calls::work_calls();
            if let Some(base) = &gate {
                partition_calls::step(base, "continue").await?;
            }
            let continued = work
                .r#continue(authenticated_request(
                    continue_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            if let Some(base) = &gate {
                partition_calls::done(base, "continue")?;
            }
            ensure!(
                continued.work_session_id == continue_input.work_session_id
                    && continued.parent_tag_id == run.tag_id
                    && continued.parent_session_id == run.session_id
                    && continued.starter_run_id == run.run_id
            );
            let replay = work
                .r#continue(authenticated_request(
                    continue_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            ensure!(
                replay == continued,
                "continuation replay changed its receipt"
            );
            let mut changed = continue_input.clone();
            changed.message = "Different answer".into();
            ensure!(
                work.r#continue(authenticated_request(changed, &bootstrap.token, None)?)
                    .await
                    .expect_err("conflicting continuation operation")
                    .code()
                    == Code::AlreadyExists
            );
            let denied = work
                .ask(authenticated_request(
                    question_input.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await
                .expect_err("parent child-question authority");
            ensure!(matches!(
                denied.code(),
                Code::PermissionDenied | Code::FailedPrecondition
            ));
        }
    }
    if direct_mailbox {
        let mut mailbox = HarnessMailboxClient::connect(bootstrap.endpoint.clone()).await?;
        let sent = mailbox
            .send_message(authenticated_request(
                direct_input.clone(),
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        ensure!(!sent.duplicate && sent.approval.is_none());
        let message = sent.message.context("direct message receipt")?;
        ensure!(
            message.source_run_id == run.run_id
                && message.sender_tag_id == run.tag_id
                && message.origin() == TagMessageOrigin::Direct
                && message.workstream_post_id.is_none(),
            "message authority or private provenance differs"
        );
        let replay = mailbox
            .send_message(authenticated_request(
                direct_input.clone(),
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        ensure!(replay.duplicate && replay.message.as_ref() == Some(&message));
        let mut changed = direct_input.clone();
        changed.text = "Different private message".into();
        let conflict = mailbox
            .send_message(authenticated_request(changed, &bootstrap.token, None)?)
            .await
            .expect_err("same operation with different content");
        ensure!(conflict.code() == Code::AlreadyExists);
        let denied = mailbox
            .send_message(authenticated_request(
                HarnessSendTagMessageRequest {
                    artifact_ids: vec![],
                    recipient_project_id: String::new(),
                    reply_to: String::new(),
                    kind: 0,
                    operation_id: "fixture-ungranted-message".into(),
                    recipient_tag_id: "observer".into(),
                    text: "Must not be sent".into(),
                    review: None,
                },
                &bootstrap.token,
                None,
            )?)
            .await
            .expect_err("message to an ungranted Tag");
        // A refused direct message names both Tags and the grant that allows it.
        ensure!(
            denied.code() == Code::FailedPrecondition,
            "ungranted message refused with {denied:?}"
        );
        ensure!(
            denied.message().contains("observer"),
            "the refusal names the recipient: {denied:?}"
        );
    }
    if std::env::args().any(|arg| arg == "--project-question")
        && run.prompt.contains("Ask which branch to release")
    {
        let mut questions = HarnessQuestionsClient::connect(bootstrap.endpoint.clone()).await?;
        let input = HarnessAskQuestionRequest {
            operation_id: "fixture-question".into(),
            text: "Which branch should I release?".into(),
        };
        let unauthorized = questions
            .ask_question(Request::new(input.clone()))
            .await
            .expect_err("question without execution credential");
        ensure!(
            unauthorized.code() == Code::Unauthenticated,
            "unexpected question authorization result"
        );
        let staged = questions
            .ask_question(authenticated_request(
                input.clone(),
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        ensure!(
            staged.run_id == run.run_id && staged.published_at_ms.is_none(),
            "question was not staged for the attached Run"
        );
        let replay = questions
            .ask_question(authenticated_request(input, &bootstrap.token, None)?)
            .await?
            .into_inner();
        ensure!(replay == staged, "question replay changed its receipt");
    }
    let mut waiting_approval_ids = Vec::new();
    if std::env::args().any(|arg| arg == "--workstream-approval") {
        let mut workstreams = HarnessWorkstreamsClient::connect(bootstrap.endpoint.clone()).await?;
        let input = HarnessPostWorkstreamRequest {
            operation_id: "fixture-release-post".into(),
            body: "The rollout is ready.".into(),
            to_tag_ids: vec![],
        };
        let unauthorized = workstreams
            .post(Request::new(input.clone()))
            .await
            .expect_err("post without an execution credential");
        ensure!(unauthorized.code() == Code::Unauthenticated);
        let pending = workstreams
            .post(authenticated_request(
                input.clone(),
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        ensure!(pending.post.is_none(), "the approval request wrote a post");
        let approval = pending.approval.context("pending post had no approval")?;
        ensure!(approval.run_id == run.run_id && approval.attempt_id == harness_attempt.attempt_id);
        let replay = workstreams
            .post(authenticated_request(input, &bootstrap.token, None)?)
            .await?
            .into_inner();
        ensure!(replay.approval.as_ref() == Some(&approval));
        waiting_approval_ids.push(approval.approval_id);
    }
    coordination::begin_unsettled(&bootstrap).await?;
    // `--say-first=<text>`: the first event is a message to the person instead of an activity.
    let (first, kind) = match std::env::args()
        .find_map(|arg| arg.strip_prefix("--say-first=").map(str::to_owned))
    {
        Some(text) => (text, RunEventKind::Message),
        None => (
            format!("{} started", harness_attempt.attempt_id),
            RunEventKind::Activity,
        ),
    };
    harness
        .publish(authenticated_request(
            HarnessPublishRequest {
                sequence: 1,
                text: first,
                kind: kind as i32,
            },
            &bootstrap.token,
            None,
        )?)
        .await?;
    crash_at("published");

    let mut result = format!(
        "{}: {} [{}]",
        run.instructions,
        run.prompt,
        run.allowed_actions.join(",")
    );
    if journey::enabled() {
        result = journey::exercise(&bootstrap, &harness_attempt, &run).await?;
    }
    if std::env::args().any(|arg| arg == "--report-environment") {
        // Names only: a fixture result must never carry a credential value.
        let mut names = std::env::vars_os()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        result = format!("environment: {}", names.join(","));
    }
    if work_flow {
        result = if may_start {
            "Started the investigation.".into()
        } else if run.session_id.starts_with("work/") {
            "Child evidence is ready.".into()
        } else {
            ensure!(
                run.prompt.contains("Child evidence is ready."),
                "the report Run did not receive the child result"
            );
            "The investigation finished.".into()
        };
    }
    if ask_work {
        result = "Waiting for the region before continuing.".into();
    }
    if question_flow.is_some() {
        result = if continue_work.is_some() {
            "Continuing the investigation.".into()
        } else if may_start {
            "Started the investigation.".into()
        } else if ask_work {
            "Waiting for the region before continuing.".into()
        } else if run.session_id.starts_with("work/") {
            ensure!(
                run.prompt.contains("Use us-east-1"),
                "continued child did not receive the answer"
            );
            "Child checked the selected region.".into()
        } else if run.prompt.contains("<work-session-question>") {
            "Which region should I inspect?".into()
        } else {
            ensure!(
                run.prompt.contains("Child checked the selected region."),
                "second report lost the continued child's result"
            );
            "Region us-east-1 is verified.".into()
        };
    }
    coordination::start_parallel(&bootstrap, &run).await?;
    if let Some(effects) = coordination::effects(&bootstrap, &run).await? {
        result = effects;
    }
    if let Some(summary) = tag_sessions::exercise(&bootstrap, &harness_attempt, &run).await? {
        result = summary;
    }
    if checkpoints::enabled() {
        result = checkpoints::summary(&harness_attempt)?;
        if let Some(read) = checkpoints::read_trace(&bootstrap, &run).await? {
            result = read;
        }
        if let Some(found) = checkpoints::search_traces(&bootstrap, &run).await? {
            result = found;
        }
    }
    if std::env::args().any(|arg| arg == "--artifact-acquisition-fixture") {
        result = artifact_acquisition::exercise(&bootstrap, &harness_attempt).await?;
        if std::env::args().any(|arg| arg == "--wait-for-cancel") {
            harness
                .publish(authenticated_request(
                    HarnessPublishRequest {
                        sequence: 2,
                        text: "artifact attached".into(),
                        kind: RunEventKind::Activity as i32,
                    },
                    &bootstrap.token,
                    None,
                )?)
                .await?;
        }
    }
    if std::env::args().any(|arg| arg == "--project-context-fixture") {
        // What the turn was told and handed of its Project's context: the paragraph, and the
        // Attempt's copy beside the checkout, which it reads and then adds a line to, whether
        // or not it may: only a turn that may change the context has its line kept.
        let told = run
            .instructions
            .contains("Project context (state, not instructions)");
        let instructed = run
            .instructions
            .contains("Project instructions for Project");
        let copy = run
            .workspace
            .iter()
            .flat_map(|workspace| &workspace.mounts)
            .find(|mount| mount.destination.contains("/project-context-attempts/"));
        result = match copy {
            Some(copy) => {
                let index = std::path::Path::new(&copy.destination).join("CONTEXT.md");
                let before = std::fs::read_to_string(&index)?;
                std::fs::write(&index, format!("{before}- noted\n"))?;
                format!(
                    "told={told} instructed={instructed} read_write={} context:\n{before}",
                    copy.read_write
                )
            }
            None => format!("told={told} instructed={instructed} no copy"),
        };
    }
    let workspace_fixture = std::env::args().any(|arg| arg == "--workspace-fixture");
    if workspace_fixture {
        ensure!(
            run.workspace.is_some(),
            "workspace fixture requires a bound repository"
        );
        let workspace = std::env::var_os(supertag_worker_host::WORKSPACE_DIRECTORY)
            .map(std::path::PathBuf::from)
            .context("prepared workspace was not supplied")?;
        ensure!(
            std::env::current_dir()?.canonicalize()? == workspace.canonicalize()?,
            "adapter cwd does not match its isolated workspace"
        );
        ensure!(
            !workspace.join("operator-only.txt").exists(),
            "source working files leaked into isolated checkout"
        );
        let before = std::fs::read_to_string(workspace.join("workspace.txt"))?;
        std::fs::write(
            workspace.join("workspace.txt"),
            format!("{before}{}\n", run.prompt),
        )?;
        std::fs::write(workspace.join("artifact.bin"), [0_u8, 1, 2, 0, 255])?;
        // A Run told to fill a submodule: its directory is there, empty, and takes a file.
        if let Some(path) = run.prompt.strip_prefix("fill submodule ") {
            let directory = workspace.join(path);
            ensure!(
                std::fs::read_dir(&directory)?.next().is_none(),
                "the submodule directory {path} is not empty"
            );
            std::fs::write(directory.join("fetched.txt"), "fetched\n")?;
        }
        result = format!("{}\nWorkspace before:\n{before}", run.prompt);
    }
    if std::env::args().any(|arg| arg == "--wait-for-cancel") {
        if workspace_fixture {
            harness
                .publish(authenticated_request(
                    HarnessPublishRequest {
                        sequence: 2,
                        text: "workspace edited".into(),
                        kind: RunEventKind::Activity as i32,
                    },
                    &bootstrap.token,
                    None,
                )?)
                .await?;
        }
        sleep(Duration::from_secs(60)).await;
    }
    // Holds an accepted Attempt open until the test releases it, so transport
    // faults can be injected while execution is in progress.
    if let Some(release) = std::env::args().find_map(|arg| {
        arg.strip_prefix("--wait-for-file=")
            .map(std::path::PathBuf::from)
    }) {
        let deadline = Instant::now() + Duration::from_secs(300);
        while !release.exists() {
            ensure!(Instant::now() < deadline, "release file never appeared");
            sleep(Duration::from_millis(20)).await;
        }
    }
    // The Run's side effect: one line per execution, so a test counts executions per Run.
    if let Some(effects) = std::env::args().find_map(|arg| {
        arg.strip_prefix("--effects-log=")
            .map(std::path::PathBuf::from)
    }) {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(effects)?
            .write_all(format!("{}\n", run.run_id).as_bytes())?;
    }
    if let Some(base) = std::env::args().find_map(|arg| {
        arg.strip_prefix("--partition-steps=")
            .map(std::path::PathBuf::from)
    }) {
        result.push('\n');
        result.push_str(&partition_calls::exercise(&base, &bootstrap, &run, &mut harness).await?);
    }
    if take_live {
        let input = take_input(&mut harness, &bootstrap.token).await?;
        if take_and_wait {
            sleep(Duration::from_secs(60)).await;
        }
        let receipt = harness
            .settle_live_input(authenticated_request(
                HarnessSettleLiveInputRequest {
                    input_id: input.input_id,
                    receipt: LiveInputReceipt::Accepted.into(),
                },
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        ensure!(
            receipt.state() == LiveInputState::Accepted,
            "input receipt was not accepted"
        );
        result.push_str("\nLive input: ");
        result.push_str(&input.text);
    }
    let mut sequence = 2;
    if let Some(summary) = memory_eval::exercise(
        &bootstrap,
        &harness_attempt,
        &run,
        (&mut harness, &mut sequence),
    )
    .await?
    {
        result = summary;
    }
    if std::env::args().any(|arg| arg == "--progress-fixture") {
        // A structured plan update, then hold the turn open until the test has observed it.
        harness
            .publish(authenticated_request(
                HarnessPublishRequest {
                    sequence,
                    text: serde_json::json!({
                        "type": "progress.updated",
                        "progress": {
                            "summary": "Inspecting",
                            "items": [{"text": "Read the fixture", "status": "active"}],
                        },
                    })
                    .to_string(),
                    kind: RunEventKind::Progress as i32,
                },
                &bootstrap.token,
                None,
            )?)
            .await?;
        sequence += 1;
        let release = std::env::args()
            .find_map(|arg| arg.strip_prefix("--progress-release=").map(str::to_owned))
            .context("progress fixture requires a release file")?;
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !std::path::Path::new(&release).exists() {
            ensure!(
                std::time::Instant::now() < deadline,
                "progress fixture was not released"
            );
            sleep(Duration::from_millis(20)).await;
        }
    }
    // `--conversation-fixture=MS` behaves like a Tag that says what it is about to do, works for
    // MS milliseconds while showing what it is doing, and then answers.
    if let Some(work) = std::env::args().find_map(|arg| {
        arg.strip_prefix("--conversation-fixture=")
            .and_then(|ms| ms.parse::<u64>().ok())
    }) {
        for (kind, text) in [
            (
                RunEventKind::Message,
                format!("I'll check the fixture, then answer: {}", run.prompt),
            ),
            (RunEventKind::Activity, "Running the fixture check".into()),
        ] {
            harness
                .publish(authenticated_request(
                    HarnessPublishRequest {
                        sequence,
                        text,
                        kind: kind as i32,
                    },
                    &bootstrap.token,
                    None,
                )?)
                .await?;
            sequence += 1;
        }
        // Then it writes its answer, a few words at a time, and quotes its own credential split
        // across two pieces: the Worker Host shows the text as it is written, never a part of
        // the credential. The recorded answer replaces it.
        let (head, tail) = bootstrap.token.split_at(bootstrap.token.len() / 2);
        for piece in [
            "Streaming the ",
            "answer with ",
            head,
            tail,
            " in it, done. ",
        ] {
            harness
                .publish_text(authenticated_request(
                    HarnessPublishTextRequest {
                        after_sequence: sequence - 1,
                        text: piece.into(),
                    },
                    &bootstrap.token,
                    None,
                )?)
                .await?;
            sleep(Duration::from_millis(work / 10)).await;
        }
        sleep(Duration::from_millis(work)).await;
    }
    let owner_read = std::env::args().any(|a| a == "--owner-read-context");
    let denied = std::env::args().any(|a| a == "--deny-worker-context");
    if owner_read
        || denied
        || std::env::args().any(|a| a == "--publish-context" || a == "--read-context")
    {
        let publish = std::env::args().any(|a| a == "--publish-context");
        let scope = harness_attempt
            .coordination
            .as_ref()
            .context("context capabilities")?;
        anyhow::ensure!(scope.may_propose_context == (publish || owner_read));
        if run.session_id.starts_with("work/") {
            ensure!(!scope.may_subscribe);
        }
        let mut client = HarnessSchedulesClient::connect(bootstrap.endpoint.clone()).await?;
        let patch = serde_json::json!({"CONTEXT.md":"Night Ferry owns CI","skills/triage/SKILL.md":"---\nname: triage\ndescription: Triage a failed workflow.\n---\nApply handbook edition eight."});
        let proposal = supertag_protocol::v2::TagContextFilesRequest {
            patch_json: patch.to_string(),
            rationale: "payments handbook".into(),
        };
        if !owner_read {
            let answer = client
                .tag_context(authenticated_request(proposal, &bootstrap.token, None)?)
                .await;
            if publish {
                result.push_str(&answer?.into_inner().summary);
            } else {
                ensure!(answer.unwrap_err().code() == tonic::Code::PermissionDenied);
                result.push_str("proposal denied");
            }
        }
        if !publish && !denied {
            ensure!(scope.may_read_context);
            let read = client
                .tag_context(authenticated_request(
                    supertag_protocol::v2::TagContextFilesRequest::default(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner()
                .summary;
            anyhow::ensure!(read.contains("Night Ferry") && !read.contains("edition eight"));
            let skill = harness_attempt
                .resolved_skills
                .first()
                .context("missing learned Skill")?;
            anyhow::ensure!(
                skill.pin.as_ref().unwrap().source == "tag-context"
                    && std::fs::read_to_string(
                        std::path::Path::new(&skill.local_path).join("SKILL.md")
                    )?
                    .contains("edition eight")
            );
            result.push_str("verified portable Skill");
        }
    }
    if let Some(source) =
        std::env::args().find_map(|v| v.strip_prefix("--subscribe=").map(str::to_owned))
    {
        anyhow::ensure!(
            harness_attempt
                .coordination
                .as_ref()
                .is_some_and(|scope| scope.may_subscribe),
            "missing subscription capability"
        );
        let mut client = HarnessSchedulesClient::connect(bootstrap.endpoint.clone()).await?;
        let mut request = supertag_protocol::v2::SubscriptionRequest::default();
        let list = client
            .subscription(authenticated_request(
                request.clone(),
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        anyhow::ensure!(list.summary.contains(&source), "source discovery failed");
        request.unsubscribe = std::env::args().any(|arg| arg == "--unsubscribe");
        request.source = source;
        let granted = run.tag_id == "lead";
        let different = std::env::args().any(|arg| arg == "--preview-other");
        let rule = if std::env::args().any(|arg| arg == "--compound") {
            r#"$.data.status == "failed" && $.data.branch == "main""#
        } else {
            r#"$.data.status == "failed""#
        };
        anyhow::ensure!(list.summary.contains("dataSchema"));
        for preview in [false, true] {
            let query = supertag_protocol::v2::SubscriptionRequest {
                source: request.source.clone(),
                examples: !preview,
                preview,
                filter: if preview && different {
                    r#"$.data.status == "ok""#.into()
                } else if preview {
                    rule.into()
                } else {
                    String::new()
                },
                ..Default::default()
            };
            let answer = client
                .subscription(authenticated_request(query, &bootstrap.token, None)?)
                .await;
            if granted {
                let summary = answer?.into_inner().summary;
                anyhow::ensure!(!summary.contains("excluded-marker"));
                let sample: serde_json::Value = serde_json::from_str(&summary)?;
                anyhow::ensure!(
                    sample["count"] == 1
                        && sample["untrustedExamples"][0]["origin"] == "imported"
                        && sample["untrustedExamples"][0]["data"]["status"] == "failed"
                );
                if preview {
                    anyhow::ensure!(
                        sample["matched"] == u32::from(!different)
                            && sample["missed"] == u32::from(different)
                    );
                }
            } else {
                anyhow::ensure!(answer.unwrap_err().code() == tonic::Code::PermissionDenied);
            }
        }
        request.instructions = if different {
            "Investigate failed checks immediately"
        } else {
            "Investigate failed checks"
        }
        .into();
        request.filter = rule.into();
        for _ in 0..2 {
            let staged = client
                .subscription(authenticated_request(
                    request.clone(),
                    &bootstrap.token,
                    None,
                )?)
                .await?
                .into_inner();
            result.push_str(&staged.summary);
        }
    }
    // `--schedule=<at>` asks to be woken that far ahead, as a built-in harness's `schedule`
    // tool does, on a turn that may schedule. The woken turn does not schedule again.
    if let Some(at) =
        std::env::args().find_map(|arg| arg.strip_prefix("--schedule=").map(str::to_owned))
        && harness_attempt
            .coordination
            .as_ref()
            .is_some_and(|scope| scope.may_schedule)
        && !run.prompt.starts_with("Scheduled wake-up.")
    {
        let mut schedules = HarnessSchedulesClient::connect(bootstrap.endpoint.clone()).await?;
        let created = schedules
            .create(authenticated_request(
                CreateAttemptScheduleRequest {
                    operation_id: "fixture-schedule".into(),
                    note: "Check PR 412".into(),
                    at,
                    every: String::new(),
                    time_zone: None,
                },
                &bootstrap.token,
                None,
            )?)
            .await?
            .into_inner();
        let schedule = created.schedule.context("created Schedule")?;
        result.push_str(&format!("\nScheduled {}", schedule.schedule_id));
    }
    if checkpoints::enabled() {
        harness
            .publish(authenticated_request(
                HarnessPublishRequest {
                    sequence,
                    text: format!("Noted: {}", run.prompt),
                    kind: RunEventKind::Message as i32,
                },
                &bootstrap.token,
                None,
            )?)
            .await?;
        sequence += 1;
    }
    harness
        .publish(authenticated_request(
            HarnessPublishRequest {
                sequence,
                text: result.clone(),
                kind: RunEventKind::Message as i32,
            },
            &bootstrap.token,
            None,
        )?)
        .await?;
    // `--fail-result=<error>` reports a failed turn with that error as its result.
    let failure =
        std::env::args().find_map(|arg| arg.strip_prefix("--fail-result=").map(str::to_owned));
    let succeeded = failure.is_none();
    if let Some(failure) = failure {
        result = failure;
    }
    // `--report-project=<status>` reports that status, as a built-in harness's
    // `report_project` tool does, on a turn that owns an open Project.
    let project_signal = match std::env::args()
        .find_map(|arg| arg.strip_prefix("--report-project=").map(str::to_owned))
    {
        Some(status)
            if succeeded
                && waiting_approval_ids.is_empty()
                && harness_attempt
                    .coordination
                    .as_ref()
                    .map_or(harness_attempt.may_ask_project_question, |scope| {
                        scope.may_ask_project_question
                    }) =>
        {
            ProjectSignal::from_str_name(&format!("PROJECT_SIGNAL_{}", status.to_uppercase()))
                .context("fixture Project status")?
        }
        _ => ProjectSignal::Progress,
    };
    // `--stay-quiet` finishes quietly, as a built-in harness's `stay_quiet` tool does, on a turn
    // no person is waiting on.
    let quiet = std::env::args().any(|arg| arg == "--stay-quiet")
        && succeeded
        && harness_attempt
            .coordination
            .as_ref()
            .is_some_and(|scope| scope.may_stay_quiet);
    if checkpoints::enabled() {
        checkpoints::leave_trace(&run, &harness_attempt.attempt_id, &bootstrap.token).await?;
    }
    harness
        .complete(authenticated_request(
            HarnessCompleteRequest {
                result,
                succeeded,
                quiet,
                project_signal: project_signal as i32,
                checkpoint: (succeeded && checkpoints::enabled())
                    .then(|| checkpoints::checkpoint(&run)),
                waiting_approval_ids,
            },
            &bootstrap.token,
            None,
        )?)
        .await?;
    crash_at("completed");
    if take_live {
        let closed = harness
            .take_live_input(authenticated_request(
                HarnessTakeLiveInputRequest {},
                &bootstrap.token,
                None,
            )?)
            .await
            .expect_err("input after proposing completion");
        ensure!(
            closed.code() == Code::FailedPrecondition,
            "unexpected input after completion"
        );
    }
    if start_work {
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        ensure!(
            work.start(authenticated_request(work_input, &bootstrap.token, None)?)
                .await
                .expect_err("start after completion")
                .code()
                == Code::FailedPrecondition
        );
    }
    if ask_work || continue_work.is_some() {
        let mut work = HarnessWorkSessionsClient::connect(bootstrap.endpoint.clone()).await?;
        if ask_work {
            ensure!(
                work.ask(authenticated_request(
                    question_input,
                    &bootstrap.token,
                    None
                )?)
                .await
                .expect_err("question after completion")
                .code()
                    == Code::FailedPrecondition
            );
        }
        if continue_work.is_some() {
            ensure!(
                work.r#continue(authenticated_request(
                    continue_input,
                    &bootstrap.token,
                    None
                )?)
                .await
                .expect_err("continuation after completion")
                .code()
                    == Code::FailedPrecondition
            );
        }
    }
    Ok(())
}

async fn take_input(harness: &mut HarnessClient<Channel>, token: &str) -> Result<LiveInput> {
    timeout(Duration::from_secs(20), async {
        loop {
            let sent = Instant::now();
            let response = harness
                .take_live_input(authenticated_request(
                    HarnessTakeLiveInputRequest {},
                    token,
                    None,
                )?)
                .await?
                .into_inner();
            if let Some(input) = response.input {
                let deadline = sent
                    .checked_add(Duration::from_millis(response.valid_for_ms))
                    .context("invalid fixture input duration")?;
                ensure!(Instant::now() < deadline, "fixture received expired input");
                return Ok(input);
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .context("fixture did not receive live input")?
}
