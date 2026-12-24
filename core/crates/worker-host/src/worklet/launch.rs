//! The Worklet's part of starting a claimed Attempt: start it under its lease, resolve the
//! branch its Workspace follows, check that this host can enforce what the Run was accepted
//! with, read the Session checkpoint this host holds, and prepare its checkout. What it hands a
//! Worker in `Assign` comes from here.

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use supertag_protocol::v2::{
    HarnessExecutionProfile, HarnessKind, Run, RunState, SessionCheckpoint,
};
use tokio::time::{self, Instant};
use tokio_util::sync::CancellationToken;
use tonic::{Code, Status};

use crate::{
    CredentialProfiles,
    credential_profiles::ProfileCredential,
    ensure_attempt, failures, lost_ownership, retryable, wait_for_work,
    worker::adapter,
    worklet::{
        authority::{AUTHORITY_EXPIRED, Authority},
        checkpoints,
        journal::Attempt,
        workspaces,
    },
};

/// What a failed Run's result begins with when its checkout could not be prepared.
const PREPARE_FAILED: &str = "Run workspace could not be prepared safely";

/// A started Attempt, ready for a Worker.
pub(crate) struct Launched {
    /// Carries the Attempt credential its start returned, for the Worker only.
    pub(crate) attempt: Attempt,
    pub(crate) run: Run,
    pub(crate) workspace: Option<workspaces::PreparedWorkspace>,
    pub(crate) checkpoint: Option<SessionCheckpoint>,
    /// The provider account the Attempt runs under, when its Session is bound to a credential
    /// profile, in place of the host's own.
    pub(crate) profile: Option<ProfileCredential>,
    pub(crate) valid_until: Instant,
}

/// The credential of the profile `run`'s Session is bound to, read now; `None` for a Run that uses
/// the host's own sign-in, and why the host may not run one it cannot give the profile to.
pub(crate) fn attempt_profile(
    profiles: &CredentialProfiles,
    run: &Run,
) -> std::result::Result<Option<ProfileCredential>, String> {
    if run.credential_profile.is_empty() {
        return Ok(None);
    }
    profiles
        .resolve(&run.credential_profile, &run.tag_id)
        .map(Some)
}

/// Starts the journaled Attempt. `None` when the journal already holds what happened instead
/// (a verdict, a release) or the start should be tried again later; `ready` is called once the
/// host has answered for it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn launch(
    (harness, profile): (HarnessKind, &HarnessExecutionProfile),
    credential_profiles: &CredentialProfiles,
    attempt: Attempt,
    workspaces: &workspaces::Workspaces,
    transfers: &checkpoints::Transfers,
    shutdown: &CancellationToken,
    mut authority: Authority<'_>,
    ready: impl FnOnce(),
) -> Result<Option<Launched>> {
    let mut attempt = attempt;
    // Starting is durable before requesting authority and never records a launch.
    // A lost start response can therefore be retried using this exact Attempt.
    let can_launch = attempt.can_launch(harness, profile)?;
    let start = if can_launch {
        authority.start(&attempt).await?
    } else {
        authority
            .inspect(&attempt)
            .await?
            .map(|run| supertag_protocol::v2::StartRunResponse {
                run: Some(run),
                attempt_credential: String::new(),
            })
    };
    let run = match start {
        Ok(started) => {
            if can_launch {
                supertag_protocol::crash_point("worker-host.start", "answered");
            }
            // The Attempt credential is the only one the Worker's data calls carry. A replayed
            // start returns a new one and ends the last.
            attempt.attempt_credential = started.attempt_credential;
            started
                .run
                .context("Control Plane started the Attempt without its Run")?
        }
        Err(error) if retryable(&error) => {
            wait_for_work(shutdown).await;
            return Ok(None);
        }
        Err(error) if lost_ownership(&error) => {
            match authority.inspect(&attempt).await? {
                Ok(run) => run,
                Err(error) if retryable(&error) => {
                    wait_for_work(shutdown).await;
                    return Ok(None);
                }
                // No adapter was launched for Starting. The Control Plane can
                // safely retire a reservation that expired before start.
                Err(error) if lost_ownership(&error) => {
                    return authority.discard_prelaunch(&attempt).map(|()| None);
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(error) => return Err(error.into()),
    };
    ensure_attempt(&run, &attempt)?;
    if !can_launch {
        ready();
        if run.state() == RunState::Claimed {
            // Starting never launched an adapter.
            return authority.release_unstarted().map(|()| None);
        }
        return authority
            .finish(
                attempt,
                adapter::failed("Worker Host execution profile changed before launch"),
            )
            .map(|()| None);
    }
    if run.state() == RunState::Claimed {
        // A pause can block Start after Claim. No adapter has launched, so
        // retain the intent while the Control Plane retires the reservation.
        ready();
        wait_for_work(shutdown).await;
        return Ok(None);
    }
    if matches!(run.state(), RunState::Cancelled | RunState::Uncertain) {
        ready();
        return authority
            .finish(attempt, adapter::failed("Attempt ended before launch"))
            .map(|()| None);
    }
    ensure!(
        run.state() == RunState::Running,
        "Control Plane did not authorize the Attempt to start"
    );
    if attempt.attempt_credential.is_empty() {
        // Started, but its start answer was lost to a refusal: nothing launched, and no data
        // call can be made for it.
        return authority
            .finish(
                attempt,
                adapter::failed("Execution authority ended before launch"),
            )
            .map(|()| None);
    }

    let sent = Instant::now();
    let renewed = authority.renew(&attempt).await?;
    let granted = match renewed {
        Ok(granted) => granted,
        Err(error) if retryable(&error) => {
            wait_for_work(shutdown).await;
            return Ok(None);
        }
        Err(error) if lost_ownership(&error) => {
            return authority.discard_prelaunch(&attempt).map(|()| None);
        }
        Err(error) => return Err(error.into()),
    };
    ready();
    let mut run = granted.run.context("execution authority has no Run")?;
    ensure_attempt(&run, &attempt)?;
    if let Some(workspace) = run
        .workspace
        .as_ref()
        .filter(|spec| !spec.base_ref.is_empty() && spec.base_commit.is_empty())
    {
        // A Tag that follows a branch: this Session's first Attempt resolves it here, and the
        // Control Plane records the first resolution for every Run of the Session.
        let branch = workspace.base_ref.clone();
        let commit = match workspaces
            .resolve_ref(&workspace.workspace_id, &branch, shutdown)
            .await
        {
            workspaces::BranchResolution::Commit(commit) => commit,
            // Shutdown keeps the Starting entry, so recovery retries this exact Attempt.
            workspaces::BranchResolution::Interrupted => return Ok(None),
            workspaces::BranchResolution::Failed(message) => {
                return authority
                    .finish(attempt, adapter::failed(&message))
                    .map(|()| None);
            }
        };
        match authority.resolve_workspace_ref(&attempt, commit).await? {
            Ok(resolved) => {
                run = resolved;
                ensure_attempt(&run, &attempt)?;
            }
            Err(error) if retryable(&error) => {
                wait_for_work(shutdown).await;
                return Ok(None);
            }
            Err(error) if lost_ownership(&error) => {
                return authority.discard_prelaunch(&attempt).map(|()| None);
            }
            Err(error) => return Err(error.into()),
        }
    }
    let valid_until = sent
        .checked_add(Duration::from_millis(granted.valid_for_ms))
        .context("invalid execution authority duration")?;
    if run.state() != RunState::Running || valid_until <= Instant::now() {
        return authority
            .finish(
                attempt,
                adapter::failed("Execution authority expired before launch"),
            )
            .map(|()| None);
    }
    if !supertag_protocol::mcp::supports(&run, harness, profile) {
        return authority
            .finish(
                attempt,
                adapter::failed("Worker Host cannot enforce accepted MCP grants"),
            )
            .map(|()| None);
    }
    if !supertag_protocol::network_scope::supports(&run, harness, profile) {
        return authority
            .finish(
                attempt,
                adapter::failed("Worker Host cannot enforce the Run's network scope"),
            )
            .map(|()| None);
    }
    if !supertag_protocol::output_policy::supports(&run, harness, profile) {
        return authority
            .finish(
                attempt,
                adapter::failed("Worker Host cannot enforce accepted Run output requirements"),
            )
            .map(|()| None);
    }
    if !supertag_protocol::run_artifact_inputs::supports(&run, harness, profile)
        || (!run.input_artifacts.is_empty()
            && !run
                .attempt_execution
                .as_ref()
                .is_some_and(|execution| execution.run_artifact_inputs))
    {
        return authority
            .finish(
                attempt,
                adapter::failed("Worker Host cannot materialize accepted Run artifact inputs"),
            )
            .map(|()| None);
    }
    // Before anything of the Attempt's is read or prepared: a profile this host cannot give the
    // Attempt ends it here, never on the host's own sign-in.
    let credential = match attempt_profile(credential_profiles, &run) {
        Ok(credential) => credential,
        Err(reason) => {
            return authority
                .finish(
                    attempt,
                    adapter::failed(&format!("{reason}. Native execution did not start.")),
                )
                .map(|()| None);
        }
    };
    let checkpoint = match time::timeout_at(
        valid_until,
        transfers.download(&attempt, (&run.tag_id, &run.session_id)),
    )
    .await
    {
        Ok(Ok(checkpoint)) => {
            checkpoint.filter(|checkpoint| checkpoints::resumable(harness, checkpoint))
        }
        Ok(Err(error)) if retryable(&error) || error.code() == Code::ResourceExhausted => {
            wait_for_work(shutdown).await;
            return Ok(None);
        }
        Ok(Err(error)) if lost_ownership(&error) || error.code() == Code::DataLoss => {
            return authority
                .finish(
                    attempt,
                    adapter::failed("Session checkpoint could not be restored"),
                )
                .map(|()| None);
        }
        Ok(Err(error)) => return Err(error.into()),
        Err(_) => {
            return authority
                .finish(
                    attempt,
                    adapter::failed("Execution authority expired during checkpoint transfer"),
                )
                .map(|()| None);
        }
    };
    let operation_cancel = shutdown.child_token();
    let prepared = authority
        .keep(&attempt, &operation_cancel, async {
            workspaces
                .prepare(&run, &attempt, transfers, &operation_cancel)
                .await
                .map_err(|error| {
                    // The whole cause goes to this host's log and the Attempt's failure detail;
                    // the Run's result says as much of it as is safe to show.
                    error.downcast::<Status>().unwrap_or_else(|error| {
                        failures::note(PREPARE_FAILED, &format!("{error:#}"));
                        Status::invalid_argument(failures::shown(PREPARE_FAILED, &error))
                    })
                })
        })
        .await;
    let (workspace, valid_until) = match prepared {
        Ok(prepared) => {
            if run.waiting_for_holder.is_some() {
                authority.report_waiting_for_holder(&attempt, false).await;
            }
            prepared
        }
        Err(error) if retryable(&error) && !shutdown.is_cancelled() => {
            // The Session's last delivery is not readable here yet: its holder has not pushed it,
            // or holds a local Workspace. Say so once, so the Run shows what it waits for, then
            // keep trying.
            if error.code() == Code::Unavailable
                && error
                    .message()
                    .contains(supertag_protocol::WAITS_FOR_HOLDER)
                && run.waiting_for_holder.is_none()
            {
                authority.report_waiting_for_holder(&attempt, true).await;
            }
            wait_for_work(shutdown).await;
            return Ok(None);
        }
        Err(error) => {
            // A failed setup names itself and keeps its untrusted output, as TypeScript's
            // `workspace-setup` failure does.
            let message = if error.message().starts_with("Workspace setup")
                || error.message().starts_with(PREPARE_FAILED)
            {
                error.message().to_owned()
            } else if error.message() == AUTHORITY_EXPIRED {
                "Execution authority expired while the Run workspace was prepared".to_owned()
            } else {
                // A call the preparation made was refused, by the Control Plane or this host:
                // the status is its own account of why, and was logged nowhere until now.
                let cause = format!("{:?}: {}", error.code(), error.message());
                failures::note(PREPARE_FAILED, &cause);
                failures::shown(PREPARE_FAILED, &anyhow::anyhow!(cause))
            };
            return authority
                .finish(attempt, adapter::failed(&message))
                .map(|()| None);
        }
    };
    if run.state() != RunState::Running || valid_until <= Instant::now() {
        return authority
            .finish(
                attempt,
                adapter::failed("Execution authority expired before launch"),
            )
            .map(|()| None);
    }
    Ok(Some(Launched {
        attempt,
        run,
        workspace,
        checkpoint,
        profile: credential,
        valid_until,
    }))
}
