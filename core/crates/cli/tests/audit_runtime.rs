//! Operator access through a Control Plane process: an audit entry commits
//! with the change it records, Worker Hosts joining with an Auth Key are recorded under that key,
//! and `supertag connect` saves a proven operator token for `--gateway NAME`.
#[path = "support/children.rs"]
mod children;
use children::reaped;
#[path = "../../../test-support/prerequisites.rs"]
mod prerequisites;
#[macro_use]
#[path = "support/database.rs"]
mod database;
#[path = "support/protocol.rs"]
mod protocol;

use std::{net::SocketAddr, path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use supertag_protocol::{
    authenticated_request,
    v2::{EnrollRequest, PrincipalRole, enrollments_client::EnrollmentsClient},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use tonic::Code;
use uuid::Uuid;

const BINARY: &str = env!("CARGO_BIN_EXE_supertag");
const WAIT: Duration = Duration::from_secs(15);

fn binary(args: &[&str]) -> Command {
    let mut command = reaped(Command::new(BINARY));
    command
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn service(mut command: Command) -> Result<(Child, String)> {
    let mut child = command.stdout(Stdio::piped()).spawn()?;
    let mut stdout = BufReader::new(child.stdout.take().context("service stdout missing")?);
    let mut line = String::new();
    timeout(WAIT, stdout.read_line(&mut line))
        .await
        .context("service did not start")??;
    let address: SocketAddr = line.trim().parse().context("missing service address")?;
    ensure!(address.ip().is_loopback() && address.port() != 0);
    Ok((child, format!("http://{address}")))
}

/// A Control Plane process and the credentials it shares across restarts.
struct Services {
    gateway_token: String,
    operator_token: String,
    control: Child,
    public: String,
}

impl Services {
    async fn start(database: &str, crash: Option<(&str, &Path)>) -> Result<Self> {
        Self::start_with(
            database,
            supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
            Uuid::new_v4().to_string(),
            crash,
            None,
        )
        .await
    }

    async fn start_with(
        database: &str,
        gateway_token: String,
        operator_token: String,
        crash: Option<(&str, &Path)>,
        audit_log: Option<&Path>,
    ) -> Result<Self> {
        let mut control = binary(&["control-plane", "--listen", "127.0.0.1:0"]);
        if let Some(path) = audit_log {
            control.arg("--audit-log").arg(path);
        }
        control
            .env("SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_GATEWAY_CREDENTIAL", &gateway_token)
            .env("SUPERTAG_OPERATOR_TOKEN", &operator_token)
            .env("SUPERTAG_DATABASE_URL", database);
        if let Some((point, marker)) = crash {
            control
                .env("SUPERTAG_TEST_CRASH_POINT", point)
                .env("SUPERTAG_TEST_CRASH_MARKER", marker);
        }
        let (control, public) = service(control).await?;
        Ok(Self {
            gateway_token,
            operator_token,
            control,
            public,
        })
    }

    fn operator(&self, args: &[&str]) -> Command {
        let mut command = binary(args);
        command
            .args(["--gateway", &self.public])
            .env("SUPERTAG_OPERATOR_TOKEN", &self.operator_token);
        command
    }

    async fn json(&self, args: &[&str]) -> Result<Value> {
        let output = timeout(WAIT, self.operator(args).output())
            .await
            .context("SuperTag command did not exit")??;
        ensure!(
            output.status.success(),
            "supertag {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    /// `(actor, action, target, outcome, code)` of every entry, oldest first.
    async fn audit(&self) -> Result<Vec<[String; 5]>> {
        let audit = self
            .json(&["audit", "--output", "json", "--limit", "500"])
            .await?;
        let mut entries: Vec<[String; 5]> = audit["entries"]
            .as_array()
            .context("entries")?
            .iter()
            .map(|entry| {
                ["actor", "action", "target", "outcome", "code"]
                    .map(|field| entry[field].as_str().unwrap_or_default().to_owned())
            })
            .collect();
        entries.reverse();
        Ok(entries)
    }

    async fn stop(mut self) -> Result<(String, String)> {
        self.control.kill().await?;
        Ok((self.gateway_token, self.operator_token))
    }
}

fn entry(actor: &str, action: &str, target: &str, outcome: &str, code: &str) -> [String; 5] {
    [actor, action, target, outcome, code].map(str::to_owned)
}

database_tests! {
    #[tokio::test]
    audit_entry_commits_with_the_change_it_records;
    #[tokio::test]
    worker_host_joins_are_recorded_under_their_auth_key;
    #[tokio::test]
    connect_saves_a_proven_token_for_later_commands;
    #[tokio::test]
    audit_log_receives_each_committed_entry_as_a_json_line;
}

/// `--audit-log PATH` appends every committed entry, failed calls included, to an owner-only
/// JSON-lines file in the order they are recorded, with no secret, as TypeScript's file sink did.
async fn audit_log_receives_each_committed_entry_as_a_json_line(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let log = directory.path().join("audit.jsonl");
    let services = Services::start_with(
        &database,
        supertag_protocol::new_secret(supertag_protocol::CREDENTIAL_SECRET_PREFIX),
        Uuid::new_v4().to_string(),
        None,
        Some(&log),
    )
    .await?;
    services
        .json(&["tag", "put", "reviewer", "--instructions", "Review"])
        .await?;
    let issued = services
        .json(&[
            "auth-key",
            "create",
            "fleet",
            "--role",
            "host",
            "--reusable",
            "--tag",
            "reviewer",
        ])
        .await?;
    let secret = issued["auth_key"].as_str().context("auth_key")?.to_owned();
    let refused = timeout(
        WAIT,
        services
            .operator(&[
                "auth-key",
                "create",
                "fleet",
                "--role",
                "host",
                "--reusable",
                "--tag",
                "reviewer",
            ])
            .output(),
    )
    .await??;
    ensure!(
        !refused.status.success(),
        "a reused Auth Key name was accepted"
    );
    let recorded = services.audit().await?;
    ensure!(recorded.len() == 3, "{recorded:?}");
    let text = std::fs::read_to_string(&log)?;
    ensure!(!text.contains(&secret), "the audit log holds the Auth Key");
    let lines = text
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    let logged = lines
        .iter()
        .map(|line| {
            assert_eq!(line["type"], "supertag.audit");
            assert!(line["id"].as_str().is_some_and(|id| !id.is_empty()));
            assert!(line["at"].as_str().is_some_and(|at| at.ends_with('Z')));
            assert!(line["method"].as_str().is_some_and(|m| m.starts_with('/')));
            ["actor", "action", "target", "outcome", "code"]
                .map(|field| line[field].as_str().unwrap_or_default().to_owned())
        })
        .collect::<Vec<_>>();
    assert_eq!(logged, recorded);
    assert_eq!(logged[2][3], "failed");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&log)?.permissions().mode() & 0o777, 0o600);
    services.stop().await?;

    // A relative path is refused before the service starts.
    let refused = timeout(
        WAIT,
        binary(&["control-plane", "--audit-log", "audit.jsonl"])
            .env("SUPERTAG_DATABASE_URL", &database)
            .output(),
    )
    .await??;
    ensure!(!refused.status.success());
    ensure!(
        String::from_utf8_lossy(&refused.stderr).contains("absolute file path"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    Ok(())
}

/// The Control Plane dies after committing an audited change and before answering. The change
/// and its entry survive together, so the restarted Control Plane lists the entry.
async fn audit_entry_commits_with_the_change_it_records(database: String) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let marker = directory.path().join("crashed");
    let services = Services::start(
        &database,
        Some(("control-plane.submit.after-commit", &marker)),
    )
    .await?;
    services
        .json(&[
            "tag",
            "put",
            "reviewer",
            "--instructions",
            "Review the change",
        ])
        .await?;
    let submitted = timeout(
        WAIT,
        services
            .operator(&[
                "task",
                "submit",
                "--tag",
                "reviewer",
                "--session",
                "review",
                "Check the diff",
            ])
            .output(),
    )
    .await??;
    ensure!(!submitted.status.success(), "the submit was answered");
    ensure!(
        std::fs::read_to_string(&marker)? == "control-plane.submit.after-commit",
        "the Control Plane did not stop at the commit"
    );
    let (gateway_token, operator_token) = services.stop().await?;

    let services =
        Services::start_with(&database, gateway_token, operator_token, None, None).await?;
    let mut connection = database::connect(&database).await?;
    let accepted: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_tasks WHERE tag_id='reviewer'")
            .fetch_one(&mut connection)
            .await?;
    assert_eq!(accepted, 1, "the change committed");
    assert_eq!(
        services.audit().await?,
        [
            entry(
                "operator:local",
                "tag.put",
                "Tag/reviewer",
                "succeeded",
                "OK"
            ),
            entry(
                "operator:local",
                "tag.message",
                "Tag/reviewer",
                "succeeded",
                "OK"
            ),
        ]
    );
    services.stop().await?;
    Ok(())
}

/// A join with a key the Control Plane does not know is not recorded, nor is a join refused before
/// its key is looked up; a join with a known key is recorded under `auth-key:NAME`, whether it
/// succeeds or is refused.
async fn worker_host_joins_are_recorded_under_their_auth_key(database: String) -> Result<()> {
    let services = Services::start(&database, None).await?;
    services
        .json(&[
            "tag",
            "put",
            "reviewer",
            "--instructions",
            "Review the change",
        ])
        .await?;
    let issued = services
        .json(&[
            "auth-key",
            "create",
            "review-key",
            "--role",
            "host",
            "--tag",
            "reviewer",
        ])
        .await?;
    let auth_key = issued["auth_key"].as_str().context("auth_key")?;
    let key_name = issued["name"].as_str().context("name")?;
    let mut enrollment = EnrollmentsClient::new(protocol::dial(services.public.clone()).await?);
    let mut join = async |key: &str, host: &str, operation: &str| {
        let mut request = authenticated_request(
            EnrollRequest {
                role: PrincipalRole::Host.into(),
                name: host.into(),
                operation_id: operation.into(),
                token_digest: Sha256::digest(format!("credential for {host} {operation}")).to_vec(),
            },
            key,
            None,
        )?;
        request.set_timeout(WAIT);
        anyhow::Ok(enrollment.enroll(request).await)
    };
    // Only an Auth Key enrolls; any other bearer is refused before anything is looked up.
    let unknown = join("unissued-test-key", "review-host", "unknown")
        .await?
        .unwrap_err();
    assert_eq!(unknown.code(), Code::Unauthenticated, "{unknown:?}");
    // The key is looked up before the request is checked, so an unknown caller cannot write
    // entries by sending invalid joins.
    let unissued = format!("stak_{}", "0".repeat(64));
    for _ in 0..3 {
        let invalid = join(&unissued, "", "invalid").await?.unwrap_err();
        assert_eq!(invalid.code(), Code::PermissionDenied, "{invalid:?}");
    }
    // A known key's invalid join is recorded under the key.
    let invalid = join(auth_key, "", "invalid").await?.unwrap_err();
    assert_eq!(invalid.code(), Code::InvalidArgument, "{invalid:?}");
    join(auth_key, "review-host", "join").await??;
    // A one-time key admits one enrollee; another may not use it.
    let refused = join(auth_key, "other-host", "other").await?.unwrap_err();
    assert_eq!(refused.code(), Code::PermissionDenied);
    // A reusable key that asks for a taken name enrolls NAME-2, and the entry names that host.
    let fleet = services
        .json(&[
            "auth-key",
            "create",
            "fleet-key",
            "--role",
            "host",
            "--reusable",
            "--tag",
            "reviewer",
        ])
        .await?;
    let fleet_key = fleet["auth_key"].as_str().context("auth_key")?;
    let suffixed = join(fleet_key, "review-host", "fleet-join")
        .await??
        .into_inner();
    assert_eq!(suffixed.name, "review-host-2");
    assert_eq!(suffixed.principal, "host:review-host-2");
    // A retried join returns the suffixed host, and its entry names that host too.
    let retried = join(fleet_key, "review-host", "fleet-join")
        .await??
        .into_inner();
    assert_eq!(retried.name, "review-host-2");

    let actor = format!("auth-key:{key_name}");
    let joins = services
        .audit()
        .await?
        .into_iter()
        .filter(|entry| entry[1] == "enrollment.join")
        .collect::<Vec<_>>();
    assert_eq!(joins.len(), 5, "{joins:?}");
    for joined in &joins[3..] {
        assert_eq!(
            *joined,
            entry(
                "auth-key:fleet-key",
                "enrollment.join",
                "WorkerHost/review-host-2",
                "succeeded",
                "OK"
            )
        );
    }
    assert_eq!(
        joins[0],
        entry(
            &actor,
            "enrollment.join",
            "Enrollment",
            "failed",
            "INVALID_ARGUMENT"
        )
    );
    assert_eq!(
        joins[1],
        entry(
            &actor,
            "enrollment.join",
            "WorkerHost/review-host",
            "succeeded",
            "OK"
        )
    );
    assert_eq!(
        joins[2],
        entry(
            &actor,
            "enrollment.join",
            "Enrollment",
            "failed",
            "PERMISSION_DENIED"
        )
    );
    services.stop().await?;
    Ok(())
}

/// `supertag connect` checks the token first, saves the Control Plane owner-only in the
/// CLI's store, and later commands use it by name.
async fn connect_saves_a_proven_token_for_later_commands(database: String) -> Result<()> {
    let services = Services::start(&database, None).await?;
    let home = tempfile::tempdir()?;
    let connect = |token: &str, name: &str, url: &str, replace: bool| {
        let mut command = binary(&["connect", url, "--name", name]);
        if replace {
            command.arg("--replace");
        }
        command
            .env("HOME", home.path())
            .env("SUPERTAG_OPERATOR_TOKEN", token);
        async move {
            let output = timeout(WAIT, command.output()).await??;
            anyhow::Ok((
                output.status.success(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
    };
    let store = if cfg!(target_os = "macos") {
        home.path()
            .join("Library/Application Support/supertag/gateways.json")
    } else {
        home.path().join(".config/supertag/gateways.json")
    };

    let (saved, stderr) = connect("not-the-token", "prod", &services.public, false).await?;
    ensure!(!saved, "a refused token was saved");
    ensure!(stderr.contains("refused the credential"), "{stderr}");
    ensure!(!store.exists(), "nothing is saved for a refused token");

    let token = services.operator_token.clone();
    let (saved, stderr) = connect(&token, "prod", &services.public, false).await?;
    ensure!(saved, "{stderr}");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&store)?.permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(store.parent().context("store directory")?)?
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["version"], 1);
    assert_eq!(profiles["gateways"][0]["name"], "prod");
    assert_eq!(profiles["gateways"][0]["url"], services.public.as_str());
    assert_eq!(profiles["gateways"][0]["token"], token.as_str());

    // A later command names the saved Control Plane and needs no token in its environment.
    let mut listed = binary(&["get", "tags", "--gateway", "prod"]);
    listed.env("HOME", home.path());
    let output = timeout(WAIT, listed.output()).await??;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let (saved, stderr) = connect(&token, "prod", &services.public, false).await?;
    ensure!(!saved && stderr.contains("--replace"), "{stderr}");
    // A profile saved with a private CA, as for an earlier generated certificate: replacing it
    // without one, as for a Control Plane behind a platform's public TLS, drops the CA file.
    let mut profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    profiles["gateways"][0]["server_ca_file"] = "/old/supertag-deploy-ca.pem".into();
    std::fs::write(&store, serde_json::to_vec(&profiles)?)?;
    let (saved, stderr) = connect(&token, "prod", &services.public, true).await?;
    ensure!(saved, "{stderr}");
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["gateways"].as_array().map(Vec::len), Some(1));
    assert!(
        profiles["gateways"][0].get("server_ca_file").is_none(),
        "{profiles}"
    );

    // `supertag disconnect` forgets it, and a second one says nothing is saved under that name.
    let disconnect = || {
        let mut command = binary(&["disconnect", "prod"]);
        command.env("HOME", home.path());
        async move {
            let output = timeout(WAIT, command.output()).await??;
            anyhow::Ok((
                output.status.success(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
    };
    let (removed, stderr) = disconnect().await?;
    ensure!(removed, "{stderr}");
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["gateways"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        std::fs::metadata(&store)?.permissions().mode() & 0o777,
        0o600
    );
    let (removed, stderr) = disconnect().await?;
    ensure!(
        !removed && stderr.contains("no Gateway is saved"),
        "{stderr}"
    );
    let (saved, stderr) = connect(&token, "prod", &services.public, false).await?;
    ensure!(saved, "{stderr}");
    // A URL that cannot be saved is refused before the token is sent anywhere.
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    for url in [
        format!("http://user:secret@127.0.0.1:{port}"),
        format!("http://127.0.0.1:{port}/#fragment"),
        format!("http://127.0.0.1:{port}/?query=1"),
    ] {
        let (saved, stderr) = connect(&token, "other", &url, false).await?;
        ensure!(
            !saved && stderr.contains("without credentials, query or fragment"),
            "{stderr}"
        );
    }
    let refused = listener.accept().map(|_| ()).unwrap_err();
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::WouldBlock,
        "the token was sent"
    );
    let (saved, stderr) = connect(&token, "prod", "http://127.0.0.2:1", true).await?;
    ensure!(!saved && stderr.contains("could not reach"), "{stderr}");
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["gateways"].as_array().map(Vec::len), Some(1));

    // --keep-credential points a saved Gateway at a new URL with the credential it has, reading
    // no secret: this command has no token in its environment and nothing on standard input.
    let repoint = |name: &str, url: &str| {
        let mut command = binary(&["connect", url, "--name", name, "--keep-credential"]);
        command.env("HOME", home.path());
        async move {
            let output = timeout(WAIT, command.output()).await??;
            anyhow::Ok((
                output.status.success(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
    };
    let mut moved: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    moved["gateways"][0]["url"] = "http://127.0.0.2:1".into();
    std::fs::write(&store, serde_json::to_vec(&moved)?)?;
    let (saved, _, stderr) = repoint("prod", "http://127.0.0.3:1").await?;
    ensure!(!saved && stderr.contains("could not reach"), "{stderr}");
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["gateways"][0]["url"], "http://127.0.0.2:1");
    let (saved, stdout, stderr) = repoint("prod", &services.public).await?;
    ensure!(saved, "{stderr}");
    ensure!(
        !stdout.contains(token.as_str()),
        "the credential was printed"
    );
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["gateways"].as_array().map(Vec::len), Some(1));
    assert_eq!(profiles["gateways"][0]["url"], services.public.as_str());
    assert_eq!(profiles["gateways"][0]["token"], token.as_str());
    let (saved, _, stderr) = repoint("missing", &services.public).await?;
    ensure!(
        !saved && stderr.contains("no Gateway is saved under \"missing\""),
        "{stderr}"
    );

    // In a terminal the token is read from a masked prompt: the terminal never shows it.
    let (terminal, input) = pseudo_terminal()?;
    let mut prompted = binary(&["connect", &services.public, "--name", "typed"]);
    prompted
        .env("HOME", home.path())
        .stdin(Stdio::from(input))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = prompted.spawn()?;
    let mut stderr = child.stderr.take().context("stderr")?;
    let mut prompt = Vec::new();
    timeout(WAIT, async {
        use tokio::io::AsyncReadExt;
        while !String::from_utf8_lossy(&prompt).contains("Operator token or Auth Key: ") {
            let mut byte = [0; 1];
            ensure!(stderr.read(&mut byte).await? == 1, "no prompt");
            prompt.push(byte[0]);
        }
        anyhow::Ok(())
    })
    .await??;
    // The prompt turns echo off before reading, so typing after it shows nothing.
    let mut writer = std::fs::File::from(terminal.try_clone()?);
    std::io::Write::write_all(&mut writer, format!("{token}\n").as_bytes())?;
    let status = timeout(WAIT, child.wait()).await??;
    ensure!(status.success(), "the prompted connect failed");
    let mut shown = Vec::new();
    let mut reader = std::fs::File::from(terminal);
    // SAFETY: sets O_NONBLOCK on a descriptor this test owns.
    unsafe {
        let fd = std::os::fd::AsRawFd::as_raw_fd(&reader);
        libc::fcntl(
            fd,
            libc::F_SETFL,
            libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK,
        );
    }
    let _ = std::io::Read::read_to_end(&mut reader, &mut shown);
    ensure!(
        !String::from_utf8_lossy(&shown).contains(&token),
        "the terminal echoed the token"
    );
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    assert_eq!(profiles["gateways"][1]["name"], "typed");
    assert_eq!(profiles["gateways"][1]["token"], token.as_str());

    // A User's invite key joins this device as client:NAME; only the enrolled credential is
    // saved, and the device reaches only the Tags the invitation allows.
    for tag in ["allowed", "hidden"] {
        services
            .json(&["tag", "put", tag, "--instructions", "Help"])
            .await?;
    }
    // Client Auth Keys are gone: people join with an invitation.
    let refused = timeout(
        WAIT,
        services
            .operator(&[
                "auth-key",
                "create",
                "laptops",
                "--role",
                "client",
                "--all-tags",
            ])
            .output(),
    )
    .await??;
    ensure!(!refused.status.success(), "a client Auth Key was created");
    let issued = services
        .json(&[
            "user",
            "invite",
            "alice",
            "--display-name",
            "Alice Ng",
            "--tag",
            "allowed",
        ])
        .await?;
    assert_eq!(issued["user"]["name"], "alice");
    assert_eq!(issued["invite_key_name"], "alice-invite-1");
    let key = issued["invite_key"]
        .as_str()
        .context("invite_key")?
        .to_owned();
    let mut join = binary(&[
        "connect",
        &services.public,
        "--name",
        "work",
        "--client-name",
        "alice-laptop",
    ]);
    join.env("HOME", home.path())
        .env("SUPERTAG_OPERATOR_TOKEN", &key);
    let joined = timeout(WAIT, join.output()).await??;
    ensure!(
        joined.status.success(),
        "{}",
        String::from_utf8_lossy(&joined.stderr)
    );
    let joined: Value = serde_json::from_slice(&joined.stdout)?;
    assert_eq!(joined["connected_as"], "client:alice-laptop");
    let profiles: Value = serde_json::from_slice(&std::fs::read(&store)?)?;
    let saved = profiles["gateways"]
        .as_array()
        .context("gateways")?
        .iter()
        .find(|entry| entry["name"] == "work")
        .context("work")?["token"]
        .as_str()
        .context("token")?
        .to_owned();
    ensure!(
        saved != key && saved.starts_with("stcr_"),
        "the Auth Key was saved"
    );
    let as_client = |args: &[&str]| {
        let mut command = binary(args);
        command.args(["--gateway", "work"]).env("HOME", home.path());
        command
    };
    let tags = timeout(WAIT, as_client(&["get", "tags"]).output()).await??;
    ensure!(
        tags.status.success(),
        "{}",
        String::from_utf8_lossy(&tags.stderr)
    );
    let tags: Value = serde_json::from_slice(&tags.stdout)?;
    let names: Vec<&str> = tags["tags"]
        .as_array()
        .context("tags")?
        .iter()
        .filter_map(|tag| tag["tag_id"].as_str())
        .collect();
    // Alice's own personal Tag, and the shared Tag her invitation lists.
    assert_eq!(names, ["alice", "allowed"]);
    for args in [
        &["tag", "put", "allowed", "--instructions", "Mine now"][..],
        &["get", "hosts"][..],
        &["get", "tag", "hidden"][..],
    ] {
        let refused = timeout(WAIT, as_client(args).output()).await??;
        ensure!(!refused.status.success(), "a client ran {args:?}");
    }
    // The directory. An operator names Alice the Sponsor of a shared Tag, and `get org` shows
    // who answers for each Tag: as text by default, and as one JSON object.
    let sponsored = services
        .json(&[
            "tag",
            "put",
            "allowed",
            "--instructions",
            "Help",
            "--sponsor",
            "alice",
        ])
        .await?;
    assert_eq!(sponsored["sponsor"], "alice");
    assert_eq!(
        services.json(&["get", "tag", "allowed"]).await?["sponsor"],
        "alice"
    );
    assert_eq!(
        services.json(&["get", "tag", "alice"]).await?["owner"],
        "alice"
    );
    let personal = timeout(
        WAIT,
        services
            .operator(&[
                "tag",
                "put",
                "alice",
                "--instructions",
                "Mine",
                "--sponsor",
                "alice",
            ])
            .output(),
    )
    .await??;
    ensure!(
        !personal.status.success()
            && String::from_utf8_lossy(&personal.stderr).contains("personal Tag"),
        "a personal Tag took a Sponsor: {}",
        String::from_utf8_lossy(&personal.stderr)
    );
    let chart = timeout(WAIT, services.operator(&["get", "org"]).output()).await??;
    ensure!(
        chart.status.success(),
        "{}",
        String::from_utf8_lossy(&chart.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&chart.stdout),
        "Operators\n  alice (Alice Ng)\n    alice: personal Tag\n    allowed: sponsored\n  hidden: no Sponsor\n"
    );
    let org = services.json(&["get", "org", "--output", "json"]).await?;
    assert_eq!(
        org,
        serde_json::json!({
            "operators": {"tags": [
                {"tag_id": "hidden", "name": "hidden", "roles": [], "personal": false, "sponsor": null, "sponsor_source": null, "sponsor_team": null, "home_team": null, "lead": false},
            ]},
            "users": [{
                "name": "alice",
                "display_name": "Alice Ng",
                "personal_tags": [
                    {"tag_id": "alice", "name": "alice", "roles": [], "personal": true, "sponsor": "alice", "sponsor_source": "owner", "sponsor_team": null, "home_team": null, "lead": false},
                ],
                "sponsored_tags": [
                    {"tag_id": "allowed", "name": "allowed", "roles": [], "personal": false, "sponsor": "alice", "sponsor_source": "named", "sponsor_team": null, "home_team": null, "lead": false},
                ],
            }],
            "teams": [],
            "truncated": false,
        })
    );
    // Alice's own device reads the directory too, cut to what she may see.
    let hers = timeout(
        WAIT,
        as_client(&["get", "orgs", "--output", "json"]).output(),
    )
    .await??;
    ensure!(
        hers.status.success(),
        "{}",
        String::from_utf8_lossy(&hers.stderr)
    );
    let hers: Value = serde_json::from_slice(&hers.stdout)?;
    assert_eq!(hers["operators"]["tags"], serde_json::json!([]));
    assert_eq!(hers["users"], org["users"]);
    // `none` removes the Sponsor again.
    let cleared = services
        .json(&[
            "tag",
            "put",
            "allowed",
            "--instructions",
            "Help",
            "--sponsor",
            "none",
        ])
        .await?;
    assert_eq!(cleared["sponsor"], Value::Null);
    // Teams as a tree. Alice leads Engineering, a Team of people; Platform sits under it and is
    // led by one of its member Tags, so its Tags answer to Alice, the nearest person above.
    let engineering = services
        .json(&[
            "team",
            "create",
            "eng",
            "--name",
            "Engineering",
            "--lead",
            "user:alice",
            "--member-user",
            "alice",
        ])
        .await?;
    assert_eq!(engineering["lead"], "user:alice");
    assert_eq!(engineering["member_users"], serde_json::json!(["alice"]));
    assert_eq!(engineering["member_tag_ids"], serde_json::json!([]));
    assert_eq!(engineering["parent"], Value::Null);
    let platform = services
        .json(&[
            "team",
            "create",
            "platform",
            "--name",
            "Platform",
            "--parent",
            "Engineering",
            "--lead",
            "tag:allowed",
            "--member",
            "allowed",
            "--member",
            "hidden",
        ])
        .await?;
    assert_eq!(platform["parent"], "eng");
    assert_eq!(platform["lead"], "tag:allowed");
    assert_eq!(
        services.json(&["get", "tag", "hidden"]).await?["home_team"],
        "platform"
    );
    let chart = timeout(WAIT, services.operator(&["get", "org"]).output()).await??;
    ensure!(
        chart.status.success(),
        "{}",
        String::from_utf8_lossy(&chart.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&chart.stdout),
        "Operators\n  \
         alice (Alice Ng)\n    \
         alice: personal Tag\n    \
         allowed: sponsored as lead of eng\n    \
         hidden: sponsored as lead of eng\n\
         \nTeams\n  \
         Engineering (eng): lead alice; Users alice\n    \
         Platform (platform): lead Tag allowed\n      \
         allowed: Sponsor alice (lead of eng); leads the Team\n      \
         hidden: Sponsor alice (lead of eng)\n"
    );
    let org = services.json(&["get", "org", "--output", "json"]).await?;
    let member = |tag: &str| {
        serde_json::json!({
            "tag_id": tag, "name": tag, "roles": [], "personal": false, "sponsor": "alice",
            "sponsor_source": "team_lead", "sponsor_team": "eng", "home_team": "platform",
            "lead": false,
        })
    };
    assert_eq!(org["operators"]["tags"], serde_json::json!([]));
    assert_eq!(
        org["users"][0]["sponsored_tags"],
        serde_json::json!([member("allowed"), member("hidden")])
    );
    assert_eq!(
        org["teams"],
        serde_json::json!([{
            "team_id": "eng",
            "name": "Engineering",
            "parent": null,
            "lead": "user:alice",
            "member_users": ["alice"],
            "members": [],
            // Neither Team is halted, nor stopped by a halted Team above it.
            "halted_at_ms": null,
            "stopped_by": null,
            "teams": [{
                "team_id": "platform",
                "name": "Platform",
                "parent": "eng",
                "lead": "tag:allowed",
                "member_users": [],
                "members": [member("allowed"), member("hidden")],
                "halted_at_ms": null,
                "stopped_by": null,
                "teams": [],
            }],
        }])
    );
    // Alice's own read holds the Team she leads and the Tags she answers for through it.
    let hers = timeout(
        WAIT,
        as_client(&["get", "org", "--output", "json"]).output(),
    )
    .await??;
    ensure!(
        hers.status.success(),
        "{}",
        String::from_utf8_lossy(&hers.stderr)
    );
    let hers: Value = serde_json::from_slice(&hers.stdout)?;
    assert_eq!(hers["teams"][0]["team_id"], "eng");
    assert_eq!(hers["users"][0]["sponsored_tags"][1]["tag_id"], "hidden");
    // A move that would put a Team under itself is refused, and so is deleting a Team with
    // Teams under it. `none` moves a Team to the top and removes a lead.
    for (args, reason) in [
        (
            &["team", "update", "eng", "--parent", "platform"][..],
            "is under Team eng",
        ),
        (&["delete", "team", "eng"][..], "has Teams under it"),
    ] {
        let refused = timeout(WAIT, services.operator(args).output()).await??;
        ensure!(
            !refused.status.success() && String::from_utf8_lossy(&refused.stderr).contains(reason),
            "{args:?}: {}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
    let top = services
        .json(&[
            "team", "update", "platform", "--parent", "none", "--lead", "none",
        ])
        .await?;
    assert_eq!(top["parent"], Value::Null);
    assert_eq!(top["lead"], Value::Null);
    // A Tag in several Teams names its home Team, and `none` removes the name.
    services
        .json(&["team", "update", "eng", "--member", "hidden"])
        .await?;
    assert_eq!(
        services.json(&["get", "tag", "hidden"]).await?["home_team"],
        Value::Null
    );
    let homed = services
        .json(&[
            "tag",
            "put",
            "hidden",
            "--instructions",
            "Help",
            "--home-team",
            "Engineering",
        ])
        .await?;
    assert_eq!(homed["home_team"], "eng");
    let unnamed = services
        .json(&[
            "tag",
            "put",
            "hidden",
            "--instructions",
            "Help",
            "--home-team",
            "none",
        ])
        .await?;
    assert_eq!(unnamed["home_team"], Value::Null);
    for team in ["platform", "eng"] {
        services.json(&["delete", "team", team]).await?;
    }
    // The same key joins Alice's second device, and her conversation follows her there: a
    // message sent from the laptop is her work on the desktop too.
    let desktop_home = tempfile::tempdir()?;
    let mut again = binary(&[
        "connect",
        &services.public,
        "--name",
        "work",
        "--client-name",
        "alice-desktop",
    ]);
    again
        .env("HOME", desktop_home.path())
        .env("SUPERTAG_OPERATOR_TOKEN", &key);
    let again = timeout(WAIT, again.output()).await??;
    ensure!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    let sent = timeout(
        WAIT,
        as_client(&["message", "allowed", "--no-wait", "Hello from the laptop"]).output(),
    )
    .await??;
    ensure!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let mut from_desktop = binary(&["get", "tasks", "--tag", "allowed", "--gateway", "work"]);
    from_desktop.env("HOME", desktop_home.path());
    let seen = timeout(WAIT, from_desktop.output()).await??;
    ensure!(
        seen.status.success(),
        "{}",
        String::from_utf8_lossy(&seen.stderr)
    );
    let turns = |output: &[u8]| -> Result<Vec<String>> {
        let page: Value = serde_json::from_slice(output)?;
        Ok(page["tasks"]
            .as_array()
            .context("tasks")?
            .iter()
            .filter_map(|task| task["task_id"].as_str().map(str::to_owned))
            .collect())
    };
    let on_laptop = timeout(
        WAIT,
        as_client(&["get", "tasks", "--tag", "allowed"]).output(),
    )
    .await??;
    let on_laptop = turns(&on_laptop.stdout)?;
    assert_eq!(on_laptop.len(), 1, "the laptop's turn");
    assert_eq!(turns(&seen.stdout)?, on_laptop);
    // Enrollment and the client's own calls are recorded under their full principals.
    let audit = services.audit().await?;
    assert!(
        audit.contains(&entry(
            "auth-key:alice-invite-1",
            "enrollment.join",
            "Client/alice-laptop",
            "succeeded",
            "OK"
        )),
        "{audit:?}"
    );
    services.stop().await?;
    Ok(())
}

/// A pseudo-terminal: the controlling side the test types into, and the terminal a child reads.
fn pseudo_terminal() -> Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::FromRawFd;
    let (mut controller, mut terminal) = (0, 0);
    // SAFETY: openpty writes two new descriptors that this function then owns.
    let opened = unsafe {
        libc::openpty(
            &mut controller,
            &mut terminal,
            std::ptr::null_mut(),
            // Mutable on macOS and const on Linux; a null mutable pointer suits both.
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    ensure!(opened == 0, "openpty failed");
    // SAFETY: both descriptors were just opened and are owned by nothing else.
    Ok(unsafe {
        (
            std::os::fd::OwnedFd::from_raw_fd(controller),
            std::os::fd::OwnedFd::from_raw_fd(terminal),
        )
    })
}
