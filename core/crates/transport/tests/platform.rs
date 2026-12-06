//! A server behind a platform's public TLS (`tls.mode` platform): it holds no certificate,
//! its tunnel listener picks `supertag.plain`, and a client with no CA file reaches it by
//! an `https://` URL. The platform's certificate is trusted as a public one would be,
//! through the system roots, which this binary points at the test platform CA.

// The shared fixture serves both test binaries; this one uses part of it.
#![allow(dead_code, unused_imports)]

include!("support/fixture.rs");

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_without_a_ca_file_reaches_a_platform_mode_server_by_https() -> Result<()> {
    let fixture = Fixture::new()?;
    let roots = fixture._directory.path().join("system-roots.pem");
    std::fs::write(&roots, fixture.platform.ca()?)?;
    // SAFETY: this binary's only test sets it before any thread reads the environment.
    unsafe { std::env::set_var("SSL_CERT_FILE", &roots) };

    let served = fixture.server(false).await?;
    let edge = fixture.edge(served.tunnel).await?;
    let url = format!("https://localhost:{}/supertag", edge.port());
    let mut client =
        RemoteWorkspaceProviderClient::new(target(&url, Tls::default())?.connect().await?)
            .max_decoding_message_size(4 << 20);
    exercise(&mut client).await?;

    // The same URL with a CA file refuses the plain tunnel rather than trust the edge alone.
    let pinned = fixture.tls(&[&fixture.supertag, &fixture.platform], None)?;
    ensure!(
        refused(&target(&url, pinned)?).await,
        "a client with a CA file accepted supertag.plain"
    );

    // A server with its own certificate behind the same kind of edge picks supertag.tls,
    // and the client without a CA file checks it against the system roots too.
    let tls_server = fixture.server(true).await?;
    let tls_edge = fixture.edge(tls_server.tunnel).await?;
    let untrusted = target(
        &format!("https://localhost:{}", tls_edge.port()),
        Tls::default(),
    )?;
    ensure!(
        refused(&untrusted).await,
        "a SuperTag certificate from a private CA was trusted without a CA file"
    );
    Ok(())
}
