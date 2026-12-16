use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

#[derive(Clone)]
pub(crate) struct Policy {
    pub(crate) write: bool,
    pub(crate) commands: bool,
    pub(crate) search: bool,
    pub(crate) network: bool,
    /// Read-write Workspace copies outside the checkout the Run may change.
    pub(crate) writable_roots: Vec<PathBuf>,
    /// The Run's path scope, applied by the `supertag` permission profile.
    pub(crate) scope: Option<Scope>,
    /// The Worker Host's egress proxy for the Run's network scope.
    pub(crate) egress: Option<Egress>,
    /// The Tag's Codex memory is staged in CODEX_HOME: Codex reads it and keeps notes.
    pub(crate) memory: bool,
    /// The Tag's daily memory review: Codex also consolidates the memory in this CODEX_HOME,
    /// and the turn waits for it.
    pub(crate) consolidate: Option<PathBuf>,
    /// The Workspace is a remote sandbox: every command and file operation runs there, through
    /// Codex's exec-server, and the sandbox is the boundary.
    pub(crate) remote: bool,
    /// Paths on the Worker Host the Run's commands may not read: the user's credential folders,
    /// SuperTag's saved Gateways, deployments and state in the home, and the Run's sign-in copy. Codex's `:workspace`
    /// profile reads the whole disk, so without these a command could read an operator token.
    pub(crate) denied: Vec<PathBuf>,
}

/// Credential locations in the Worker Host user's home that a Run's commands never read, the
/// same list Claude Code's sandbox denies.
pub(crate) const HOME_SECRETS: [&str; 19] = [
    ".ssh",
    ".aws",
    ".gnupg",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".docker",
    ".kube",
    ".codex",
    ".claude",
    ".claude.json",
    ".config/gh",
    ".config/opencode",
    ".supertag",
    // The CLI's saved Gateways (operator tokens), deployments, and the desktop app's Gateways.
    ".config/supertag",
    ".config/ai.supertag.desktop",
    "Library/Application Support/supertag",
    "Library/Application Support/ai.supertag.desktop",
    "Library/Keychains",
];

/// What a Run's commands may not read: the paths of [`HOME_SECRETS`] under `home` and the
/// `extra` paths, where they exist. A Run works inside some of them: its checkout and Codex home
/// sit in the Worker Host's state directory, under `~/.supertag` by default. Codex cannot reopen a
/// path inside a denied one, so a denied path that holds a `kept` path is replaced by everything
/// beside the way down to it: the host's credential, the local Control Plane's database, `.env`,
/// and other Runs' checkouts. Only existing paths are listed: a deny entry for a missing path
/// could stop Codex's Linux sandbox from starting.
pub(crate) fn denied_paths(home: &Path, extra: &[&Path], kept: &[&Path]) -> Vec<PathBuf> {
    let resolve = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let kept: Vec<PathBuf> = kept.iter().map(|path| resolve(path)).collect();
    let mut denied = Vec::new();
    // An `extra` path inside a kept one, such as the sign-in in the Codex home, is still denied.
    for (path, explicit) in HOME_SECRETS
        .iter()
        .map(|entry| (home.join(entry), false))
        .chain(extra.iter().map(|path| (path.to_path_buf(), true)))
        .filter(|(path, _)| path.is_absolute() && path.exists())
        .map(|(path, explicit)| (resolve(&path), explicit))
    {
        if kept.iter().any(|keep| path.starts_with(keep)) {
            if explicit && !kept.contains(&path) {
                denied.push(path);
            }
            continue;
        }
        if kept.iter().any(|keep| keep.starts_with(&path)) {
            deny_beside(&path, &kept, &mut denied);
        } else {
            denied.push(path);
        }
    }
    let mut unique = Vec::with_capacity(denied.len());
    for path in denied {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    unique
}

/// Deny every entry of `directory` that is neither a `kept` path nor on the way down to one.
fn deny_beside(directory: &Path, kept: &[PathBuf], denied: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        // An unreadable directory on the way down: deny nothing rather than guess.
        return;
    };
    for entry in entries.flatten() {
        let child = entry.path();
        if kept.contains(&child) {
            continue;
        }
        let is_directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_directory && kept.iter().any(|keep| keep.starts_with(&child)) {
            deny_beside(&child, kept, denied);
        } else {
            denied.push(child);
        }
    }
}

/// The Attempt's egress proxy, from the Worker Host.
#[derive(Clone, Default)]
pub(crate) struct Egress {
    /// `http://supertag:PASSWORD@127.0.0.1:PORT`.
    pub(crate) proxy: String,
    /// The Attempt CA's certificate, and a bundle of the host's roots plus it.
    pub(crate) ca_certificate: PathBuf,
    pub(crate) ca_bundle: PathBuf,
    /// Each credential's sandbox variable and its placeholder.
    pub(crate) placeholders: std::collections::BTreeMap<String, String>,
    /// Host names a narrowed scope reaches; empty when the scope only binds credentials and
    /// commands may reach any origin directly.
    pub(crate) hosts: std::collections::BTreeSet<String>,
    pub(crate) narrowed: bool,
}

/// CA variables common tools read, pointed at the bundle.
const CA_BUNDLE_VARIABLES: [&str; 5] = [
    "SSL_CERT_FILE",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "PIP_CERT",
    "GIT_SSL_CAINFO",
];
const PROXY_VARIABLES: [&str; 4] = ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"];

impl Egress {
    /// Variables Codex sets in every command: the CA, each placeholder, and, when commands reach
    /// the network directly, the proxy itself. Under a narrowed scope Codex points commands at
    /// its own managed proxy, which forwards to this one.
    pub(crate) fn command_environment(&self) -> Result<Vec<(String, String)>> {
        let path = |path: &Path| {
            path.to_str()
                .map(str::to_owned)
                .context("egress CA path must be UTF-8")
        };
        let mut variables = vec![];
        for name in CA_BUNDLE_VARIABLES {
            variables.push((name.to_owned(), path(&self.ca_bundle)?));
        }
        variables.push((
            "NODE_EXTRA_CA_CERTS".to_owned(),
            path(&self.ca_certificate)?,
        ));
        if !self.narrowed {
            for name in PROXY_VARIABLES {
                variables.push((name.to_owned(), self.proxy.clone()));
            }
            for name in ["NO_PROXY", "no_proxy"] {
                variables.push((name.to_owned(), "localhost,127.0.0.1,::1".to_owned()));
            }
        }
        for (name, placeholder) in &self.placeholders {
            variables.push((name.clone(), placeholder.clone()));
        }
        Ok(variables)
    }

    /// Variables of the Codex process itself. Under a narrowed scope its managed proxy reads the
    /// upstream proxy from them, and `NO_PROXY=*` keeps Codex's own model traffic direct.
    pub(crate) fn process_environment(&self) -> Vec<(String, String)> {
        if !self.narrowed {
            return vec![];
        }
        let mut variables: Vec<(String, String)> = PROXY_VARIABLES
            .iter()
            .map(|name| ((*name).to_owned(), self.proxy.clone()))
            .collect();
        variables.push(("NO_PROXY".to_owned(), "*".to_owned()));
        variables.push(("no_proxy".to_owned(), "*".to_owned()));
        variables
    }
}

/// A Run's path scope, resolved on this Worker Host.
#[derive(Clone, Default)]
pub(crate) struct Scope {
    pub(crate) files: supertag_protocol::v2::FileScope,
    /// Canonical outside directories: writable, then readable.
    pub(crate) outside_write: Vec<PathBuf>,
    pub(crate) outside_read: Vec<PathBuf>,
    /// The Attempt's output directory, which stays writable when Workspace writes are narrowed.
    pub(crate) output_directory: Option<PathBuf>,
}

impl Scope {
    fn narrows_writes(&self) -> bool {
        !self.files.write.is_empty()
    }
}

impl Policy {
    /// [`Policy::from_actions`] for `run`'s admitted actions. A refusal that tells the operator
    /// to grant an action says where: on the Tag, or on the Run's Project when its ceiling is
    /// what keeps the action from the Run.
    pub(crate) fn from_run(run: &supertag_protocol::v2::Run, disposable: bool) -> Result<Self> {
        let has = |name: &str| run.allowed_actions.iter().any(|action| action == name);
        ensure!(
            !has("web:fetch") || has("files:write"),
            "Codex runs web:fetch only with files:write. {}, or take web:fetch away",
            supertag_protocol::native_tools::grant_advice(run, &["files:write"])
        );
        Self::from_actions(&run.allowed_actions, disposable)
    }

    pub(crate) fn from_actions(actions: &[String], disposable: bool) -> Result<Self> {
        ensure!(
            actions.iter().all(|action| matches!(
                action.as_str(),
                "files:read"
                    | "files:write"
                    | "commands:execute"
                    | "web:search"
                    | "web:fetch"
                    | "workstream:post"
                    | "mailbox:send"
                    | "schedule:create"
            )),
            "Codex adapter cannot enforce the requested allowed actions"
        );
        let has = |name| actions.iter().any(|action| action == name);
        // Codex reads the Workspace in every sandbox mode, so it needs file access. Lanes leave
        // such Runs to other harnesses by the same rule.
        if let Some(reason) = supertag_protocol::native_tools::file_access_refusal(
            supertag_protocol::v2::HarnessKind::Codex,
            actions,
        ) {
            anyhow::bail!(reason);
        }
        let policy = Self {
            write: has("files:write"),
            commands: has("commands:execute"),
            search: has("web:search"),
            network: has("web:fetch"),
            writable_roots: vec![],
            scope: None,
            egress: None,
            memory: false,
            consolidate: None,
            remote: false,
            denied: vec![],
        };
        ensure!(
            !policy.write || disposable,
            "Codex files:write requires an isolated or explicitly disposable workspace"
        );
        ensure!(
            !policy.network || policy.write,
            "Codex runs web:fetch only with files:write. Grant the Tag files:write, or take \
             web:fetch away"
        );
        Ok(policy)
    }
}

/// Whether Codex runs commands only to read files: a Run with neither commands:execute nor
/// files:write. Codex has no file-reading tool of its own and reads with commands, as in its
/// read-only sandbox mode. Such a Run's commands run under the `supertag` profile from
/// `:read-only`: they write nothing, reach no network (web:fetch requires files:write), and read
/// none of the host's credentials.
pub(crate) fn reads_with_commands(policy: &Policy) -> bool {
    !policy.commands && !policy.write
}

/// Keep the event validator in sync with the tools actually enabled by
/// the sandbox profile. Read-only Codex uses the shell to read Skill files.
pub(crate) fn shell_enabled(policy: &Policy) -> bool {
    policy.commands || reads_with_commands(policy)
}

/// The Worker Host user's home from the password database. The adapter gives Codex a private
/// `HOME`, so `$HOME` does not name the directory a path scope's `~/` means.
pub(crate) fn user_home() -> Result<PathBuf> {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call and the buffer outlives `entry`'s strings.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    ensure!(
        status == 0 && !found.is_null() && !entry.pw_dir.is_null(),
        "could not find the Worker Host user's home directory"
    );
    // SAFETY: getpwuid_r succeeded, so pw_dir is a NUL-terminated string inside `buffer`.
    let home = unsafe { CStr::from_ptr(entry.pw_dir) };
    let home = PathBuf::from(std::ffi::OsStr::from_bytes(home.to_bytes()));
    ensure!(
        home.is_absolute(),
        "the Worker Host user's home is not absolute"
    );
    Ok(home)
}

/// Whether Codex may start its code-mode host. Code-mode-only models, every current Codex model,
/// run commands only through it. Native code-mode commands reached a non-loopback endpoint under
/// the limited network profile in the Codex 0.163.0 macOS integration probe, so it runs only when
/// the Run also admits web:fetch and the sandbox allows the network anyway.
///
/// A narrowed network scope keeps code mode: code-mode commands run under the same managed-proxy
/// profile and reach only the scope's hosts through the egress proxy (live probe on Codex
/// 0.163.0 with gpt-6-sol, 2026-11-17: the allowed origin passed through the egress proxy, another
/// origin got 403 from the managed proxy, a direct connection could not resolve, and code-mode
/// JavaScript has no fetch).
///
/// A Run that only reads keeps code mode too: its profile enables no network at all, so the
/// sandbox refuses every socket, code-mode commands included.
pub(crate) fn code_mode_host(policy: &Policy) -> bool {
    // In a remote sandbox no Codex sandbox limits the network, so code mode always works there.
    policy.commands && (policy.network || policy.remote) || reads_with_commands(policy)
}

/// The consolidation model of every Codex turn but the Tag's daily review: no model, so Codex's
/// consolidation agent fails at its first request and spends nothing.
///
/// `generate_memories=false` does not stop consolidation. Codex 0.163.0 (and 0.171.0) starts its
/// memory pipeline at every `turn/start` of a non-ephemeral thread with memories on, and phase 2
/// spawns a consolidation agent whenever the memory folder lacks `MEMORY.md` or a valid
/// `memory_summary.md`, or changed since the baseline it commits at the start of the Attempt
/// (`memories/write/src/phase2.rs`). A Tag's folder lacks them until a consolidation lands, so
/// every ordinary turn started one. Measured live on Codex 0.163.0, 2026-11-19: a one-line turn
/// of 12,964 tokens on gpt-5.6-luna started a gpt-5.6-terra agent that spent 121,944 more
/// (96,115 cached), unreported to the app-server client; with this model it made only refused
/// requests (404, no tokens) and Codex marked the job failed. Codex offers no switch for phase 2
/// alone: turning `features.memories` off would also take away the summary and memory tools.
pub(crate) const NO_CONSOLIDATION_MODEL: &str = "supertag-no-consolidation";

pub(crate) fn arguments(
    workspace: &Path,
    model: Option<&str>,
    effort: Option<&str>,
    policy: &Policy,
) -> Result<Vec<String>> {
    workspace
        .to_str()
        .context("Codex workspace path must be UTF-8")?;
    let mut args = vec!["app-server".into(), "--listen".into(), "stdio://".into()];
    if let Some(model) = model {
        ensure!(
            !model.is_empty() && model.len() <= 256 && !model.chars().any(char::is_control),
            "invalid Codex model selection"
        );
        args.extend([
            "--config".into(),
            format!("model={}", serde_json::to_string(model)?),
        ]);
    }
    if let Some(effort) = effort {
        ensure!(
            matches!(effort, "low" | "medium" | "high"),
            "invalid Codex reasoning effort"
        );
        args.extend([
            "--config".into(),
            format!("model_reasoning_effort={}", serde_json::to_string(effort)?),
        ]);
    }
    let mut configuration = vec![
        "approval_policy=\"never\"".into(),
        "agents.enabled=false".into(),
        "mcp_servers={}".into(),
        "project_doc_max_bytes=0".into(),
        "analytics.enabled=false".into(),
        // A model may select code-mode-only even when the feature is disabled.
        // Keep the admitted SuperTag namespace directly callable in that mode, and Codex's own
        // memory tools, which it otherwise offers only through the code-mode host.
        "features.code_mode.enabled=false".into(),
        format!(
            "features.code_mode.direct_only_tool_namespaces={}",
            if policy.memory {
                "[\"supertag\",\"memories\"]"
            } else {
                "[\"supertag\"]"
            }
        ),
    ];
    for feature in [
        "multi_agent",
        "multi_agent_v2",
        "enable_fanout",
        "apps",
        "enable_mcp_apps",
        "plugins",
        "plugin_sharing",
        "remote_plugin",
        "skill_mcp_dependency_install",
        "browser_use",
        "browser_use_external",
        "computer_use",
        "in_app_browser",
        "hooks",
        "code_mode_only",
        "code_mode_only_strict_3p_tools",
        "image_generation",
    ] {
        configuration.push(format!("features.{feature}=false"));
    }
    // Codex reads the Tag's memory and keeps notes with its memory tools. Only the Tag's daily
    // memory review runs Codex's own extraction and consolidation agents, which spend model
    // calls Codex doesn't report: the review turn is reported unpriced.
    configuration.push(format!("features.memories={}", policy.memory));
    if policy.memory {
        configuration.extend([
            // The pipeline whose folder, `memories`, SuperTag carries. Codex 0.163.0 defaults to
            // v1, but later releases select `memories_v2` on fresh profiles, which every
            // Attempt's Codex home is (`MemoriesToml::version`, `codex-rs/config/src/types.rs`).
            "memories.version=\"v1\"".into(),
            "memories.use_memories=true".into(),
            "memories.dedicated_tools=true".into(),
            format!(
                "memories.generate_memories={}",
                policy.consolidate.is_some()
            ),
        ]);
        if policy.consolidate.is_none() {
            configuration.push(format!(
                "memories.consolidation_model={}",
                serde_json::to_string(NO_CONSOLIDATION_MODEL)?
            ));
        }
    }
    configuration.push(format!(
        "features.code_mode_host={}",
        code_mode_host(policy)
    ));
    let commands = shell_enabled(policy);
    configuration.push(format!("features.shell_tool={commands}"));
    configuration.push(format!("features.unified_exec={commands}"));
    configuration.push(format!(
        "web_search=\"{}\"",
        // Provider-hosted search is egress outside a remote sandbox's relay.
        if policy.search && !policy.remote {
            "live"
        } else {
            "disabled"
        }
    ));
    if policy.remote {
        // The sandbox is the boundary: Codex's own sandbox cannot run inside it, and its managed
        // network proxy, here on the Worker Host, is unreachable from it. The sandbox's only route
        // out is SuperTag's egress relay, whose variables its commands already have.
        ensure!(
            policy.commands && policy.scope.is_none(),
            "Codex on a remote Workspace runs only Runs with commands:execute and no path scope"
        );
        configuration.extend(
            [
                "sandbox_mode=\"danger-full-access\"",
                "features.network_proxy.enabled=false",
            ]
            .map(str::to_owned),
        );
    } else {
        ensure!(
            !reads_with_commands(policy) || policy.writable_roots.is_empty(),
            "Codex read-write Workspace copies require files:write"
        );
        // Every local Run uses SuperTag's own `supertag` permission profile, so its filesystem
        // table (protected entries, Workspace copies, the path scope, the host's credentials)
        // applies whatever the network access. A Run that only reads gets no network grant.
        // A path scope that narrows Workspace writes starts from `:read-only` and grants each
        // write path explicitly.
        configuration.push("default_permissions=\"supertag\"".into());
        configuration.push(format!(
            "permissions.supertag.extends=\"{}\"",
            if workspace_writable(policy) {
                ":workspace"
            } else {
                ":read-only"
            }
        ));
        if let Some(egress) = policy.egress.as_ref().filter(|egress| egress.narrowed) {
            // A narrowed network scope: the sandbox allows only loopback, and Codex's managed
            // proxy allows only the scope's hosts and forwards each connection to the Attempt's
            // egress proxy, the upstream in the Codex process's HTTPS_PROXY, which checks the
            // origin, method, and credentials (probed on Codex 0.163.0).
            ensure!(
                !egress.hosts.is_empty(),
                "a narrowed network scope needs at least one host for Codex"
            );
            configuration.extend(
                [
                    "permissions.supertag.network.enabled=true",
                    "permissions.supertag.network.mode=\"full\"",
                    "permissions.supertag.network.allow_local_binding=true",
                    "permissions.supertag.network.allow_upstream_proxy=true",
                    "features.network_proxy.enabled=true",
                ]
                .map(str::to_owned),
            );
            configuration.push(format!(
                "{DOMAINS}={}",
                inline_table(
                    egress
                        .hosts
                        .iter()
                        .map(|host| (host.clone(), "allow".to_owned()))
                )?
            ));
        } else if policy.network {
            // web:fetch: direct, unrestricted outbound network, as Codex's legacy
            // `workspace-write` mode with `network_access`. Without the network proxy the
            // profile's network grant leaves sockets open (probed on Codex 0.163.0); the mode
            // only selects the proxy's policy, so it is stated for when one is configured.
            configuration.extend(
                [
                    "permissions.supertag.network.enabled=true",
                    "permissions.supertag.network.mode=\"full\"",
                    "permissions.supertag.network.allow_local_binding=true",
                    "features.network_proxy.enabled=false",
                ]
                .map(str::to_owned),
            );
        } else if policy.commands {
            // Exact legacy profile: permit loopback only for admitted commands and
            // deny external sockets via the limited network proxy's empty allowlist.
            configuration.extend(
                [
                    "permissions.supertag.network.enabled=true",
                    "permissions.supertag.network.mode=\"limited\"",
                    "permissions.supertag.network.allow_local_binding=true",
                    "features.network_proxy.enabled=true",
                ]
                .map(str::to_owned),
            );
        }
        let entries = filesystem(workspace, policy)?
            .iter()
            .map(|(path, access)| Ok(format!("{} = \"{access}\"", serde_json::to_string(path)?)))
            .collect::<Result<Vec<_>>>()?;
        configuration.push(format!(
            "permissions.supertag.filesystem={{ {} }}",
            entries.join(", ")
        ));
    }
    if let Some(egress) = policy.egress.as_ref().filter(|_| !policy.remote) {
        configuration.push(format!(
            "{COMMAND_ENVIRONMENT}={}",
            inline_table(egress.command_environment()?)?
        ));
    }
    for value in configuration {
        args.extend(["--config".into(), value]);
    }
    Ok(args)
}

const DOMAINS: &str = "permissions.supertag.network.domains";
const COMMAND_ENVIRONMENT: &str = "shell_environment_policy.set";

/// A TOML inline table of strings, `{ "key" = "value", ... }`.
fn inline_table(entries: impl IntoIterator<Item = (String, String)>) -> Result<String> {
    let entries = entries
        .into_iter()
        .map(|(key, value)| {
            Ok(format!(
                "{} = {}",
                serde_json::to_string(&key)?,
                serde_json::to_string(&value)?
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("{{ {} }}", entries.join(", ")))
}

/// The inline tables of [`arguments`], as JSON objects for a resumed thread.
fn table_value(key: &str, policy: &Policy) -> Result<Option<serde_json::Value>> {
    let Some(egress) = &policy.egress else {
        return Ok(None);
    };
    let entries: Vec<(String, String)> = match key {
        DOMAINS => egress
            .hosts
            .iter()
            .map(|host| (host.clone(), "allow".to_owned()))
            .collect(),
        COMMAND_ENVIRONMENT => egress.command_environment()?,
        _ => return Ok(None),
    };
    Ok(Some(serde_json::Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key, serde_json::Value::from(value)))
            .collect(),
    )))
}

/// Reapply the current Run's policy when resuming a native thread. Native
/// history cannot select the new Attempt's model, tools, or sandbox.
pub(crate) fn thread_parameters(
    workspace: &Path,
    policy: &Policy,
    args: &[String],
) -> Result<serde_json::Value> {
    let mut configuration = serde_json::Map::new();
    for pair in args.windows(2).filter(|pair| pair[0] == "--config") {
        let (key, raw) = pair[1]
            .split_once('=')
            .context("invalid owned Codex configuration")?;
        let value = if let Some(table) = table_value(key, policy)? {
            table
        } else if key == "permissions.supertag.filesystem" {
            serde_json::Value::Object(
                filesystem(workspace, policy)?
                    .into_iter()
                    .map(|(path, access)| (path, serde_json::Value::from(access)))
                    .collect(),
            )
        } else {
            serde_json::from_str(raw).context("invalid owned Codex configuration")?
        };
        configuration.insert(key.to_owned(), value);
    }
    let mut params = serde_json::json!({
        "cwd": workspace,
        "approvalPolicy": "never",
        "config": configuration,
    });
    if let Some(model) = configuration.get("model") {
        params["model"] = model.clone();
    }
    if let Some(sandbox) = configuration.get("sandbox_mode") {
        params["sandbox"] = sandbox.clone();
    }
    Ok(params)
}

/// The entries Codex 0.163.0's built-in `:workspace` profile keeps read-only in each writable
/// root, whether or not they exist (probed with `codex sandbox -P :workspace`).
const PROTECTED_ENTRIES: [&str; 4] = [".git", ".codex", ".agents", ".aws"];

/// Filesystem rules of the `supertag` permission profile. In the Workspace and each read-write
/// Workspace copy, every entry Codex protects by default stays read-only: `.git` (a directory, a
/// linked worktree's `gitdir:` file, or absent), `.codex`, `.agents`, and `.aws`. So do the Git
/// directories a `gitdir:` file names. SuperTag and the Worker Host later run `git` there outside
/// the sandbox.
///
/// Codex 0.163.0 protects these entries for its built-in profiles, but a profile that `extends`
/// `:workspace` loses that protection when the Workspace lies under another writable root such as
/// `/tmp` or `$TMPDIR` (openai/codex#52620), so the grants are always explicit. A grant for an
/// absent entry also keeps a sandboxed command from creating it where the Workspace is writable.
fn filesystem(workspace: &Path, policy: &Policy) -> Result<Vec<(String, &'static str)>> {
    let utf8 = |path: &Path, what: &str| {
        path.to_str()
            .map(str::to_owned)
            .with_context(|| format!("{what} must be UTF-8"))
    };
    let mut entries = PROTECTED_ENTRIES
        .iter()
        .map(|name| Ok((utf8(&workspace.join(name), "Workspace path")?, "read")))
        .collect::<Result<Vec<_>>>()?;
    for directory in pointed_git_directories(workspace)? {
        entries.push((utf8(&directory, "Git directory path")?, "read"));
    }
    for root in &policy.writable_roots {
        ensure!(root.is_absolute(), "Workspace copy path must be absolute");
        entries.push((utf8(root, "Workspace copy path")?, "write"));
        for name in PROTECTED_ENTRIES {
            entries.push((utf8(&root.join(name), "Workspace copy path")?, "read"));
        }
    }
    if let Some(scope) = &policy.scope {
        entries.extend(scoped_entries(workspace, policy, scope)?);
    }
    for path in &policy.denied {
        entries.push((utf8(path, "Denied path")?, "deny"));
    }
    // One grant per path, the strongest: a path scope never weakens a protected entry.
    let strength = |access: &str| match access {
        "deny" => 2,
        "read" => 1,
        _ => 0,
    };
    let mut unique: Vec<(String, &'static str)> = Vec::with_capacity(entries.len());
    for (path, access) in entries {
        match unique.iter_mut().find(|(existing, _)| *existing == path) {
            Some(entry) if strength(access) > strength(entry.1) => entry.1 = access,
            Some(_) => {}
            None => unique.push((path, access)),
        }
    }
    if policy.scope.is_some() && !workspace_writable(policy) {
        unique = without_absent_mount_points(workspace, unique);
    }
    Ok(unique)
}

/// Whether the profile lets the Run write anywhere in the Workspace: it extends `:workspace`.
fn workspace_writable(policy: &Policy) -> bool {
    policy.write && !policy.scope.as_ref().is_some_and(Scope::narrows_writes)
}

/// Drop `read` and `deny` entries for Workspace paths that do not exist, where a path scope
/// leaves the Workspace itself read-only. On Linux, Codex 0.163.0's bubblewrap sandbox creates a mount point
/// for each such entry and fails to start when its parent is read-only.
///
/// An absent path that no write grant covers cannot be created, so its entry adds nothing. One
/// under a write path can be: its `read` entry stays, since bubblewrap mounts that one. A `deny`
/// entry there is dropped on Linux only. The agent can then create that path and read what it
/// wrote, as with a hidden glob Codex snapshots at start, and the delivery check refuses it.
fn without_absent_mount_points(
    workspace: &Path,
    entries: Vec<(String, &'static str)>,
) -> Vec<(String, &'static str)> {
    let writable: Vec<PathBuf> = entries
        .iter()
        .filter(|(path, access)| *access == "write" && !path.starts_with(':'))
        .map(|(path, _)| PathBuf::from(path))
        .collect();
    entries
        .into_iter()
        .filter(|(path, access)| {
            let candidate = Path::new(path);
            if *access == "write"
                || path.contains(['*', '?'])
                || !candidate.starts_with(workspace)
                || candidate.symlink_metadata().is_ok()
            {
                return true;
            }
            let creatable = writable
                .iter()
                .any(|root| candidate != root && candidate.starts_with(root));
            creatable && (*access == "read" || cfg!(not(target_os = "linux")))
        })
        .collect()
}

/// The profile entries for a Run's path scope. SuperTag's pattern semantics, translated:
/// a write path is an exact path or subtree; a read-only entry stays readable; a hidden entry
/// is denied with its whole subtree. A literal deny covers its subtree already; a glob also gets
/// `<glob>/**`, because Codex matches a deny glob against the path itself only. Outside
/// directories are already canonical.
fn scoped_entries(
    workspace: &Path,
    policy: &Policy,
    scope: &Scope,
) -> Result<Vec<(String, &'static str)>> {
    let utf8 = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .context("path scope entry must be UTF-8")
    };
    let inside = |entry: &str| workspace.join(entry.trim_end_matches('/'));
    let mut entries = vec![];
    if policy.write && scope.narrows_writes() {
        // The temporary directory stays writable for tools. The Workspace itself is named
        // read-only, which outranks `:tmpdir` when the Workspace lies inside it.
        entries.push((":tmpdir".to_owned(), "write"));
        entries.push((utf8(workspace)?, "read"));
        for entry in &scope.files.write {
            entries.push((utf8(&inside(entry))?, "write"));
        }
        if let Some(output) = &scope.output_directory {
            entries.push((utf8(output)?, "write"));
        }
    }
    if policy.write {
        for path in &scope.outside_write {
            entries.push((utf8(path)?, "write"));
        }
    }
    for path in scope.outside_read.iter().chain(if policy.write {
        &[][..]
    } else {
        &scope.outside_write[..]
    }) {
        entries.push((utf8(path)?, "read"));
    }
    for entry in &scope.files.read_only {
        entries.push((utf8(&inside(entry))?, "read"));
    }
    for entry in &scope.files.hidden {
        let path = utf8(&inside(entry))?;
        // A literal deny already covers its subtree. Adding `<literal>/**` would make Linux's
        // bubblewrap mask each file inside a directory it has already masked, which fails to
        // start the sandbox (Codex 0.163.0).
        if entry.contains(['*', '?']) {
            entries.push((format!("{path}/**"), "deny"));
        }
        entries.push((path, "deny"));
    }
    Ok(entries)
}

/// The Git directories a `gitdir:` pointer at `<workspace>/.git` names: its own Git directory
/// and, for a linked worktree, the common Git directory. A `.git` directory, or no `.git`,
/// names none.
pub(crate) fn pointed_git_directories(workspace: &Path) -> Result<Vec<PathBuf>> {
    let marker = match std::fs::read_to_string(workspace.join(".git")) {
        Ok(value) => value,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::IsADirectory
            ) =>
        {
            return Ok(vec![]);
        }
        Err(_) => return Err(anyhow::anyhow!("could not inspect workspace Git metadata")),
    };
    let directory = marker
        .trim()
        .strip_prefix("gitdir: ")
        .context("workspace Git pointer is invalid")?;
    let directory = workspace
        .join(directory)
        .canonicalize()
        .context("could not resolve workspace Git directory")?;
    let common = match std::fs::read_to_string(directory.join("commondir")) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(vec![directory]);
        }
        Err(_) => return Err(anyhow::anyhow!("could not inspect common Git directory")),
    };
    let common = directory
        .join(common.trim())
        .canonicalize()
        .context("could not resolve common Git directory")?;
    Ok(if directory.starts_with(&common) {
        vec![common]
    } else {
        vec![directory, common]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// Codex's `:workspace` profile reads the whole disk, so the profile denies the home's
    /// credential folders and SuperTag's saved Gateways, but never the Workspace or a missing path.
    #[test]
    fn commands_cannot_read_the_hosts_credentials_or_saved_gateways() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().canonicalize()?;
        for entry in [".ssh", ".config/supertag"] {
            std::fs::create_dir_all(home.join(entry))?;
        }
        // The default layout: the host's state, with this Run's checkout and Codex home inside it.
        let state = home.join(".supertag");
        let slot = state.join("hosts/h/slots/0");
        let workspace = slot.join("workspaces/w/checkouts/c");
        let codex_home = slot.join("adapter-attempt-1/codex");
        for directory in [
            &workspace,
            &codex_home,
            &slot.join("workspaces/w/checkouts/other"),
            &state.join("hosts/h/slots/1"),
            &state.join("hosts/other"),
        ] {
            std::fs::create_dir_all(directory)?;
        }
        let sign_in = codex_home.join("auth.json");
        for file in [
            &sign_in,
            &state.join(".env"),
            &state.join("runtime.sqlite3"),
            &state.join("hosts/h/enrollment.json"),
        ] {
            std::fs::write(file, "secret")?;
        }
        let denied = denied_paths(
            &home,
            &[sign_in.as_path(), state.as_path()],
            &[workspace.as_path(), codex_home.as_path()],
        );
        for path in [
            home.join(".ssh"),
            home.join(".config/supertag"),
            state.join(".env"),
            state.join("runtime.sqlite3"),
            state.join("hosts/other"),
            state.join("hosts/h/enrollment.json"),
            state.join("hosts/h/slots/1"),
            slot.join("workspaces/w/checkouts/other"),
            sign_in.clone(),
        ] {
            assert!(denied.contains(&path), "{} in {denied:?}", path.display());
        }
        // Never the way down to the Run's own files, nor the files themselves.
        for path in [&state, &slot, &workspace, &codex_home] {
            assert!(!denied.contains(path), "{}", path.display());
        }
        assert_eq!(
            denied.len(),
            denied
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        );

        let mut policy = Policy::from_actions(&actions(&["files:read", "commands:execute"]), true)?;
        policy.denied = denied;
        let entries = filesystem(&workspace, &policy)?;
        for path in [state.join("hosts/h/enrollment.json"), sign_in] {
            assert!(
                entries.contains(&(path.to_str().unwrap().to_owned(), "deny")),
                "{}",
                path.display()
            );
        }
        Ok(())
    }

    /// Codex has no file-reading tool, and every current model runs tools only through code mode,
    /// so a Run with files:read alone reads with commands in code mode: under the `supertag`
    /// profile from `:read-only`, with the host's credentials denied and no network grant.
    #[test]
    fn files_read_alone_reads_with_offline_read_only_commands() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let secret = tempfile::tempdir()?;
        for granted in [&["files:read"][..], &["files:read", "web:search"]] {
            let mut policy = Policy::from_actions(&actions(granted), false)?;
            policy.denied = vec![secret.path().to_path_buf()];
            assert!(reads_with_commands(&policy) && code_mode_host(&policy));
            let args = arguments(workspace.path(), None, None, &policy)?;
            for setting in [
                "features.code_mode_host=true",
                "features.shell_tool=true",
                "features.unified_exec=true",
                "default_permissions=\"supertag\"",
                "permissions.supertag.extends=\":read-only\"",
            ] {
                assert!(args.contains(&setting.to_owned()), "{setting}");
            }
            assert!(!args.iter().any(|arg| arg.contains("network")
                || arg.starts_with("sandbox_mode")
                || arg.starts_with("shell_environment_policy")));
            let table = grants(workspace.path(), &policy)?;
            assert_eq!(table[secret.path().to_str().unwrap()], "deny");
            assert!(
                !table
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|access| access == "write")
            );
        }
        // Commands or writes take a Run out of this mode; web:fetch is refused without writes.
        for granted in [
            &["files:read", "commands:execute"][..],
            &["files:read", "files:write"],
        ] {
            assert!(!reads_with_commands(&Policy::from_actions(
                &actions(granted),
                true
            )?));
        }
        let refused = Policy::from_actions(&actions(&["files:read", "web:fetch"]), true)
            .err()
            .unwrap();
        assert!(refused.to_string().contains("Grant the Tag files:write"));
        // A Project's Run is told of its Project's ceiling, which is what keeps the action
        // from it.
        let run = supertag_protocol::v2::Run {
            allowed_actions: actions(&["files:read", "web:fetch"]),
            policy_snapshot: Some(supertag_protocol::v2::RunPolicySnapshot {
                runtime_authority: Some(supertag_protocol::v2::RunRuntimeAuthority {
                    actions: actions(&["files:read", "web:fetch"]),
                    project_id: Some("launch".into()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let refused = Policy::from_run(&run, true)
            .err()
            .expect("web:fetch without files:write is refused")
            .to_string();
        assert!(
            refused.contains(
                "supertag project set-runtime-actions launch --runtime-action files:read --runtime-action files:write --runtime-action web:fetch"
            ),
            "{refused}"
        );
        Ok(())
    }

    /// On a remote Workspace the sandbox is the boundary: no Codex sandbox, no managed proxy, no
    /// provider-hosted search, and code mode without web:fetch.
    #[test]
    fn a_remote_workspace_runs_codex_unsandboxed_inside_its_sandbox() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let mut policy = Policy::from_actions(
            &actions(&[
                "files:read",
                "files:write",
                "commands:execute",
                "web:search",
            ]),
            true,
        )?;
        policy.remote = true;
        policy.egress = Some(Egress::default());
        let args = arguments(workspace.path(), None, None, &policy)?;
        for setting in [
            "sandbox_mode=\"danger-full-access\"",
            "features.network_proxy.enabled=false",
            "web_search=\"disabled\"",
            "features.code_mode_host=true",
        ] {
            assert!(args.contains(&setting.to_owned()), "{setting}");
        }
        assert!(
            !args.iter().any(|arg| arg.starts_with("default_permissions")
                || arg.starts_with("permissions.")
                || arg.starts_with("shell_environment_policy"))
        );
        let thread = thread_parameters(workspace.path(), &policy, &args)?;
        assert_eq!(thread["sandbox"], "danger-full-access");
        // Without commands, or with a path scope, Codex has nothing to keep it in bounds there.
        let mut read_only = Policy::from_actions(&actions(&["files:read"]), true)?;
        read_only.remote = true;
        assert!(arguments(workspace.path(), None, None, &read_only).is_err());
        policy.scope = Some(Scope::default());
        assert!(arguments(workspace.path(), None, None, &policy).is_err());
        Ok(())
    }

    /// A project Codex trusts loads its own `.codex/config.toml`, which can add MCP servers. On a
    /// remote Workspace that file is the Run's to write, so no setting may ever trust a project.
    #[test]
    fn no_configuration_marks_a_project_trusted() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        for granted in [
            &["files:read"][..],
            &["files:read", "files:write"],
            &["files:read", "files:write", "commands:execute"],
            &["files:read", "files:write", "commands:execute", "web:fetch"],
        ] {
            let policy = Policy::from_actions(&actions(granted), true)?;
            for argument in arguments(workspace.path(), None, None, &policy)? {
                assert!(
                    !argument.starts_with("projects") && !argument.contains("trust_level"),
                    "{argument}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn codex_memory_reads_and_keeps_notes_and_generates_only_in_the_review() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let mut policy = Policy::from_actions(&actions(&["files:read"]), false)?;
        let without = arguments(workspace.path(), None, None, &policy)?;
        assert!(without.contains(&"features.memories=false".to_owned()));
        assert!(
            !without
                .iter()
                .any(|argument| argument.starts_with("memories."))
        );
        policy.memory = true;
        let with = arguments(workspace.path(), None, None, &policy)?;
        for setting in [
            "features.memories=true",
            "memories.version=\"v1\"",
            "memories.use_memories=true",
            "memories.dedicated_tools=true",
            "memories.generate_memories=false",
            "features.code_mode.direct_only_tool_namespaces=[\"supertag\",\"memories\"]",
        ] {
            assert!(with.contains(&setting.to_owned()), "{setting}");
        }
        assert!(!with.contains(&"features.memories=false".to_owned()));
        // An ordinary turn's consolidation agent, which Codex starts anyway, has no model.
        assert!(
            with.contains(&"memories.consolidation_model=\"supertag-no-consolidation\"".to_owned())
        );
        // Only the Tag's daily review runs Codex's own consolidation, with Codex's model.
        policy.consolidate = Some(workspace.path().to_path_buf());
        let review = arguments(workspace.path(), None, None, &policy)?;
        assert!(review.contains(&"memories.generate_memories=true".to_owned()));
        assert!(
            !review
                .iter()
                .any(|argument| argument.starts_with("memories.consolidation_model"))
        );
        Ok(())
    }

    #[test]
    fn read_write_copies_are_the_only_extra_writable_roots() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let mut policy = Policy::from_actions(&actions(&["files:read", "files:write"]), true)?;
        policy.writable_roots = vec![PathBuf::from("/mnt/data \"quoted\"")];
        let args = arguments(workspace.path(), None, None, &policy)?;
        let copy = "/mnt/data \"quoted\"";
        let mut expected = protected(workspace.path());
        expected.push((copy.into(), "write"));
        expected.extend(protected(Path::new(copy)));
        let listed = expected
            .iter()
            .map(|(path, access)| {
                format!("{} = \"{access}\"", serde_json::to_string(path).unwrap())
            })
            .collect::<Vec<_>>();
        assert!(args.contains(&format!(
            "permissions.supertag.filesystem={{ {} }}",
            listed.join(", ")
        )));
        assert!(args.contains(&"permissions.supertag.extends=\":workspace\"".into()));
        let params = thread_parameters(workspace.path(), &policy, &args)?;
        assert_eq!(
            params["config"]["permissions.supertag.filesystem"],
            object(expected, &[])
        );
        // A read-only Run cannot be given a writable copy.
        let mut read_only = Policy::from_actions(&actions(&["files:read"]), false)?;
        read_only.writable_roots = policy.writable_roots.clone();
        assert!(arguments(workspace.path(), None, None, &read_only).is_err());
        read_only.writable_roots.clear();
        let args = arguments(workspace.path(), None, None, &read_only)?;
        assert!(args.contains(&"permissions.supertag.extends=\":read-only\"".into()));
        assert_eq!(
            thread_parameters(workspace.path(), &read_only, &args)?["config"]["permissions.supertag.filesystem"],
            object(protected(workspace.path()), &[])
        );
        Ok(())
    }

    fn git(directory: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .current_dir(directory)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// The entries Codex protects by default in `root`, in grant order.
    fn protected(root: &Path) -> Vec<(String, &'static str)> {
        PROTECTED_ENTRIES
            .iter()
            .map(|name| (root.join(name).to_str().unwrap().to_owned(), "read"))
            .collect()
    }

    /// `entries` and then each of `extra` read-only, as a JSON object.
    fn object(mut entries: Vec<(String, &'static str)>, extra: &[&Path]) -> serde_json::Value {
        entries.extend(
            extra
                .iter()
                .map(|path| (path.to_str().unwrap().to_owned(), "read")),
        );
        serde_json::Value::Object(
            entries
                .into_iter()
                .map(|(path, access)| (path, access.into()))
                .collect(),
        )
    }

    fn grants(workspace: &Path, policy: &Policy) -> Result<serde_json::Value> {
        let args = arguments(workspace, None, None, policy)?;
        let resumed = thread_parameters(workspace, policy, &args)?;
        Ok(resumed["config"]["permissions.supertag.filesystem"].clone())
    }

    /// Every supertag profile names the Workspace's `.git`, whatever its shape, and the other
    /// entries Codex protects by default read-only, and a
    /// resumed thread gets the same grants.
    #[test]
    fn every_supertag_profile_keeps_workspace_git_metadata_read_only() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path().canonicalize()?;
        for granted in [&["files:write"][..], &["commands:execute"]] {
            let policy = Policy::from_actions(&actions(granted), true)?;
            // No `.git`: the grant still keeps a command from creating one.
            let plain = root.join("plain");
            std::fs::create_dir_all(&plain)?;
            assert_eq!(grants(&plain, &policy)?, object(protected(&plain), &[]));
            // A full clone: its `.git` directory.
            let clone = root.join("clone");
            if !clone.exists() {
                std::fs::create_dir(&clone)?;
                git(&clone, &["init", "--quiet"]);
                git(
                    &clone,
                    &["commit", "--quiet", "--allow-empty", "-m", "initial"],
                );
                git(&clone, &["worktree", "add", "--quiet", "../linked"]);
                git(
                    &root,
                    &[
                        "init",
                        "--quiet",
                        "--separate-git-dir",
                        "separate.git",
                        "separated",
                    ],
                );
            }
            assert_eq!(grants(&clone, &policy)?, object(protected(&clone), &[]));
            // A linked worktree: the pointer file and the common directory, which holds the
            // worktree's own Git directory.
            let linked = root.join("linked");
            assert_eq!(
                grants(&linked, &policy)?,
                object(protected(&linked), &[&clone.join(".git")])
            );
            // A separate Git directory outside the Workspace.
            let separated = root.join("separated");
            assert_eq!(
                grants(&separated, &policy)?,
                object(protected(&separated), &[&root.join("separate.git")])
            );
        }
        Ok(())
    }

    fn scope(files: supertag_protocol::v2::FileScope) -> Scope {
        Scope {
            files,
            ..Default::default()
        }
    }

    /// A path scope maps onto the profile: narrowed writes start from `:read-only`, read-only
    /// entries stay `read`, hidden globs deny their subtree too, and the protected entries
    /// stay. A resumed thread gets the same table.
    #[test]
    fn a_path_scope_extends_the_supertag_profile() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let ws = workspace.path().canonicalize()?;
        let at = |entry: &str| ws.join(entry).to_str().unwrap().to_owned();
        // Under a read-only Workspace only existing entries are listed; see the absent case below.
        std::fs::create_dir_all(ws.join(".git"))?;
        std::fs::create_dir_all(ws.join("secrets"))?;
        let existing_protected = || vec![(at(".git"), "read")];
        let mut policy = Policy::from_actions(
            &actions(&["files:read", "files:write", "commands:execute"]),
            true,
        )?;
        let mut narrowed = scope(supertag_protocol::v2::FileScope {
            write: vec!["src/".into(), "package.json".into()],
            read_only: vec!["src/generated/".into(), ".git/".into()],
            hidden: vec!["**/.env".into(), "secrets/".into()],
            ..Default::default()
        });
        narrowed.outside_write = vec![PathBuf::from("/opt/cache")];
        narrowed.outside_read = vec![PathBuf::from("/opt/data")];
        narrowed.output_directory = Some(ws.join(".supertag/outputs/a"));
        policy.scope = Some(narrowed);
        let args = arguments(&ws, None, None, &policy)?;
        assert!(args.contains(&"permissions.supertag.extends=\":read-only\"".into()));
        let mut expected = existing_protected();
        expected.extend([
            (":tmpdir".to_owned(), "write"),
            (ws.to_str().unwrap().to_owned(), "read"),
            (at("src"), "write"),
            (at("package.json"), "write"),
            (at(".supertag/outputs/a"), "write"),
            ("/opt/cache".to_owned(), "write"),
            ("/opt/data".to_owned(), "read"),
            (at("src/generated"), "read"),
            (format!("{}/**", at("**/.env")), "deny"),
            (at("**/.env"), "deny"),
            (at("secrets"), "deny"),
        ]);
        assert_eq!(grants(&ws, &policy)?, object(expected.clone(), &[]));
        // A whole-Workspace write keeps `:workspace` and adds only the narrowing entries.
        policy.scope = Some(scope(supertag_protocol::v2::FileScope {
            read_only: vec!["Cargo.lock".into()],
            ..Default::default()
        }));
        let args = arguments(&ws, None, None, &policy)?;
        assert!(args.contains(&"permissions.supertag.extends=\":workspace\"".into()));
        let mut expected = protected(&ws);
        expected.push((at("Cargo.lock"), "read"));
        assert_eq!(grants(&ws, &policy)?, object(expected, &[]));
        // Hiding `.git` strengthens its protected entry instead of duplicating it.
        policy.scope = Some(scope(supertag_protocol::v2::FileScope {
            hidden: vec![".git/".into()],
            ..Default::default()
        }));
        let table = grants(&ws, &policy)?;
        assert_eq!(table[at(".git")], "deny");
        // A read-only Run with a scope uses the profile too, so hidden entries apply.
        let mut reader = Policy::from_actions(&actions(&["files:read"]), false)?;
        reader.scope = Some(scope(supertag_protocol::v2::FileScope {
            hidden: vec!["secrets/".into()],
            ..Default::default()
        }));
        let args = arguments(&ws, None, None, &reader)?;
        assert!(args.contains(&"permissions.supertag.extends=\":read-only\"".into()));
        assert!(!args.contains(&"sandbox_mode=\"read-only\"".into()));
        // web:fetch keeps the same profile and table and adds direct outbound network.
        let mut fetch = Policy::from_actions(
            &actions(&["files:write", "commands:execute", "web:fetch"]),
            true,
        )?;
        fetch.scope = Some(scope(supertag_protocol::v2::FileScope {
            write: vec!["src/".into()],
            hidden: vec!["secrets/".into()],
            ..Default::default()
        }));
        let args = arguments(&ws, None, None, &fetch)?;
        assert!(args.contains(&"permissions.supertag.extends=\":read-only\"".into()));
        let mut expected = existing_protected();
        expected.extend([
            (":tmpdir".to_owned(), "write"),
            (ws.to_str().unwrap().to_owned(), "read"),
            (at("src"), "write"),
            (at("secrets"), "deny"),
        ]);
        assert_eq!(grants(&ws, &fetch)?, object(expected, &[]));
        Ok(())
    }

    /// web:fetch moves onto the `supertag` profile: direct outbound network without the proxy,
    /// no legacy `sandbox_mode`, and the same filesystem table, including Workspace copies. A
    /// resumed thread reapplies all of it.
    #[test]
    fn web_fetch_grants_network_on_the_supertag_profile() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let ws = workspace.path().canonicalize()?;
        let copy = PathBuf::from("/mnt/copy");
        for granted in [
            &["files:write", "web:fetch"][..],
            &["files:write", "commands:execute", "web:fetch"],
        ] {
            let mut policy = Policy::from_actions(&actions(granted), true)?;
            policy.writable_roots = vec![copy.clone()];
            let args = arguments(&ws, None, None, &policy)?;
            for expected in [
                "default_permissions=\"supertag\"",
                "permissions.supertag.extends=\":workspace\"",
                "permissions.supertag.network.enabled=true",
                "permissions.supertag.network.mode=\"full\"",
                "features.network_proxy.enabled=false",
            ] {
                assert!(args.contains(&expected.to_owned()), "{expected}: {args:?}");
            }
            assert!(
                !args.iter().any(|arg| arg.starts_with("sandbox_mode")
                    || arg.starts_with("sandbox_workspace_write"))
            );
            let mut expected = protected(&ws);
            expected.push((copy.to_str().unwrap().to_owned(), "write"));
            expected.extend(protected(&copy));
            assert_eq!(grants(&ws, &policy)?, object(expected, &[]));
            let resumed = thread_parameters(&ws, &policy, &args)?;
            assert!(resumed.get("sandbox").is_none());
            assert_eq!(
                resumed["config"]["permissions.supertag.network.enabled"],
                true
            );
            assert_eq!(resumed["config"]["features.network_proxy.enabled"], false);
        }
        Ok(())
    }

    fn egress(narrowed: bool) -> Egress {
        Egress {
            proxy: "http://supertag:pw@127.0.0.1:4100".into(),
            ca_certificate: "/state/egress/ca.pem".into(),
            ca_bundle: "/state/egress/bundle.pem".into(),
            placeholders: [(
                "GITHUB_TOKEN".to_owned(),
                "supertag-credential-github-x".to_owned(),
            )]
            .into(),
            hosts: if narrowed {
                ["api.github.com".to_owned(), "pypi.org".to_owned()].into()
            } else {
                Default::default()
            },
            narrowed,
        }
    }

    #[test]
    fn a_narrowed_network_scope_sends_commands_through_the_managed_and_egress_proxies() -> Result<()>
    {
        let workspace = tempfile::tempdir()?;
        let ws = workspace.path().canonicalize()?;
        let mut policy = Policy::from_actions(
            &actions(&["files:write", "commands:execute", "web:fetch"]),
            true,
        )?;
        policy.egress = Some(egress(true));
        let args = arguments(&ws, None, None, &policy)?;
        for expected in [
            "permissions.supertag.network.enabled=true",
            "permissions.supertag.network.mode=\"full\"",
            "permissions.supertag.network.allow_upstream_proxy=true",
            "features.network_proxy.enabled=true",
            "permissions.supertag.network.domains={ \"api.github.com\" = \"allow\", \"pypi.org\" = \"allow\" }",
            // Code-mode commands run under the same profile.
            "features.code_mode_host=true",
        ] {
            assert!(args.contains(&expected.to_owned()), "{expected}: {args:?}");
        }
        let environment = args
            .iter()
            .find(|arg| arg.starts_with("shell_environment_policy.set="))
            .unwrap();
        assert!(environment.contains("\"SSL_CERT_FILE\" = \"/state/egress/bundle.pem\""));
        assert!(environment.contains("\"NODE_EXTRA_CA_CERTS\" = \"/state/egress/ca.pem\""));
        assert!(environment.contains("\"GITHUB_TOKEN\" = \"supertag-credential-github-x\""));
        // Codex points commands at its own managed proxy; the password stays in Codex's process.
        assert!(!environment.contains("HTTPS_PROXY"), "{environment}");
        let process = policy.egress.as_ref().unwrap().process_environment();
        assert!(process.contains(&(
            "HTTPS_PROXY".into(),
            "http://supertag:pw@127.0.0.1:4100".into()
        )));
        assert!(process.contains(&("NO_PROXY".into(), "*".into())));
        let resumed = thread_parameters(&ws, &policy, &args)?;
        assert_eq!(
            resumed["config"]["permissions.supertag.network.domains"]["pypi.org"],
            "allow"
        );
        assert_eq!(
            resumed["config"]["shell_environment_policy.set"]["GITHUB_TOKEN"],
            "supertag-credential-github-x"
        );
        Ok(())
    }

    #[test]
    fn a_credential_only_scope_keeps_direct_network_and_offers_the_proxy() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let ws = workspace.path().canonicalize()?;
        let mut policy = Policy::from_actions(
            &actions(&["files:write", "commands:execute", "web:fetch"]),
            true,
        )?;
        policy.egress = Some(egress(false));
        let args = arguments(&ws, None, None, &policy)?;
        assert!(args.contains(&"features.network_proxy.enabled=false".to_owned()));
        assert!(args.contains(&"features.code_mode_host=true".to_owned()));
        assert!(!args.iter().any(|arg| arg.contains("network.domains")));
        let environment = args
            .iter()
            .find(|arg| arg.starts_with("shell_environment_policy.set="))
            .unwrap();
        assert!(environment.contains("\"HTTPS_PROXY\" = \"http://supertag:pw@127.0.0.1:4100\""));
        assert!(environment.contains("\"NO_PROXY\" = \"localhost,127.0.0.1,::1\""));
        assert!(
            policy
                .egress
                .as_ref()
                .unwrap()
                .process_environment()
                .is_empty()
        );
        Ok(())
    }

    /// Under a read-only Workspace, an entry for an absent path is listed only when a write path
    /// covers it, so it could be created: Codex's Linux sandbox cannot mount over an absent path
    /// in a read-only directory. A covered absent hidden path stays denied except on Linux.
    #[test]
    fn a_read_only_workspace_lists_only_entries_that_exist_or_can_be_created() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let ws = workspace.path().canonicalize()?;
        let at = |entry: &str| ws.join(entry).to_str().unwrap().to_owned();
        std::fs::create_dir_all(ws.join("src"))?;
        std::fs::write(ws.join(".env"), "KEY=1\n")?;
        let mut policy =
            Policy::from_actions(&actions(&["files:write", "commands:execute"]), true)?;
        policy.scope = Some(scope(supertag_protocol::v2::FileScope {
            write: vec!["src/".into()],
            read_only: vec!["src/generated/".into(), "docs/".into()],
            hidden: vec![
                ".env".into(),
                "secrets/".into(),
                "src/secret".into(),
                "**/.npmrc".into(),
            ],
            ..Default::default()
        }));
        let mut expected = vec![
            (":tmpdir".to_owned(), "write"),
            (ws.to_str().unwrap().to_owned(), "read"),
            (at("src"), "write"),
            (at("src/generated"), "read"),
            (at(".env"), "deny"),
        ];
        if cfg!(not(target_os = "linux")) {
            expected.push((at("src/secret"), "deny"));
        }
        expected.extend([
            (format!("{}/**", at("**/.npmrc")), "deny"),
            (at("**/.npmrc"), "deny"),
        ]);
        assert_eq!(grants(&ws, &policy)?, object(expected, &[]));
        // A whole-Workspace write keeps every entry: Codex mounts over absent paths there.
        policy.scope = Some(scope(supertag_protocol::v2::FileScope {
            hidden: vec!["secrets/".into()],
            ..Default::default()
        }));
        let mut expected = protected(&ws);
        expected.push((at("secrets"), "deny"));
        assert_eq!(grants(&ws, &policy)?, object(expected, &[]));
        Ok(())
    }

    #[test]
    fn finds_the_users_home_in_the_password_database() -> Result<()> {
        assert!(user_home()?.is_absolute());
        Ok(())
    }

    #[test]
    fn writing_or_running_commands_implies_reading() -> Result<()> {
        for granted in [
            &["files:write"][..],
            &["commands:execute"],
            &["files:write", "commands:execute"],
        ] {
            let policy = Policy::from_actions(&actions(granted), true)?;
            assert_eq!(policy.write, granted.contains(&"files:write"));
            assert_eq!(policy.commands, granted.contains(&"commands:execute"));
        }
        // Codex cannot run without reading the Workspace, so it refuses a Run with no file access.
        assert!(Policy::from_actions(&actions(&["web:search"]), true).is_err());
        Ok(())
    }

    #[test]
    fn schedule_create_offers_tools_and_changes_no_sandbox_permission() -> Result<()> {
        let plain = Policy::from_actions(&actions(&["files:read"]), false)?;
        let scheduling = Policy::from_actions(&actions(&["files:read", "schedule:create"]), false)?;
        assert_eq!(
            (
                scheduling.write,
                scheduling.commands,
                scheduling.search,
                scheduling.network
            ),
            (plain.write, plain.commands, plain.search, plain.network)
        );
        Ok(())
    }
}
