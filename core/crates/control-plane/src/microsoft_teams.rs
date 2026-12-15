//! Durable Microsoft Teams activity routing and authenticated reply destinations.
use super::*;
use crate::surface_policy::{
    Admission, VerifiedConnectorOrigin, VerifiedScope, admit_connector_run_in,
};
use supertag_protocol::v2::{
    AcceptMicrosoftTeamsActivityRequest, AcceptMicrosoftTeamsActivityResponse,
    GetMicrosoftTeamsReplyRouteRequest, MicrosoftTeamsReplyRoute,
};

impl Store {
    pub async fn accept_microsoft_teams_activity(
        &self,
        principal: &str,
        input: &AcceptMicrosoftTeamsActivityRequest,
    ) -> Result<AcceptMicrosoftTeamsActivityResponse> {
        let account = connector_account(principal)?;
        if account != input.account_id || !account.strip_prefix("teams/").is_some_and(valid_account)
        {
            return Err(StoreError::PermissionDenied);
        }
        for (label, value) in [
            ("Tag", &input.tag_id),
            ("channel", &input.channel_id),
            ("conversation", &input.conversation_id),
            ("activity", &input.activity_id),
            ("actor", &input.actor_id),
        ] {
            name(label, value)?;
        }
        if [&input.app_id, &input.tenant_id, &input.team_id]
            .iter()
            .any(|id| !uuid_id(id))
            || !numeric_id(&input.root_activity_id)
            || !valid_service_url(&input.service_url)
        {
            return Err(invalid("invalid Microsoft Teams activity coordinates"));
        }
        text("Microsoft Teams prompt", &input.prompt, 128 * 1024)?;
        if input.prompt.trim().is_empty() {
            return Err(invalid("Microsoft Teams prompt is required"));
        }
        let digest = hash(&(
            &input.app_id,
            &input.tenant_id,
            &input.team_id,
            &input.channel_id,
            &input.conversation_id,
            &input.activity_id,
            &input.root_activity_id,
            &input.actor_id,
            &input.service_url,
            &input.prompt,
            &input.tag_id,
        ))?;
        let (mut tx, order) = self.write().await?;
        let prior=sqlx::query("SELECT request_digest,run_id FROM supertag_v2_microsoft_teams_activities WHERE account_id=$1 AND conversation_id=$2 AND activity_id=$3").bind(account).bind(&input.conversation_id).bind(&input.activity_id).fetch_optional(&mut *tx).await?;
        if let Some(prior) = prior {
            if prior.try_get::<String, _>("request_digest")? != digest {
                return Err(StoreError::Conflict(
                    "Microsoft Teams activity changed content or routing".into(),
                ));
            }
            // A refused activity replays as answered: its notice was posted once.
            let run = match prior.try_get::<Option<String>, _>("run_id")? {
                Some(run) => Some(run_in(&mut tx, &run).await?),
                None => None,
            };
            tx.commit().await?;
            return Ok(AcceptMicrosoftTeamsActivityResponse { run });
        }
        let route=sqlx::query("SELECT app_id,tenant_id,team_id,channel_id,tag_id FROM supertag_v2_microsoft_teams_routes WHERE account_id=$1").bind(account).fetch_optional(&mut *tx).await?;
        if let Some(route) = &route {
            for (column, expected) in [
                ("app_id", &input.app_id),
                ("tenant_id", &input.tenant_id),
                ("team_id", &input.team_id),
                ("channel_id", &input.channel_id),
            ] {
                if route.try_get::<String, _>(column)? != *expected {
                    return Err(StoreError::Conflict(
                        "Microsoft Teams account is bound to another app, tenant, or channel"
                            .into(),
                    ));
                }
            }
            // The same channel now routed to another Tag: say so in the thread, once, instead of
            // dropping the message. The bound route still names this channel, so the notice
            // reaches the person who wrote.
            let bound: String = route.try_get("tag_id")?;
            if bound != input.tag_id {
                let text = format!(
                    "SuperTag did not pass this message on: this Microsoft Teams channel is \
                     connected to the Tag {bound}, not {}. Ask an operator to update the \
                     Microsoft Teams connection.",
                    input.tag_id
                );
                sqlx::query("INSERT INTO supertag_v2_microsoft_teams_activities (account_id,conversation_id,activity_id,root_activity_id,service_url,request_digest,refusal) VALUES ($1,$2,$3,$4,$5,$6,$7)").bind(account).bind(&input.conversation_id).bind(&input.activity_id).bind(&input.root_activity_id).bind(&input.service_url).bind(&digest).bind(&text).execute(&mut *tx).await?;
                crate::surface_policy::refusal_notice_in(
                    &mut tx,
                    account,
                    &input.conversation_id,
                    Some(&input.root_activity_id),
                    &format!("teams:{}:{}", input.conversation_id, input.activity_id),
                    &text,
                )
                .await?;
                tx.commit().await?;
                return Ok(AcceptMicrosoftTeamsActivityResponse { run: None });
            }
        }
        let session = format!(
            "teams:{account}:{}:{}:{}",
            input.tenant_id, input.conversation_id, input.root_activity_id
        );
        let origin = VerifiedConnectorOrigin {
            connector_account_id: account,
            tag_id: &input.tag_id,
            scope: VerifiedScope::MicrosoftTeams {
                app_id: &input.app_id,
                tenant_id: &input.tenant_id,
                team_id: &input.team_id,
                channel_id: &input.channel_id,
            },
        };
        let event = hash(&(&input.tenant_id, &input.conversation_id, &input.activity_id))?;
        let now_ms = self.execution_now_ms();
        // A refusal a redelivery cannot change is answered in the thread instead of retried.
        let mut savepoint = sqlx::Acquire::begin(&mut *tx).await?;
        let admitted = Box::pin(admit(
            &mut savepoint,
            order,
            input,
            origin,
            &event,
            &session,
            now_ms,
        ))
        .await;
        let admitted = match admitted {
            Ok(admitted) => {
                savepoint.commit().await?;
                admitted
            }
            Err(StoreError::FailedPrecondition(reason)) => {
                savepoint.rollback().await?;
                match crate::surface_policy::refusal_in(&mut tx, &input.tag_id, &session, now_ms)
                    .await?
                {
                    Some(text) => Admission::Refused(text),
                    None => return Err(StoreError::FailedPrecondition(reason)),
                }
            }
            Err(error) => return Err(error),
        };
        let audit_call = crate::surface_projects::audit_call_id(account, &event);
        let (run, answered) = match admitted {
            Admission::Admitted(run, answered) => (*run, answered),
            Admission::Refused(text) => {
                if route.is_none() {
                    insert_route(&mut tx, account, input).await?;
                }
                sqlx::query("INSERT INTO supertag_v2_microsoft_teams_activities (account_id,conversation_id,activity_id,root_activity_id,service_url,request_digest,refusal) VALUES ($1,$2,$3,$4,$5,$6,$7)").bind(account).bind(&input.conversation_id).bind(&input.activity_id).bind(&input.root_activity_id).bind(&input.service_url).bind(&digest).bind(&text).execute(&mut *tx).await?;
                crate::surface_policy::refusal_notice_in(
                    &mut tx,
                    account,
                    &input.conversation_id,
                    Some(&input.root_activity_id),
                    &format!("teams:{}:{}", input.conversation_id, input.activity_id),
                    &text,
                )
                .await?;
                tx.commit().await?;
                self.emit_audit_call(&audit_call).await;
                return Ok(AcceptMicrosoftTeamsActivityResponse { run: None });
            }
        };
        let Some(run) = run else {
            tx.commit().await?;
            self.emit_audit_call(&audit_call).await;
            return Ok(AcceptMicrosoftTeamsActivityResponse { run: None });
        };
        if route.is_none() {
            insert_route(&mut tx, account, input).await?;
        }
        let thread = Some(input.root_activity_id.clone());
        let source = hash(&(
            &input.tag_id,
            &session,
            &input.prompt,
            &input.conversation_id,
            &thread,
        ))?;
        sqlx::query("INSERT INTO supertag_v2_inbound_events (account_id,event_id,request_digest,run_id,conversation_id,thread_id) VALUES ($1,$2,$3,$4,$5,$6)").bind(account).bind(event).bind(source).bind(&run.run_id).bind(&input.conversation_id).bind(thread).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO supertag_v2_microsoft_teams_activities (account_id,conversation_id,activity_id,root_activity_id,service_url,request_digest,run_id) VALUES ($1,$2,$3,$4,$5,$6,$7)").bind(account).bind(&input.conversation_id).bind(&input.activity_id).bind(&input.root_activity_id).bind(&input.service_url).bind(digest).bind(&run.run_id).execute(&mut *tx).await?;
        if answered {
            crate::surface_projects::reply_in(&mut tx, &run).await?;
        }
        tx.commit().await?;
        self.emit_audit_call(&audit_call).await;
        Ok(AcceptMicrosoftTeamsActivityResponse { run: Some(run) })
    }
    pub async fn get_microsoft_teams_reply_route(
        &self,
        principal: &str,
        input: &GetMicrosoftTeamsReplyRouteRequest,
    ) -> Result<MicrosoftTeamsReplyRoute> {
        let account = connector_account(principal)?;
        if !account.strip_prefix("teams/").is_some_and(valid_account) {
            return Err(StoreError::PermissionDenied);
        }
        name("reply ID", &input.reply_id)?;
        name("lease token", &input.lease_token)?;
        // A continued Work Session reports through the Run that continued it.
        // A Project report can itself start a continuation, so follow older
        // starter Runs until reaching the original authenticated activity.
        let row = sqlx::query(
            "WITH RECURSIVE ancestry(run_id, accepted_order) AS (
                SELECT r.run_id,t.accepted_order FROM supertag_v2_replies r
                JOIN supertag_v2_runs t ON t.run_id=r.run_id
                WHERE r.reply_id=$1 AND r.account_id=$2 AND r.lease_token=$3 AND r.state=$4
                UNION ALL
                SELECT starter.run_id,starter.accepted_order FROM ancestry
                JOIN supertag_v2_work_session_reports wr ON wr.report_run_id=ancestry.run_id
                JOIN supertag_v2_work_sessions ws ON ws.work_session_id=wr.work_session_id
                JOIN supertag_v2_work_session_runs child ON child.run_id=wr.child_run_id
                    AND child.work_session_id=ws.work_session_id AND child.kind=1
                JOIN supertag_v2_runs starter ON starter.run_id=COALESCE(child.starter_run_id,ws.starter_run_id)
                    AND starter.accepted_order<ancestry.accepted_order
            )
            SELECT a.service_url,a.conversation_id,a.root_activity_id,c.app_id,c.tenant_id,c.team_id,c.channel_id
            FROM ancestry JOIN supertag_v2_microsoft_teams_activities a ON a.run_id=ancestry.run_id
            JOIN supertag_v2_microsoft_teams_routes c ON c.account_id=a.account_id
            WHERE a.account_id=$2 ORDER BY ancestry.accepted_order DESC LIMIT 1",
        )
        .bind(&input.reply_id)
        .bind(account)
        .bind(&input.lease_token)
        .bind(i64::from(ReplyState::Claimed as i32))
        .fetch_optional(&self.pool)
        .await?;
        // A Project's own turns and Control Plane notices post to its home thread without an
        // activity of their own: they reply through the latest authenticated activity there.
        let row = match row {
            Some(row) => row,
            None => sqlx::query(
                "SELECT a.service_url,a.conversation_id,a.root_activity_id,c.app_id,c.tenant_id,c.team_id,c.channel_id
                 FROM supertag_v2_replies r
                 JOIN supertag_v2_microsoft_teams_activities a ON a.account_id=r.account_id
                     AND a.conversation_id=r.conversation_id AND a.root_activity_id=r.thread_id
                 LEFT JOIN supertag_v2_runs t ON t.run_id=a.run_id
                 JOIN supertag_v2_microsoft_teams_routes c ON c.account_id=a.account_id
                 WHERE r.reply_id=$1 AND r.account_id=$2 AND r.lease_token=$3 AND r.state=$4
                 ORDER BY COALESCE(t.accepted_order, 0) DESC LIMIT 1",
            )
            .bind(&input.reply_id)
            .bind(account)
            .bind(&input.lease_token)
            .bind(i64::from(ReplyState::Claimed as i32))
            .fetch_optional(&self.pool)
            .await?
            .ok_or(StoreError::PermissionDenied)?,
        };
        Ok(MicrosoftTeamsReplyRoute {
            service_url: row.try_get("service_url")?,
            conversation_id: row.try_get("conversation_id")?,
            root_activity_id: row.try_get("root_activity_id")?,
            app_id: row.try_get("app_id")?,
            tenant_id: row.try_get("tenant_id")?,
            team_id: row.try_get("team_id")?,
            channel_id: row.try_get("channel_id")?,
        })
    }
}
async fn insert_route(
    tx: &mut Transaction<'_, Any>,
    account: &str,
    input: &AcceptMicrosoftTeamsActivityRequest,
) -> Result<()> {
    sqlx::query("INSERT INTO supertag_v2_microsoft_teams_routes (account_id,app_id,tenant_id,team_id,channel_id,tag_id) VALUES ($1,$2,$3,$4,$5,$6)").bind(account).bind(&input.app_id).bind(&input.tenant_id).bind(&input.team_id).bind(&input.channel_id).bind(&input.tag_id).execute(&mut **tx).await?;
    Ok(())
}

/// Runs the thread's Project commands, then admits the activity as work.
async fn admit(
    tx: &mut Transaction<'_, Any>,
    order: i64,
    input: &AcceptMicrosoftTeamsActivityRequest,
    origin: VerifiedConnectorOrigin<'_>,
    event: &str,
    session: &str,
    now_ms: i64,
) -> Result<Admission> {
    let actor = format!("teams:{}", input.actor_id);
    // The Gateway forwards only messages that mention the app, with the mention removed, so
    // the message itself is the command: `@SuperTag /project <outcome>` arrives as `/project ...`.
    let handled = Box::pin(crate::surface_projects::handle_in(
        tx,
        order,
        crate::surface_projects::Message {
            origin,
            session_id: session,
            conversation_id: &input.conversation_id,
            thread_id: &input.root_activity_id,
            event_id: event,
            prompt: &input.prompt,
            command: crate::surface_projects::parse(&input.prompt),
            actor: &actor,
            method: "/supertag.runtime.v2.Connector/AcceptMicrosoftTeamsActivity",
        },
        now_ms,
    ))
    .await?;
    Ok(match Admission::from_handled(handled) {
        Some(admission) => admission,
        None => Admission::Admitted(
            Box::new(
                admit_connector_run_in(tx, order, origin, session, event, &input.prompt, now_ms)
                    .await?,
            ),
            false,
        ),
    })
}

fn valid_account(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
fn uuid_id(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|id| !id.is_nil() && id.hyphenated().to_string() == value)
}
fn numeric_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.bytes().any(|b| b != b'0')
}
fn valid_service_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|u| {
        value.len() <= 2048
            && u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && u.port().is_none()
            && u.host_str()
                .is_some_and(|h| h.contains('.') && h.parse::<std::net::IpAddr>().is_err())
    })
}
fn hash(value: &impl serde::Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::{Connection, Executor};
    const PRINCIPAL: &str = "connector:teams/shared";
    fn event(id: &str) -> AcceptMicrosoftTeamsActivityRequest {
        AcceptMicrosoftTeamsActivityRequest {
            account_id: "teams/shared".into(),
            app_id: "11111111-1111-4111-8111-111111111111".into(),
            tenant_id: "22222222-2222-4222-8222-222222222222".into(),
            team_id: "33333333-3333-4333-8333-333333333333".into(),
            channel_id: "19:channel@thread.tacv2".into(),
            conversation_id: "19:conversation@thread.tacv2".into(),
            activity_id: id.into(),
            root_activity_id: "1741000000000".into(),
            actor_id: "44444444-4444-4444-8444-444444444444".into(),
            service_url: "https://smba.trafficmanager.net/amer/".into(),
            prompt: "Inspect this".into(),
            tag_id: "builder".into(),
        }
    }
    async fn contract(url: &str) {
        let store = Store::open(url).await.unwrap();
        store
            .put_tag("builder", "Original", vec!["files:read".into()])
            .await
            .unwrap();
        store.put_tag("other", "Other", vec![]).await.unwrap();
        let input = event("1741000000001");
        let original = store
            .accept_microsoft_teams_activity(PRINCIPAL, &input)
            .await
            .unwrap()
            .run
            .unwrap();
        store.close().await;
        let left = Store::open(url).await.unwrap();
        let right = Store::open(url).await.unwrap();
        let (a, b) = tokio::join!(
            left.accept_microsoft_teams_activity(PRINCIPAL, &input),
            right.accept_microsoft_teams_activity(PRINCIPAL, &input)
        );
        assert_eq!(a.unwrap().run, Some(original.clone()));
        assert_eq!(b.unwrap().run, Some(original.clone()));
        for field in ["text", "url", "tenant", "app", "actor", "tag", "root"] {
            let mut changed = input.clone();
            match field {
                "text" => changed.prompt = "different".into(),
                "url" => changed.service_url = "https://smba.trafficmanager.net/emea/".into(),
                "tenant" => changed.tenant_id = changed.app_id.clone(),
                "app" => changed.app_id = changed.tenant_id.clone(),
                "actor" => changed.actor_id = changed.app_id.clone(),
                "tag" => changed.tag_id = "other".into(),
                _ => changed.root_activity_id = "1741000000009".into(),
            };
            assert!(
                matches!(
                    left.accept_microsoft_teams_activity(PRINCIPAL, &changed)
                        .await,
                    Err(StoreError::Conflict(_))
                ),
                "{field}"
            );
        }
        left.put_tag("builder", "Updated", vec![]).await.unwrap();
        let next = left
            .accept_microsoft_teams_activity(PRINCIPAL, &event("1741000000002"))
            .await
            .unwrap()
            .run
            .unwrap();
        assert_eq!(next.session_id, original.session_id);
        assert_eq!(next.instructions, "Updated");
        assert_eq!(original.instructions, "Original");
        let mut another = input.clone();
        another.conversation_id = "19:another-conversation".into();
        let distinct = left
            .accept_microsoft_teams_activity(PRINCIPAL, &another)
            .await
            .unwrap()
            .run
            .unwrap();
        assert_ne!(distinct.run_id, original.run_id);
        // The channel now routed to another Tag: no Run, one notice in the thread, even when
        // Teams redelivers the activity.
        let mut moved = event("1741000000003");
        moved.tag_id = "other".into();
        for _ in 0..2 {
            assert_eq!(
                left.accept_microsoft_teams_activity(PRINCIPAL, &moved)
                    .await
                    .unwrap()
                    .run,
                None
            );
        }
        let notices: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT text,thread_id FROM supertag_v2_replies WHERE notice_key LIKE 'refusal:teams/shared:%' AND run_id IS NULL",
        )
        .fetch_all(&left.pool)
        .await
        .unwrap();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0]
                .0
                .contains("connected to the Tag builder, not other")
        );
        assert_eq!(
            notices[0].1.as_deref(),
            Some(moved.root_activity_id.as_str())
        );
        // Another app, tenant, or channel is still refused outright.
        let mut foreign = event("1741000000004");
        foreign.channel_id = "19:elsewhere@thread.tacv2".into();
        assert!(matches!(
            left.accept_microsoft_teams_activity(PRINCIPAL, &foreign)
                .await,
            Err(StoreError::Conflict(_))
        ));
        assert!(matches!(
            left.accept_microsoft_teams_activity("connector:shared", &input)
                .await,
            Err(StoreError::PermissionDenied)
        ));
        // The route is available only to the connector holding this reply's actual claim.
        let reply = Uuid::new_v4().to_string();
        let lease = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO supertag_v2_replies (reply_id,run_id,account_id,conversation_id,thread_id,text,state,lease_token,ready_order) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,1)").bind(&reply).bind(&original.run_id).bind(&input.account_id).bind(&input.conversation_id).bind(&input.root_activity_id).bind("result").bind(i64::from(ReplyState::Claimed as i32)).bind(&lease).execute(&left.pool).await.unwrap();
        let request = GetMicrosoftTeamsReplyRouteRequest {
            reply_id: reply,
            lease_token: lease,
        };
        let route = left
            .get_microsoft_teams_reply_route(PRINCIPAL, &request)
            .await
            .unwrap();
        assert_eq!(route.service_url, input.service_url);
        assert_eq!(route.root_activity_id, input.root_activity_id);
        let mut wrong = request.clone();
        wrong.lease_token = "wrong".into();
        assert!(
            left.get_microsoft_teams_reply_route(PRINCIPAL, &wrong)
                .await
                .is_err()
        );
        assert!(
            left.get_microsoft_teams_reply_route("connector:teams/other", &request)
                .await
                .is_err()
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM supertag_v2_runs")
                .fetch_one(&left.pool)
                .await
                .unwrap(),
            3
        );
        // `@SuperTag /project <outcome>` arrives without its mention and starts a Project whose
        // home is a new thread. The thread hears its ID at once, through its latest activity.
        let home = "1741000000100";
        let mut command = event("1741000000101");
        command.root_activity_id = home.into();
        command.prompt = "/project Ship the release notes".into();
        let started = left
            .accept_microsoft_teams_activity(PRINCIPAL, &command)
            .await
            .unwrap()
            .run
            .unwrap();
        let projects = left
            .list_projects("operator:local", &Default::default())
            .await
            .unwrap()
            .projects;
        assert_eq!(projects.len(), 1);
        let project = &projects[0];
        assert_eq!(project.starting_run_id, started.run_id);
        assert_eq!(project.owner_tag_id, "builder");
        assert_eq!(project.outcome, "Ship the release notes");
        let (ack, text): (String, String) =
            sqlx::query_as("SELECT reply_id, text FROM supertag_v2_replies WHERE thread_id=$1")
                .bind(home)
                .fetch_one(&left.pool)
                .await
                .unwrap();
        assert!(
            text.starts_with(&format!(
                "Started Project {}: Ship the release notes",
                project.project_id
            )),
            "{text}"
        );
        sqlx::query(
            "UPDATE supertag_v2_replies SET state=$1, lease_token='ack-lease' WHERE reply_id=$2",
        )
        .bind(i64::from(ReplyState::Claimed as i32))
        .bind(&ack)
        .execute(&left.pool)
        .await
        .unwrap();
        let route = left
            .get_microsoft_teams_reply_route(
                PRINCIPAL,
                &GetMicrosoftTeamsReplyRouteRequest {
                    reply_id: ack,
                    lease_token: "ack-lease".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(route.root_activity_id, home);
        assert_eq!(route.conversation_id, input.conversation_id);
        // The home thread directs that Project: another `/project` is answered, and any other
        // message is its next turn.
        let mut again = command.clone();
        again.activity_id = "1741000000102".into();
        again.prompt = "/project Another".into();
        let answered = left
            .accept_microsoft_teams_activity(PRINCIPAL, &again)
            .await
            .unwrap()
            .run
            .unwrap();
        assert_eq!(answered.state(), RunState::Succeeded);
        assert!(
            answered
                .result
                .unwrap()
                .starts_with("This thread already directs Project")
        );
        let mut steer = command.clone();
        steer.activity_id = "1741000000103".into();
        steer.prompt = "Focus on the API changes".into();
        let steer = left
            .accept_microsoft_teams_activity(PRINCIPAL, &steer)
            .await
            .unwrap()
            .run
            .unwrap();
        assert_eq!(steer.session_id, started.session_id);
        // The Gateway strips the app mention on Teams. A bare command
        // still requires the sender's confirmation in the source thread.
        let mut draft = event("1741000000201");
        draft.prompt = "/project".into();
        let reply = left
            .accept_microsoft_teams_activity(PRINCIPAL, &draft)
            .await
            .unwrap()
            .run
            .unwrap()
            .result
            .unwrap();
        assert!(reply.starts_with("Proposed Project"), "{reply}");
        let token = reply
            .split_once("--confirm ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap();
        let mut confirm = event("1741000000202");
        confirm.prompt = format!("/project --confirm {token} Review vendor bids");
        // A permission change between proposing and confirming must not
        // quietly give the Project more access or consume the draft.
        right
            .put_tag("builder", "Updated", vec!["files:read".into()])
            .await
            .unwrap();
        let changed = right
            .accept_microsoft_teams_activity(PRINCIPAL, &confirm)
            .await
            .unwrap()
            .run
            .unwrap();
        assert!(
            changed
                .result
                .unwrap()
                .contains("permissions or context changed")
        );
        assert_eq!(
            left.list_projects("operator:local", &Default::default())
                .await
                .unwrap()
                .projects
                .len(),
            1
        );
        right.put_tag("builder", "Updated", vec![]).await.unwrap();
        confirm.activity_id = "1741000000203".into();
        let created = right
            .accept_microsoft_teams_activity(PRINCIPAL, &confirm)
            .await
            .unwrap()
            .run
            .unwrap();
        assert!(created.prompt.contains("Review vendor bids"), "{created:?}");
        assert!(
            left.list_projects("operator:local", &Default::default())
                .await
                .unwrap()
                .projects
                .iter()
                .any(|p| p.starting_run_id == created.run_id)
        );
        left.close().await;
        right.close().await;
    }
    #[tokio::test]
    async fn sqlite_microsoft_teams_receipts_and_routes() {
        let dir = tempfile::tempdir().unwrap();
        contract(&format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("teams.db").display()
        ))
        .await;
    }
    #[tokio::test]
    #[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL test server"]
    async fn postgres_microsoft_teams_receipts_and_routes() {
        let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
            .expect("PostgreSQL file required");
        let raw = std::fs::read_to_string(path).unwrap();
        let name = format!("supertag_rust_ms_teams_{}", Uuid::new_v4().simple());
        let mut admin = sqlx::PgConnection::connect(raw.trim()).await.unwrap();
        admin
            .execute(format!("CREATE DATABASE {name}").as_str())
            .await
            .unwrap();
        let mut url = url::Url::parse(raw.trim()).unwrap();
        url.set_path(&name);
        let result = tokio::task::LocalSet::new()
            .run_until(async move {
                tokio::task::spawn_local(async move {
                    contract(url.as_str()).await;
                })
                .await
            })
            .await;
        admin
            .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
            .await
            .unwrap();
        admin.close().await.unwrap();
        result.expect("Microsoft Teams PostgreSQL contract failed");
    }
}
