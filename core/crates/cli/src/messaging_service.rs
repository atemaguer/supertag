//! `supertag messaging-service`: messages between Tags, served by a process of their own beside
//! a Control Plane, over the same database.
//!
//! It is the Control Plane's own code for those calls, so both decide a call alike and either may
//! serve any one of them. It holds no authority of its own. An Attempt credential is good here
//! while the lease the Control Plane last renewed lives; when the Control Plane is gone nothing
//! renews it, so running turns go on messaging until their leases lapse and are then refused. What
//! a message wakes is stored with it, and the Control Plane starts those turns when it is back.
use std::{net::SocketAddr, time::Duration};

use anyhow::{Context, Result, anyhow};
use supertag_api::Api;
use supertag_control_plane::ControlPlane;
use supertag_protocol::{
    negotiation::{Negotiator, connect, fence},
    v2::ServiceRole,
};
use tokio_util::sync::CancellationToken;

use crate::{
    bind_websocket, listen_on, network, required_env, termination_signal, with_test_clock,
};

/// How often the service checks that the database still has its release's schema. A newer Control
/// Plane may have migrated a PostgreSQL database under it.
const SCHEMA_CHECK: Duration = Duration::from_secs(5);

pub(crate) async fn run(listen: SocketAddr, websocket: Option<SocketAddr>) -> Result<()> {
    let (builder, subprotocol) = network::server(listen, websocket).await?;
    let secret = || supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX);
    let service_token = secret();
    let plane = with_test_clock(
        ControlPlane::open_messaging(
            &required_env("SUPERTAG_DATABASE_URL")?,
            service_token.clone(),
        )
        .await?,
    );
    let (connector, incoming) = supertag_api::in_process::pair();
    let owner_shutdown = CancellationToken::new();
    let owner = tokio::spawn(state_owner(plane.clone(), incoming, owner_shutdown.clone()));
    let channel = connect(
        connector.channel(),
        ServiceRole::Gateway,
        ServiceRole::ControlPlane,
    )
    .await?;
    let api = Api::new(
        channel,
        service_token,
        // No operator is served, so the admin credential is one nobody has.
        uuid::Uuid::new_v4().simple().to_string() + &uuid::Uuid::new_v4().simple().to_string(),
        "operator:messaging".into(),
    )?;
    let listener = listen_on(listen).await?;
    outln!("{}", listener.local_addr()?);
    let tunnel = bind_websocket(websocket).await?;
    let shutdown = CancellationToken::new();
    let authorize = api.authorize();
    let routes = api.messaging_routes(shutdown.clone()).await;
    let mut builder = builder
        .layer(fence(ServiceRole::ControlPlane))
        .layer(authorize);
    let serve = builder.add_routes(routes).serve_with_incoming_shutdown(
        supertag_transport::incoming(listener, tunnel, vec![], subprotocol, None),
        shutdown.clone().cancelled_owned(),
    );
    tokio::pin!(serve);
    let outdated = async {
        loop {
            tokio::time::sleep(SCHEMA_CHECK).await;
            // A database that does not answer fails each call; only another schema is final.
            if matches!(plane.schema_is_current().await, Ok(false)) {
                return anyhow!(
                    "another release migrated the database; start the messaging service from that release"
                );
            }
        }
    };
    let result = tokio::select! {
        served = &mut serve => served.map_err(anyhow::Error::from),
        error = outdated => {
            shutdown.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(5), &mut serve).await;
            Err(error)
        }
        _ = termination_signal() => {
            shutdown.cancel();
            tokio::time::timeout(Duration::from_secs(15), &mut serve)
                .await
                .context("messaging service shutdown timed out")
                .and_then(|served| served.map_err(anyhow::Error::from))
        }
    };
    owner_shutdown.cancel();
    match tokio::time::timeout(Duration::from_secs(5), owner).await {
        Ok(stopped) => result.and(stopped.map_err(|error| anyhow!(error)).and_then(|run| run)),
        Err(_) => result,
    }
}

/// The state owner, reachable only from this process: the two services about messages.
async fn state_owner(
    plane: ControlPlane,
    incoming: supertag_api::in_process::Incoming,
    shutdown: CancellationToken,
) -> Result<()> {
    plane.close_follows_on(shutdown.clone());
    tonic::transport::Server::builder()
        .layer(fence(ServiceRole::ControlPlane))
        .layer(plane.audit_layer())
        .add_service(Negotiator::new(ServiceRole::ControlPlane, &[ServiceRole::Gateway]).service())
        .add_service(plane.attempt_mailbox_service())
        .add_service(plane.attempt_messaging_service())
        .serve_with_incoming_shutdown(incoming, shutdown.cancelled_owned())
        .await?;
    Ok(())
}
