//! The IMAP side: one TLS connection to the mailbox, and the four things a visit does there.
use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::TryStreamExt as _;
use std::{fmt::Debug, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, crypto::ring, pki_types::ServerName},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Unread messages one visit looks at. The rest wait for the next visit.
const MAX_UNREAD: usize = 200;

pub(super) trait Io: AsyncRead + AsyncWrite + Unpin + Send + Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Debug> Io for T {}

pub(super) type Session = async_imap::Session<Box<dyn Io>>;

fn tls() -> Result<TlsConnector> {
    let mut roots = RootCertStore::empty();
    for certificate in rustls_native_certs::load_native_certs().certs {
        // A system store may hold certificates rustls cannot use; the rest still serve.
        let _ = roots.add(certificate);
    }
    ensure!(!roots.is_empty(), "no trusted root certificates found");
    let config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Connects with TLS from the first byte, checks the server's certificate against the
/// system's roots, and logs in as the mailbox's address. `plaintext` is for loopback tests.
pub(super) async fn open(
    (host, port): &(String, u16),
    address: &str,
    password: &str,
    plaintext: bool,
) -> Result<Session> {
    let connect = async {
        let tcp = TcpStream::connect((host.as_str(), *port))
            .await
            .context("connect to the IMAP server")?;
        let stream: Box<dyn Io> = if plaintext {
            ensure!(
                tcp.peer_addr()?.ip().is_loopback(),
                "unencrypted IMAP is for loopback tests only"
            );
            Box::new(tcp)
        } else {
            let name = ServerName::try_from(host.clone()).context("invalid IMAP host name")?;
            Box::new(
                tls()?
                    .connect(name, tcp)
                    .await
                    .context("TLS handshake with the IMAP server")?,
            )
        };
        let mut client = async_imap::Client::new(stream);
        client
            .read_response()
            .await
            .context("read the IMAP greeting")?
            .context("the IMAP server closed the connection")?;
        // async-imap writes each command, this one with the password, to the `log` crate at
        // trace level. No log backend is installed in this workspace. If one ever is, it must
        // keep `async_imap` below trace.
        client
            .login(address, password)
            .await
            // The error may quote the server's answer, never the password.
            .map_err(|(error, _)| anyhow!("IMAP login failed: {error}"))
    };
    time::timeout(CONNECT_TIMEOUT, connect)
        .await
        .context("connecting to the IMAP server timed out")?
}

/// Selects the inbox and lists its unread messages, oldest first, with the `UIDVALIDITY` that
/// scopes their UIDs.
pub(super) async fn unread(session: &mut Session) -> Result<(u32, Vec<u32>)> {
    let inbox = session.select("INBOX").await.context("select INBOX")?;
    let uid_validity = inbox
        .uid_validity
        .context("the IMAP server reported no UIDVALIDITY")?;
    let mut unread: Vec<u32> = session
        .uid_search("UNSEEN")
        .await
        .context("search for unread messages")?
        .into_iter()
        .collect();
    unread.sort_unstable();
    unread.truncate(MAX_UNREAD);
    Ok((uid_validity, unread))
}

/// The message's size in bytes, asked before reading it.
pub(super) async fn size(session: &mut Session, uid: u32) -> Result<u32> {
    let fetched: Vec<_> = session
        .uid_fetch(uid.to_string(), "RFC822.SIZE")
        .await
        .context("fetch a message size")?
        .try_collect()
        .await
        .context("fetch a message size")?;
    fetched
        .iter()
        .find_map(|fetch| fetch.size)
        .context("the IMAP server reported no message size")
}

/// The whole raw message. `BODY.PEEK[]` leaves it unread.
pub(super) async fn fetch(session: &mut Session, uid: u32) -> Result<Vec<u8>> {
    let fetched: Vec<_> = session
        .uid_fetch(uid.to_string(), "BODY.PEEK[]")
        .await
        .context("fetch a message")?
        .try_collect()
        .await
        .context("fetch a message")?;
    match fetched.iter().find_map(|fetch| fetch.body()) {
        Some(body) => Ok(body.to_vec()),
        None => bail!("the IMAP server returned no message body"),
    }
}

/// Sets `\Seen`. The answer is checked: a server that refuses leaves the message unread, and
/// the visit fails instead of reading it again and again unnoticed.
pub(super) async fn mark_read(session: &mut Session, uid: u32) -> Result<()> {
    session
        .run_command_and_check_ok(format!("UID STORE {uid} +FLAGS.SILENT (\\Seen)"))
        .await
        .context("mark a message read")
}
