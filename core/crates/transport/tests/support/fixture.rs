// Shared by the transport test binaries through `include!`.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use supertag_protocol::v2::{
    ArtifactInputFile, RemoteMcpServerStart, RemoteStdioServerInput, RemoteStdioServerOutput,
    RemoteStdioServerStart, RemoteWorkspaceAllocateRequest, RemoteWorkspaceAllocation,
    RemoteWorkspaceCaptureChunk, RemoteWorkspaceCaptureCopyRequest, RemoteWorkspaceCaptureRequest,
    RemoteWorkspaceCopyDownload, RemoteWorkspaceCopyStaged, RemoteWorkspaceCopyUpload,
    RemoteWorkspaceOwner, RemoteWorkspaceRemoveArtifactRequest,
    RemoteWorkspaceRemoveArtifactResponse, RemoteWorkspaceSnapshot, RemoteWorkspaceSnapshotRequest,
    RemoteWorkspaceStageChunk, RemoteWorkspaceStageResponse, RemoteWorkspaceStopRequest,
    RemoteWorkspaceStopResponse, remote_stdio_server_input, remote_stdio_server_start,
    remote_workspace_capture_chunk,
    remote_workspace_provider_client::RemoteWorkspaceProviderClient,
    remote_workspace_provider_server::{RemoteWorkspaceProvider, RemoteWorkspaceProviderServer},
    remote_workspace_stage_chunk,
};
use supertag_transport::{Proxy, Subprotocol, Target, Tls, incoming};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{AbortHandle, JoinHandle},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};
use tokio_stream::{Stream, StreamExt};
use tonic::{
    Request, Response, Status, Streaming,
    transport::{Certificate, Identity, Server, ServerTlsConfig},
};

const PAYLOAD: usize = 3 * 1024 * 1024 + 17;

// ---------------------------------------------------------------------------
// A provider service with one call of each shape

#[derive(Clone, Default)]
struct Provider;

type Boxed<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

#[tonic::async_trait]
impl RemoteWorkspaceProvider for Provider {
    async fn allocate(
        &self,
        request: Request<RemoteWorkspaceAllocateRequest>,
    ) -> Result<Response<RemoteWorkspaceAllocation>, Status> {
        let owner = request.into_inner().owner.unwrap_or_default();
        Ok(Response::new(RemoteWorkspaceAllocation {
            sandbox_id: format!("sandbox-for-{}", owner.task_id),
        }))
    }

    async fn snapshot(
        &self,
        _: Request<RemoteWorkspaceSnapshotRequest>,
    ) -> Result<Response<RemoteWorkspaceSnapshot>, Status> {
        Err(Status::unimplemented("the tunnel test takes no snapshot"))
    }

    async fn remove_artifact(
        &self,
        _: Request<RemoteWorkspaceRemoveArtifactRequest>,
    ) -> Result<Response<RemoteWorkspaceRemoveArtifactResponse>, Status> {
        Err(Status::unimplemented("the tunnel test removes no artifact"))
    }

    async fn stage(
        &self,
        request: Request<Streaming<RemoteWorkspaceStageChunk>>,
    ) -> Result<Response<RemoteWorkspaceStageResponse>, Status> {
        let mut stream = request.into_inner();
        let (mut chunks, mut bytes, mut sum) = (0_u64, 0_u64, 0_u64);
        while let Some(chunk) = stream.next().await {
            if let Some(remote_workspace_stage_chunk::Part::Payload(payload)) = chunk?.part {
                chunks += 1;
                bytes += payload.len() as u64;
                sum = payload.iter().fold(sum, |sum, byte| sum + u64::from(*byte));
            }
        }
        Ok(Response::new(RemoteWorkspaceStageResponse {
            input_files: vec![ArtifactInputFile {
                path: format!("{chunks}:{bytes}:{sum}"),
                blob: None,
            }],
        }))
    }

    type CaptureStream = Boxed<RemoteWorkspaceCaptureChunk>;

    async fn capture(
        &self,
        _: Request<RemoteWorkspaceCaptureRequest>,
    ) -> Result<Response<Self::CaptureStream>, Status> {
        let chunks = payload()
            .chunks(64 * 1024)
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>();
        Ok(Response::new(Box::pin(tokio_stream::iter(chunks).map(
            |payload| {
                Ok(RemoteWorkspaceCaptureChunk {
                    part: Some(remote_workspace_capture_chunk::Part::Payload(payload)),
                })
            },
        ))))
    }

    async fn stop(
        &self,
        _: Request<RemoteWorkspaceStopRequest>,
    ) -> Result<Response<RemoteWorkspaceStopResponse>, Status> {
        Ok(Response::new(RemoteWorkspaceStopResponse::default()))
    }

    async fn stage_copy(
        &self,
        _: Request<Streaming<RemoteWorkspaceCopyUpload>>,
    ) -> Result<Response<RemoteWorkspaceCopyStaged>, Status> {
        Err(Status::unimplemented("not part of the tunnel fixture"))
    }

    type CaptureCopyStream = Boxed<RemoteWorkspaceCopyDownload>;

    async fn capture_copy(
        &self,
        _: Request<RemoteWorkspaceCaptureCopyRequest>,
    ) -> Result<Response<Self::CaptureCopyStream>, Status> {
        Err(Status::unimplemented("not part of the tunnel fixture"))
    }

    type RunStdioServerStream = Boxed<RemoteStdioServerOutput>;

    /// Answers each stdin message as soon as it arrives, so the client can interleave.
    async fn run_stdio_server(
        &self,
        request: Request<Streaming<RemoteStdioServerInput>>,
    ) -> Result<Response<Self::RunStdioServerStream>, Status> {
        let mut inputs = request.into_inner();
        let output = async_stream(move |sender| async move {
            while let Some(input) = inputs.next().await {
                let reply = match input.map(|input| input.part) {
                    Ok(Some(remote_stdio_server_input::Part::Start(RemoteStdioServerStart {
                        server: Some(remote_stdio_server_start::Server::Mcp(start)),
                    }))) => format!("started {}", start.name).into_bytes(),
                    Ok(Some(remote_stdio_server_input::Part::Stdin(stdin))) => {
                        [b"echo ".as_slice(), &stdin].concat()
                    }
                    Ok(Some(remote_stdio_server_input::Part::Start(_))) | Ok(None) => continue,
                    Err(status) => {
                        let _ = sender.send(Err(status)).await;
                        return;
                    }
                };
                if sender
                    .send(Ok(RemoteStdioServerOutput { stdout: reply }))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
        Ok(Response::new(output))
    }
}

fn async_stream<T, F, Fut>(body: F) -> Boxed<T>
where
    T: Send + 'static,
    F: FnOnce(tokio::sync::mpsc::Sender<Result<T, Status>>) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (sender, receiver) = tokio::sync::mpsc::channel(4);
    tokio::spawn(body(sender));
    Box::pin(tokio_stream::wrappers::ReceiverStream::new(receiver))
}

fn payload() -> Vec<u8> {
    (0..PAYLOAD).map(|index| (index % 251) as u8).collect()
}

// ---------------------------------------------------------------------------
// Certificates

struct Pki {
    directory: PathBuf,
}

struct Leaf {
    cert: PathBuf,
    key: PathBuf,
}

impl Leaf {
    fn identity(&self) -> Result<Identity> {
        Ok(Identity::from_pem(
            std::fs::read(&self.cert)?,
            std::fs::read(&self.key)?,
        ))
    }
}

impl Pki {
    fn openssl(&self, args: &[&str]) -> Result<()> {
        let output = std::process::Command::new("openssl")
            .args(args)
            .current_dir(&self.directory)
            .stdin(Stdio::null())
            .output()
            .context("openssl is required for TLS tests")?;
        ensure!(
            output.status.success(),
            "openssl {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    fn authority(root: &Path, name: &str) -> Result<Self> {
        let directory = root.join(name);
        std::fs::create_dir_all(&directory)?;
        let pki = Self { directory };
        pki.openssl(&[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-days",
            "1",
            "-subj",
            &format!("/CN={name}"),
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign,cRLSign",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
        ])?;
        Ok(pki)
    }

    fn ca(&self) -> Result<Vec<u8>> {
        Ok(std::fs::read(self.directory.join("ca.pem"))?)
    }

    fn leaf(&self, name: &str) -> Result<Leaf> {
        std::fs::write(
            self.directory.join(format!("{name}.ext")),
            "subjectAltName=IP:127.0.0.1,DNS:localhost,DNS:gateway.test\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth,clientAuth\n",
        )?;
        self.openssl(&[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-subj",
            &format!("/CN={name}"),
            "-keyout",
            &format!("{name}.key"),
            "-out",
            &format!("{name}.csr"),
        ])?;
        self.openssl(&[
            "x509",
            "-req",
            "-in",
            &format!("{name}.csr"),
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            &format!("{name}.ext"),
            "-out",
            &format!("{name}.pem"),
        ])?;
        Ok(Leaf {
            cert: self.directory.join(format!("{name}.pem")),
            key: self.directory.join(format!("{name}.key")),
        })
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    supertag: Pki,
    platform: Pki,
    server: Leaf,
    client: Leaf,
    rogue_client: Leaf,
    edge: Leaf,
}

impl Fixture {
    fn new() -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let supertag = Pki::authority(directory.path(), "supertag-ca")?;
        let platform = Pki::authority(directory.path(), "platform-ca")?;
        let rogue = Pki::authority(directory.path(), "rogue-ca")?;
        Ok(Self {
            server: supertag.leaf("gateway")?,
            client: supertag.leaf("worker-host")?,
            rogue_client: rogue.leaf("worker-host")?,
            edge: platform.leaf("edge")?,
            supertag,
            platform,
            _directory: directory,
        })
    }

    /// A server with mutual TLS on its native listener and its tunnel listener, picking
    /// `supertag.tls`; or, without `tls`, a cleartext one picking `supertag.plain`, as a server
    /// behind a platform's TLS does.
    async fn server(&self, tls: bool) -> Result<Served> {
        let native = TcpListener::bind("127.0.0.1:0").await?;
        let tunnel = TcpListener::bind("127.0.0.1:0").await?;
        let addresses = (native.local_addr()?, tunnel.local_addr()?);
        let mut builder = Server::builder();
        if tls {
            builder = builder.tls_config(
                ServerTlsConfig::new()
                    .identity(self.server.identity()?)
                    .client_ca_root(Certificate::from_pem(self.supertag.ca()?)),
            )?;
        }
        let task = tokio::spawn(
            builder
                .add_service(RemoteWorkspaceProviderServer::new(Provider))
                .serve_with_incoming(incoming(
                    native,
                    Some(tunnel),
                    Vec::new(),
                    if tls {
                        Subprotocol::Tls
                    } else {
                        Subprotocol::Plain
                    },
                    None,
                )),
        );
        Ok(Served {
            native: addresses.0,
            tunnel: addresses.1,
            task,
        })
    }

    /// A platform edge: terminates the outer TLS with the platform's certificate and
    /// relays the decrypted HTTP/1.1 bytes to `backend`.
    async fn edge(&self, backend: SocketAddr) -> Result<Edge> {
        self.edge_on(TcpListener::bind(("127.0.0.1", 0)).await?, backend)
            .await
    }

    /// An edge serving on `listener`, which the caller binds, so a test that reuses a port keeps
    /// it from the moment it is free.
    async fn edge_on(&self, listener: TcpListener, backend: SocketAddr) -> Result<Edge> {
        let config = ServerConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            CertificateDer::pem_file_iter(&self.edge.cert)?.collect::<Result<_, _>>()?,
            PrivateKeyDer::from_pem_file(&self.edge.key)?,
        )?;
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let address = listener.local_addr()?;
        let links: Arc<Mutex<Vec<AbortHandle>>> = Arc::default();
        let open = links.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let link = tokio::spawn(async move {
                    let Ok(mut downstream) = acceptor.accept(stream).await else {
                        return;
                    };
                    if let Ok(mut upstream) = TcpStream::connect(backend).await {
                        let _ = tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
                    }
                });
                open.lock().unwrap().push(link.abort_handle());
            }
        });
        Ok(Edge {
            address,
            links,
            task,
        })
    }

    /// A client's TLS: `roots` as its server CA file, and `client`'s certificate.
    fn tls(&self, roots: &[&Pki], client: Option<&Leaf>) -> Result<Tls> {
        let mut ca = Vec::new();
        for pki in roots {
            ca.extend(pki.ca()?);
        }
        Ok(Tls {
            ca: Some(ca),
            identity: client
                .map(|leaf| anyhow::Ok((std::fs::read(&leaf.cert)?, std::fs::read(&leaf.key)?)))
                .transpose()?,
        })
    }

    /// A client whose CA file trusts both SuperTag's CA and the platform edge's.
    fn target(&self, url: &str, client: Option<&Leaf>) -> Result<Target> {
        let tls = self.tls(&[&self.supertag, &self.platform], client)?;
        Ok(target(url, tls)?
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30)))
    }
}

fn target(url: &str, tls: Tls) -> Result<Target> {
    Target::new(url, tls).map_err(|error| anyhow::anyhow!(error))
}

struct Edge {
    address: SocketAddr,
    links: Arc<Mutex<Vec<AbortHandle>>>,
    task: JoinHandle<()>,
}

impl Edge {
    fn port(&self) -> u16 {
        self.address.port()
    }

    /// Drops every open tunnel and stops accepting, as a crashed edge would.
    fn crash(&self) {
        self.task.abort();
        for link in self.links.lock().unwrap().drain(..) {
            link.abort();
        }
    }
}

impl Drop for Edge {
    fn drop(&mut self) {
        self.crash();
    }
}

struct Served {
    native: SocketAddr,
    tunnel: SocketAddr,
    task: JoinHandle<Result<(), tonic::transport::Error>>,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Whether a call through `target` fails.
async fn refused(target: &Target) -> bool {
    match target.connect().await {
        Err(_) => true,
        Ok(channel) => RemoteWorkspaceProviderClient::new(channel)
            .allocate(RemoteWorkspaceAllocateRequest::default())
            .await
            .is_err(),
    }
}

async fn exercise(
    client: &mut RemoteWorkspaceProviderClient<tonic::transport::Channel>,
) -> Result<()> {
    // Unary.
    let allocation = client
        .allocate(RemoteWorkspaceAllocateRequest {
            owner: Some(RemoteWorkspaceOwner {
                task_id: "task-1".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(allocation.sandbox_id, "sandbox-for-task-1");

    // Client streaming, larger than one WebSocket message.
    let bytes = payload();
    let chunks = bytes
        .chunks(60 * 1024)
        .map(|chunk| RemoteWorkspaceStageChunk {
            part: Some(remote_workspace_stage_chunk::Part::Payload(chunk.to_vec())),
        })
        .collect::<Vec<_>>();
    let count = chunks.len();
    let staged = client.stage(tokio_stream::iter(chunks)).await?.into_inner();
    let sum: u64 = bytes.iter().map(|byte| u64::from(*byte)).sum();
    assert_eq!(
        staged.input_files[0].path,
        format!("{count}:{PAYLOAD}:{sum}")
    );

    // Server streaming.
    let mut capture = client
        .capture(RemoteWorkspaceCaptureRequest::default())
        .await?
        .into_inner();
    let mut received = Vec::new();
    while let Some(chunk) = capture.next().await {
        if let Some(remote_workspace_capture_chunk::Part::Payload(payload)) = chunk?.part {
            received.extend_from_slice(&payload);
        }
    }
    ensure!(received == bytes, "captured bytes differ");

    // Bidirectional: each reply arrives before the next input is sent.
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
    let first = outputs.next().await.context("start reply")??;
    assert_eq!(first.stdout, b"started files");
    for round in 0..20 {
        let line = format!("{{\"id\":{round}}}");
        sender
            .send(RemoteStdioServerInput {
                part: Some(remote_stdio_server_input::Part::Stdin(
                    line.clone().into_bytes(),
                )),
            })
            .await?;
        let reply = outputs.next().await.context("echo")??;
        assert_eq!(reply.stdout, format!("echo {line}").into_bytes());
    }
    drop(sender);
    ensure!(outputs.next().await.is_none(), "the call did not end");
    Ok(())
}

