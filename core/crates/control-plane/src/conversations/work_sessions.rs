use sqlx::any::AnyRow;

use super::*;

const VIEW: &str = "SELECT ws.work_session_id, ws.title, ws.parent_tag_id, ws.parent_session_id,
    ws.tag_id, ws.objective_id, COALESCE(k.starter_task_id, ws.starter_task_id) AS starter_task_id,
    child.task_id AS latest_task_id, child.state AS latest_task_state,
    (SELECT running.task_id FROM supertag_v2_work_session_tasks running_key
       JOIN supertag_v2_tasks running ON running.task_id=running_key.task_id
       WHERE running_key.work_session_id=ws.work_session_id AND running_key.kind=1 AND running.state=2
       ORDER BY running.accepted_order DESC LIMIT 1) AS running_task_id,
    child.workspace_delivery, child.accepted_order AS created_order,
    report.report_task_id, delivered.state AS report_task_state,
    q.attempt_id AS question_attempt_id, q.text AS question_text,
    q.asked_at_ms, q.published_at_ms, q.answer_task_id, ws.closed_at_ms, ws.close_reason,
    ws.created_order AS ws_created_order
    FROM supertag_v2_work_sessions ws
    JOIN supertag_v2_work_session_tasks k ON k.work_session_id=ws.work_session_id AND k.kind=1
    JOIN supertag_v2_tasks child ON child.task_id=k.task_id
    JOIN supertag_v2_task_audience audience ON audience.task_id=child.task_id
    LEFT JOIN supertag_v2_work_session_reports report ON report.child_task_id=child.task_id
    LEFT JOIN supertag_v2_tasks delivered ON delivered.task_id=report.report_task_id
    LEFT JOIN supertag_v2_work_session_questions q ON q.attempt_id=child.attempt_id
        AND q.task_id=child.task_id AND q.published_at_ms IS NOT NULL";

fn projection(row: &AnyRow) -> Result<WorkSession> {
    let work_session_id: String = row.try_get("work_session_id")?;
    let latest_task_id: String = row.try_get("latest_task_id")?;
    let question = match row.try_get::<Option<String>, _>("question_attempt_id")? {
        Some(attempt_id) => Some(WorkSessionQuestion {
            work_session_id: work_session_id.clone(),
            task_id: latest_task_id.clone(),
            attempt_id,
            text: row.try_get("question_text")?,
            asked_at_ms: row.try_get("asked_at_ms")?,
            published_at_ms: row.try_get("published_at_ms")?,
            answer_task_id: row.try_get("answer_task_id")?,
        }),
        None => None,
    };
    Ok(WorkSession {
        work_session_id,
        title: row.try_get("title")?,
        parent_tag_id: row.try_get("parent_tag_id")?,
        parent_session_id: row.try_get("parent_session_id")?,
        starter_task_id: row.try_get("starter_task_id")?,
        tag_id: row.try_get("tag_id")?,
        latest_task_id,
        latest_task_state: row.try_get::<i64, _>("latest_task_state")? as i32,
        report_task_id: row.try_get("report_task_id")?,
        report_task_state: row
            .try_get::<Option<i64>, _>("report_task_state")?
            .unwrap_or(0) as i32,
        objective_id: row.try_get("objective_id")?,
        workspace_delivery: crate::workspaces::delivery_from_row(row)?,
        created_order: row.try_get::<i64, _>("created_order")? as u64,
        question,
        closed_at_ms: row.try_get("closed_at_ms")?,
        close_reason: row.try_get::<i64, _>("close_reason")? as i32,
        steering_offered: false,
        running_task_id: row.try_get("running_task_id")?,
    })
}

async fn read_in(
    tx: &mut Transaction<'_, Any>,
    id: &str,
    principal: Option<&str>,
    report_id: Option<&str>,
) -> Result<WorkSession> {
    let owner2 = crate::store::sees_owner_sql("audience.owner", "$2");
    let row = sqlx::query(&format!(
        "{VIEW} WHERE ws.work_session_id=$1
         AND (CAST($2 AS TEXT) IS NULL OR {owner2})
         AND ((CAST($3 AS TEXT) IS NULL AND child.task_id=ws.latest_task_id) OR report.report_task_id=$3)"
    ))
    .bind(id)
    .bind(principal)
    .bind(report_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| StoreError::NotFound("Work Session was not found".into()))?;
    projection(&row)
}

/// Internal projection used after the child Task and its Work Session relation
/// are both written in the same transaction.
pub(crate) async fn work_session_in(
    tx: &mut Transaction<'_, Any>,
    work_session_id: &str,
) -> Result<WorkSession> {
    read_in(tx, work_session_id, None, None).await
}

pub(crate) async fn work_session_child_in(
    tx: &mut Transaction<'_, Any>,
    child_id: &str,
) -> Result<WorkSession> {
    let row = sqlx::query(&format!("{VIEW} WHERE child.task_id=$1"))
        .bind(child_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| StoreError::NotFound("Work Session child was not found".into()))?;
    projection(&row)
}

impl Store {
    /// An operator or client closes a Work Session it may see.
    pub async fn close_work_session(
        &self,
        principal: &str,
        input: &CloseWorkSessionRequest,
    ) -> Result<WorkSession> {
        crate::store::actor(principal)?;
        name("Work Session ID", &input.work_session_id)?;
        let (mut tx, _) = self.write().await?;
        read_in(&mut tx, &input.work_session_id, Some(principal), None).await?;
        let reason = if input.delivery_pulled {
            WorkSessionCloseReason::DeliveryPulled
        } else if input.discard {
            WorkSessionCloseReason::Discarded
        } else {
            WorkSessionCloseReason::Operator
        };
        crate::work_sessions::close_in(
            &mut tx,
            &input.work_session_id,
            reason,
            self.execution_now_ms(),
        )
        .await?;
        let value = read_in(&mut tx, &input.work_session_id, Some(principal), None).await?;
        tx.commit().await?;
        Ok(value)
    }

    pub async fn get_work_session(&self, principal: &str, id: &str) -> Result<WorkSession> {
        self.get_work_session_report(principal, id, None).await
    }

    pub async fn get_work_session_report(
        &self,
        principal: &str,
        id: &str,
        report_id: Option<&str>,
    ) -> Result<WorkSession> {
        crate::store::actor(principal)?;
        name("Work Session ID", id)?;
        if let Some(report_id) = report_id {
            name("report Task ID", report_id)?;
        }
        let mut tx = self.pool.begin().await?;
        let value = read_in(&mut tx, id, Some(principal), report_id).await?;
        tx.commit().await?;
        Ok(value)
    }

    pub async fn list_work_sessions(
        &self,
        principal: &str,
        input: &ListWorkSessionsRequest,
    ) -> Result<ListWorkSessionsResponse> {
        crate::store::actor(principal)?;
        if input.unlanded {
            return self.list_unlanded_work_sessions(principal, input).await;
        }
        if input.parent_session_id.is_empty() && input.starter_task_id.is_none() {
            return self.list_open_work_sessions(principal, input).await;
        }
        name("parent Tag ID", &input.parent_tag_id)?;
        name("parent Session ID", &input.parent_session_id)?;
        if let Some(id) = &input.starter_task_id {
            name("starter Task ID", id)?;
        }
        let limit = page_size(input.limit);
        let cursor = order_cursor(&input.cursor)?;
        let owner5 = crate::store::sees_owner_sql("audience.owner", "$5");
        let rows = sqlx::query(&format!(
            "{VIEW} WHERE ws.parent_tag_id=$1 AND ws.parent_session_id=$2
            AND ((CAST($3 AS TEXT) IS NULL AND child.task_id=ws.latest_task_id)
                OR COALESCE(k.starter_task_id, ws.starter_task_id)=$3)
            AND child.accepted_order<$4 AND {owner5}
            ORDER BY child.accepted_order DESC LIMIT $6"
        ))
        .bind(&input.parent_tag_id)
        .bind(&input.parent_session_id)
        .bind(input.starter_task_id.as_deref())
        .bind(cursor)
        .bind(principal)
        .bind(limit + 1)
        .fetch_all(&self.pool)
        .await?;
        let mut page = Page::new(limit);
        for row in rows {
            let work = projection(&row)?;
            let cursor = work.created_order.to_string();
            if !page.push(work, cursor)? {
                break;
            }
        }
        let (work_sessions, next_cursor) = page.finish();
        let mut tx = self.pool.begin().await?;
        let (open, max) =
            crate::work_sessions::open_count_in(&mut tx, &input.parent_tag_id).await?;
        tx.commit().await?;
        Ok(ListWorkSessionsResponse {
            work_sessions,
            next_cursor,
            open_work_sessions: open,
            max_work_sessions: max,
        })
    }
}

/// Open Work Sessions from the Work Session record alone, as `open_count_in` counts them: one
/// whose latest Task or its relation is missing still shows.
const OPEN_VIEW: &str = "SELECT ws.work_session_id, ws.title, ws.parent_tag_id, ws.parent_session_id,
    ws.tag_id, ws.objective_id, COALESCE(k.starter_task_id, ws.starter_task_id) AS starter_task_id,
    ws.latest_task_id AS latest_task_id, COALESCE(child.state, 0) AS latest_task_state,
    (SELECT running.task_id FROM supertag_v2_work_session_tasks running_key
       JOIN supertag_v2_tasks running ON running.task_id=running_key.task_id
       WHERE running_key.work_session_id=ws.work_session_id AND running_key.kind=1 AND running.state=2
       ORDER BY running.accepted_order DESC LIMIT 1) AS running_task_id,
    child.workspace_delivery, COALESCE(child.accepted_order, ws.created_order) AS created_order,
    report.report_task_id, delivered.state AS report_task_state,
    q.attempt_id AS question_attempt_id, q.text AS question_text,
    q.asked_at_ms, q.published_at_ms, q.answer_task_id, ws.closed_at_ms, ws.close_reason,
    ws.created_order AS ws_created_order
    FROM supertag_v2_work_sessions ws
    LEFT JOIN supertag_v2_work_session_tasks k ON k.task_id=ws.latest_task_id
    LEFT JOIN supertag_v2_tasks child ON child.task_id=ws.latest_task_id
    LEFT JOIN supertag_v2_task_audience audience ON audience.task_id=ws.latest_task_id
    LEFT JOIN supertag_v2_work_session_reports report ON report.child_task_id=ws.latest_task_id
    LEFT JOIN supertag_v2_tasks delivered ON delivered.task_id=report.report_task_id
    LEFT JOIN supertag_v2_work_session_questions q ON q.attempt_id=child.attempt_id
        AND q.task_id=child.task_id AND q.published_at_ms IS NOT NULL";

impl Store {
    /// Operators only, with a parent Tag and no parent Session: the Tag's open Work Sessions
    /// across all its Sessions, the same ones `open_work_sessions` counts.
    async fn list_open_work_sessions(
        &self,
        principal: &str,
        input: &ListWorkSessionsRequest,
    ) -> Result<ListWorkSessionsResponse> {
        crate::policy::operator(principal)?;
        name("parent Tag ID", &input.parent_tag_id)?;
        let limit = page_size(input.limit);
        let cursor = order_cursor(&input.cursor)?;
        let owner2 = crate::store::sees_owner_sql("audience.owner", "$2");
        let rows = sqlx::query(&format!(
            "{OPEN_VIEW} WHERE ws.parent_tag_id=$1 AND ws.closed_at_ms IS NULL
            AND ws.created_order<$3 AND (audience.owner IS NULL OR {owner2})
            ORDER BY ws.created_order DESC LIMIT $4"
        ))
        .bind(&input.parent_tag_id)
        .bind(principal)
        .bind(cursor)
        .bind(limit + 1)
        .fetch_all(&self.pool)
        .await?;
        let mut page = Page::new(limit);
        for row in rows {
            let work = projection(&row)?;
            let cursor: i64 = row.try_get("ws_created_order")?;
            if !page.push(work, cursor.to_string())? {
                break;
            }
        }
        let (work_sessions, next_cursor) = page.finish();
        let mut tx = self.pool.begin().await?;
        let (open, max) =
            crate::work_sessions::open_count_in(&mut tx, &input.parent_tag_id).await?;
        tx.commit().await?;
        Ok(ListWorkSessionsResponse {
            work_sessions,
            next_cursor,
            open_work_sessions: open,
            max_work_sessions: max,
        })
    }

    /// Closed Work Sessions whose committed delivery a local Workspace's `merge` has not
    /// recorded yet, each with its delivering Task as its child.
    async fn list_unlanded_work_sessions(
        &self,
        principal: &str,
        input: &ListWorkSessionsRequest,
    ) -> Result<ListWorkSessionsResponse> {
        crate::policy::operator(principal)?;
        if !input.parent_tag_id.is_empty()
            || !input.parent_session_id.is_empty()
            || input.starter_task_id.is_some()
        {
            return Err(StoreError::InvalidArgument(
                "unlanded Work Sessions are listed without a parent".into(),
            ));
        }
        let limit = page_size(input.limit);
        let cursor = order_cursor(&input.cursor)?;
        let owner2 = crate::store::sees_owner_sql("audience.owner", "$2");
        let rows = sqlx::query(&format!(
            "{VIEW} JOIN supertag_v2_workspace_heads h ON h.tag_id=ws.tag_id AND h.session_id=ws.work_session_id
            JOIN supertag_v2_workspace_deliveries d ON d.attempt_id=h.attempt_id AND d.task_id=child.task_id
            WHERE ws.closed_at_ms IS NOT NULL AND ws.close_reason IN ($4,$5,$6)
            AND d.committed_at_ms IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM supertag_v2_local_landings ll WHERE ll.task_id=d.task_id)
            AND NOT EXISTS (SELECT 1 FROM supertag_v2_workspace_landings wl WHERE wl.task_id=d.task_id)
            AND ws.created_order<$1 AND {owner2}
            ORDER BY ws.created_order DESC LIMIT $3"
        ))
        .bind(cursor)
        .bind(principal)
        .bind(limit + 1)
        .bind(WorkSessionCloseReason::Tag as i64)
        .bind(WorkSessionCloseReason::Operator as i64)
        .bind(WorkSessionCloseReason::ObjectiveClosed as i64)
        .fetch_all(&self.pool)
        .await?;
        let mut page = Page::new(limit);
        for row in rows {
            let work = projection(&row)?;
            let cursor: i64 = row.try_get("ws_created_order")?;
            if !page.push(work, cursor.to_string())? {
                break;
            }
        }
        let (work_sessions, next_cursor) = page.finish();
        Ok(ListWorkSessionsResponse {
            work_sessions,
            next_cursor,
            ..Default::default()
        })
    }
}

impl ControlPlane {
    pub fn work_sessions_service(&self) -> work_sessions_server::WorkSessionsServer<Self> {
        work_sessions_server::WorkSessionsServer::new(self.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }
}

#[tonic::async_trait]
impl work_sessions_server::WorkSessions for ControlPlane {
    async fn get(
        &self,
        request: Request<GetWorkSessionRequest>,
    ) -> std::result::Result<Response<WorkSession>, Status> {
        let principal = self.actor(&request)?;
        let input = request.into_inner();
        Ok(Response::new(
            self.store
                .get_work_session_report(
                    &principal,
                    &input.work_session_id,
                    input.report_task_id.as_deref(),
                )
                .await?,
        ))
    }

    async fn list(
        &self,
        request: Request<ListWorkSessionsRequest>,
    ) -> std::result::Result<Response<ListWorkSessionsResponse>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .list_work_sessions(&principal, &request.into_inner())
                .await?,
        ))
    }

    async fn close(
        &self,
        request: Request<CloseWorkSessionRequest>,
    ) -> std::result::Result<Response<WorkSession>, Status> {
        let principal = self.actor(&request)?;
        Ok(Response::new(
            self.store
                .close_work_session(&principal, request.get_ref())
                .await?,
        ))
    }
}
