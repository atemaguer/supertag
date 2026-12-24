mod auth;
mod catalog;
mod host;
mod http;
pub(crate) mod messaging;
mod oauth;
mod stdio;
mod workspace;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use supertag_protocol::{
    MAX_MESSAGE_BYTES, mcp,
    v2::{HarnessMcpTool, McpResourceRule, PolicyPermission, Run},
};
use tokio::time::{self, Instant};
use tokio::{sync::Mutex, task::JoinSet};
use tokio_util::sync::CancellationToken;
use tonic::Status;

use crate::worklet::journal::Processes;

pub(crate) use catalog::McpSource;
pub use catalog::{McpCatalog, McpCatalogEntry};
pub(crate) use host::{HostMcp, HostServers, McpRequest};
pub use oauth::{
    LoginOptions as McpLoginOptions, McpLogin, McpLoginState, McpLoginStore, login_command,
    run_login as run_mcp_login,
};
pub use workspace::VARIABLE_PREFIX;
pub(crate) use workspace::{WorkspaceMcp, host_variable as workspace_mcp_variable};

const SCHEMA_BYTES: usize = 16 * 1024;
const DISCOVERY_PAGES: usize = 16;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) enum Failure {
    Denied,
    InvalidArguments,
    InvalidResponse,
    ResponseTooLarge,
    Unavailable,
    UnconfirmedCall,
    Cancelled,
}

impl From<Failure> for Status {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Denied => {
                Self::permission_denied("MCP tool or resource is outside accepted Run permissions")
            }
            Failure::InvalidArguments => Self::invalid_argument("invalid MCP tool arguments"),
            Failure::InvalidResponse => {
                Self::data_loss("MCP provider returned an unverifiable response")
            }
            Failure::ResponseTooLarge => {
                Self::resource_exhausted("MCP provider response exceeds its limit")
            }
            Failure::Unavailable => Self::unavailable("MCP provider did not confirm the request"),
            Failure::UnconfirmedCall => {
                Self::failed_precondition("a prior MCP call is unconfirmed; this call was not sent")
            }
            Failure::Cancelled => Self::cancelled("MCP execution authority ended"),
        }
    }
}

pub(crate) struct AttemptMcp {
    servers: BTreeMap<String, AttemptServer>,
    secrets: Vec<String>,
}

/// One server's connection: HTTP, or a stdio process the Worker Host launched.
enum Session {
    Http(Box<http::Session>),
    Stdio(Box<stdio::Session>),
}

/// The Worker Host's private provider connection to a remote Workspace's staged sandbox.
pub(crate) struct SandboxConnection {
    pub(crate) channel: tonic::transport::Channel,
    pub(crate) token: String,
}

impl Session {
    fn open(
        client: &reqwest::Client,
        (name, server): (&str, &catalog::Server),
        logins: Option<&McpLoginStore>,
        sandbox: Option<&SandboxConnection>,
        processes: Option<&Processes>,
    ) -> Result<Self, Failure> {
        Ok(match &server.transport {
            catalog::Transport::Http(http) => Self::Http(Box::new(http::Session::new(
                client.clone(),
                http.clone(),
                logins,
            ))),
            catalog::Transport::Stdio(stdio) if stdio.sandboxed => {
                // A sandboxed server never receives a Worker Host variable.
                if !stdio.env.is_empty() || !stdio.env_files.is_empty() || stdio.cwd.is_some() {
                    return Err(Failure::Denied);
                }
                Self::Stdio(Box::new(stdio::Session::start_sandbox(
                    sandbox.ok_or(Failure::Unavailable)?,
                    name,
                    &stdio.command,
                )?))
            }
            catalog::Transport::Stdio(stdio) => {
                Self::Stdio(Box::new(stdio::Session::start(stdio, processes)?))
            }
        })
    }

    async fn initialize(&self) -> Result<(), Failure> {
        match self {
            Self::Http(session) => session.initialize().await,
            Self::Stdio(session) => session.initialize().await,
        }
    }

    async fn rpc(&self, method: &str, params: Value) -> Result<Value, Failure> {
        match self {
            Self::Http(session) => session.rpc(method, params).await,
            Self::Stdio(session) => session.rpc(method, params).await,
        }
    }

    /// Credentials this connection learned: an HTTP session ID, OAuth access tokens and minted
    /// credentials, or the values of a stdio server's credential files.
    fn credentials(&self) -> Vec<String> {
        match self {
            Self::Http(session) => session.credentials(),
            Self::Stdio(session) => session.secrets.clone(),
        }
    }

    async fn close(&self) {
        match self {
            Self::Http(session) => session.close().await,
            Self::Stdio(session) => session.close().await,
        }
    }

    /// Completes once the connection can carry no further request.
    async fn failed(&self) {
        match self {
            Self::Http(session) => session.failed().await,
            Self::Stdio(session) => session.failed().await,
        }
    }

    fn is_failed(&self) -> bool {
        match self {
            Self::Http(session) => session.is_failed(),
            Self::Stdio(session) => session.is_failed(),
        }
    }

    /// Completes each time the server's tool list may have changed.
    async fn changed(&self) {
        match self {
            Self::Http(session) => session.changed().await,
            Self::Stdio(session) => session.changed().await,
        }
    }
}

/// How an Attempt reaches one of its servers.
enum Connection {
    /// A Workspace server, which this Attempt opened and closes.
    Own(Arc<Session>),
    /// A host catalog server, which the Worklet keeps running for every Attempt on the host.
    Host(Arc<dyn HostServers>),
    /// The Worker's own messaging tools, which its harness bridge answers.
    Messaging,
}

struct AttemptServer {
    connection: Connection,
    /// Held for each call, so one runs at a time; set once a call of this Attempt went
    /// unconfirmed, after which the Attempt sends the server no other.
    unconfirmed: Mutex<bool>,
    resources: BTreeMap<String, Vec<McpResourceRule>>,
    tools: BTreeMap<String, HarnessMcpTool>,
    provider_binding: String,
}

pub(crate) struct AdmittedCall {
    pub(crate) provider_binding: String,
    pub(crate) tool_schema_sha256: String,
    pub(crate) requires_approval: bool,
}

/// Where an Attempt's servers come from besides the host catalog's configuration.
pub(crate) struct Sources<'a> {
    /// The Workspace servers this Attempt resolved and recorded with the Control Plane.
    pub(crate) workspace: Option<&'a WorkspaceMcp>,
    /// The sandbox a remote Workspace's stdio servers run in.
    pub(crate) sandbox: Option<&'a SandboxConnection>,
    /// The host catalog servers the Worklet keeps running.
    pub(crate) host: Option<&'a Arc<dyn HostServers>>,
}

impl AttemptMcp {
    /// The resolved credentials of this Attempt's servers, which no text may carry upstream.
    pub(crate) fn secrets(&self) -> &[String] {
        &self.secrets
    }

    /// Prepares each granted server. A Workspace server, which this Attempt already recorded
    /// with the Control Plane, is opened here and closed with the Attempt. A host catalog
    /// server already runs: the Attempt takes the tool list its Worklet holds and keeps only
    /// the tools its own grants cover.
    pub(crate) async fn prepare(
        catalog: &McpCatalog,
        sources: Sources<'_>,
        run: &Run,
        processes: &Processes,
        cancel: &CancellationToken,
    ) -> Result<Option<Self>, Status> {
        let Sources {
            workspace,
            sandbox,
            host,
        } = sources;
        let names = mcp::grants(run)
            .map(|(_, permission)| mcp::parse_action(&permission.action).map(|(server, _)| server))
            .collect::<Option<BTreeSet<_>>>()
            .ok_or(Failure::Denied)?;
        if names.is_empty() {
            return Ok(None);
        }
        let workspace_names = mcp::workspace_servers(run);
        let mut attempt = Self {
            servers: BTreeMap::new(),
            secrets: catalog
                .secrets
                .iter()
                .chain(workspace.iter().flat_map(|workspace| &workspace.secrets))
                .cloned()
                .collect(),
        };
        // Only a Workspace HTTP server needs a client of this Attempt's own.
        let mut client = None;
        let discovery_deadline = Instant::now() + DISCOVERY_TIMEOUT;
        let mut bytes = 0usize;
        let mut count = 0usize;
        for name in names {
            let own = workspace_names.contains(name);
            if !own && messaging::provided(name, catalog, run) {
                let discovered = discover(
                    Pages::Held([messaging::tools()].iter()),
                    &|| vec![],
                    run,
                    (name, &BTreeMap::new()),
                    &attempt.secrets,
                )
                .await;
                let tools = match discovered {
                    Ok(tools) => tools,
                    Err(failure) => {
                        attempt.close().await;
                        return Err(failure.into());
                    }
                };
                attempt.servers.insert(
                    name.into(),
                    AttemptServer {
                        connection: Connection::Messaging,
                        unconfirmed: Mutex::new(false),
                        resources: BTreeMap::new(),
                        tools,
                        provider_binding: mcp::messaging_capability()
                            .provider_binding
                            .unwrap_or_default(),
                    },
                );
                continue;
            }
            let config = if own {
                workspace
                    .and_then(|workspace| workspace.servers.get(name))
                    .filter(|config| {
                        workspace.is_some_and(|workspace| {
                            workspace.record.servers.contains(&config.capability)
                        })
                    })
            } else {
                catalog.servers.get(name).filter(|config| {
                    run.attempt_execution
                        .as_ref()
                        .is_some_and(|execution| execution.mcp_servers.contains(&config.capability))
                })
            };
            let Some(config) = config else {
                attempt.close().await;
                return Err(Failure::Denied.into());
            };
            let provider_binding = config
                .capability
                .provider_binding
                .clone()
                .expect("verified provider binding");
            let (connection, credentials, tools) = if own {
                let opened = match &client {
                    Some(client) => Ok(client),
                    None => http::client().map(|built| &*client.insert(built)),
                }
                .and_then(|client| {
                    Session::open(
                        client,
                        (name, config),
                        catalog.logins.as_ref(),
                        sandbox,
                        Some(processes),
                    )
                });
                let session = match opened {
                    Ok(session) => session,
                    Err(failure) => {
                        attempt.close().await;
                        return Err(failure.into());
                    }
                };
                let credentials = || session.credentials();
                let discovery = async {
                    session.initialize().await?;
                    let pages = Pages::Live(&session);
                    discover(
                        pages,
                        &credentials,
                        run,
                        (name, &config.resources),
                        &attempt.secrets,
                    )
                    .await
                };
                let tools = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(Failure::Cancelled),
                    result = time::timeout_at(discovery_deadline, discovery) => result.unwrap_or(Err(Failure::Unavailable)),
                };
                let credentials = session.credentials();
                if tools.is_err() {
                    session.close().await;
                }
                (Connection::Own(Arc::new(session)), credentials, tools)
            } else {
                let opening = async {
                    let host = host.ok_or(Failure::Unavailable)?;
                    Ok((host, host.open(name).await?))
                };
                let opened = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(Failure::Cancelled),
                    result = time::timeout_at(discovery_deadline, opening) => result.unwrap_or(Err(Failure::Unavailable)),
                };
                let (host, opened) = match opened {
                    // The Worklet runs the server this Run's execution was accepted for.
                    Ok((_, opened)) if opened.provider_binding != provider_binding => {
                        attempt.close().await;
                        return Err(Failure::Denied.into());
                    }
                    Ok(opened) => opened,
                    Err(failure) => {
                        attempt.close().await;
                        return Err(failure.into());
                    }
                };
                let tools = {
                    let credentials = || opened.credentials.clone();
                    let pages = Pages::Held(opened.pages.iter());
                    discover(
                        pages,
                        &credentials,
                        run,
                        (name, &config.resources),
                        &attempt.secrets,
                    )
                    .await
                };
                (Connection::Host(host.clone()), opened.credentials, tools)
            };
            attempt.secrets.extend(credentials);
            let tools = match tools {
                Ok(tools) => tools,
                Err(failure) => {
                    attempt.close().await;
                    return Err(failure.into());
                }
            };
            bytes += tools
                .values()
                .map(|tool| {
                    tool.server.len()
                        + tool.name.len()
                        + tool.description.len()
                        + tool.input_schema_json.len()
                        + 32
                })
                .sum::<usize>();
            count += tools.len();
            attempt.servers.insert(
                name.into(),
                AttemptServer {
                    connection,
                    unconfirmed: Mutex::new(false),
                    resources: config.resources.clone(),
                    tools,
                    provider_binding,
                },
            );
            if bytes > MAX_MESSAGE_BYTES / 2 || count > mcp::MAX_TOOLS {
                attempt.close().await;
                return Err(Failure::ResponseTooLarge.into());
            }
        }
        // A later server's session credential must also be absent from all catalog output.
        if attempt.list().iter().any(|tool| {
            contains_secret(&tool.description, &attempt.secrets)
                || contains_secret(&tool.input_schema_json, &attempt.secrets)
                || contains_secret(&tool.name, &attempt.secrets)
                || contains_secret(&tool.server, &attempt.secrets)
        }) {
            attempt.close().await;
            return Err(Failure::InvalidResponse.into());
        }
        Ok(Some(attempt))
    }

    pub(crate) fn list(&self) -> Vec<HarnessMcpTool> {
        self.servers
            .values()
            .flat_map(|server| server.tools.values().cloned())
            .collect()
    }

    pub(crate) fn authorize(
        &self,
        run: &Run,
        server: &str,
        tool: &str,
        arguments: &str,
    ) -> Result<AdmittedCall, Status> {
        let server_config = self.servers.get(server).ok_or(Failure::Denied)?;
        let discovered = server_config.tools.get(tool).ok_or(Failure::Denied)?;
        if arguments.len() > mcp::MAX_ARGUMENT_BYTES {
            return Err(Failure::InvalidArguments.into());
        }
        // Only the parsed object reaches the provider, so it sees exactly the arguments checked here.
        let parsed: Value =
            serde_json::from_str(arguments).map_err(|_| Failure::InvalidArguments)?;
        if !parsed.is_object() || has_secret(&parsed, &self.secrets) {
            return Err(Failure::InvalidArguments.into());
        }
        let mapping = server_config
            .resources
            .get(tool)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let authority =
            mcp::authorize(run, server, tool, mapping, &parsed).map_err(|_| Failure::Denied)?;
        Ok(AdmittedCall {
            provider_binding: server_config.provider_binding.clone(),
            tool_schema_sha256: format!(
                "{:x}",
                Sha256::digest(discovered.input_schema_json.as_bytes())
            ),
            requires_approval: !authority.gates.is_empty(),
        })
    }

    pub(crate) async fn call(
        &self,
        server: &str,
        tool: &str,
        arguments: Value,
    ) -> Result<String, Status> {
        let name = server;
        let server = self.servers.get(server).ok_or(Failure::Denied)?;
        let mut unconfirmed = server.unconfirmed.lock().await;
        if *unconfirmed {
            return Err(Failure::UnconfirmedCall.into());
        }
        *unconfirmed = true;
        let result = match &server.connection {
            Connection::Own(session) => {
                let result = session
                    .rpc("tools/call", json!({"name":tool, "arguments":arguments}))
                    .await?;
                // A refreshed OAuth access token is as private as the catalog's own credentials.
                sanitized(&result, &[&self.secrets, &session.credentials()])?
            }
            // The Worklet withholds a result that carries the shared server's credentials.
            // The bridge answers these before they reach a provider.
            Connection::Messaging => return Err(Failure::Denied.into()),
            Connection::Host(host) => {
                let result = host.call(name, tool, arguments).await?;
                if has_secret(&result, &self.secrets) {
                    return Err(Failure::InvalidResponse.into());
                }
                result
            }
        };
        *unconfirmed = false;
        Ok(result.to_string())
    }

    /// Whether the Worker itself answers the server's calls.
    pub(crate) fn answers_messaging(&self, server: &str) -> bool {
        self.servers
            .get(server)
            .is_some_and(|server| matches!(server.connection, Connection::Messaging))
    }

    /// Closes the servers this Attempt opened. Host catalog servers keep running.
    pub(crate) async fn close(&self) {
        let mut closing = JoinSet::new();
        for server in self.servers.values() {
            let Connection::Own(session) = &server.connection else {
                continue;
            };
            let session = session.clone();
            closing.spawn(async move {
                // A stdio server gets its grace period before SIGKILL.
                let _ = tokio::time::timeout(Duration::from_secs(5), session.close()).await;
            });
        }
        while closing.join_next().await.is_some() {}
    }
}

/// What a `tools/call` result may carry to a Run: its content, error flag, and structured
/// content. An upstream server can reflect a header or session ID, so decoded strings are
/// checked as well as raw JSON, and the whole result is withheld rather than altered when it
/// carries one of `secrets`.
fn sanitized(result: &Value, secrets: &[&[String]]) -> Result<Value, Failure> {
    let content = result
        .get("content")
        .and_then(Value::as_array)
        .ok_or(Failure::InvalidResponse)?;
    if result
        .get("isError")
        .is_some_and(|value| !value.is_boolean())
        || result
            .get("structuredContent")
            .is_some_and(|value| !value.is_object())
    {
        return Err(Failure::InvalidResponse);
    }
    let mut sanitized = json!({"content":content});
    if let Some(value) = result.get("isError") {
        sanitized["isError"] = value.clone();
    }
    if let Some(value) = result.get("structuredContent") {
        sanitized["structuredContent"] = value.clone();
    }
    if secrets
        .iter()
        .any(|secrets| has_secret(&sanitized, secrets))
    {
        return Err(Failure::InvalidResponse);
    }
    Ok(sanitized)
}

fn matches<'a>(
    run: &'a Run,
    server: &str,
    tool: &str,
) -> impl Iterator<Item = &'a PolicyPermission> {
    mcp::grants(run).filter_map(move |(_, grant)| {
        let (name, pattern) = mcp::parse_action(&grant.action)?;
        (name == server && mcp::tool_matches(pattern, tool)).then_some(grant)
    })
}

/// The pages of a server's `tools/list`: asked of the server, or the pages the Worklet holds
/// for a host catalog server it keeps running.
enum Pages<'a> {
    Live(&'a Session),
    Held(std::slice::Iter<'a, Value>),
}

impl Pages<'_> {
    async fn next(&mut self, cursor: Option<String>) -> Result<Value, Failure> {
        match self {
            Self::Live(session) => {
                session
                    .rpc(
                        "tools/list",
                        cursor.map_or_else(|| json!({}), |cursor| json!({"cursor": cursor})),
                    )
                    .await
            }
            // The Worklet followed the same cursors, so a page it does not hold never came.
            Self::Held(pages) => pages.next().cloned().ok_or(Failure::Unavailable),
        }
    }
}

/// Lists every page of a server's tools, following its cursors as [`discover`] reads them.
async fn list_pages(session: &Session) -> Result<Vec<Value>, Failure> {
    let mut pages = Vec::new();
    let mut cursor = None;
    let mut cursors = BTreeSet::new();
    while pages.len() < DISCOVERY_PAGES {
        let page = Pages::Live(session).next(cursor).await?;
        let next = next_cursor(&page, &mut cursors);
        pages.push(page);
        match next {
            Ok(Some(next)) => cursor = Some(next),
            // The last page, or a cursor each Attempt refuses when it reads this page.
            Ok(None) | Err(_) => break,
        }
    }
    Ok(pages)
}

/// The cursor of the page after `page`, which must be new, or `None` on the last page.
fn next_cursor(page: &Value, seen: &mut BTreeSet<String>) -> Result<Option<String>, Failure> {
    let Some(next) = page.get("nextCursor") else {
        return Ok(None);
    };
    let next = next
        .as_str()
        .filter(|cursor| !cursor.is_empty() && cursor.len() <= 1024)
        .ok_or(Failure::InvalidResponse)?;
    if !seen.insert(next.to_owned()) {
        return Err(Failure::InvalidResponse);
    }
    Ok(Some(next.to_owned()))
}

/// The tools of server `name` that `run`'s grants cover, from `pages`. `credentials` are the
/// connection's own, which no definition may carry.
async fn discover(
    mut pages: Pages<'_>,
    credentials: &dyn Fn() -> Vec<String>,
    run: &Run,
    (name, resources): (&str, &BTreeMap<String, Vec<McpResourceRule>>),
    secrets: &[String],
) -> Result<BTreeMap<String, HarnessMcpTool>, Failure> {
    let mut tools = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut cursor = None;
    let mut cursors = BTreeSet::new();
    for _ in 0..DISCOVERY_PAGES {
        let page = pages.next(cursor).await?;
        let definitions = page
            .get("tools")
            .and_then(Value::as_array)
            .ok_or(Failure::InvalidResponse)?;
        for definition in definitions {
            let name_of_tool = definition
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| mcp::tool_name(name))
                .ok_or(Failure::InvalidResponse)?;
            if !names.insert(name_of_tool.to_owned()) || names.len() > 1024 {
                return Err(Failure::InvalidResponse);
            }
            if !matches(run, name, name_of_tool)
                .any(|grant| grant.resource.is_empty() || resources.contains_key(name_of_tool))
            {
                continue;
            }
            let schema = definition
                .get("inputSchema")
                .filter(|schema| schema.get("type").and_then(Value::as_str) == Some("object"))
                .ok_or(Failure::InvalidResponse)?;
            let description = definition
                .get("description")
                .map_or(Some(""), Value::as_str)
                .ok_or(Failure::InvalidResponse)?;
            let input_schema_json = schema.to_string();
            if input_schema_json.len() > SCHEMA_BYTES || description.len() > 2048 {
                return Err(Failure::ResponseTooLarge);
            }
            if has_secret(definition, secrets) || has_secret(definition, &credentials()) {
                return Err(Failure::InvalidResponse);
            }
            tools.insert(
                name_of_tool.to_owned(),
                HarnessMcpTool {
                    server: name.into(),
                    name: name_of_tool.into(),
                    description: description.into(),
                    input_schema_json,
                },
            );
        }
        match next_cursor(&page, &mut cursors)? {
            Some(next) => cursor = Some(next),
            None => return Ok(tools),
        }
    }
    Err(Failure::ResponseTooLarge)
}

fn contains_secret(value: &str, secrets: &[String]) -> bool {
    secrets.iter().any(|secret| value.contains(secret))
}

fn has_secret(value: &Value, secrets: &[String]) -> bool {
    match value {
        Value::String(value) => contains_secret(value, secrets),
        Value::Array(entries) => entries.iter().any(|value| has_secret(value, secrets)),
        Value::Object(entries) => entries
            .iter()
            .any(|(key, value)| contains_secret(key, secrets) || has_secret(value, secrets)),
        _ => false,
    }
}

/// A raw loopback HTTP server for tests: answers each request with the next canned response
/// and reports every request as `METHOD PATH`, its headers, and its body.
/// Starts one sandboxed stdio server, lists its tools, calls the first, and closes it.
#[cfg(test)]
pub(crate) async fn sandbox_round_trip(
    connection: &SandboxConnection,
    name: &str,
    command: &[String],
) -> Result<Vec<String>, Status> {
    let session = stdio::Session::start_sandbox(connection, name, command)?;
    session.initialize().await?;
    let listed = session.rpc("tools/list", json!({})).await?;
    let tool = listed["tools"][0]["name"]
        .as_str()
        .ok_or(Failure::InvalidResponse)?
        .to_owned();
    let called = session
        .rpc("tools/call", json!({"name": tool, "arguments": {}}))
        .await?;
    let text = called["content"][0]["text"]
        .as_str()
        .ok_or(Failure::InvalidResponse)?
        .to_owned();
    session.close().await;
    Ok(vec![tool, text])
}

#[cfg(test)]
pub(super) mod test_http {
    use std::net::SocketAddr;

    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
        task::JoinHandle,
    };

    pub(crate) struct Request {
        pub(crate) line: String,
        pub(crate) headers: Vec<String>,
        pub(crate) body: String,
    }

    pub(crate) async fn serve(
        responses: Vec<(u16, &'static str, String)>,
    ) -> (SocketAddr, JoinHandle<Vec<Request>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        (address, serve_on(listener, responses))
    }

    /// Answers one connection per response, in order, on `listener`.
    pub(crate) fn serve_on(
        listener: TcpListener,
        responses: Vec<(u16, &'static str, String)>,
    ) -> JoinHandle<Vec<Request>> {
        tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, content_type, body) in responses {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let mut headers = Vec::new();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    stream.read_line(&mut header).await.unwrap();
                    if header == "\r\n" {
                        break;
                    }
                    let lower = header.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    headers.push(lower.trim().to_owned());
                }
                let mut request_body = vec![0u8; length];
                stream.read_exact(&mut request_body).await.unwrap();
                requests.push(Request {
                    line: line.trim().to_owned(),
                    headers,
                    body: String::from_utf8(request_body).unwrap(),
                });
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
            requests
        })
    }
}
