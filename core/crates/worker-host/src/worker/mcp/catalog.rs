use std::{
    collections::{BTreeMap, BTreeSet},
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

use super::{
    auth::{self, AuthConfig, ClientCredentialsConfig, GithubAppConfig, MintedAuth, OAuthConfig},
    oauth::McpLoginStore,
};
use prost::Message;
use reqwest::{
    Url,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use supertag_protocol::{
    mcp,
    v2::{
        HarnessExecutionProfile, McpResourceBinding, McpResourceComponent, McpResourceCondition,
        McpResourceRule, McpServerCapability,
    },
};

const CATALOG_BYTES: u64 = 128 * 1024;

#[derive(Clone, Default)]
pub struct McpCatalog {
    pub(super) servers: BTreeMap<String, Server>,
    pub(super) secrets: Vec<String>,
    pub(super) logins: Option<McpLoginStore>,
    /// What the catalog was read from, which the Worklet hands each Worker it starts.
    source: Option<std::sync::Arc<McpSource>>,
    /// Each server left out because it failed its checks, with why.
    skipped: Vec<SkippedServer>,
}

/// A catalog server the Worker Host does not offer because it failed its checks. The reason
/// names variables and files, never their values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedServer {
    pub name: String,
    pub reason: String,
}

/// A catalog as its Worklet read it: the file's bytes and the values of the Worker Host
/// variables it names. A Worker parses it again from these, never from the file, so it runs
/// with the catalog its Worklet validated and offers.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct McpSource {
    bytes: Vec<u8>,
    variables: BTreeMap<String, String>,
}

#[derive(Clone)]
pub(super) struct Server {
    pub(super) include_run_identity: bool,
    pub(super) include_run_id: bool,
    pub(super) transport: Transport,
    pub(super) resources: BTreeMap<String, Vec<McpResourceRule>>,
    pub(super) capability: McpServerCapability,
}

#[derive(Clone)]
pub(super) enum Transport {
    Http(HttpServer),
    Stdio(StdioServer),
}

#[derive(Clone)]
pub(super) struct HttpServer {
    pub(super) name: String,
    pub(super) endpoint: Url,
    pub(super) headers: HeaderMap,
    /// Headers whose values are read from host-local files at each Attempt (`headerFile`).
    pub(super) header_files: Vec<(HeaderName, CredentialFile)>,
    /// Whether the Authorization header comes from this host's `supertag mcp login`.
    pub(super) oauth: bool,
    /// Headers minted for each Attempt: client credentials, a GitHub App, a helper, or a
    /// refresh token from a Worker Host variable.
    pub(super) minted: Option<std::sync::Arc<MintedAuth>>,
    /// GitHub's REST API, for App installation tokens.
    pub(super) github_api: Box<Url>,
}

/// A server the Worker Host launches: a host catalog server once, when the Worklet starts, and
/// a Workspace server for each Attempt. Only `env`, resolved from the Worker Host
/// environment when the catalog loads, `env_files`, read at each launch, and a minimal default
/// environment reach it.
#[derive(Clone)]
pub(super) struct StdioServer {
    pub(super) command: Vec<String>,
    pub(super) env: BTreeMap<String, String>,
    pub(super) env_files: BTreeMap<String, CredentialFile>,
    /// A Workspace server runs in the Worker-owned snapshot of its Run's base commit.
    pub(super) cwd: Option<std::path::PathBuf>,
    /// A Workspace server of a remote Workspace runs inside the Run's sandbox, in the
    /// provider's trusted copy of the base commit, with no `env` and no `cwd` of the host.
    pub(super) sandboxed: bool,
}

/// A catalog's servers, each with its preset expanded.
pub(super) struct Config {
    pub(super) servers: Vec<ServerConfig>,
}

/// Parses only the catalog's shape, resolving nothing, for `supertag mcp list` and login.
pub(super) fn read_config(path: &Path) -> Result<Config> {
    let servers = decode(&read_private(path)?)?
        .into_iter()
        .map(|(_, server)| server)
        .collect::<Result<_>>()?;
    Ok(Config { servers })
}

/// Decodes a catalog: each server, named as well as it can be, with its preset expanded to the
/// official URL and mapping, or why it is not a valid server. One bad entry fails only that
/// server; a file that is not a catalog fails as a whole.
fn decode(bytes: &[u8]) -> Result<Vec<(String, Result<ServerConfig>)>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Raw {
        version: u32,
        servers: Vec<serde_json::Value>,
    }
    let raw: Raw =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("invalid MCP catalog format"))?;
    ensure!(
        raw.version == 1 && raw.servers.len() <= mcp::MAX_SERVERS,
        "unsupported MCP catalog version or size"
    );
    Ok(raw
        .servers
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let name = value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map_or_else(|| format!("#{}", index + 1), str::to_owned);
            let server = serde_json::from_value::<ServerConfig>(value)
                .map_err(|error| {
                    // A wrong-typed value may be a credential pasted in place of a variable
                    // name, so only messages that name a field, never a value, are kept.
                    let error = error.to_string();
                    let detail = if error.starts_with("unknown field")
                        || error.starts_with("missing field")
                    {
                        error
                    } else {
                        "a field has a value of the wrong type".to_owned()
                    };
                    anyhow::anyhow!("MCP server {name}: not a valid server entry: {detail}")
                })
                .and_then(|mut server| {
                    ensure!(
                        !server.include_run_identity
                            || (server.command.is_some()
                                && server.preset.is_none()
                                && server.url.is_none()),
                        "includeRunIdentity requires a host stdio command"
                    );
                    ensure!(
                        !server.include_run_id
                            || (server.url.is_some()
                                && server.preset.is_none()
                                && server.command.is_none()),
                        "includeRunId requires a custom host HTTP endpoint"
                    );
                    apply_preset(&mut server)?;
                    Ok(server)
                });
            (name, server)
        })
        .collect())
}

/// The official servers SuperTag knows. An HTTP preset fixes
/// the URL its resource mapping was written for, so Permission Set grants on its tools can name
/// a `resource`. The Teams server's URL names the Microsoft tenant. The `lark` preset is a stdio
/// server: it runs `lark-mcp` from the official `@larksuiteoapi/lark-mcp` package on the Worker
/// Host's PATH, with the App credentials the server's `env` names (`APP_ID`, `APP_SECRET`, and
/// optionally `LARK_DOMAIN`).
fn apply_preset(server: &mut ServerConfig) -> Result<()> {
    let Some(preset) = server.preset.as_deref() else {
        ensure!(
            server.tenant_id.is_none(),
            "MCP server {}: tenantId belongs only with preset teams",
            server.name
        );
        return Ok(());
    };
    ensure!(
        server.url.is_none(),
        "MCP server {}: url must not be set with a preset; the {preset} preset uses its official URL and resource mapping. For another server, drop preset and give url",
        server.name
    );
    ensure!(
        server.command.is_none(),
        "MCP server {}: command must not be set with a preset; the {preset} preset runs its official server. For another server, drop preset and give command",
        server.name
    );
    ensure!(
        server.resources.tools.is_empty(),
        "MCP server {}: the {preset} preset supplies its own resource mapping",
        server.name
    );
    let rule = |prefix: &str, separator: &str, components: &[&[&str]]| ResourceRule {
        prefix: prefix.into(),
        separator: separator.into(),
        components: components
            .iter()
            .map(|arguments| Component {
                arguments: arguments
                    .iter()
                    .map(|argument| (*argument).into())
                    .collect(),
            })
            .collect(),
        when: None,
    };
    if preset == "lark" {
        ensure!(
            server.tenant_id.is_none(),
            "MCP server {}: tenantId belongs only with preset teams",
            server.name
        );
        server.command = Some(
            ["lark-mcp", "mcp", "--tool-name-case", "snake"]
                .map(str::to_owned)
                .to_vec(),
        );
        // Only a chat recipient is checkable; a user or email recipient names no chat resource.
        let chat = |argument: &str, equals: &str, path: &str| ResourceRule {
            prefix: "chat:".into(),
            separator: String::new(),
            components: vec![Component {
                arguments: vec![path.into()],
            }],
            when: Some(Condition {
                argument: argument.into(),
                equals: equals.into(),
            }),
        };
        server.resources.tools = BTreeMap::from([
            (
                "im_v1_message_list".to_owned(),
                vec![chat(
                    "params.container_id_type",
                    "chat",
                    "params.container_id",
                )],
            ),
            (
                "im_v1_message_create".to_owned(),
                vec![chat("params.receive_id_type", "chat_id", "data.receive_id")],
            ),
        ]);
        return Ok(());
    }
    let (url, tools, rule) = match preset {
        "github" => (
            "https://api.githubcopilot.com/mcp/".to_owned(),
            &[
                "get_file_contents",
                "issue_read",
                "add_issue_comment",
                "pull_request_read",
                "create_branch",
                "create_pull_request",
                "merge_pull_request",
            ][..],
            rule("repository:", "/", &[&["owner"], &["repo", "repository"]]),
        ),
        "slack" => (
            "https://mcp.slack.com/mcp".to_owned(),
            &[
                "slack_read_channel",
                "slack_read_thread",
                "slack_send_message",
            ][..],
            rule("channel:", "", &[&["channel_id", "channelId", "channel"]]),
        ),
        "linear" => (
            "https://mcp.linear.app/mcp".to_owned(),
            &["list_issues", "create_issue"][..],
            rule("team:", "", &[&["team_id", "teamId", "team"]]),
        ),
        "teams" => {
            let tenant = server
                .tenant_id
                .as_deref()
                .map(str::trim)
                .filter(|tenant| {
                    !tenant.is_empty()
                        && tenant.len() <= 253
                        && tenant
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
                })
                .with_context(|| {
                    format!(
                        "MCP server {}: tenantId is required for the teams preset: the Microsoft Entra tenant ID or domain",
                        server.name
                    )
                })?;
            (
                format!(
                    "https://agent365.svc.cloud.microsoft/agents/tenants/{tenant}/servers/mcp_TeamsServer"
                ),
                &[
                    "mcp_graph_teams_listChannelMessages",
                    "mcp_graph_teams_postChannelMessage",
                    "mcp_graph_teams_replyToChannelMessage",
                ][..],
                rule(
                    "team:",
                    "/channel:",
                    &[&["team_id", "teamId"], &["channel_id", "channelId"]],
                ),
            )
        }
        _ => anyhow::bail!(
            "MCP server {}: preset must be github, slack, linear, teams, or lark",
            server.name
        ),
    };
    if preset != "teams" {
        ensure!(
            server.tenant_id.is_none(),
            "MCP server {}: tenantId belongs only with preset teams",
            server.name
        );
    }
    server.url = Some(url);
    server.resources.tools = tools
        .iter()
        .map(|tool| ((*tool).to_owned(), vec![rule.clone()]))
        .collect();
    Ok(())
}

fn read_private(path: &Path) -> Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| anyhow::anyhow!("MCP catalog could not be opened"))?;
    let metadata = file.metadata()?;
    // SAFETY: geteuid takes no parameters and has no caller invariants.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        metadata.is_file()
            && metadata.nlink() == 1
            && metadata.uid() == uid
            && metadata.mode() & 0o077 == 0
            && metadata.len() <= CATALOG_BYTES,
        "MCP catalog must be a bounded, owner-only regular file"
    );
    let mut bytes = Vec::new();
    file.take(CATALOG_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= CATALOG_BYTES,
        "MCP catalog exceeds its limit"
    );
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ServerConfig {
    pub(super) name: String,
    pub(super) url: Option<String>,
    /// An official server SuperTag knows: HTTP `github`, `slack`, `linear`, or `teams`, or
    /// stdio `lark`.
    pub(super) preset: Option<String>,
    /// The Microsoft Entra tenant, for the `teams` preset only.
    pub(super) tenant_id: Option<String>,
    #[serde(default)]
    pub(super) header_env: BTreeMap<String, String>,
    /// Request headers whose values are host-local files, each holding the full header value.
    #[serde(default)]
    pub(super) header_file: BTreeMap<String, PathBuf>,
    /// `true` for this host's `supertag mcp login`, or `{"refreshTokenEnv": VAR}` or
    /// `{"refreshTokenFile": PATH}`.
    #[serde(default)]
    pub(super) oauth: OAuthConfig,
    /// An OAuth client-credentials grant with a client secret or a JWT client assertion.
    pub(super) client_credentials: Option<ClientCredentialsConfig>,
    /// A GitHub App installation token.
    pub(super) github_app: Option<GithubAppConfig>,
    /// A host command that prints a JSON object of request headers.
    pub(super) helper: Option<Vec<String>>,
    /// Share assigned IDs only with a trusted, explicitly configured host process.
    #[serde(default)]
    include_run_identity: bool,
    /// Attach only the assigned Run ID on calls to a trusted custom HTTP endpoint.
    #[serde(default)]
    include_run_id: bool,
    /// A stdio server: the executable and its arguments.
    pub(super) command: Option<Vec<String>>,
    /// A stdio server's environment: each variable it receives, mapped to the Worker Host
    /// variable that holds its value, or to `{"file": PATH}`, an owner-only file that holds it.
    #[serde(default)]
    pub(super) env: BTreeMap<String, EnvSource>,
    #[serde(default)]
    resources: ResourceMapping,
}

impl ServerConfig {
    pub(super) fn auth(&self) -> AuthConfig<'_> {
        AuthConfig {
            name: &self.name,
            oauth: &self.oauth,
            client_credentials: self.client_credentials.as_ref(),
            github_app: self.github_app.as_ref(),
            helper: self.helper.as_deref(),
        }
    }
}

/// Where a stdio server's variable comes from. Never the value itself.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum EnvSource {
    /// A Worker Host environment variable.
    Variable(String),
    File(FileSource),
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileSource {
    file: PathBuf,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceMapping {
    tools: BTreeMap<String, Vec<ResourceRule>>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceRule {
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    separator: String,
    components: Vec<Component>,
    when: Option<Condition>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Component {
    arguments: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Condition {
    argument: String,
    equals: String,
}

/// One catalog server as `supertag mcp list` shows it: references and states, never values.
#[derive(Debug, PartialEq, Eq)]
pub struct McpCatalogEntry {
    pub name: String,
    /// The URL of an HTTP server, or `stdio: EXECUTABLE` (never its arguments).
    pub target: String,
    /// `none`, `headers`, `oauth login`, or `env`.
    pub auth: &'static str,
    /// The URL an `"oauth": true` server's login is for.
    pub login_url: Option<String>,
    /// Worker Host variables the server reads that are unset here, and credential files this
    /// host would refuse.
    pub missing: Vec<String>,
}

impl McpCatalog {
    /// Each server of the catalog at `path`, resolving nothing.
    pub fn entries(path: &Path) -> Result<Vec<McpCatalogEntry>> {
        let config = read_config(path)?;
        Ok(config
            .servers
            .into_iter()
            .map(|server| {
                let variable_missing = |source: &String| {
                    std::env::var(source).map_or(true, |value| value.trim().is_empty())
                };
                let missing = if server.command.is_some() {
                    server
                        .env
                        .values()
                        .filter_map(|source| match source {
                            EnvSource::Variable(variable) => {
                                variable_missing(variable).then(|| variable.clone())
                            }
                            EnvSource::File(source) => {
                                file_missing(&source.file, ENV_FILE_BYTES, false)
                            }
                        })
                        .collect()
                } else {
                    let mut missing: Vec<_> = server
                        .header_env
                        .values()
                        .cloned()
                        .chain(server.auth().variables())
                        .filter(|source| variable_missing(source))
                        .collect();
                    missing.extend(
                        server
                            .header_file
                            .values()
                            .map(|path| (path, ENV_FILE_BYTES, false))
                            .chain(server.auth().files())
                            .filter_map(|(path, limit, lines)| file_missing(path, limit, lines)),
                    );
                    missing
                };
                let (target, auth, login_url) = match (&server.url, &server.command) {
                    (_, Some(command)) => (
                        format!(
                            "stdio: {}",
                            command.first().map(String::as_str).unwrap_or_default()
                        ),
                        if server.env.is_empty() { "none" } else { "env" },
                        None,
                    ),
                    (Some(url), None) if server.auth().oauth_login() => {
                        (url.clone(), "oauth login", Some(url.clone()))
                    }
                    (Some(url), None) => (
                        url.clone(),
                        match server.auth().label() {
                            Some(label) => label,
                            None if server.header_env.is_empty()
                                && server.header_file.is_empty() =>
                            {
                                "none"
                            }
                            None => "headers",
                        },
                        None,
                    ),
                    (None, None) => (String::new(), "none", None),
                };
                McpCatalogEntry {
                    name: server.name,
                    target,
                    auth,
                    login_url,
                    missing,
                }
            })
            .collect())
    }

    /// Loads the catalog. Servers with `"oauth": true` take their tokens from `logins`, the
    /// store `supertag mcp login` writes. A server whose login lapsed is advertised as needing
    /// a new login, so Runs that need it wait. A server that fails its checks, including one
    /// this host never logged in to, is left out and listed in [`Self::skipped`]; only a file
    /// that cannot be read as a catalog is an error.
    pub fn load(path: Option<&Path>, logins: Option<McpLoginStore>) -> Result<Self> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let bytes = read_private(path)?;
        let read = std::cell::RefCell::new(BTreeMap::new());
        let mut catalog = Self::parse(&bytes, |name| {
            let value = std::env::var(name).ok()?;
            read.borrow_mut().insert(name.to_owned(), value.clone());
            Some(value)
        })?;
        catalog.source = Some(std::sync::Arc::new(McpSource {
            bytes,
            variables: read.into_inner(),
        }));
        Ok(catalog.with_logins(logins))
    }

    /// The catalog its Worklet read, for a Worker.
    pub(crate) fn received(source: McpSource, logins: Option<McpLoginStore>) -> Result<Self> {
        let mut catalog = Self::parse(&source.bytes, |name| source.variables.get(name).cloned())?;
        catalog.source = Some(std::sync::Arc::new(source));
        Ok(catalog.with_logins(logins))
    }

    /// What the catalog was read from, if it was read from a file.
    pub(crate) fn source(&self) -> Option<McpSource> {
        self.source.as_deref().cloned()
    }

    /// The servers left out because they failed their checks, in catalog order.
    pub fn skipped(&self) -> &[SkippedServer] {
        &self.skipped
    }

    /// Leaves out each `"oauth": true` server this host never logged in to.
    fn with_logins(mut self, logins: Option<McpLoginStore>) -> Self {
        let refused: Vec<(String, String)> = self
            .servers
            .values()
            .filter_map(|server| match &server.transport {
                Transport::Http(http) if http.oauth => {
                    let Some(store) = logins.as_ref() else {
                        return Some((
                            http.name.clone(),
                            "its login needs an MCP login store, and this host has none".to_owned(),
                        ));
                    };
                    match store.check(&http.name, http.endpoint.as_str()) {
                        Err(_)
                            if store.state(
                                &http.name,
                                http.endpoint.as_str(),
                                super::oauth::now_ms(),
                            ) == super::oauth::McpLoginState::Missing =>
                        {
                            Some((
                                http.name.clone(),
                                format!(
                                    "this host never logged in to it; run {}",
                                    super::oauth::login_command(&http.name)
                                ),
                            ))
                        }
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect();
        for (name, reason) in refused {
            self.servers.remove(&name);
            self.skip(name, reason);
        }
        self.logins = logins;
        self
    }

    /// Records `name` as left out, `reason` saying why without repeating the name.
    fn skip(&mut self, name: String, reason: String) {
        let reason = reason
            .strip_prefix(&format!("MCP server {name}: "))
            .or_else(|| reason.strip_prefix(&format!("MCP server {name} ")))
            .map_or_else(|| reason.clone(), str::to_owned);
        self.skipped.push(SkippedServer { name, reason });
    }

    /// [`Self::parse`], failing on the first server left out, for tests of a server's checks.
    #[cfg(test)]
    pub(super) fn checked(
        bytes: &[u8],
        environment: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let catalog = Self::parse(bytes, environment)?;
        if let Some(skipped) = catalog.skipped.first() {
            anyhow::bail!("MCP server {}: {}", skipped.name, skipped.reason);
        }
        Ok(catalog)
    }

    /// OAuth servers without a current login on this host: never logged in, logged in for
    /// another URL, or lapsed. Each needs `supertag mcp login NAME`.
    pub fn lapsed_logins(&self) -> Vec<String> {
        self.servers
            .iter()
            .filter(|(name, server)| match &server.transport {
                Transport::Http(http) if http.oauth => self
                    .logins
                    .as_ref()
                    .is_none_or(|store| store.check(name, http.endpoint.as_str()).is_err()),
                _ => false,
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// The profile this host advertises now: each server in `lapsed` moves from `mcp_servers`
    /// to `mcp_login_servers`, so no Run that needs it is placed here until its login.
    pub fn advertised(
        profile: &HarnessExecutionProfile,
        lapsed: &[String],
    ) -> HarnessExecutionProfile {
        let mut advertised = profile.clone();
        advertised
            .mcp_servers
            .retain(|server| !lapsed.contains(&server.name));
        advertised.mcp_login_servers = lapsed.to_vec();
        advertised.mcp_login_servers.sort_unstable();
        advertised
    }

    /// Parses a catalog. A server that fails its checks is left out and listed in
    /// [`Self::skipped`]; only bytes that are not a catalog are an error.
    pub(super) fn parse(
        bytes: &[u8],
        environment: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        let mut secrets = BTreeSet::new();
        for (name, server) in decode(bytes)? {
            // A server left out may have read credentials too; they stay redacted.
            let server =
                server.and_then(|server| catalog_server(server, &environment, &mut secrets));
            match server {
                Err(error) => catalog.skip(name, format!("{error:#}")),
                Ok(_) if catalog.servers.contains_key(&name) => catalog.skip(
                    name,
                    "duplicate MCP server name; the first server with this name is offered".into(),
                ),
                Ok(server) => {
                    catalog.servers.insert(name, server);
                }
            }
        }
        catalog.secrets = secrets.into_iter().collect();
        catalog
            .secrets
            .sort_unstable_by_key(|value| std::cmp::Reverse(value.len()));
        let private = |value: &str| catalog.secrets.iter().any(|secret| value.contains(secret));
        let leaking: Vec<String> = catalog
            .servers
            .iter()
            .filter(|(_, server)| {
                server.resources.values().flatten().any(|rule| {
                    private(&rule.prefix)
                        || private(&rule.separator)
                        || rule
                            .components
                            .iter()
                            .flat_map(|component| &component.arguments)
                            .any(|path| private(path))
                        || rule.when.as_ref().is_some_and(|condition| {
                            private(&condition.argument) || private(&condition.equals)
                        })
                })
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in leaking {
            catalog.servers.remove(&name);
            catalog.skip(
                name,
                "MCP resource mappings must not contain provider credentials".into(),
            );
        }
        Ok(catalog)
    }

    pub fn capabilities(&self) -> Vec<McpServerCapability> {
        self.servers
            .values()
            .map(|server| server.capability.clone())
            .collect()
    }
}

/// One catalog server, checked and resolved from `environment`, adding the credentials it reads
/// to `secrets`.
fn catalog_server(
    server: ServerConfig,
    environment: &impl Fn(&str) -> Option<String>,
    secrets: &mut BTreeSet<String>,
) -> Result<Server> {
    ensure!(
        mcp::server_name(&server.name),
        "invalid or reserved MCP server name"
    );
    let transport = match (&server.url, &server.command) {
        (Some(url), None) => {
            ensure!(
                server.env.is_empty(),
                "MCP server {}: env is for stdio servers; an HTTP server uses headerEnv",
                server.name
            );
            Transport::Http(http_server(&server, url, environment, secrets)?)
        }
        (None, Some(command)) => {
            ensure!(
                server.header_env.is_empty()
                    && server.header_file.is_empty()
                    && !server.auth().any(),
                "MCP server {}: a stdio server has no HTTP authentication; pass its credentials in env",
                server.name
            );
            Transport::Stdio(stdio_server(&server, command, environment, secrets)?)
        }
        _ => anyhow::bail!(
            "MCP server {} needs exactly one of url (HTTP) or command (stdio)",
            server.name
        ),
    };
    let auth_identity = server.auth().identity(environment);
    let resources: BTreeMap<_, Vec<McpResourceRule>> = server
        .resources
        .tools
        .into_iter()
        .map(|(name, rules)| (name, rules.into_iter().map(Into::into).collect()))
        .collect();
    ensure!(
        resources.len() <= mcp::MAX_TOOLS
            && resources.iter().all(|(tool, rules)| {
                mcp::tool_name(tool)
                    && !rules.is_empty()
                    && rules.len() <= 16
                    && rules.iter().all(mcp::valid_resource_rule)
            }),
        "invalid MCP tool resource mapping"
    );
    let bindings: Vec<_> = resources
        .iter()
        .map(|(tool, rules)| McpResourceBinding {
            tool: tool.clone(),
            rules: rules.clone(),
        })
        .collect();
    let mut identity = Sha256::new();
    match &transport {
        Transport::Http(http) => {
            identity.update(b"supertag-mcp-provider-binding-v1\0");
            let headers_by_name: BTreeMap<_, _> = http
                .headers
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_bytes()))
                .collect();
            identity.update(serde_json::to_vec(&(
                http.endpoint.as_str(),
                headers_by_name,
            ))?);
            // A file is read at each use, so the binding names the file, not a value.
            if !http.header_files.is_empty() {
                identity.update(b"\0header-files\0");
                let files: BTreeMap<_, _> = http
                    .header_files
                    .iter()
                    .map(|(name, file)| (name.as_str(), file.path()))
                    .collect();
                identity.update(serde_json::to_vec(&files)?);
            }
            // A login's tokens rotate; the binding names the login, not a token.
            if http.oauth {
                identity.update(b"\0oauth-login\0");
                identity.update(server.name.as_bytes());
            }
            // A minted form's binding names its settings and credential digests.
            if http.minted.is_some() {
                identity.update(b"\0minted-auth\0");
                identity.update(serde_json::to_vec(&auth_identity)?);
            }
        }
        Transport::Stdio(stdio) => {
            identity.update(b"supertag-mcp-stdio-provider-binding-v1\0");
            identity.update(serde_json::to_vec(&(&stdio.command, &stdio.env))?);
            if server.include_run_identity {
                identity.update(b"\0include-run-identity\0");
            }
            if !stdio.env_files.is_empty() {
                identity.update(b"\0env-files\0");
                let files: BTreeMap<_, _> = stdio
                    .env_files
                    .iter()
                    .map(|(name, file)| (name, file.path()))
                    .collect();
                identity.update(serde_json::to_vec(&files)?);
            }
        }
    }
    if server.include_run_identity {
        ensure!(
            server.command.is_some(),
            "includeRunIdentity requires a host stdio server"
        );
        identity.update(b"\0run-identity-v1\0");
    }
    if server.include_run_id {
        ensure!(
            matches!(transport, Transport::Http(_)),
            "includeRunId requires HTTP"
        );
        identity.update(b"\0run-id-header-v1\0");
    }
    for binding in &bindings {
        let mut frame = Vec::new();
        binding.encode_length_delimited(&mut frame)?;
        identity.update(frame);
    }
    let capability = McpServerCapability {
        name: server.name.clone(),
        mapped_tools: resources.keys().cloned().collect(),
        provider_binding: Some(format!("{:x}", identity.finalize())),
        resource_bindings: bindings,
    };
    Ok(Server {
        include_run_identity: server.include_run_identity,
        include_run_id: server.include_run_id,
        transport,
        resources,
        capability,
    })
}

fn http_server(
    server: &ServerConfig,
    url: &str,
    environment: &impl Fn(&str) -> Option<String>,
    secrets: &mut BTreeSet<String>,
) -> Result<HttpServer> {
    let endpoint = validate_url(url)?;
    secrets.insert(endpoint.as_str().into());
    ensure!(
        server.header_env.len() + server.header_file.len() <= 16,
        "too many MCP request headers"
    );
    let header_name = |name: &str| -> Result<HeaderName> {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| anyhow::anyhow!("invalid MCP request header"))?;
        ensure!(valid_header(&name), "invalid MCP request header binding");
        ensure!(
            !(server.auth().any() && name == reqwest::header::AUTHORIZATION),
            "MCP server {}: its oauth, clientCredentials, githubApp, or helper supplies the Authorization header",
            server.name
        );
        Ok(name)
    };
    let mut headers = HeaderMap::new();
    for (name, variable) in &server.header_env {
        let name = header_name(name)?;
        ensure!(valid_env(variable), "invalid MCP request header binding");
        let value = environment(variable)
            .filter(|value| !value.trim().is_empty() && value.len() <= 4096)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "a configured MCP header environment variable is missing or invalid"
                )
            })?;
        let header = header_value(&value)
            .map_err(|_| anyhow::anyhow!("invalid MCP header environment value"))?;
        ensure!(
            headers.insert(name, header).is_none(),
            "duplicate MCP request header"
        );
        secrets.extend(header_secrets(&value));
    }
    let mut header_files = Vec::new();
    for (name, path) in &server.header_file {
        let field = || format!("MCP server {}: headerFile {name}", server.name);
        let name = header_name(name)?;
        ensure!(
            !headers.contains_key(&name),
            "{}: set the header in headerEnv or headerFile, not both",
            field()
        );
        ensure!(
            !header_files.iter().any(|(other, _)| *other == name),
            "duplicate MCP request header"
        );
        let file = CredentialFile::new(path, ENV_FILE_BYTES, false).with_context(field)?;
        // Read now so a missing file refuses the start; the proxy reads it again at each use.
        let value = file.read().with_context(|| {
            format!(
                "{} reads {}, which must be an owner-only file holding the header value",
                field(),
                file.path().display()
            )
        })?;
        header_value(&value).with_context(|| {
            format!(
                "{} reads {}, which holds no valid header value",
                field(),
                file.path().display()
            )
        })?;
        secrets.extend(header_secrets(&value));
        header_files.push((name, file));
    }
    let minted = auth::resolve(&server.auth(), url, environment, secrets)?.map(std::sync::Arc::new);
    Ok(HttpServer {
        name: server.name.clone(),
        endpoint,
        headers,
        header_files,
        oauth: server.auth().oauth_login(),
        minted,
        github_api: Box::new(Url::parse(auth::GITHUB_API)?),
    })
}

/// A sensitive request header value.
pub(super) fn header_value(value: &str) -> Result<HeaderValue> {
    let mut header = HeaderValue::from_str(value)?;
    header.set_sensitive(true);
    Ok(header)
}

/// The values a header value reveals: itself, and the credential of a Bearer or Basic value.
pub(super) fn header_secrets(value: &str) -> Vec<String> {
    let mut secrets = vec![value.to_owned()];
    if let Some((scheme, credential)) = value.split_once(' ')
        && (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic"))
        && !credential.trim().is_empty()
    {
        secrets.push(credential.trim().to_owned());
    }
    secrets
}

/// Values shorter than this are passed to a stdio server but are too short to recognize in its
/// output; `env` is meant for credentials, which are longer.
pub(super) const TRACKED_ENV_VALUE_BYTES: usize = 8;

/// The largest value a header file or a stdio server's variable file holds, on one line.
const ENV_FILE_BYTES: usize = 4096;

fn stdio_server(
    server: &ServerConfig,
    command: &[String],
    environment: &impl Fn(&str) -> Option<String>,
    secrets: &mut BTreeSet<String>,
) -> Result<StdioServer> {
    let name = &server.name;
    ensure!(
        !command.is_empty()
            && command.len() <= 64
            && !command[0].trim().is_empty()
            && command
                .iter()
                .all(|part| { part.len() <= 4096 && !part.contains('\0') && !part.contains("${") }),
        "MCP server {name}: command must list the executable and its arguments, without environment references"
    );
    ensure!(
        server.env.len() <= 32,
        "MCP server {name} sets too many environment variables"
    );
    let mut env = BTreeMap::new();
    let mut env_files = BTreeMap::new();
    for (variable, source) in &server.env {
        ensure!(
            valid_server_env(variable),
            "MCP server {name}: env must map variable names to Worker Host variables not named SUPERTAG_*"
        );
        let value = match source {
            EnvSource::Variable(source) => {
                ensure!(
                    valid_env(source),
                    "MCP server {name}: env must map variable names to Worker Host variables not named SUPERTAG_*"
                );
                environment(source)
                    .map(|value| value.trim().to_owned())
                    .filter(|value| {
                        !value.is_empty() && value.len() <= 4096 && !value.contains('\0')
                    })
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "MCP server {name} reads {source}, which is not set on this Worker Host"
                        )
                    })?
            }
            EnvSource::File(source) => {
                let file = CredentialFile::new(&source.file, ENV_FILE_BYTES, false)
                    .with_context(|| format!("MCP server {name}: {variable}"))?;
                // Read now so a missing file refuses the start; the launch reads it again.
                let value = file.read().with_context(|| {
                    format!(
                        "MCP server {name}: {variable} reads {}, which must be an owner-only file holding one value",
                        file.path().display()
                    )
                })?;
                if value.len() >= TRACKED_ENV_VALUE_BYTES {
                    secrets.insert(value);
                }
                env_files.insert(variable.clone(), file);
                continue;
            }
        };
        if value.len() >= TRACKED_ENV_VALUE_BYTES {
            secrets.insert(value.clone());
        }
        env.insert(variable.clone(), value);
    }
    Ok(StdioServer {
        command: command.to_vec(),
        env,
        env_files,
        cwd: None,
        sandboxed: false,
    })
}

/// A host-local credential file a catalog field names: `{"file": PATH}` for a stdio server's
/// variable, or a `*File` field of an HTTP server. A leading `~` is the home
/// directory and surrounding whitespace is not part of the value. The path must otherwise be
/// absolute, and the file an owner-only regular file that is not a symbolic link. The catalog
/// reads it when it loads, so a missing file refuses the start, and again at each use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CredentialFile {
    path: PathBuf,
    /// The largest value the file may hold.
    limit: usize,
    /// Whether the value may span lines, as a PEM key or a refresh token's JSON may.
    lines: bool,
}

impl CredentialFile {
    pub(super) fn new(path: &Path, limit: usize, lines: bool) -> Result<Self> {
        let path = match path.to_str() {
            Some("~") => home()?,
            Some(value) if value.starts_with("~/") => home()?.join(&value[2..]),
            _ => path.to_owned(),
        };
        ensure!(
            path.is_absolute(),
            "credential file path is neither absolute nor under ~/"
        );
        Ok(Self { path, limit, lines })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// The file's value now. Messages name the path, never the contents.
    pub(super) fn read(&self) -> Result<String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
            .map_err(|_| anyhow::anyhow!("credential file could not be opened"))?;
        let metadata = file.metadata()?;
        // SAFETY: geteuid takes no parameters and has no caller invariants.
        let uid = unsafe { libc::geteuid() };
        ensure!(
            metadata.is_file() && metadata.uid() == uid && metadata.mode() & 0o077 == 0,
            "credential file must be an owner-only regular file"
        );
        // Room for surrounding whitespace, such as a trailing newline.
        let limit = self.limit as u64 + 64;
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= limit,
            "credential file must hold one value of at most {} bytes",
            self.limit
        );
        let value = String::from_utf8(bytes)
            .map_err(|_| anyhow::anyhow!("credential file must hold UTF-8 text"))?;
        let value = value.trim();
        ensure!(
            !value.is_empty() && value.len() <= self.limit && !value.contains('\0'),
            "credential file must hold one value of at most {} bytes",
            self.limit
        );
        ensure!(
            self.lines || !value.contains(['\n', '\r']),
            "credential file must hold one line"
        );
        Ok(value.to_owned())
    }
}

/// The path `supertag mcp list` shows for a file it cannot read as a credential file.
/// The file must hold a value the Worker Host would accept for its field.
fn file_missing(path: &Path, limit: usize, lines: bool) -> Option<String> {
    let file = CredentialFile::new(path, limit, lines);
    match file {
        Ok(file) if file.read().is_ok() => None,
        Ok(file) => Some(file.path().display().to_string()),
        Err(_) => Some(path.display().to_string()),
    }
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .context("HOME is required for a ~/ credential file")
}

pub(super) fn valid_server_env(value: &str) -> bool {
    value.len() <= 128
        && value
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(super) fn validate_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| anyhow::anyhow!("invalid MCP endpoint"))?;
    let loopback = value
        .strip_prefix("http://")
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|authority| {
            ["127.0.0.1", "[::1]"].iter().any(|host| {
                authority == *host
                    || authority
                        .strip_prefix(host)
                        .is_some_and(|rest| rest.starts_with(':'))
            })
        })
        && url
            .host_str()
            .is_some_and(|host| matches!(host, "127.0.0.1" | "[::1]"));
    ensure!(
        value.len() <= 2048
            && value.trim() == value
            && !value.chars().any(char::is_control)
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.query().is_none()
            && (url.scheme() == "https" || (url.scheme() == "http" && loopback)),
        "MCP endpoint must be HTTPS or literal loopback HTTP without embedded credentials"
    );
    Ok(url)
}

pub(super) fn valid_header(name: &HeaderName) -> bool {
    let name = name.as_str();
    !name.starts_with("mcp-")
        && !name.starts_with("x-supertag-")
        && !matches!(
            name,
            "accept"
                | "accept-encoding"
                | "content-type"
                | "content-length"
                | "connection"
                | "host"
                | "transfer-encoding"
                | "te"
                | "upgrade"
                | "origin"
                | "proxy-authorization"
                | "last-event-id"
        )
}

fn valid_env(value: &str) -> bool {
    !value.starts_with("SUPERTAG_")
        && value.len() <= 128
        && value.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && value
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

impl From<ResourceRule> for McpResourceRule {
    fn from(rule: ResourceRule) -> Self {
        Self {
            prefix: rule.prefix,
            separator: rule.separator,
            components: rule
                .components
                .into_iter()
                .map(|component| McpResourceComponent {
                    arguments: component.arguments,
                })
                .collect(),
            when: rule.when.map(|condition| McpResourceCondition {
                argument: condition.argument,
                equals: condition.equals,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn configuration_accepts_only_private_pinned_header_bindings() {
        let valid = json!({"version":1,"servers":[{
            "name":"catalog", "url":"https://catalog.example.test/mcp",
            "headerEnv":{"Authorization":"CATALOG_AUTH"}
        }]});
        let environment =
            |name: &str| (name == "CATALOG_AUTH").then(|| "Bearer fixture-secret".into());
        let parse = |value: &Value| McpCatalog::checked(value.to_string().as_bytes(), environment);
        let catalog = parse(&valid).unwrap();
        assert_eq!(catalog.capabilities()[0].name, "catalog");
        let changed = McpCatalog::checked(valid.to_string().as_bytes(), |_| {
            Some("Bearer another-fixture-secret".into())
        })
        .unwrap();
        assert_ne!(
            catalog.capabilities()[0].provider_binding,
            changed.capabilities()[0].provider_binding
        );
        assert!(
            catalog
                .secrets
                .iter()
                .any(|value| value == "fixture-secret")
        );
        for endpoint in [
            "http://localhost/mcp",
            "http://127.1/mcp",
            "http://0x7f000001/mcp",
            "http://192.0.2.1/mcp",
            "https://user:secret@catalog.example.test/mcp",
            "https://catalog.example.test/mcp?token=secret",
            "ftp://127.0.0.1/mcp",
        ] {
            let mut invalid = valid.clone();
            invalid["servers"][0]["url"] = json!(endpoint);
            assert!(parse(&invalid).is_err(), "{endpoint}");
        }
        for (name, variable) in [
            ("Host", "CATALOG_AUTH"),
            ("Mcp-Session-Id", "CATALOG_AUTH"),
            ("Authorization", "SUPERTAG_HOST_TOKEN"),
            ("Authorization", "ABSENT_AUTH"),
        ] {
            let mut invalid = valid.clone();
            invalid["servers"][0]["headerEnv"] = json!({(name):variable});
            assert!(parse(&invalid).is_err());
        }
    }

    #[test]
    fn http_run_header_is_explicit_and_changes_the_binding() {
        let parse = |entry: Value| {
            McpCatalog::checked(
                json!({"version":1,"servers":[entry]})
                    .to_string()
                    .as_bytes(),
                |_| Some("opaque-credential-for-test".into()),
            )
        };
        let mut entry = json!({"name":"reports","url":"https://example.org/mcp"});
        let default = parse(entry.clone()).unwrap();
        assert!(!default.servers["reports"].include_run_id);
        entry["includeRunId"] = json!(true);
        let opted_in = parse(entry.clone()).unwrap();
        assert_ne!(default.capabilities(), opted_in.capabilities());
        entry["headerEnv"] = json!({"X-SuperTag-Run-Id":"FORGED"});
        assert!(parse(entry).is_err());
        assert!(parse(json!({"name":"remote","preset":"github","includeRunId":true})).is_err());
        assert!(parse(json!({"name":"process","command":["echo"],"includeRunId":true})).is_err());
    }

    #[test]
    fn host_identity_requires_an_explicit_stdio_command_and_changes_the_binding() {
        let parse = |entry: Value| {
            McpCatalog::checked(
                json!({"version":1,"servers":[entry]})
                    .to_string()
                    .as_bytes(),
                |_| None,
            )
        };
        let mut entry = json!({"name":"example","command":["/usr/bin/example"]});
        let default = parse(entry.clone()).unwrap();
        assert!(!default.servers["example"].include_run_identity);
        entry["includeRunIdentity"] = json!(true);
        let opted_in = parse(entry).unwrap();
        assert!(opted_in.servers["example"].include_run_identity);
        assert_ne!(default.capabilities(), opted_in.capabilities());
        assert!(
            parse(json!({"name":"remote","url":"https://example.org","includeRunIdentity":true}))
                .is_err()
        );
        assert!(
            parse(json!({"name":"official","preset":"lark","includeRunIdentity":true})).is_err()
        );
    }

    #[test]
    fn stdio_servers_take_only_named_host_variables_and_pin_their_launch() {
        let valid = json!({"version":1,"servers":[{
            "name":"db", "command":["npx","-y","@acme/db-mcp"],
            "env":{"DB_TOKEN":"ACME_DB_TOKEN"}
        }]});
        let environment =
            |name: &str| (name == "ACME_DB_TOKEN").then(|| " stdio-secret-value-7f3a\n".into());
        let parse = |value: &Value| McpCatalog::checked(value.to_string().as_bytes(), environment);
        let catalog = parse(&valid).unwrap();
        let Transport::Stdio(server) = &catalog.servers["db"].transport else {
            panic!("stdio server expected");
        };
        assert_eq!(server.command, ["npx", "-y", "@acme/db-mcp"]);
        assert_eq!(server.env["DB_TOKEN"], "stdio-secret-value-7f3a");
        assert!(
            catalog
                .secrets
                .iter()
                .any(|secret| secret == "stdio-secret-value-7f3a")
        );
        let changed = McpCatalog::checked(valid.to_string().as_bytes(), |_| {
            Some("another-secret-value".into())
        })
        .unwrap();
        assert_ne!(
            catalog.capabilities()[0].provider_binding,
            changed.capabilities()[0].provider_binding
        );
        for invalid in [
            json!({"name":"db","command":[]}),
            json!({"name":"db","command":["npx","${SECRET}"]}),
            json!({"name":"db","command":["npx"],"env":{"DB_TOKEN":"SUPERTAG_HOST_TOKEN"}}),
            json!({"name":"db","command":["npx"],"env":{"DB_TOKEN":"ABSENT_TOKEN"}}),
            json!({"name":"db","command":["npx"],"env":{"1BAD":"ACME_DB_TOKEN"}}),
            json!({"name":"db","command":["npx"],"headerEnv":{"Authorization":"ACME_DB_TOKEN"}}),
            json!({"name":"db","command":["npx"],"oauth":true}),
            json!({"name":"db","command":["npx"],"url":"https://db.example.test/mcp"}),
            json!({"name":"db"}),
            json!({"name":"db","url":"https://db.example.test/mcp","env":{"DB_TOKEN":"ACME_DB_TOKEN"}}),
        ] {
            let config = json!({"version":1,"servers":[invalid]});
            assert!(parse(&config).is_err(), "{config}");
        }
    }

    #[test]
    fn stdio_env_reads_owner_only_credential_files() {
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str, contents: &str, mode: u32| {
            let path = directory.path().join(name);
            fs::write(&path, contents).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let parse = |source: Value| {
            McpCatalog::checked(
                json!({"version":1,"servers":[
                    {"name":"db","command":["db-mcp"],"env":{"DB_TOKEN":source}}
                ]})
                .to_string()
                .as_bytes(),
                |_| None,
            )
        };
        // Surrounding whitespace is trimmed from a file reference.
        let private = file("token", "  file-secret-value-1c9e \r\n", 0o600);
        let catalog = parse(json!({"file": private})).unwrap();
        let Transport::Stdio(server) = &catalog.servers["db"].transport else {
            panic!("stdio server expected");
        };
        // The launch reads the file again; the catalog keeps only its path.
        assert!(server.env.is_empty());
        assert_eq!(server.env_files["DB_TOKEN"].path(), private);
        assert_eq!(
            server.env_files["DB_TOKEN"].read().unwrap(),
            "file-secret-value-1c9e"
        );
        assert!(
            catalog
                .secrets
                .contains(&"file-secret-value-1c9e".to_owned())
        );
        let shared = file("shared", "file-secret-value-1c9e", 0o644);
        let multiple = file("multiple", "one\ntwo\n", 0o600);
        let empty = file("empty", " \n\t", 0o600);
        for refused in [
            json!({"file": shared}),
            json!({"file": multiple}),
            json!({"file": empty}),
            json!({"file": "token"}),
            json!({"file": directory.path().join("absent")}),
            json!({"file": private, "env": "DB_TOKEN"}),
            json!({"secretRef": "db"}),
        ] {
            let error = parse(refused.clone())
                .err()
                .map(|error| format!("{error:#}"));
            assert!(error.is_some(), "{refused}");
            assert!(
                !error.unwrap().contains("file-secret-value-1c9e"),
                "{refused}"
            );
        }
    }

    #[test]
    fn credential_files_expand_home_and_refuse_shared_linked_or_oversized_files() {
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str, contents: &str, mode: u32| {
            let path = directory.path().join(name);
            fs::write(&path, contents).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let value = "credential-file-value-5d21";
        // `~` and `~/PATH` are under the home directory.
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(
            CredentialFile::new(Path::new("~/keys/app.pem"), 64, false)
                .unwrap()
                .path(),
            home.join("keys/app.pem")
        );
        assert_eq!(
            CredentialFile::new(Path::new("~"), 64, false)
                .unwrap()
                .path(),
            home
        );
        for relative in ["token", "./token", "~other/token", ""] {
            assert!(
                CredentialFile::new(Path::new(relative), 64, false).is_err(),
                "{relative}"
            );
        }
        let read = |path: &Path, limit: usize, lines: bool| {
            CredentialFile::new(path, limit, lines)
                .unwrap()
                .read()
                .map_err(|error| format!("{error:#}"))
        };
        let private = file("private", &format!("\t{value}\r\n\n"), 0o600);
        assert_eq!(read(&private, 64, false).unwrap(), value);
        assert_eq!(
            read(&file("readonly", value, 0o400), 64, false).unwrap(),
            value
        );
        // A PEM key spans lines; other values must not.
        let pem = file(
            "pem",
            "-----BEGIN KEY-----\nAAAA\n-----END KEY-----\n",
            0o600,
        );
        assert!(read(&pem, 64, true).is_ok());
        assert!(read(&pem, 64, false).is_err());
        let link = directory.path().join("link");
        std::os::unix::fs::symlink(&private, &link).unwrap();
        for (refused, limit) in [
            (file("group-readable", value, 0o640), 64),
            (file("world-readable", value, 0o604), 64),
            (file("group-writable", value, 0o620), 64),
            (link, 64),
            (directory.path().to_owned(), 64),
            (directory.path().join("absent"), 64),
            (file("oversized", value, 0o600), value.len() - 1),
            (
                file("padded", &format!("{value}{}", " ".repeat(200)), 0o600),
                64,
            ),
            (file("empty", " \n", 0o600), 64),
            (file("nul", "credential\0file-value", 0o600), 64),
        ] {
            let error = read(&refused, limit, false).unwrap_err();
            // A message names the path at most, never the contents.
            assert!(
                !error.contains(value) && !error.contains("credential\0"),
                "{error}"
            );
        }
    }

    #[test]
    fn presets_use_the_official_url_and_resource_mapping() {
        let environment = |name: &str| match name {
            "GITHUB_MCP_AUTH" => Some("Bearer preset-secret-value".into()),
            "LARK_APP_ID" | "LARK_APP_SECRET" => Some(format!("{name}-fixture-value")),
            _ => None,
        };
        let catalog = McpCatalog::checked(
            json!({"version":1,"servers":[
                {"name":"github","preset":"github","headerEnv":{"Authorization":"GITHUB_MCP_AUTH"}},
                {"name":"slack","preset":"slack"},
                {"name":"linear","preset":"linear"},
                {"name":"teams","preset":"teams","tenantId":"contoso.onmicrosoft.com"},
                {"name":"lark","preset":"lark","env":{"APP_ID":"LARK_APP_ID","APP_SECRET":"LARK_APP_SECRET"}},
                {"name":"custom","url":"https://mcp.example.com/mcp"}
            ]})
            .to_string()
            .as_bytes(),
            environment,
        )
        .unwrap();
        let url = |name: &str| {
            let Transport::Http(server) = &catalog.servers[name].transport else {
                panic!("HTTP server expected");
            };
            server.endpoint.to_string()
        };
        assert_eq!(url("github"), "https://api.githubcopilot.com/mcp/");
        assert_eq!(url("slack"), "https://mcp.slack.com/mcp");
        assert_eq!(url("linear"), "https://mcp.linear.app/mcp");
        assert_eq!(
            url("teams"),
            "https://agent365.svc.cloud.microsoft/agents/tenants/contoso.onmicrosoft.com/servers/mcp_TeamsServer"
        );
        let tools = |name: &str| {
            catalog.servers[name]
                .resources
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            tools("github"),
            [
                "add_issue_comment",
                "create_branch",
                "create_pull_request",
                "get_file_contents",
                "issue_read",
                "merge_pull_request",
                "pull_request_read"
            ]
        );
        assert_eq!(
            tools("slack"),
            [
                "slack_read_channel",
                "slack_read_thread",
                "slack_send_message"
            ]
        );
        assert_eq!(tools("linear"), ["create_issue", "list_issues"]);
        assert_eq!(tools("teams").len(), 3);
        let rule = &catalog.servers["github"].resources["create_pull_request"][0];
        assert_eq!(
            (rule.prefix.as_str(), rule.separator.as_str()),
            ("repository:", "/")
        );
        assert_eq!(
            rule.components
                .iter()
                .map(|component| component.arguments.clone())
                .collect::<Vec<_>>(),
            [
                vec!["owner".to_owned()],
                vec!["repo".into(), "repository".into()]
            ]
        );
        let rule = &catalog.servers["teams"].resources["mcp_graph_teams_postChannelMessage"][0];
        assert_eq!(
            (rule.prefix.as_str(), rule.separator.as_str()),
            ("team:", "/channel:")
        );
        // Preset tools name resources, so the capability advertises them.
        let github = catalog
            .capabilities()
            .into_iter()
            .find(|server| server.name == "github")
            .unwrap();
        assert_eq!(github.mapped_tools.len(), 7);
        assert!(catalog.servers["custom"].resources.is_empty());
        // The Lark preset is a stdio server running the official package's lark-mcp, with the
        // App credentials its env names, and chat resources only for chat recipients.
        let Transport::Stdio(lark) = &catalog.servers["lark"].transport else {
            panic!("stdio server expected");
        };
        assert_eq!(
            lark.command,
            ["lark-mcp", "mcp", "--tool-name-case", "snake"]
        );
        assert_eq!(
            lark.env.keys().collect::<Vec<_>>(),
            ["APP_ID", "APP_SECRET"]
        );
        assert_eq!(
            tools("lark"),
            ["im_v1_message_create", "im_v1_message_list"]
        );
        let rule = &catalog.servers["lark"].resources["im_v1_message_create"][0];
        assert_eq!(rule.prefix, "chat:");
        assert_eq!(rule.components[0].arguments, ["data.receive_id"]);
        let when = rule.when.as_ref().unwrap();
        assert_eq!(
            (when.argument.as_str(), when.equals.as_str()),
            ("params.receive_id_type", "chat_id")
        );
        let when = catalog.servers["lark"].resources["im_v1_message_list"][0]
            .when
            .as_ref()
            .unwrap();
        assert_eq!(
            (when.argument.as_str(), when.equals.as_str()),
            ("params.container_id_type", "chat")
        );
        for (server, message) in [
            (
                json!({"name":"github","preset":"github","url":"https://example.com/mcp"}),
                "must not be set with a preset",
            ),
            (
                json!({"name":"github","preset":"github","resources":{"tools":{"x":[{"components":[{"arguments":["a"]}]}]}}}),
                "supplies its own resource mapping",
            ),
            (
                json!({"name":"teams","preset":"teams"}),
                "tenantId is required",
            ),
            (
                json!({"name":"teams","preset":"teams","tenantId":"bad/tenant"}),
                "tenantId is required",
            ),
            (
                json!({"name":"slack","preset":"slack","tenantId":"contoso"}),
                "belongs only with preset teams",
            ),
            (
                json!({"name":"x","url":"https://example.com/mcp","tenantId":"contoso"}),
                "belongs only with preset teams",
            ),
            (json!({"name":"x","preset":"jira"}), "preset must be github"),
            (
                json!({"name":"lark","preset":"lark","command":["node","lark.js"]}),
                "command must not be set with a preset",
            ),
            (
                json!({"name":"lark","preset":"lark","url":"https://example.com/mcp"}),
                "url must not be set with a preset",
            ),
            (
                json!({"name":"lark","preset":"lark","headerEnv":{"X":"LARK_X"}}),
                "a stdio server has no HTTP authentication",
            ),
        ] {
            let error = McpCatalog::checked(
                json!({"version":1,"servers":[server]})
                    .to_string()
                    .as_bytes(),
                |_| None,
            )
            .err()
            .unwrap()
            .to_string();
            assert!(error.contains(message), "{server}: {error}");
        }
    }

    #[test]
    fn oauth_servers_need_a_login_for_their_url() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("catalog.json");
        fs::write(
            &file,
            json!({"version":1,"servers":[{"name":"docs","url":"https://docs.example.test/mcp","oauth":true}]}).to_string(),
        )
        .unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let store = McpLoginStore::new(root.path().join("mcp-logins"));
        let skipped = |catalog: McpCatalog| {
            assert!(catalog.capabilities().is_empty());
            catalog.skipped()[0].clone()
        };
        assert_eq!(
            skipped(McpCatalog::load(Some(&file), None).unwrap()).name,
            "docs"
        );
        // A host that never logged in leaves the server out, naming the command.
        let error = skipped(McpCatalog::load(Some(&file), Some(store.clone())).unwrap()).reason;
        assert!(error.contains("supertag mcp login docs"), "{error}");
        store
            .store(
                "docs",
                &super::super::oauth::McpLogin {
                    url: "https://docs.example.test/mcp".into(),
                    token_endpoint: "https://docs.example.test/token".into(),
                    client_id: "client".into(),
                    client_secret: None,
                    refresh_token: "refresh".into(),
                    access_token: None,
                    access_token_expires_at: None,
                    refresh_token_expires_at: None,
                    logged_in_at: 1,
                    lapsed_at: None,
                },
            )
            .unwrap();
        let catalog = McpCatalog::load(Some(&file), Some(store.clone())).unwrap();
        assert!(catalog.lapsed_logins().is_empty());
        let profile = HarnessExecutionProfile {
            mcp_servers: catalog.capabilities(),
            ..Default::default()
        };
        assert_eq!(
            McpCatalog::advertised(&profile, &catalog.lapsed_logins()),
            profile
        );
        // A login refused later is advertised as needing a new one, without a restart.
        let mut lapsed = store.read("docs").unwrap().unwrap();
        lapsed.lapsed_at = Some(2);
        store.store("docs", &lapsed).unwrap();
        assert_eq!(catalog.lapsed_logins(), ["docs"]);
        let advertised = McpCatalog::advertised(&profile, &catalog.lapsed_logins());
        assert!(advertised.mcp_servers.is_empty());
        assert_eq!(advertised.mcp_login_servers, ["docs"]);
        // A host whose login already lapsed still starts, advertising the hold.
        let restarted = McpCatalog::load(Some(&file), Some(store.clone())).unwrap();
        assert_eq!(restarted.lapsed_logins(), ["docs"]);
        let Transport::Http(server) = &catalog.servers["docs"].transport else {
            panic!("HTTP server expected");
        };
        assert!(server.oauth && server.headers.is_empty());
        let entries = McpCatalog::entries(&file).unwrap();
        assert_eq!(entries[0].auth, "oauth login");
        let header = json!({"version":1,"servers":[{"name":"docs","url":"https://docs.example.test/mcp","oauth":true,"headerEnv":{"Authorization":"DOCS_AUTH"}}]});
        assert!(
            McpCatalog::checked(header.to_string().as_bytes(), |_| Some("Bearer x".into()))
                .is_err()
        );
    }

    #[test]
    fn listing_reports_a_credential_file_the_worker_host_would_refuse() {
        let root = tempfile::tempdir().unwrap();
        let file = |name: &str, contents: &str| {
            let path = root.path().join(name);
            fs::write(&path, contents).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            path
        };
        let one = file("one", "one-line-credential-value\n");
        let lines = file("lines", "first-line\nsecond-line\n");
        let long = file("long", &"x".repeat(5 * 1024));
        let key = file("key", "-----BEGIN KEY-----\nAAAA\n-----END KEY-----\n");
        let catalog = root.path().join("catalog.json");
        let config = json!({"version":1,"servers":[
            {"name":"header","url":"https://header.example.test/mcp",
                "headerFile":{"X-One":one,"X-Lines":lines,"X-Long":long}},
            {"name":"stdio","command":["/bin/true"],
                "env":{"ONE":{"file":one},"LINES":{"file":lines},"LONG":{"file":long}}},
            // A key may span lines and hold more than a header value.
            {"name":"app","url":"https://app.example.test/mcp",
                "githubApp":{"appId":1,"installationId":2,"privateKeyFile":key}},
            {"name":"refresh","url":"https://refresh.example.test/mcp",
                "oauth":{"refreshTokenFile":lines}},
            {"name":"secret","url":"https://secret.example.test/mcp",
                "clientCredentials":{"clientId":"id","clientSecretFile":lines}}
        ]});
        fs::write(&catalog, config.to_string()).unwrap();
        fs::set_permissions(&catalog, fs::Permissions::from_mode(0o600)).unwrap();
        let missing: BTreeMap<_, _> = McpCatalog::entries(&catalog)
            .unwrap()
            .into_iter()
            .map(|entry| (entry.name, entry.missing))
            .collect();
        let refused = vec![lines.display().to_string(), long.display().to_string()];
        let sorted = |mut values: Vec<String>| {
            values.sort();
            values
        };
        assert_eq!(sorted(missing["header"].clone()), sorted(refused.clone()));
        assert_eq!(sorted(missing["stdio"].clone()), sorted(refused));
        assert!(missing["app"].is_empty());
        assert!(missing["refresh"].is_empty());
        assert_eq!(missing["secret"], [lines.display().to_string()]);
    }

    #[test]
    fn catalog_loader_refuses_shared_files_and_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("catalog.json");
        fs::write(&file, br#"{"version":1,"servers":[]}"#).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(McpCatalog::load(Some(&file), None).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(McpCatalog::load(Some(&file), None).is_ok());
        let link = root.path().join("link.json");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(McpCatalog::load(Some(&link), None).is_err());
    }

    /// One server that fails its checks is left out, with why; the others are offered. Only
    /// bytes that are not a catalog fail as a whole.
    #[test]
    fn a_server_that_fails_its_checks_is_skipped_and_the_rest_are_kept() {
        let environment = |name: &str| {
            matches!(name, "SUPERTAG_MCP_SLACK_TOKEN" | "DB_TOKEN" | "LEAKED")
                .then(|| "Bearer pasted-secret-value-91".to_owned())
        };
        let catalog = McpCatalog::parse(
            json!({"version":1,"servers":[
                {"name":"slack","command":["slack-mcp"],"env":{"SLACK_TOKEN":"SUPERTAG_MCP_SLACK_TOKEN"}},
                {"name":"db","command":["db-mcp"],"env":{"TOKEN":"DB_TOKEN"}},
                {"name":"typo","url":"https://typo.example.test/mcp","headerEnvs":{}},
                {"name":"pasted","url":"https://pasted.example.test/mcp","headerEnv":"Bearer pasted-secret-value-91"},
                {"name":"jira","preset":"jira"},
                {"url":"https://unnamed.example.test/mcp"},
                {"name":"db","url":"https://db.example.test/mcp"},
                {"name":"leaky","url":"https://leaky.example.test/mcp",
                    "headerEnv":{"Authorization":"LEAKED"},
                    "resources":{"tools":{"read":[{"prefix":"pasted-secret-value-91","components":[{"arguments":["id"]}]}]}}},
                {"name":"docs","url":"https://docs.example.test/mcp"}
            ]})
            .to_string()
            .as_bytes(),
            environment,
        )
        .unwrap();
        let offered: Vec<_> = catalog
            .capabilities()
            .into_iter()
            .map(|server| server.name)
            .collect();
        assert_eq!(offered, ["db", "docs"]);
        let skipped: BTreeMap<_, _> = catalog
            .skipped()
            .iter()
            .map(|server| (server.name.as_str(), server.reason.as_str()))
            .collect();
        assert_eq!(
            skipped.keys().copied().collect::<Vec<_>>(),
            ["#6", "db", "jira", "leaky", "pasted", "slack", "typo"]
        );
        assert!(skipped["slack"].contains("not named SUPERTAG_*"));
        assert!(skipped["typo"].contains("unknown field `headerEnvs`"));
        assert!(skipped["jira"].starts_with("preset must be"));
        assert!(skipped["db"].starts_with("duplicate MCP server name"));
        assert!(skipped["#6"].contains("missing field `name`"));
        assert!(skipped["leaky"].contains("must not contain provider credentials"));
        // A reason never repeats a value, even one pasted in place of a variable name.
        assert!(
            catalog
                .skipped()
                .iter()
                .all(|server| !server.reason.contains("pasted-secret-value-91")),
            "{:?}",
            catalog.skipped()
        );
        // A Worker parsing the same catalog leaves out the same servers.
        let again = McpCatalog::parse(
            json!({"version":1,"servers":[
                {"name":"slack","command":["slack-mcp"],"env":{"SLACK_TOKEN":"SUPERTAG_MCP_SLACK_TOKEN"}}
            ]})
            .to_string()
            .as_bytes(),
            environment,
        )
        .unwrap();
        assert!(again.capabilities().is_empty());
        assert_eq!(again.skipped()[0].name, "slack");
        for unreadable in [
            "{\"version\": 1, \"servers\": [".to_owned(),
            json!({"version":2,"servers":[]}).to_string(),
            json!({"version":1,"servers":[],"extra":true}).to_string(),
        ] {
            assert!(
                McpCatalog::parse(unreadable.as_bytes(), |_| None).is_err(),
                "{unreadable}"
            );
        }
    }
}
