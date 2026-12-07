use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use supertag_protocol::{
    negotiation::{Negotiated, NegotiationError, ProtocolChannel, connect_any},
    v2::ServiceRole,
};
use supertag_transport::{KEEPALIVE_INTERVAL, KEEPALIVE_TIMEOUT, Proxy, Subprotocol, Target, Tls};
use tonic::transport::{Certificate, Identity, Server, ServerTlsConfig};

/// A gRPC server builder for a service listening on `listen` and, when set, accepting
/// WebSocket tunnels on `websocket`, and the subprotocol those tunnels run.
///
/// With a certificate (`SUPERTAG_TLS_CERT_FILE`), its TLS also runs inside each tunnel
/// (`supertag.tls`). `SUPERTAG_TLS_MODE=platform` serves behind a platform's public TLS
/// instead: no certificate, a tunnel listener on any address whose tunnels run gRPC directly
/// (`supertag.plain`), and a gRPC listener only on loopback or a private network for the
/// services beside it. Without either, every listener must use loopback.
pub async fn server(
    listen: SocketAddr,
    websocket: Option<SocketAddr>,
) -> Result<(Server, Subprotocol)> {
    let identity = identity("SUPERTAG_TLS_CERT_FILE", "SUPERTAG_TLS_KEY_FILE").await?;
    let client_ca = read_pem("SUPERTAG_TLS_CLIENT_CA_FILE").await?;
    let platform = match std::env::var("SUPERTAG_TLS_MODE").ok().as_deref() {
        None | Some("") => false,
        Some("platform") => true,
        Some(other) => bail!("SUPERTAG_TLS_MODE must be platform or unset, not {other:?}"),
    };
    if platform {
        ensure!(
            identity.is_none() && client_ca.is_none(),
            "SUPERTAG_TLS_MODE=platform serves no certificate of its own; unset SUPERTAG_TLS_CERT_FILE, SUPERTAG_TLS_KEY_FILE, and SUPERTAG_TLS_CLIENT_CA_FILE"
        );
        ensure!(
            websocket.is_some(),
            "SUPERTAG_TLS_MODE=platform needs --websocket-listen, where the platform's TLS ends"
        );
        ensure!(
            private(listen.ip()),
            "with SUPERTAG_TLS_MODE=platform the gRPC listener must use a loopback or private network address"
        );
        return Ok((keepalive(Server::builder()), Subprotocol::Plain));
    }
    if let Some(identity) = identity {
        let mut tls = ServerTlsConfig::new().identity(identity);
        if let Some(ca) = client_ca {
            tls = tls.client_ca_root(Certificate::from_pem(ca));
        }
        return Ok((
            keepalive(Server::builder()).tls_config(tls)?,
            Subprotocol::Tls,
        ));
    }
    ensure!(
        client_ca.is_none(),
        "client CA configuration requires server TLS"
    );
    ensure!(
        listen.ip().is_loopback() && websocket.is_none_or(|address| address.ip().is_loopback()),
        "listeners outside loopback require TLS or SUPERTAG_TLS_MODE=platform"
    );
    Ok((keepalive(Server::builder()), Subprotocol::Plain))
}

/// A loopback address, or one on a private network (RFC 1918, or IPv6 unique local).
pub(crate) fn private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.is_loopback() || address.is_private(),
        IpAddr::V6(address) => address.is_loopback() || address.is_unique_local(),
    }
}

/// Pings every accepted HTTP/2 connection, so a client that vanished without closing its
/// connection releases what it held (a Watch stream, an upload) within a bounded time.
fn keepalive(server: Server) -> Server {
    server
        .http2_keepalive_interval(Some(KEEPALIVE_INTERVAL))
        .http2_keepalive_timeout(Some(KEEPALIVE_TIMEOUT))
}

/// Connects to a Gateway as an operator client and negotiates the protocol version every later
/// call names; the Gateway refuses calls that skip this. A Control Plane serves the same calls
/// directly, so an operator can still reach one when its Gateway is down.
pub async fn operator_channel(target: &Target) -> Result<ProtocolChannel> {
    let channel = target.connect().await?;
    let (channel, negotiated) = connect_any(
        channel,
        ServiceRole::Client,
        &[ServiceRole::Gateway, ServiceRole::ControlPlane],
    )
    .await
    .map_err(|error| error.at(target.url()).speaking_as("This CLI"))?;
    warn_deprecated(negotiated, target);
    Ok(channel)
}

/// Connects to a Gateway as an operator client, for its test notification. Given a
/// deployment's root `https://` address, where its Control Plane answers, it tries the same URL
/// plus `/gateway` once, where a deployment usually serves its Gateway.
pub async fn gateway_operator_channel(url: String) -> Result<ProtocolChannel> {
    let target = endpoint(url.clone()).await?;
    let error = match gateway_channel(&target).await? {
        Ok(channel) => return Ok(channel),
        Err(error) => error,
    };
    if matches!(error, NegotiationError::ReachedControlPlane(_))
        && let Some(gateway) = gateway_beside(&url)
        && let Ok(Ok(channel)) = gateway_channel(&endpoint(gateway).await?).await
    {
        return Ok(channel);
    }
    Err(error.at(target.url()).speaking_as("This CLI").into())
}

/// Negotiates with `target` as an operator client that needs a Gateway. The outer error is a
/// connection failure; the inner one, what negotiation refused.
async fn gateway_channel(target: &Target) -> Result<Result<ProtocolChannel, NegotiationError>> {
    let channel = target.connect().await?;
    Ok(
        match connect_any(channel, ServiceRole::Client, &[ServiceRole::Gateway]).await {
            Ok((channel, negotiated)) => {
                warn_deprecated(negotiated, target);
                Ok(channel)
            }
            Err(error) => Err(error),
        },
    )
}

/// `https://example.com/gateway` for an `https://` URL with no path, such as a deployment's root
/// address.
fn gateway_beside(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    (parsed.scheme() == "https" && matches!(parsed.path(), "" | "/"))
        .then(|| format!("{}/gateway", url.trim_end_matches('/')))
}

/// Prints, once per command, that the peer deprecates this CLI's protocol version.
fn warn_deprecated(negotiated: Negotiated, target: &Target) {
    static WARNED: std::sync::Once = std::sync::Once::new();
    if let Some(warning) = negotiated
        .at(target.url())
        .speaking_as("This CLI")
        .deprecation()
    {
        WARNED.call_once(|| errln!("Warning: {warning}"));
    }
}

pub async fn endpoint(uri: String) -> Result<Target> {
    endpoint_with_timeout(uri, Duration::from_secs(15)).await
}

/// TLS files saved with a Control Plane profile. They replace the TLS environment
/// variables for that connection.
#[derive(Clone, Debug, Default)]
pub struct TlsFiles {
    pub server_ca: Option<PathBuf>,
    pub client_cert: Option<PathBuf>,
    pub client_key: Option<PathBuf>,
}

/// A public operator endpoint, using saved profile TLS files when present.
pub async fn operator_endpoint(
    uri: String,
    timeout: Duration,
    files: Option<&TlsFiles>,
) -> Result<Target> {
    configured_endpoint(uri, timeout, files, Proxy::from_env()).await
}

/// A Worker Host's Control Plane endpoint: `server_ca`, its `control-plane-ca`, replaces
/// `SUPERTAG_SERVER_CA_FILE` when set; the client certificate still comes from the environment.
pub async fn host_endpoint(uri: String, server_ca: Option<PathBuf>) -> Result<Target> {
    let files = server_ca.map(|server_ca| TlsFiles {
        server_ca: Some(server_ca),
        client_cert: std::env::var_os("SUPERTAG_CLIENT_CERT_FILE").map(PathBuf::from),
        client_key: std::env::var_os("SUPERTAG_CLIENT_KEY_FILE").map(PathBuf::from),
    });
    configured_endpoint(
        uri,
        Duration::from_secs(15),
        files.as_ref(),
        Proxy::from_env(),
    )
    .await
}

pub async fn endpoint_with_timeout(uri: String, timeout: Duration) -> Result<Target> {
    configured_endpoint(uri, timeout, None, Proxy::from_env()).await
}

/// A Gateway's Control Plane: like [`endpoint`], and also `http://` on a private network
/// address, where a Gateway beside a Control Plane behind a platform's TLS reaches its gRPC
/// listener directly.
pub async fn control_plane_endpoint(uri: String) -> Result<Target> {
    build_endpoint(uri, Duration::from_secs(15), None, Proxy::from_env(), true).await
}

/// `https://` URLs, and `http://` on a loopback address. Each connection first tries a
/// WebSocket tunnel at the URL and otherwise speaks native gRPC to its origin. Either goes
/// through the HTTP proxy `HTTPS_PROXY` names unless `NO_PROXY` lists its host or the host
/// is loopback.
async fn configured_endpoint(
    uri: String,
    timeout: Duration,
    files: Option<&TlsFiles>,
    proxy: Option<Proxy>,
) -> Result<Target> {
    build_endpoint(uri, timeout, files, proxy, false).await
}

async fn build_endpoint(
    uri: String,
    timeout: Duration,
    files: Option<&TlsFiles>,
    proxy: Option<Proxy>,
    private_network: bool,
) -> Result<Target> {
    let parsed =
        url::Url::parse(&uri).map_err(|error| anyhow!("invalid endpoint URL {uri:?}: {error}"))?;
    if parsed.scheme() == "http" {
        let address = parsed
            .host_str()
            .map(|host| host.trim_matches(['[', ']']))
            .and_then(|host| host.parse::<IpAddr>().ok());
        ensure!(
            address.is_some_and(
                |address| address.is_loopback() || (private_network && private(address))
            ),
            "cleartext endpoint must use a loopback IP address"
        );
    }
    let (ca, identity) = match files {
        Some(files) => (
            read_file(files.server_ca.as_ref()).await?,
            match (
                read_file(files.client_cert.as_ref()).await?,
                read_file(files.client_key.as_ref()).await?,
            ) {
                (Some(cert), Some(key)) => Some((cert, key)),
                (None, None) => None,
                _ => bail!("configure both the TLS certificate and key"),
            },
        ),
        None => (
            read_pem("SUPERTAG_SERVER_CA_FILE").await?,
            match (
                read_pem("SUPERTAG_CLIENT_CERT_FILE").await?,
                read_pem("SUPERTAG_CLIENT_KEY_FILE").await?,
            ) {
                (Some(cert), Some(key)) => Some((cert, key)),
                (None, None) => None,
                _ => bail!("configure both the TLS certificate and key"),
            },
        ),
    };
    // The dial covers any outer TLS and the WebSocket upgrade, and a platform proxy may hold
    // the upgrade while it starts a container that scaled to zero.
    Target::new(&uri, Tls { ca, identity })
        .map_err(|error| anyhow!("invalid endpoint URL {uri:?}: {error}"))?
        .connect_timeout(Duration::from_secs(30))
        .timeout(timeout)
        .proxy(proxy)
        .map_err(|error| anyhow!("invalid endpoint URL: {error}"))
}

async fn identity(cert: &str, key: &str) -> Result<Option<Identity>> {
    match (read_pem(cert).await?, read_pem(key).await?) {
        (Some(cert), Some(key)) => Ok(Some(Identity::from_pem(cert, key))),
        (None, None) => Ok(None),
        _ => bail!("configure both the TLS certificate and key"),
    }
}

async fn read_pem(name: &str) -> Result<Option<Vec<u8>>> {
    match std::env::var_os(name) {
        Some(path) => Ok(Some(
            tokio::fs::read(PathBuf::from(path))
                .await
                .with_context(|| format!("read {name}"))?,
        )),
        None => Ok(None),
    }
}

async fn read_file(path: Option<&PathBuf>) -> Result<Option<Vec<u8>>> {
    match path {
        Some(path) => Ok(Some(
            tokio::fs::read(path)
                .await
                .with_context(|| format!("read {}", path.display()))?,
        )),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::gateway_beside;

    #[test]
    fn only_a_root_https_address_has_a_gateway_beside_it() {
        assert_eq!(
            gateway_beside("https://supertag.example.com").as_deref(),
            Some("https://supertag.example.com/gateway")
        );
        assert_eq!(
            gateway_beside("https://supertag.example.com/").as_deref(),
            Some("https://supertag.example.com/gateway")
        );
        assert_eq!(gateway_beside("https://supertag.example.com/gateway"), None);
        assert_eq!(gateway_beside("http://127.0.0.1:3434"), None);
    }
}
