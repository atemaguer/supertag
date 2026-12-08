//! Every gRPC call shape through a WebSocket tunnel behind a TLS-terminating edge proxy,
//! with SuperTag's mutual TLS running end to end inside the tunnel, and the ways a tunnel
//! must refuse to connect rather than fall back to weaker security.

include!("support/fixture.rs");

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_call_shape_crosses_the_tunnel_with_mutual_tls() -> Result<()> {
    let fixture = Fixture::new()?;
    let served = fixture.server(true).await?;
    let edge = fixture.edge(served.tunnel).await?;
    let target = fixture.target(
        &format!("https://localhost:{}/supertag", edge.port()),
        Some(&fixture.client),
    )?;
    let mut client = RemoteWorkspaceProviderClient::new(target.connect().await?)
        .max_decoding_message_size(4 << 20);
    exercise(&mut client).await?;
    // A lazy channel works the same way.
    let mut lazy = RemoteWorkspaceProviderClient::new(target.connect_lazy());
    exercise(&mut lazy).await?;

    // The same kind of URL on the native listener: its TLS refuses the upgrade, and the client
    // speaks native gRPC there instead.
    let native = fixture.target(
        &format!("https://localhost:{}", served.native.port()),
        Some(&fixture.client),
    )?;
    let mut native = RemoteWorkspaceProviderClient::new(native.connect().await?)
        .max_decoding_message_size(4 << 20);
    exercise(&mut native).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_loopback_http_url_reaches_plain_tunnels_tls_tunnels_and_native_grpc() -> Result<()> {
    let fixture = Fixture::new()?;
    // A cleartext server: a plain tunnel on its tunnel listener, native gRPC on the other.
    let served = fixture.server(false).await?;
    for address in [served.tunnel, served.native] {
        let target = target(
            &format!("http://127.0.0.1:{}", address.port()),
            Tls::default(),
        )?;
        let mut client = RemoteWorkspaceProviderClient::new(target.connect().await?)
            .max_decoding_message_size(4 << 20);
        exercise(&mut client).await?;
    }
    // A server with TLS picks supertag.tls, so its TLS runs inside the cleartext upgrade.
    let served = fixture.server(true).await?;
    let tls = fixture.tls(&[&fixture.supertag], Some(&fixture.client))?;
    let target = target(&format!("http://127.0.0.1:{}", served.tunnel.port()), tls)?;
    RemoteWorkspaceProviderClient::new(target.connect().await?)
        .allocate(RemoteWorkspaceAllocateRequest::default())
        .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_without_valid_inner_tls_fails_closed() -> Result<()> {
    let fixture = Fixture::new()?;
    let served = fixture.server(true).await?;
    let edge = fixture.edge(served.tunnel).await?;
    let url = format!("https://localhost:{}", edge.port());

    // No client certificate, or one another authority issued.
    ensure!(
        refused(&fixture.target(&url, None)?).await,
        "anonymous client accepted"
    );
    ensure!(
        refused(&fixture.target(&url, Some(&fixture.rogue_client))?).await,
        "rogue client certificate accepted"
    );

    // A server certificate the client does not trust inside the tunnel.
    let untrusted = target(
        &url,
        fixture.tls(&[&fixture.platform], Some(&fixture.client))?,
    )?;
    ensure!(
        refused(&untrusted).await,
        "untrusted inner server certificate accepted"
    );

    // A client with a CA file refuses a server that picks supertag.plain: no downgrade.
    let cleartext = fixture.server(false).await?;
    let cleartext_edge = fixture.edge(cleartext.tunnel).await?;
    let downgraded = fixture.target(
        &format!("https://localhost:{}", cleartext_edge.port()),
        Some(&fixture.client),
    )?;
    let error = downgraded
        .connect()
        .await
        .err()
        .context("a client with a CA file accepted supertag.plain")?;
    ensure!(
        format!("{error:?}").contains("supertag.plain"),
        "unexpected refusal: {error:?}"
    );

    // An edge certificate the client does not trust: the outer TLS fails, and so does the
    // native connection tried after it.
    let target = target(
        &url,
        fixture.tls(&[&fixture.supertag], Some(&fixture.client))?,
    )?;
    ensure!(
        refused(&target).await,
        "untrusted edge certificate accepted"
    );

    // The real client still works against the same edge.
    let mut client = RemoteWorkspaceProviderClient::new(
        fixture
            .target(&url, Some(&fixture.client))?
            .connect()
            .await?,
    );
    client
        .allocate(RemoteWorkspaceAllocateRequest::default())
        .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_http_request_to_the_tunnel_listener_is_not_served() -> Result<()> {
    let fixture = Fixture::new()?;
    let served = fixture.server(true).await?;
    let response = tokio::time::timeout(Duration::from_secs(15), async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = TcpStream::connect(served.tunnel).await?;
        stream
            .write_all(b"GET /supertag.runtime.v2.RemoteWorkspaceProvider/Allocate HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        anyhow::Ok(response)
    })
    .await??;
    let text = String::from_utf8_lossy(&response);
    ensure!(!text.contains(" 200 "), "plain HTTP was served: {text}");
    Ok(())
}

/// A front server, like a Control Plane, with TLS the client never trusts (another
/// authority's certificate), whose tunnel listener forwards `/gateway` to `backend`.
async fn front(fixture: &Fixture, backend: SocketAddr) -> Result<Served> {
    let native = TcpListener::bind("127.0.0.1:0").await?;
    let tunnel = TcpListener::bind("127.0.0.1:0").await?;
    let addresses = (native.local_addr()?, tunnel.local_addr()?);
    let forward = format!("/gateway={backend}")
        .parse()
        .map_err(anyhow::Error::msg)?;
    let task = tokio::spawn(
        Server::builder()
            .tls_config(ServerTlsConfig::new().identity(fixture.rogue_client.identity()?))?
            .add_service(RemoteWorkspaceProviderServer::new(Provider))
            .serve_with_incoming(incoming(
                native,
                Some(tunnel),
                vec![forward],
                Subprotocol::Tls,
                None,
            )),
    );
    Ok(Served {
        native: addresses.0,
        tunnel: addresses.1,
        task,
    })
}

async fn plain_request(address: SocketAddr, request: &str) -> Result<String> {
    let response = tokio::time::timeout(Duration::from_secs(15), async {
        let mut stream = TcpStream::connect(address).await?;
        let _ = stream.write_all(request.as_bytes()).await;
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response).await;
        anyhow::Ok(response)
    })
    .await??;
    Ok(String::from_utf8_lossy(&response).into_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forwarded_path_relays_to_a_tls_back_end_that_ends_the_tls() -> Result<()> {
    let fixture = Fixture::new()?;
    let backend = fixture.server(true).await?;
    let front = front(&fixture, backend.tunnel).await?;
    let edge = fixture.edge(front.tunnel).await?;
    let url = |path: &str| format!("https://localhost:{}{path}", edge.port());

    // Through /gateway the client completes mutual TLS with the back end: the front's own
    // certificate, which the client does not trust, never takes part.
    let target = fixture.target(&url("/gateway"), Some(&fixture.client))?;
    let mut client = RemoteWorkspaceProviderClient::new(target.connect().await?)
        .max_decoding_message_size(4 << 20);
    exercise(&mut client).await?;
    // The back end alone checks client certificates: none, or a rogue one, is refused.
    ensure!(refused(&fixture.target(&url("/gateway"), None)?).await);
    ensure!(refused(&fixture.target(&url("/gateway"), Some(&fixture.rogue_client))?).await);
    // A path below the forward's reaches the back end too, as a Trigger's endpoint does.
    let below = fixture.target(&url("/gateway/triggers/ci"), Some(&fixture.client))?;
    exercise(
        &mut RemoteWorkspaceProviderClient::new(below.connect().await?)
            .max_decoding_message_size(4 << 20),
    )
    .await?;
    // Every other path reaches the front, whose TLS the client refuses.
    for path in ["/", "/gatewayx", "/other"] {
        ensure!(
            refused(&fixture.target(&url(path), Some(&fixture.client))?).await,
            "{path} reached the back end"
        );
    }
    // The health check is the front's own.
    let healthy = plain_request(front.tunnel, "GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n").await?;
    ensure!(healthy.starts_with("HTTP/1.1 200 OK"), "{healthy}");
    // A browser is refused before anything reaches the back end, as on the tunnel itself.
    let browser = plain_request(
        front.tunnel,
        "GET /gateway HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nOrigin: https://evil.example\r\n\r\n",
    )
    .await?;
    ensure!(browser.starts_with("HTTP/1.1 403 "), "{browser}");

    // Stopping the front closes the forwarded connections it carries. Aborting its tasks takes
    // effect at their next poll, so a call made at once may still cross; within the timeout,
    // calls must start failing.
    drop(front);
    let closed = tokio::time::timeout(Duration::from_secs(30), async {
        while client
            .allocate(RemoteWorkspaceAllocateRequest::default())
            .await
            .is_ok()
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    ensure!(closed.is_ok(), "a forwarded call outlived the listener");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forward_whose_target_is_down_answers_bad_gateway() -> Result<()> {
    let fixture = Fixture::new()?;
    let closed = TcpListener::bind("127.0.0.1:0").await?.local_addr()?;
    let front = front(&fixture, closed).await?;
    let response = plain_request(front.tunnel, "GET /gateway HTTP/1.1\r\nHost: x\r\n\r\n").await?;
    ensure!(
        response.starts_with("HTTP/1.1 502 Bad Gateway\r\n"),
        "{response}"
    );
    Ok(())
}

/// Whether a Worker Host retries after this failure rather than giving up on its work.
fn retryable(status: &Status) -> bool {
    matches!(
        status.code(),
        tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
    ) || supertag_protocol::local_transport_failure(status)
}

/// A tunnel that drops mid-call fails the call with a retryable transport status, the
/// next call while the edge is down is unavailable, and the same lazy channel works
/// again once a new edge serves the address.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_tunnel_fails_calls_as_retryable_and_the_channel_recovers() -> Result<()> {
    let fixture = Fixture::new()?;
    let served = fixture.server(true).await?;
    let edge = fixture.edge(served.tunnel).await?;
    let port = edge.port();
    let target = fixture.target(&format!("https://localhost:{port}"), Some(&fixture.client))?;
    let mut client = RemoteWorkspaceProviderClient::new(target.connect_lazy());

    // A bidirectional call in progress when the edge crashes.
    let (sender, receiver) = tokio::sync::mpsc::channel(1);
    sender
        .send(RemoteStdioServerInput {
            part: Some(remote_stdio_server_input::Part::Start(
                RemoteStdioServerStart {
                    server: Some(remote_stdio_server_start::Server::Mcp(
                        RemoteMcpServerStart {
                            name: "files".into(),
                            ..Default::default()
                        },
                    )),
                },
            )),
        })
        .await?;
    let mut outputs = client
        .run_stdio_server(tokio_stream::wrappers::ReceiverStream::new(receiver))
        .await?
        .into_inner();
    outputs.next().await.context("start reply")??;
    edge.crash();
    let status = tokio::time::timeout(Duration::from_secs(10), outputs.next())
        .await
        .context("the call never noticed the dropped tunnel")?
        .context("the call ended cleanly")?
        .expect_err("the call succeeded after its tunnel dropped");
    ensure!(
        retryable(&status),
        "a dropped tunnel is not retryable: {status:?}"
    );
    // A Gateway forwarding this failure from its Control Plane link reports it as
    // Unavailable, because the local cause does not cross the wire.
    ensure!(
        supertag_protocol::upstream_status(status.clone()).code() == tonic::Code::Unavailable,
        "a dropped upstream tunnel is not forwarded as retryable: {status:?}"
    );
    drop(sender);

    // With the edge down, a new call cannot connect.
    let status = client
        .allocate(RemoteWorkspaceAllocateRequest::default())
        .await
        .expect_err("a call succeeded with the edge down");
    ensure!(
        retryable(&status),
        "an unreachable edge is not retryable: {status:?}"
    );

    // A new edge on the same address: the same channel reconnects. The port is held from the
    // moment it frees, so no other test can take it in between.
    let listener = loop {
        match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => break listener,
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    };
    let _restored = fixture.edge_on(listener, served.tunnel).await?;
    let mut recovered = None;
    for _ in 0..50 {
        match client
            .allocate(RemoteWorkspaceAllocateRequest::default())
            .await
        {
            Ok(response) => {
                recovered = Some(response.into_inner());
                break;
            }
            Err(status) => {
                ensure!(
                    retryable(&status),
                    "reconnecting failed permanently: {status:?}"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    ensure!(recovered.is_some(), "the channel never reconnected");
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP CONNECT proxies

/// An HTTP proxy that answers `CONNECT gateway.test:PORT` by relaying to the loopback
/// port, so the client only reaches the service through it. It records each request
/// line and `Proxy-Authorization` value, and refuses everything when `refuse` is set.
/// Each `CONNECT` request line and its `Proxy-Authorization` value.
type ProxyRequests = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct ConnectProxy {
    address: SocketAddr,
    requests: ProxyRequests,
    task: JoinHandle<()>,
}

impl ConnectProxy {
    async fn start(refuse: bool) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let requests: ProxyRequests = Arc::default();
        let seen = requests.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut downstream, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut byte = [0_u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        if downstream.read(&mut byte).await.unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let mut lines = head.split("\r\n");
                    let request = lines.next().unwrap_or_default().to_owned();
                    let authorization = lines
                        .find_map(|line| line.strip_prefix("Proxy-Authorization: "))
                        .map(str::to_owned);
                    seen.lock().unwrap().push((request.clone(), authorization));
                    let port = request
                        .strip_prefix("CONNECT gateway.test:")
                        .and_then(|rest| rest.strip_suffix(" HTTP/1.1"))
                        .and_then(|port| port.parse::<u16>().ok());
                    let (Some(port), false) = (port, refuse) else {
                        let _ = downstream
                            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                            .await;
                        return;
                    };
                    let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", port)).await else {
                        return;
                    };
                    if downstream
                        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                        .await
                        .is_ok()
                    {
                        let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
                    }
                });
            }
        });
        Ok(Self {
            address,
            requests,
            task,
        })
    }

    fn url(&self, credentials: &str) -> String {
        format!("http://{credentials}{}", self.address)
    }

    fn requests(&self) -> Vec<(String, Option<String>)> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for ConnectProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `HTTPS_PROXY` support: a native gRPC endpoint and a tunnel both reach a
/// host the client cannot resolve, only through the proxy's `CONNECT`, with SuperTag's
/// mutual TLS (and the tunnel's outer TLS) running end to end through it. A host listed
/// in `NO_PROXY` and a loopback host never reach the proxy, and a proxy that refuses
/// `CONNECT` fails the call instead of letting the client connect directly.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_and_tunnel_targets_cross_an_http_connect_proxy() -> Result<()> {
    let fixture = Fixture::new()?;
    let served = fixture.server(true).await?;
    let edge = fixture.edge(served.tunnel).await?;
    let proxy = ConnectProxy::start(false).await?;
    let configured = || {
        Proxy::new(
            &proxy.url("operator:p%40ss@"),
            "bypass.test, .internal.test",
        )
    };

    let native = fixture
        .target(
            &format!("https://gateway.test:{}", served.native.port()),
            Some(&fixture.client),
        )?
        .proxy(Some(configured()))
        .map_err(|error| anyhow::anyhow!(error))?;
    ensure!(native.proxied());
    let mut client = RemoteWorkspaceProviderClient::new(native.connect().await?)
        .max_decoding_message_size(4 << 20);
    exercise(&mut client).await?;

    let tunnel = fixture
        .target(
            &format!("https://gateway.test:{}/supertag", edge.port()),
            Some(&fixture.client),
        )?
        .proxy(Some(configured()))
        .map_err(|error| anyhow::anyhow!(error))?;
    ensure!(tunnel.proxied());
    let mut client = RemoteWorkspaceProviderClient::new(tunnel.connect_lazy())
        .max_decoding_message_size(4 << 20);
    exercise(&mut client).await?;

    let requests = proxy.requests();
    let expected = format!(
        "Basic {}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "operator:p@ss")
    );
    ensure!(
        requests
            .iter()
            .any(|(line, _)| line
                == &format!("CONNECT gateway.test:{} HTTP/1.1", served.native.port()))
            && requests
                .iter()
                .any(|(line, _)| line == &format!("CONNECT gateway.test:{} HTTP/1.1", edge.port()))
            && requests
                .iter()
                .all(|(_, authorization)| authorization.as_deref() == Some(expected.as_str())),
        "unexpected proxy requests: {requests:?}"
    );

    // Excluded hosts and loopback addresses are reached directly.
    for url in [
        "https://bypass.test:1".to_owned(),
        "https://api.internal.test:1".to_owned(),
        format!("https://127.0.0.1:{}", served.native.port()),
        format!("https://localhost:{}", served.native.port()),
    ] {
        let target = target(&url, Tls::default())?
            .proxy(Some(configured()))
            .map_err(|error| anyhow::anyhow!(error))?;
        ensure!(!target.proxied(), "{url} was proxied");
    }
    let direct = fixture
        .target(
            &format!("https://localhost:{}", served.native.port()),
            Some(&fixture.client),
        )?
        .proxy(Some(configured()))
        .map_err(|error| anyhow::anyhow!(error))?;
    RemoteWorkspaceProviderClient::new(direct.connect().await?)
        .allocate(RemoteWorkspaceAllocateRequest::default())
        .await?;
    ensure!(
        proxy.requests().len() == requests.len(),
        "a direct target reached the proxy"
    );

    // A refusing proxy fails the connection; nothing falls back to a direct dial.
    let refusing = ConnectProxy::start(true).await?;
    let native = fixture
        .target(
            &format!("https://gateway.test:{}", served.native.port()),
            Some(&fixture.client),
        )?
        .proxy(Some(Proxy::new(&refusing.url(""), "")))
        .map_err(|error| anyhow::anyhow!(error))?;
    let error = native
        .connect()
        .await
        .expect_err("a refused CONNECT connected");
    let chain = format!("{error:?}");
    ensure!(
        chain.contains("refused CONNECT") && chain.contains("407"),
        "unexpected refusal: {chain}"
    );
    ensure!(refusing.requests().len() == 1);

    // A proxy URL SuperTag cannot use fails only the targets it applies to: a loopback or
    // excluded target still connects directly, and a proxied one never dials directly.
    let unusable = || Proxy::new("https://proxy.corp:443", "bypass.test");
    for url in [
        format!("https://127.0.0.1:{}", served.native.port()),
        "https://bypass.test:1".to_owned(),
    ] {
        let target = target(&url, Tls::default())?
            .proxy(Some(unusable()))
            .map_err(|error| anyhow::anyhow!(error))?;
        ensure!(!target.proxied(), "{url} was proxied");
    }
    let error = target("https://gateway.test:1", Tls::default())?
        .proxy(Some(unusable()))
        .err()
        .context("an unusable proxy was accepted")?
        .to_string();
    ensure!(
        error.contains("must be an http:// URL"),
        "unexpected error: {error}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Connections dropped without a close

/// A TCP relay that can go silent: it stops forwarding in both directions but keeps
/// both sockets open, as a proxy or NAT that dropped its state does.
struct SilentRelay {
    address: SocketAddr,
    silent: Arc<std::sync::atomic::AtomicBool>,
    task: JoinHandle<()>,
}

impl SilentRelay {
    async fn start(backend: SocketAddr) -> Result<Self> {
        use std::sync::atomic::Ordering;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let silent = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = silent.clone();
        let task = tokio::spawn(async move {
            while let Ok((downstream, _)) = listener.accept().await {
                let Ok(upstream) = TcpStream::connect(backend).await else {
                    continue;
                };
                let (down_read, down_write) = downstream.into_split();
                let (up_read, up_write) = upstream.into_split();
                for (mut from, mut to, flag) in [
                    (
                        Box::new(down_read) as Box<dyn tokio::io::AsyncRead + Send + Unpin>,
                        Box::new(up_write) as Box<dyn tokio::io::AsyncWrite + Send + Unpin>,
                        flag.clone(),
                    ),
                    (Box::new(up_read), Box::new(down_write), flag.clone()),
                ] {
                    tokio::spawn(async move {
                        let mut buffer = vec![0_u8; 16 * 1024];
                        loop {
                            let Ok(read) = from.read(&mut buffer).await else {
                                return;
                            };
                            if read == 0 {
                                // Hold the other side open: a silent drop never closes.
                                std::future::pending::<()>().await;
                            }
                            if flag.load(Ordering::SeqCst) {
                                continue;
                            }
                            if to.write_all(&buffer[..read]).await.is_err() {
                                return;
                            }
                        }
                    });
                }
            }
        });
        Ok(Self {
            address,
            silent,
            task,
        })
    }

    fn go_silent(&self) {
        self.silent.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Drop for SilentRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// HTTP/2 keepalive: a call waiting on a connection that a relay stopped forwarding
/// (without closing it) fails within the keepalive interval and timeout, as a retryable
/// transport failure, instead of hanging until a deadline it may not have.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keepalive_fails_a_call_on_a_connection_dropped_without_a_close() -> Result<()> {
    let fixture = Fixture::new()?;
    let served = fixture.server(true).await?;
    let relay = SilentRelay::start(served.native).await?;
    let target = fixture
        .target(
            &format!("https://localhost:{}", relay.address.port()),
            Some(&fixture.client),
        )?
        .keepalive(Duration::from_millis(300), Duration::from_millis(500));
    let mut client = RemoteWorkspaceProviderClient::new(target.connect().await?);
    let (sender, receiver) = tokio::sync::mpsc::channel(1);
    sender
        .send(RemoteStdioServerInput {
            part: Some(remote_stdio_server_input::Part::Start(
                RemoteStdioServerStart {
                    server: Some(remote_stdio_server_start::Server::Mcp(
                        RemoteMcpServerStart {
                            name: "files".into(),
                            ..Default::default()
                        },
                    )),
                },
            )),
        })
        .await?;
    let mut outputs = client
        .run_stdio_server(tokio_stream::wrappers::ReceiverStream::new(receiver))
        .await?
        .into_inner();
    outputs.next().await.context("start reply")??;
    // Idle but healthy: pings are answered and the call stays open.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    relay.go_silent();
    let started = std::time::Instant::now();
    let status = tokio::time::timeout(Duration::from_secs(10), outputs.next())
        .await
        .context("the call never noticed the silent connection")?
        .context("the call ended cleanly")?
        .expect_err("the call succeeded on a silent connection");
    ensure!(
        started.elapsed() < Duration::from_secs(5),
        "keepalive took {:?}",
        started.elapsed()
    );
    ensure!(
        retryable(&status),
        "a silently dropped connection is not retryable: {status:?}"
    );
    drop(sender);
    Ok(())
}
