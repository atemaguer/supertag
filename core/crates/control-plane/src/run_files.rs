//! Where a client can read a Run's files itself (contributing/client-file-access-design.md,
//! slice 1). A Worker Host reports where a running Attempt's local checkout is; a client on the
//! same machine, proven by presenting the host's machine identifier, gets that directory and lists
//! and reads it itself. The Control Plane returns locations only, never file content.
use crate::AttemptAccess;
use supertag_protocol::{MAX_MESSAGE_BYTES, v2::*};
use tonic::{Request, Response, Status};

use crate::{
    ControlPlane, Store, StoreError,
    store::{Result, invalid, lease_is_live, owned, run_row},
};

const MAX_LOCAL_PATH: usize = 4096;

/// A machine identifier as hosts and clients keep it in `~/.supertag/machine-id`.
pub(crate) fn valid_machine_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

impl Store {
    /// Records where a running Attempt's local checkout is on its Worker Host.
    pub async fn report_run_files_location(
        &self,
        authority: &AttemptAccess,
        input: &ReportRunFilesLocationRequest,
    ) -> Result<ReportRunFilesLocationResponse> {
        let host = authority.host();
        let attempt = authority.lease();
        let path = &input.local_path;
        if !path.starts_with('/')
            || path.len() > MAX_LOCAL_PATH
            || path.chars().any(char::is_control)
        {
            return Err(invalid(
                "a Run files location must be an absolute path of at most 4,096 bytes",
            ));
        }
        let (mut tx, _) = self.write().await?;
        let now = self.execution_now_ms();
        let row = owned(
            &mut tx,
            host,
            &attempt.run_id,
            &attempt.attempt_id,
            &attempt.lease_token,
        )
        .await?;
        let run = run_row(&row)?;
        if run.state() != RunState::Running || !lease_is_live(&row, now)? {
            return Err(StoreError::FailedPrecondition(
                "a Run files location requires a live running Attempt".into(),
            ));
        }
        sqlx::query("INSERT INTO supertag_v2_run_file_locations (attempt_id,run_id,host_id,local_path,reported_at_ms) VALUES ($1,$2,$3,$4,$5) ON CONFLICT(attempt_id) DO UPDATE SET local_path=excluded.local_path,reported_at_ms=excluded.reported_at_ms")
            .bind(&attempt.attempt_id).bind(&attempt.run_id).bind(host.id()).bind(path).bind(now)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(ReportRunFilesLocationResponse {})
    }

    /// Where `principal` can read the Run's files itself: the running Attempt's checkout when
    /// the caller presents its Worker Host's machine identifier, else why it can't.
    pub async fn locate_run_files(
        &self,
        principal: &str,
        input: &LocateRunFilesRequest,
    ) -> Result<RunFileLocations> {
        crate::store::name("Run ID", &input.run_id)?;
        if !input.machine_id.is_empty() && !valid_machine_id(&input.machine_id) {
            return Err(invalid(
                "machine ID must be 32 lowercase hexadecimal digits",
            ));
        }
        let mut tx = self.pool.begin().await?;
        if !crate::conversations::run_access_in(&mut tx, principal, &input.run_id).await? {
            return Err(StoreError::NotFound("Run was not found".into()));
        }
        let run = crate::store::run_in(&mut tx, &input.run_id).await?;
        let running = matches!(run.state(), RunState::Running);
        let attempt = run.attempt_id.clone().unwrap_or_default();
        let located: Option<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT l.local_path,l.host_id,r.machine_id FROM supertag_v2_run_file_locations l
             LEFT JOIN supertag_v2_host_readiness r ON r.host_id=l.host_id
             WHERE l.attempt_id=$1 AND l.run_id=$2",
        )
        .bind(&attempt)
        .bind(&input.run_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut location = RunFileLocation {
            id: format!("attempt:{attempt}"),
            live: running,
            ..Default::default()
        };
        match located {
            _ if !running => {
                location.unavailable_reason =
                    "This Run isn't running, so it has no checkout to read. Its work is on its Session branch.".into();
            }
            None => {
                location.unavailable_reason =
                    "This Run's Worker Host hasn't said where its files are.".into();
            }
            Some((path, host, machine)) => {
                location.host_id = host.clone();
                if !input.machine_id.is_empty() && machine.as_deref() == Some(&input.machine_id) {
                    location.kind = Some(run_file_location::Kind::LocalPath(RunFilesLocalPath {
                        path,
                    }));
                } else {
                    location.unavailable_reason =
                        format!("Files on Worker Host {host} are unreachable from here.");
                }
            }
        }
        Ok(RunFileLocations {
            locations: vec![location],
        })
    }
}

impl ControlPlane {
    pub fn run_files_service(&self) -> run_files_server::RunFilesServer<Self> {
        run_files_server::RunFilesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    pub fn attempt_run_files_service(
        &self,
    ) -> attempt_run_files_server::AttemptRunFilesServer<Self> {
        attempt_run_files_server::AttemptRunFilesServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl run_files_server::RunFiles for ControlPlane {
    async fn locate(
        &self,
        request: Request<LocateRunFilesRequest>,
    ) -> std::result::Result<Response<RunFileLocations>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .locate_run_files(&principal, request.get_ref())
                .await?,
        ))
    }
}

#[tonic::async_trait]
impl attempt_run_files_server::AttemptRunFiles for ControlPlane {
    async fn report_location(
        &self,
        request: Request<ReportRunFilesLocationRequest>,
    ) -> std::result::Result<Response<ReportRunFilesLocationResponse>, Status> {
        let host = self.attempt(&request).await?;
        Ok(Response::new(
            self.store
                .report_run_files_location(&host, request.get_ref())
                .await?,
        ))
    }
}
