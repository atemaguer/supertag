//! Standalone gRPC service with real Attempt credentials and no running scheduler.
#[path = "support/children.rs"]
mod children;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;
#[path = "support/protocol.rs"]
mod protocol;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use supertag_control_plane::{HostAuthority, Store};
use supertag_protocol::{authenticated_request, v2::*};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

async fn serve(url: &str) -> Result<(Child, String)> {
    let mut c = children::reaped(Command::new(env!("CARGO_BIN_EXE_supertag")));
    let mut child = c
        .args(["messaging-service", "--listen", "127.0.0.1:0"])
        .env_clear()
        .env("SUPERTAG_DATABASE_URL", url)
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .spawn()?;
    let mut line = String::new();
    timeout(
        Duration::from_secs(20),
        BufReader::new(child.stdout.take().context("stdout")?).read_line(&mut line),
    )
    .await??;
    ensure!(!line.is_empty(), "service did not start");
    Ok((child, format!("http://{}", line.trim())))
}

async fn start(store: &Store, tag: &str, host: &str) -> Result<String> {
    store
        .seed_host(host, &Sha256::digest(host.as_bytes()))
        .await?;
    let h = store.register_host(host, "test").await?;
    let auth = HostAuthority::new(format!("host:{host}"), h.generation)?;
    store
        .submit_run(
            "operator:local",
            &SubmitRunRequest {
                tag_id: tag.into(),
                operation_id: tag.into(),
                session_id: "main".into(),
                prompt: "Coordinate".into(),
                ..Default::default()
            },
        )
        .await?;
    let a = store
        .claim_run(&auth, &uuid::Uuid::new_v4().to_string())
        .await?
        .context("claim")?;
    let run = a.run.context("run")?;
    ensure!(run.tag_id == tag);
    Ok(store
        .start_run(
            &auth,
            &StartRunRequest {
                run_id: run.run_id,
                attempt_id: a.attempt_id,
                lease_token: a.lease_token,
            },
        )
        .await?
        .attempt_credential)
}

database_tests! {
 #[tokio::test(flavor="multi_thread",worker_threads=4)]
 restart_and_outage;
}

async fn restart_and_outage(url: String) -> Result<()> {
    let store = Store::open(&url).await?;
    for t in ["chief", "reviewer", "quad", "maya", "studio", "designer"] {
        store.put_tag(t, t, vec!["files:read".into()]).await?;
    }
    for (id, from, to) in [
        ("rsi", "chief", "reviewer"),
        ("studio-one", "studio", "designer"),
        ("personal", "quad", "maya"),
    ] {
        store
            .create_team(
                "operator:local",
                &CreateTeamRequest {
                    operation_id: id.into(),
                    team_id: id.into(),
                    name: id.into(),
                    member_tag_ids: vec![from.into(), to.into()],
                    ..Default::default()
                },
            )
            .await?;
    }
    let sender = start(&store, "chief", "one").await?;
    let receiver = start(&store, "reviewer", "two").await?;
    let private = start(&store, "quad", "three").await?;
    let maya = start(&store, "maya", "four").await?;
    let studio = start(&store, "studio", "five").await?;
    let designer = start(&store, "designer", "six").await?;
    let (mut child, addr) = serve(&url).await?;
    drop(store);
    let request = SendAttemptTagMessageRequest {
        operation_id: "handoff".into(),
        recipient_tag_id: "reviewer".into(),
        text: "Check the change".into(),
        ..Default::default()
    };
    let mut writer = attempt_mailbox_client::AttemptMailboxClient::new(protocol::dial(addr).await?);
    let mut deliveries = Vec::new();
    for (from, to, recipient, text) in [
        (&private, &maya, "maya", "Confirm Sunday availability"),
        (&studio, &designer, "designer", "Review the prototype"),
    ] {
        let req = SendAttemptTagMessageRequest {
            operation_id: format!("handoff-{recipient}"),
            recipient_tag_id: recipient.into(),
            text: text.into(),
            ..Default::default()
        };
        let msg = writer
            .send_message(authenticated_request(req, from, None)?)
            .await?
            .into_inner()
            .message
            .context("receipt")?;
        deliveries.push((to, msg.message_id, text));
    }
    let denied = writer
        .send_message(authenticated_request(
            SendAttemptTagMessageRequest {
                operation_id: "outside".into(),
                recipient_tag_id: "designer".into(),
                text: "Private".into(),
                ..Default::default()
            },
            &private,
            None,
        )?)
        .await
        .unwrap_err();
    ensure!(
        denied.code() == tonic::Code::FailedPrecondition
            && denied.message().contains("does not accept messages"),
        "wrong send denial {:?}",
        denied.code()
    );
    let before = Instant::now();
    let sent = writer
        .send_message(authenticated_request(request.clone(), &sender, None)?)
        .await?
        .into_inner()
        .message
        .context("message")?;
    eprintln!("accepted {:?}", before.elapsed());
    child.kill().await?;
    let (mut child, addr) = serve(&url).await?;
    let channel = protocol::dial(addr).await?;
    let mut writer = attempt_mailbox_client::AttemptMailboxClient::new(channel.clone());
    let replay = writer
        .send_message(authenticated_request(request, &sender, None)?)
        .await?
        .into_inner()
        .message
        .context("replay")?;
    ensure!(replay.message_id == sent.message_id);
    let mut reader = attempt_messaging_client::AttemptMessagingClient::new(channel);
    for (to, message_id, text) in deliveries {
        let get = GetTagMessageRequest { message_id };
        ensure!(
            reader
                .get_message(authenticated_request(get.clone(), to, None)?)
                .await?
                .into_inner()
                .text
                == text
        );
        ensure!(
            reader
                .get_message(authenticated_request(get, &receiver, None)?)
                .await
                .unwrap_err()
                .code()
                == tonic::Code::NotFound
        );
    }
    let get = GetTagMessageRequest {
        message_id: sent.message_id.clone(),
    };
    ensure!(
        reader
            .get_message(authenticated_request(get.clone(), &private, None)?)
            .await
            .unwrap_err()
            .code()
            == tonic::Code::NotFound
    );
    ensure!(
        reader
            .get_message(authenticated_request(get, &receiver, None)?)
            .await?
            .into_inner()
            .text
            == sent.text
    );
    let mut stream = reader
        .subscribe(authenticated_request(
            SubscribeMessagesRequest { after_sequence: 0 },
            &receiver,
            None,
        )?)
        .await?
        .into_inner();
    let batch = timeout(Duration::from_secs(5), stream.message())
        .await??
        .context("empty stream")?;
    ensure!(batch.messages.len() == 1 && batch.messages[0].message_id == sent.message_id);
    child.kill().await?;
    Ok(())
}
