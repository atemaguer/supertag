//! How SuperTag's gRPC services reach each other: native gRPC over TCP, or the same
//! HTTP/2 connection carried inside a WebSocket for hosts that only forward HTTP/1.1.
//!
//! A client connects to an `https://` URL, or an `http://` URL on loopback. It first sends
//! one HTTP/1.1 WebSocket upgrade to that URL, offering two subprotocols:
//!
//! - [`Subprotocol::Tls`] (`supertag.tls`): SuperTag's own TLS, including client
//!   certificates, runs end to end inside the tunnel, so a platform proxy that terminates
//!   the outer TLS sees only ciphertext and cannot impersonate either side.
//! - [`Subprotocol::Plain`] (`supertag.plain`): gRPC runs directly inside the tunnel,
//!   protected by the platform's public TLS in front of the server.
//!
//! The server picks one. A `101 Switching Protocols` answer makes the connection a tunnel;
//! any other answer means the URL serves gRPC itself, and the client opens a native gRPC
//! connection to the same origin. A client configured with a server CA file refuses
//! `supertag.plain`, so a proxy cannot downgrade it, and no client accepts it over a
//! cleartext connection outside loopback.
//!
//! A tunnel listener also answers one plain HTTP request, `GET /healthz`, so a platform's
//! HTTP health check can probe it. It reports only that the listener is accepting
//! connections, and it is refused to browsers like every upgrade.
//!
//! Every target can reach its service through an HTTP `CONNECT` proxy ([`Proxy`]), and
//! every connection sends HTTP/2 keepalive pings, so a connection that a proxy or NAT
//! drops without closing it fails within [`KEEPALIVE_INTERVAL`] plus
//! [`KEEPALIVE_TIMEOUT`] instead of at a call's deadline.

mod proxy;
mod websocket;

use std::{
    fmt,
    future::Future,
    io,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
    time::Duration,
};

use hyper_util::rt::TokioIo;
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::TlsConnector;
use tokio_stream::{Stream, wrappers::TcpListenerStream};
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, error::ProtocolError};
use tonic::transport::{
    Channel, Endpoint,
    server::{Connected, TcpConnectInfo},
};
use tower_service::Service;
use url::Url;

pub use proxy::Proxy;
pub use websocket::{Forward, HEALTH_PATH, Replayed, WebSocketIo};

/// How often each end of a tunnel pings the other. Platform proxies close idle
/// connections (about 100 seconds on Cloudflare), and a
/// peer that stops answering for three intervals is treated as gone.
pub const PING_INTERVAL: Duration = Duration::from_secs(20);

/// How often an HTTP/2 connection is pinged, idle or not. Servers use the same values
/// for the connections they accept. With [`KEEPALIVE_TIMEOUT`], a connection dropped
/// without a close fails within 20 seconds: inside the Control Plane's 30-second
/// execution lease, so a Worker Host reconnects and renews its running Attempt before
/// the lease lapses and the Task becomes Uncertain.
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// How long a ping may go unanswered before the connection is treated as gone.
pub const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long opening the TCP connection (and any proxy `CONNECT`) may take. The rest of a dial,
/// the WebSocket upgrade a platform may hold while it starts a container, may take longer.
pub const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// What runs inside a WebSocket tunnel. A server picks one for every tunnel it accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subprotocol {
    /// `supertag.tls`: the server's own TLS runs inside the tunnel. Servers that hold a
    /// certificate (`tls.mode` generated or provided) pick it.
    Tls,
    /// `supertag.plain`: gRPC runs directly inside the tunnel, and the platform's public
    /// TLS in front of the server protects it (`tls.mode` platform).
    Plain,
}

impl Subprotocol {
    /// The name sent in the upgrade's `Sec-WebSocket-Protocol` header.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tls => "supertag.tls",
            Self::Plain => "supertag.plain",
        }
    }

    fn named(name: &str) -> Option<Self> {
        [Self::Tls, Self::Plain]
            .into_iter()
            .find(|subprotocol| subprotocol.name() == name)
    }
}

/// The TLS settings a client uses for SuperTag's own TLS: on a native `https://`
/// connection, and inside a `supertag.tls` tunnel.
#[derive(Clone, Default)]
pub struct Tls {
    /// PEM roots that replace the system roots. A client with its own roots also refuses
    /// `supertag.plain`, which would leave it nothing to check them against.
    pub ca: Option<Vec<u8>>,
    /// The PEM certificate chain and private key the client presents.
    pub identity: Option<(Vec<u8>, Vec<u8>)>,
}

/// Where a SuperTag client connects: an `https://` URL, or an `http://` URL on a loopback
/// address. Each connection tries a WebSocket tunnel at the URL first and falls back to
/// native gRPC on its origin; see the crate documentation.
#[derive(Clone)]
pub struct Target {
    endpoint: Endpoint,
    dialer: Dialer,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.url())
    }
}

impl Target {
    /// A target for `url`, which may carry a path for the WebSocket upgrade, but no
    /// credentials, query, or fragment.
    pub fn new(url: &str, tls: Tls) -> Result<Self, Error> {
        let parsed = Url::parse(url)?;
        let secure = match parsed.scheme() {
            "https" => true,
            "http" => false,
            _ => {
                return Err(
                    "a SuperTag URL must use https, or http on a loopback or private network address"
                        .into(),
                );
            }
        };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("a SuperTag URL must not carry credentials".into());
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err("a SuperTag URL must not carry a query or fragment".into());
        }
        let host = parsed
            .host()
            .ok_or("a SuperTag URL needs a host")?
            .to_owned();
        if !secure && !private(&host) {
            return Err(
                "a cleartext http URL must use a loopback or private network IP address".into(),
            );
        }
        let port = parsed
            .port_or_known_default()
            .ok_or("a SuperTag URL needs a port")?;
        let authority = match &host {
            url::Host::Ipv6(address) => format!("[{address}]:{port}"),
            host => format!("{host}:{port}"),
        };
        // Tonic dials the cleartext form, since the dialer runs every TLS itself; requests
        // still name the URL's own scheme.
        let endpoint = Endpoint::from_shared(format!("http://{authority}"))?
            .origin(format!("{}://{authority}", parsed.scheme()).parse()?);
        let server_name =
            ServerName::try_from(host.to_string().trim_matches(['[', ']']))?.to_owned();
        let plain = tls.ca.is_none() && (secure || loopback(&host));
        let mut upgrade = parsed.clone();
        upgrade
            .set_scheme(if secure { "wss" } else { "ws" })
            .map_err(|()| "a SuperTag URL cannot carry a WebSocket upgrade")?;
        Ok(Self {
            endpoint: keepalive(endpoint, KEEPALIVE_INTERVAL, KEEPALIVE_TIMEOUT),
            dialer: Dialer {
                host,
                port,
                proxy: None,
                named: None,
                connect_timeout: None,
                url: Arc::new(parsed),
                upgrade: Arc::new(upgrade.to_string()),
                server_name,
                outer: secure
                    .then(|| outer_tls(tls.ca.as_deref()))
                    .transpose()?
                    .map(Arc::new),
                direct: Arc::new(direct_tls(&tls)?),
                plain,
                ping: PING_INTERVAL,
            },
        })
    }

    /// The same target reached through `proxy`, unless the proxy's exceptions or a
    /// loopback address exclude its host. `None` leaves the target unchanged. A proxy URL
    /// SuperTag cannot use is an error only when the proxy applies to this target.
    pub fn proxy(mut self, proxy: Option<Proxy>) -> Result<Self, Error> {
        let Some(proxy) = proxy else {
            return Ok(self);
        };
        if !proxy.applies_to(&self.dialer.host) {
            return Ok(self);
        }
        self.dialer.proxy = Some(Arc::new(proxy.server()?));
        Ok(self)
    }

    /// The same target, with every connection it cannot open reported as `what` at its URL,
    /// such as `the data endpoint https://gateway.example:3434 is unreachable: Connection
    /// refused`. The call still fails `Unavailable`, so callers retry it as before.
    ///
    /// A dial that outlasts the endpoint's connect timeout is reported the same way (`...
    /// is unreachable: connection timed out after 5s`): the dial (TCP, any proxy `CONNECT`,
    /// any WebSocket upgrade, and the TLS handshakes) gets that timeout, so tonic's unnamed
    /// timeout is only its backstop.
    pub fn named(mut self, what: &str) -> Result<Self, Error> {
        let named = format!("{what} {}", self.url().trim_end_matches('/'));
        let connect_timeout = self.endpoint.get_connect_timeout();
        if let Some(timeout) = connect_timeout {
            self.endpoint = self.endpoint.connect_timeout(timeout * 2);
        }
        self.dialer.named = Some(named.into());
        self.dialer.connect_timeout = connect_timeout;
        Ok(self)
    }

    /// The same target with other HTTP/2 keepalive timing than [`KEEPALIVE_INTERVAL`]
    /// and [`KEEPALIVE_TIMEOUT`].
    pub fn keepalive(mut self, interval: Duration, timeout: Duration) -> Self {
        self.endpoint = keepalive(self.endpoint, interval, timeout);
        self
    }

    /// Whether connections go through an HTTP proxy.
    pub fn proxied(&self) -> bool {
        self.dialer.proxy.is_some()
    }

    /// The URL this target was configured with. Stable across connections, so it can
    /// identify the target in saved state.
    pub fn url(&self) -> String {
        self.dialer.url.to_string()
    }

    /// The same target with a different per-call timeout.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.endpoint = self.endpoint.timeout(timeout);
        self
    }

    /// The same target with a limit on how long opening a connection may take.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.endpoint = self.endpoint.connect_timeout(timeout);
        self
    }

    pub async fn connect(&self) -> Result<Channel, tonic::transport::Error> {
        self.endpoint
            .connect_with_connector(self.dialer.clone())
            .await
    }

    /// A channel that connects on first use and reconnects after a failure.
    pub fn connect_lazy(&self) -> Channel {
        self.endpoint
            .connect_with_connector_lazy(self.dialer.clone())
    }
}

fn loopback(host: &url::Host<String>) -> bool {
    match host {
        url::Host::Ipv4(address) => address.is_loopback(),
        url::Host::Ipv6(address) => address.is_loopback(),
        url::Host::Domain(domain) => domain
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback()),
    }
}

/// A loopback address, or one on a private network (RFC 1918, or IPv6 unique local), where
/// services beside each other may speak cleartext gRPC.
fn private(host: &url::Host<String>) -> bool {
    match host {
        url::Host::Ipv4(address) => address.is_loopback() || address.is_private(),
        url::Host::Ipv6(address) => address.is_loopback() || address.is_unique_local(),
        url::Host::Domain(_) => false,
    }
}

fn keepalive(endpoint: Endpoint, interval: Duration, timeout: Duration) -> Endpoint {
    endpoint
        .http2_keep_alive_interval(interval)
        .keep_alive_timeout(timeout)
        .keep_alive_while_idle(true)
}

/// The system roots, loaded once per process: loading them can block for a while
/// (the macOS keychain), and clients build a new target on every reconnect.
fn system_roots() -> &'static RootCertStore {
    static ROOTS: OnceLock<RootCertStore> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        for certificate in rustls_native_certs::load_native_certs().certs {
            // Unparseable system roots are skipped, as every rustls client does.
            let _ = roots.add(certificate);
        }
        roots
    })
}

fn add_pem(roots: &mut RootCertStore, pem: &[u8]) -> Result<(), Error> {
    for certificate in CertificateDer::pem_slice_iter(pem) {
        roots.add(certificate?)?;
    }
    Ok(())
}

fn builder() -> Result<rustls::ConfigBuilder<ClientConfig, rustls::WantsVerifier>, Error> {
    Ok(
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?,
    )
}

/// The TLS a platform edge terminates in front of a tunnel: the system roots plus any
/// server CA, for a private platform. It offers only HTTP/1.1, so an edge never answers
/// the upgrade with HTTP/2.
fn outer_tls(ca: Option<&[u8]>) -> Result<ClientConfig, Error> {
    let mut roots = system_roots().clone();
    if let Some(pem) = ca {
        add_pem(&mut roots, pem)?;
    }
    let mut config = builder()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// SuperTag's own TLS, on a native connection or inside a `supertag.tls` tunnel: the server
/// CA when one is configured, otherwise the system roots, and the client's certificate.
fn direct_tls(tls: &Tls) -> Result<ClientConfig, Error> {
    let roots = match &tls.ca {
        Some(pem) => {
            let mut roots = RootCertStore::empty();
            add_pem(&mut roots, pem)?;
            roots
        }
        None => system_roots().clone(),
    };
    let builder = builder()?.with_root_certificates(roots);
    let mut config = match &tls.identity {
        Some((cert, key)) => builder.with_client_auth_cert(
            CertificateDer::pem_slice_iter(cert).collect::<Result<_, _>>()?,
            PrivateKeyDer::from_pem_slice(key)?,
        )?,
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(config)
}

/// Opens each HTTP/2 connection tonic asks for: TCP to the service or, through an HTTP
/// proxy, `CONNECT` to it; then the WebSocket upgrade and, when the server answers
/// anything else, a native connection instead.
#[derive(Clone)]
struct Dialer {
    host: url::Host<String>,
    port: u16,
    proxy: Option<Arc<proxy::Server>>,
    /// What a failed dial reports itself as; see [`Target::named`].
    named: Option<Arc<str>>,
    /// How long a named dial may take before it fails as timed out; see [`Target::named`].
    connect_timeout: Option<Duration>,
    /// The URL as configured.
    url: Arc<Url>,
    /// The same URL in the form the WebSocket client sends its upgrade to.
    upgrade: Arc<String>,
    server_name: ServerName<'static>,
    /// TLS to a platform edge; `None` for a loopback `http://` URL.
    outer: Option<Arc<ClientConfig>>,
    /// SuperTag's own TLS.
    direct: Arc<ClientConfig>,
    /// Whether this client accepts `supertag.plain`.
    plain: bool,
    ping: Duration,
}

/// Any byte stream a dial produces.
trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

/// How a WebSocket upgrade ended without a tunnel.
enum NoTunnel {
    /// The server answered something else: it serves gRPC itself.
    Direct,
    /// The server answered with a tunnel this client must not use.
    Refused(io::Error),
}

impl Dialer {
    async fn dial(self) -> io::Result<TokioIo<Dialed>> {
        let named = self.named.clone();
        let opened = match self.connect_timeout {
            Some(timeout) => tokio::time::timeout(timeout, self.open())
                .await
                .unwrap_or_else(|_| {
                    Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("connection timed out after {timeout:?}"),
                    ))
                }),
            None => self.open().await,
        };
        opened.map_err(|error| match named {
            Some(named) => io::Error::new(error.kind(), format!("{named} is unreachable: {error}")),
            None => error,
        })
    }

    /// TCP to the service, or through the proxy. It gets [`TCP_CONNECT_TIMEOUT`] even when the
    /// whole dial may take longer, so an unreachable address fails as promptly as before.
    async fn tcp(&self) -> io::Result<TcpStream> {
        let connect = async {
            match &self.proxy {
                Some(proxy) => proxy.connect(&self.host, self.port).await,
                None => proxy::open(&self.host, self.port).await,
            }
        };
        tokio::time::timeout(TCP_CONNECT_TIMEOUT, connect)
            .await
            .unwrap_or_else(|_| {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("connection timed out after {TCP_CONNECT_TIMEOUT:?}"),
                ))
            })
    }

    async fn open(self) -> io::Result<TokioIo<Dialed>> {
        let stream = self.tcp().await?;
        let io = match self.tunnel(stream).await {
            Ok(io) => io,
            Err(NoTunnel::Refused(error)) => return Err(error),
            Err(NoTunnel::Direct) => self.direct().await?,
        };
        Ok(TokioIo::new(Dialed(io)))
    }

    /// SuperTag's TLS over `stream`, or `stream` itself for a loopback `http://` URL.
    async fn secure<S: Io + 'static>(&self, stream: S, tls: bool) -> io::Result<Box<dyn Io>> {
        if !tls {
            return Ok(Box::new(stream));
        }
        Ok(Box::new(
            TlsConnector::from(self.direct.clone())
                .connect(self.server_name.clone(), stream)
                .await?,
        ))
    }

    /// A native gRPC connection to the URL's origin.
    async fn direct(&self) -> io::Result<Box<dyn Io>> {
        let stream = self.tcp().await?;
        self.secure(stream, self.outer.is_some()).await
    }

    /// The WebSocket upgrade, and the tunnel the server picked.
    async fn tunnel(&self, stream: TcpStream) -> Result<Box<dyn Io>, NoTunnel> {
        let outer: Box<dyn Io> = match &self.outer {
            Some(config) => Box::new(
                TlsConnector::from(config.clone())
                    .connect(self.server_name.clone(), stream)
                    .await
                    .map_err(|_| NoTunnel::Direct)?,
            ),
            None => Box::new(stream),
        };
        let mut request = self
            .upgrade
            .as_str()
            .into_client_request()
            .map_err(|error| NoTunnel::Refused(io::Error::other(error)))?;
        request.headers_mut().insert(
            http::header::SEC_WEBSOCKET_PROTOCOL,
            http::HeaderValue::from_static("supertag.tls, supertag.plain"),
        );
        let (socket, response) = match tokio_tungstenite::client_async_with_config(
            request,
            outer,
            Some(websocket::config()),
        )
        .await
        {
            Ok(upgraded) => upgraded,
            Err(tungstenite::Error::Protocol(ProtocolError::SecWebSocketSubProtocolError(
                error,
            ))) => {
                return Err(NoTunnel::Refused(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "the server answered the tunnel upgrade without a SuperTag subprotocol: {error}"
                    ),
                )));
            }
            Err(_) => return Err(NoTunnel::Direct),
        };
        let picked = response
            .headers()
            .get(http::header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|value| value.to_str().ok())
            .and_then(Subprotocol::named);
        let tunnel = WebSocketIo::new(socket, self.ping);
        match picked {
            Some(Subprotocol::Tls) => self.secure(tunnel, true).await.map_err(NoTunnel::Refused),
            Some(Subprotocol::Plain) if self.plain => Ok(Box::new(tunnel)),
            Some(Subprotocol::Plain) => Err(NoTunnel::Refused(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the server picked supertag.plain, but this client has a server CA file and requires SuperTag's TLS inside the tunnel",
            ))),
            None => Err(NoTunnel::Refused(io::Error::new(
                io::ErrorKind::InvalidData,
                "the server picked an unknown tunnel subprotocol",
            ))),
        }
    }
}

impl Service<http::Uri> for Dialer {
    type Response = TokioIo<Dialed>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Self::Response>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _: http::Uri) -> Self::Future {
        Box::pin(self.clone().dial())
    }
}

/// A connection a [`Dialer`] opened.
struct Dialed(Box<dyn Io>);

impl AsyncRead for Dialed {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(self.get_mut().0.as_mut()).poll_read(cx, buf)
    }
}

impl AsyncWrite for Dialed {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(self.get_mut().0.as_mut()).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(self.get_mut().0.as_mut()).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.0.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.get_mut().0.as_mut()).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.get_mut().0.as_mut()).poll_shutdown(cx)
    }
}

/// One accepted connection: native gRPC, or gRPC that arrived inside a WebSocket.
/// A server's own TLS configuration applies to both.
pub enum Connection {
    Native(TcpStream),
    Tunnel(Box<WebSocketIo<Replayed<TcpStream>>>, TcpConnectInfo),
    /// A plain HTTP request on the tunnel listener for a path the server serves without a tunnel
    /// (see [`incoming`]).
    Plain(Box<Replayed<TcpStream>>, TcpConnectInfo),
}

impl Connected for Connection {
    type ConnectInfo = TcpConnectInfo;

    fn connect_info(&self) -> TcpConnectInfo {
        match self {
            Self::Native(stream) => stream.connect_info(),
            Self::Tunnel(_, info) | Self::Plain(_, info) => info.clone(),
        }
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Native(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tunnel(stream, _) => Pin::new(stream.as_mut()).poll_read(cx, buf),
            Self::Plain(stream, _) => Pin::new(stream.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Native(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tunnel(stream, _) => Pin::new(stream.as_mut()).poll_write(cx, buf),
            Self::Plain(stream, _) => Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Native(stream) => Pin::new(stream).poll_write_vectored(cx, bufs),
            Self::Tunnel(stream, _) => Pin::new(stream.as_mut()).poll_write_vectored(cx, bufs),
            Self::Plain(stream, _) => Pin::new(stream.as_mut()).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Self::Native(stream) => stream.is_write_vectored(),
            Self::Tunnel(stream, _) => stream.is_write_vectored(),
            Self::Plain(stream, _) => stream.is_write_vectored(),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Native(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tunnel(stream, _) => Pin::new(stream.as_mut()).poll_flush(cx),
            Self::Plain(stream, _) => Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Native(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tunnel(stream, _) => Pin::new(stream.as_mut()).poll_shutdown(cx),
            Self::Plain(stream, _) => Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
}

/// The connections a gRPC server accepts: every native connection on `native`, plus
/// every completed WebSocket upgrade on `tunnel` when one is configured, each running
/// `subprotocol`. Pass it to tonic's `serve_with_incoming*`; a server with TLS picks
/// [`Subprotocol::Tls`] so its TLS runs inside each tunnel, and a server behind a
/// platform's TLS picks [`Subprotocol::Plain`].
/// A request on `tunnel` for a path in `forwards` is spliced to that forward's address
/// instead, and the server never sees it.
/// With [`Subprotocol::Plain`], a plain HTTP request on `tunnel` (no `Upgrade` header) whose path
/// `plain` accepts reaches the server as it is, as on the native listener; any other is refused
/// as before.
pub fn incoming(
    native: TcpListener,
    tunnel: Option<TcpListener>,
    forwards: Vec<Forward>,
    subprotocol: Subprotocol,
    plain: Option<fn(&str) -> bool>,
) -> Incoming {
    // Behind a server's own TLS, a plain request could not be served without a tunnel.
    let plain = plain.filter(|_| subprotocol == Subprotocol::Plain);
    Incoming {
        native: TcpListenerStream::new(native),
        tunnel: tunnel.map(|listener| {
            websocket::Upgrades::spawn(listener, PING_INTERVAL, forwards, subprotocol, plain)
        }),
        prefer_tunnel: false,
    }
}

pub struct Incoming {
    native: TcpListenerStream,
    tunnel: Option<websocket::Upgrades>,
    prefer_tunnel: bool,
}

impl Stream for Incoming {
    type Item = io::Result<Connection>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        // Alternate which source goes first so neither can starve the other.
        this.prefer_tunnel = !this.prefer_tunnel;
        if this.prefer_tunnel
            && let Some(upgrades) = &mut this.tunnel
            && let Poll::Ready(Some(connection)) = upgrades.poll_next(cx)
        {
            return Poll::Ready(Some(Ok(connection)));
        }
        if let Poll::Ready(next) = Pin::new(&mut this.native).poll_next(cx) {
            return Poll::Ready(next.map(|result| result.map(Connection::Native)));
        }
        if !this.prefer_tunnel
            && let Some(upgrades) = &mut this.tunnel
            && let Poll::Ready(Some(connection)) = upgrades.poll_next(cx)
        {
            return Poll::Ready(Some(Ok(connection)));
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loopback address nothing listens on.
    fn refusing() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        format!("http://{address}")
    }

    #[tokio::test]
    async fn a_named_target_says_which_endpoint_it_could_not_reach() {
        let url = refusing();
        let target = Target::new(&url, Tls::default())
            .unwrap()
            .named("the data endpoint")
            .unwrap();
        assert_eq!(target.url(), format!("{url}/"));
        let mut client =
            supertag_protocol::v2::worker_host_client::WorkerHostClient::new(target.connect_lazy());
        let status = client
            .append_event(supertag_protocol::v2::AppendEventRequest::default())
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::Unavailable, "{status:?}");
        assert!(
            status
                .message()
                .starts_with(&format!("the data endpoint {url} is unreachable: ")),
            "{status:?}"
        );
    }

    #[tokio::test]
    async fn a_named_target_says_which_endpoint_timed_out() {
        // Accepts TCP but never answers the WebSocket upgrade, so the dial hangs.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let _accepting = tokio::spawn(async move {
            let mut held = vec![];
            while let Ok((stream, _)) = listener.accept().await {
                held.push(stream);
            }
        });
        let url = format!("http://127.0.0.1:{port}");
        let target = Target::new(&url, Tls::default())
            .unwrap()
            .connect_timeout(Duration::from_millis(300))
            .named("the data endpoint")
            .unwrap();
        let mut client =
            supertag_protocol::v2::worker_host_client::WorkerHostClient::new(target.connect_lazy());
        let status = tokio::time::timeout(
            Duration::from_secs(5),
            client.append_event(supertag_protocol::v2::AppendEventRequest::default()),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(status.code(), tonic::Code::Unavailable, "{status:?}");
        assert!(
            status.message().starts_with(&format!(
                "the data endpoint {url} is unreachable: connection timed out after 300ms"
            )),
            "{status:?}"
        );
    }

    #[test]
    fn takes_https_or_loopback_http_urls_only() {
        for url in [
            "https://cp.example",
            "https://cp.example:8443/supertag/",
            "http://127.0.0.1:7001",
            "http://[::1]:7001/tunnel",
            "http://10.0.0.5:3434",
        ] {
            assert!(Target::new(url, Tls::default()).is_ok(), "{url}");
        }
        for url in [
            "wss://cp.example",
            "ws://127.0.0.1:7001",
            "http://cp.example",
            "http://localhost:7001",
            "https://user:secret@cp.example",
            "https://cp.example/?token=secret",
            "https://cp.example/#secret",
        ] {
            assert!(Target::new(url, Tls::default()).is_err(), "{url}");
        }
        let target = Target::new("https://cp.example/supertag", Tls::default()).unwrap();
        assert_eq!(target.url(), "https://cp.example/supertag");
        assert_eq!(*target.dialer.upgrade, "wss://cp.example/supertag");
    }

    #[test]
    fn only_a_client_without_its_own_ca_accepts_a_plain_tunnel() {
        assert!(
            Target::new("https://cp.example", Tls::default())
                .unwrap()
                .dialer
                .plain
        );
        let ca = Tls {
            ca: Some(Vec::new()),
            identity: None,
        };
        assert!(!Target::new("https://cp.example", ca).unwrap().dialer.plain);
        // Never over cleartext outside loopback: a private network address dials native gRPC.
        assert!(
            Target::new("http://127.0.0.1:1", Tls::default())
                .unwrap()
                .dialer
                .plain
        );
        assert!(
            !Target::new("http://10.0.0.5:1", Tls::default())
                .unwrap()
                .dialer
                .plain
        );
    }
}
