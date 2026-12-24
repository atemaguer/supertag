use std::{ffi::OsString, io::Read, path::PathBuf, time::Duration};

use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use prost::Message;
use supertag_codex_adapter::CodexOptions;
use supertag_protocol::v2::{AdapterBootstrap, HarnessKind};
use supertag_worker_host::{
    ADAPTER_STATE_DIRECTORY, WORKSPACE_DIRECTORY, WorkspaceMapping, WorkspaceSource,
    provider_environment,
};

use crate::node_bridges::{self, NodeBridge};

#[derive(Clone, Copy, ValueEnum, PartialEq)]
pub enum Harness {
    Codex,
    ClaudeCode,
    #[value(name = "openai-agents")]
    OpenaiAgents,
    #[value(name = "opencode")]
    Opencode,
    Cursor,
}

impl Harness {
    fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude-code",
            Self::OpenaiAgents => "openai-agents",
            Self::Opencode => "opencode",
            Self::Cursor => "cursor",
        }
    }

    pub fn kind(self) -> HarnessKind {
        match self {
            Self::Codex => HarnessKind::Codex,
            Self::ClaudeCode => HarnessKind::ClaudeCode,
            Self::OpenaiAgents => HarnessKind::OpenaiAgents,
            Self::Opencode => HarnessKind::Opencode,
            Self::Cursor => HarnessKind::Cursor,
        }
    }
}

#[derive(Args, Clone, Default, PartialEq)]
pub struct AdapterOptions {
    /// Executable that implements the SuperTag harness protocol.
    #[arg(long, conflicts_with = "harness")]
    adapter: Option<PathBuf>,
    /// Argument passed to the --adapter executable. Repeat for more arguments.
    #[arg(long, requires = "adapter", allow_hyphen_values = true)]
    adapter_arg: Vec<OsString>,
    /// A function or convenience capability the --adapter executable supports, such as
    /// live-input. Repeat for more. SuperTag shows them and routes by them; security and limits
    /// are confirmed when each Run starts.
    #[arg(long, value_name = "NAME", requires = "adapter", value_delimiter = ',')]
    adapter_capability: Vec<String>,
    /// Built-in harness to use for Runs on this host.
    #[arg(long)]
    harness: Option<Harness>,
    /// Node or Python interpreter used by a language adapter.
    #[arg(long, requires = "harness")]
    harness_runtime: Option<PathBuf>,
    /// Override the JavaScript or Python application entrypoint.
    #[arg(long, requires = "harness")]
    harness_entrypoint: Option<PathBuf>,
    /// Default model ID for the built-in harness.
    #[arg(long, requires = "harness")]
    harness_model: Option<String>,
    /// Additional model IDs this Worker Host can run.
    #[arg(long, requires = "harness", value_delimiter = ',')]
    harness_models: Vec<String>,
    /// Absolute OpenCode executable path. Otherwise resolve opencode on PATH.
    #[arg(long, requires = "harness")]
    opencode_path: Option<PathBuf>,
    /// OpenCode's auth file (its auth.json): owner-only, absolute, API-key sign-ins only. Each
    /// Run reads only its own provider's entry; a provider without one uses its environment key.
    #[arg(long, requires = "harness")]
    opencode_auth_file: Option<PathBuf>,
    /// Allow Claude Code, OpenCode, or Cursor commands without an operating-system sandbox.
    #[arg(long, requires = "harness")]
    allow_unsandboxed_commands: bool,
    /// Run Claude Code's commands under Claude Code's own operating-system sandbox, confined to
    /// the Run's Workspace and permissions, with no network unless the Run has web:fetch.
    #[arg(
        long,
        requires = "harness",
        conflicts_with = "allow_unsandboxed_commands"
    )]
    sandbox_commands: bool,
    /// NAME=VARIABLE: a network credential the egress proxy injects for Runs whose network
    /// scope names NAME. The sandbox sees VARIABLE holding a placeholder; the value comes from
    /// this host's SUPERTAG_NETWORK_CREDENTIAL_NAME variable. Repeat for more credentials.
    #[arg(long, value_name = "NAME=VARIABLE", requires = "harness")]
    network_credential: Vec<String>,
    /// A private file naming the credential profiles this Claude Code host offers: other provider
    /// accounts that `supertag session route` may move a Session to. Only their names leave the
    /// host. See the Worker Host reference for its format.
    #[arg(long, value_name = "FILE", requires = "harness")]
    credential_profiles: Option<PathBuf>,
    /// Claude executable used by the Agent SDK.
    #[arg(long, requires = "harness")]
    claude_path: Option<PathBuf>,
    /// Codex executable. Otherwise resolve codex on PATH.
    #[arg(long, requires = "harness")]
    codex_path: Option<PathBuf>,
    /// Local Workspace that this host can prepare for accepted Runs. Repeat it, each
    /// followed by its --workspace-source, to map several Workspaces.
    #[arg(long, requires = "workspace_source")]
    workspace_id: Vec<String>,
    /// Trusted local Git source for the preceding --workspace-id; Runs use separate
    /// pinned checkouts. Several Workspace IDs may name the same source.
    #[arg(long, requires = "workspace_id")]
    workspace_source: Vec<PathBuf>,
    /// ID=COMMAND: a shell command, such as `npm ci`, that prepares each new Run checkout of
    /// a local Workspace. It runs on this host, outside any harness sandbox, in the checkout on
    /// the Workspace's base commit, with a 10-minute limit.
    #[arg(long, value_name = "ID=COMMAND", requires = "workspace_id")]
    workspace_setup: Vec<String>,
    /// ID=PATH: the absolute path of a mascc executable on this host. Each Run checkout of the
    /// Workspace is attached to it (`mascc workspace attach`), and the harness reports its tool
    /// calls there, so mascc can tell where Sessions' work overlaps. For a remote Workspace whose
    /// Workspace resource sets `mascc`, this host also exchanges mascc's records with the other
    /// Worker Hosts through the remote.
    #[arg(long, value_name = "ID=PATH")]
    workspace_mascc: Vec<String>,
    /// ID=BRANCH: the branch the local Workspace's Sessions merge into on this machine, which
    /// its --workspace-mascc is told with each Run checkout.
    #[arg(long, value_name = "ID=BRANCH", requires = "workspace_mascc")]
    workspace_mascc_target: Vec<String>,
    /// ID: deliver a local Workspace as patches only; this host writes no Session branch into
    /// its repository.
    #[arg(long, value_name = "ID", requires = "workspace_source")]
    workspace_patch: Vec<String>,
    /// ID of a remote Workspace this host serves, read from and pushed to its git server with a
    /// credential the Control Plane grants for each operation. Repeat it for several; it may be
    /// combined with local Workspaces.
    #[arg(long, value_name = "ID")]
    remote_workspace: Vec<String>,
}

impl AdapterOptions {
    /// The Codex executable's version (`codex --version` without its `codex-cli ` prefix), which
    /// a remote Workspace's sandbox image must contain too.
    pub fn codex_version(&self) -> Result<String> {
        let executable =
            executable_path(self.codex_path.clone().unwrap_or_else(|| "codex".into()))?;
        let output = std::process::Command::new(&executable)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .with_context(|| format!("run {} --version", executable.display()))?;
        ensure!(output.status.success(), "Codex version probe failed");
        let version = std::str::from_utf8(&output.stdout)
            .ok()
            .and_then(|line| line.trim().strip_prefix("codex-cli "))
            .filter(|version| {
                !version.is_empty()
                    && version.len() <= 64
                    && version
                        .chars()
                        .all(|value| value.is_ascii_alphanumeric() || matches!(value, '.' | '-'))
            })
            .context("invalid Codex version response")?;
        Ok(version.to_owned())
    }

    pub fn is_selected(&self) -> bool {
        self.adapter.is_some() || self.harness.is_some()
    }

    /// The host's Workspace mappings: each `--workspace-id` paired with the `--workspace-source`
    /// in the same position, then each `--remote-workspace`.
    pub fn workspace_mappings(&self) -> Result<Vec<WorkspaceMapping>> {
        ensure!(
            self.workspace_source.len() == self.workspace_id.len(),
            "give each --workspace-id its own --workspace-source"
        );
        let mut setups = std::collections::BTreeMap::new();
        for value in &self.workspace_setup {
            let (id, command) = value
                .split_once('=')
                .context("give --workspace-setup as ID=COMMAND")?;
            ensure!(
                self.workspace_id.iter().any(|workspace| workspace == id),
                "--workspace-setup names an unmapped Workspace"
            );
            ensure!(
                setups.insert(id, command.to_owned()).is_none(),
                "Workspace {id} has more than one setup command"
            );
        }
        for id in &self.workspace_patch {
            ensure!(
                self.workspace_id.iter().any(|workspace| workspace == id),
                "--workspace-patch names an unmapped Workspace"
            );
        }
        let mut masccs = std::collections::BTreeMap::new();
        for value in &self.workspace_mascc {
            let (id, path) = value
                .split_once('=')
                .context("give --workspace-mascc as ID=PATH")?;
            ensure!(
                self.workspace_id.iter().any(|workspace| workspace == id)
                    || self
                        .remote_workspace
                        .iter()
                        .any(|workspace| workspace == id),
                "--workspace-mascc names an unmapped Workspace"
            );
            let path = PathBuf::from(path);
            supertag_workspaces::mascc::validate(&path)
                .with_context(|| format!("Workspace {id}"))?;
            ensure!(
                masccs.insert(id, path).is_none(),
                "Workspace {id} has more than one mascc"
            );
        }
        let mut mascc_targets = std::collections::BTreeMap::new();
        for value in &self.workspace_mascc_target {
            let (id, branch) = value
                .split_once('=')
                .context("give --workspace-mascc-target as ID=BRANCH")?;
            ensure!(
                masccs.contains_key(id)
                    && self.workspace_id.iter().any(|workspace| workspace == id),
                "--workspace-mascc-target names a local Workspace with --workspace-mascc"
            );
            ensure!(
                supertag_protocol::git_remote::valid_merge_target(branch),
                "--workspace-mascc-target names a branch Sessions may merge into"
            );
            ensure!(
                mascc_targets.insert(id, branch.to_owned()).is_none(),
                "Workspace {id} has more than one mascc target"
            );
        }
        let mut seen = std::collections::BTreeSet::new();
        let local =
            self.workspace_id
                .iter()
                .zip(&self.workspace_source)
                .map(|(workspace_id, source)| WorkspaceMapping {
                    workspace_id: workspace_id.clone(),
                    source: WorkspaceSource::Local(source.clone()),
                    setup: setups.get(workspace_id.as_str()).cloned(),
                    session_branches: !self.workspace_patch.contains(workspace_id),
                    mascc: masccs.get(workspace_id.as_str()).cloned(),
                    mascc_target: mascc_targets.get(workspace_id.as_str()).cloned(),
                });
        let remote = self
            .remote_workspace
            .iter()
            .map(|workspace_id| WorkspaceMapping {
                workspace_id: workspace_id.clone(),
                source: WorkspaceSource::ControlPlane,
                setup: None,
                session_branches: false,
                mascc: masccs.get(workspace_id.as_str()).cloned(),
                mascc_target: None,
            });
        local
            .chain(remote)
            .map(|mapping| {
                ensure!(
                    seen.insert(mapping.workspace_id.clone()),
                    "Workspace {} is mapped more than once",
                    mapping.workspace_id
                );
                Ok(mapping)
            })
            .collect()
    }

    pub fn harness_kind(&self) -> HarnessKind {
        self.harness.map_or(HarnessKind::Unspecified, Harness::kind)
    }

    pub fn provider_model(&self) -> Option<String> {
        if matches!(self.harness, Some(Harness::Opencode)) {
            self.harness_model.clone()
        } else {
            None
        }
    }

    /// The file of credential profiles a Claude Code lane offers, when it has one.
    pub fn credential_profiles(&self) -> Option<&std::path::Path> {
        self.credential_profiles.as_deref()
    }

    /// The OpenCode lane's `opencode-auth-file`, when it has one.
    pub fn opencode_auth_file(&self) -> Option<&std::path::Path> {
        self.opencode_auth_file.as_deref()
    }

    pub fn execution_profile(&self) -> Result<supertag_protocol::v2::HarnessExecutionProfile> {
        let default_model = self.harness_model.clone();
        let mut model_ids = self.harness_models.clone();
        model_ids.extend(default_model.iter().cloned());
        model_ids.sort_unstable();
        model_ids.dedup();
        ensure!(
            model_ids.len() <= 128
                && model_ids.iter().all(|model| !model.is_empty()
                    && model.len() <= 256
                    && !model
                        .chars()
                        .any(|value| value.is_control() || value.is_whitespace())),
            "Worker Host model IDs must be bounded identifiers"
        );
        if matches!(self.harness, Some(Harness::Opencode)) {
            let provider = supertag_worker_host::validate_opencode_model(
                default_model
                    .as_deref()
                    .context("OpenCode requires --harness-model")?,
            )?;
            // The Worker Host passes one provider's key variable and keeps one provider's key
            // behind its provider proxy, both chosen by the default model.
            for model in &model_ids {
                let other = supertag_worker_host::validate_opencode_model(model)?;
                ensure!(
                    other == provider,
                    "OpenCode model {model} uses provider {other}, but this host's default model {} uses {provider}; an OpenCode host serves one provider. Add another host service for {other}",
                    default_model.as_deref().unwrap_or_default()
                );
            }
        }
        let network_credentials = self
            .network_credentials()?
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        Ok(supertag_protocol::v2::HarnessExecutionProfile {
            // A built-in harness's come from SuperTag's table once the lane is known.
            capabilities: self.adapter_capabilities()?,
            // Read by the Worklet, which offers only those whose credential it can read.
            credential_profiles: vec![],
            mcp_login_servers: vec![],
            network_credentials,
            network_sandbox: self.harness_kind() == HarnessKind::ClaudeCode
                && supertag_worker_host::egress::claude_sandbox_available(),
            model_ids,
            default_model,
            allow_unsandboxed_commands: self.allow_unsandboxed_commands,
            command_sandbox: self.sandbox_commands,
            remote_file_workspace: false,
            unverified_workspace_provider: false,
            remote_egress_relay: false,
            mcp_servers: vec![],
            declared_run_outputs: supertag_protocol::harness::has(
                self.harness_kind(),
                supertag_protocol::harness::RUN_OUTPUTS,
                supertag_protocol::harness::Lane::default(),
            ),
            run_artifact_inputs: false,
            workspace_mounts: vec![],
            volumes: vec![],
        })
    }
    /// The capabilities an `--adapter` declares, sorted: known function and convenience names.
    pub fn adapter_capabilities(&self) -> Result<Vec<String>> {
        use supertag_protocol::harness::{Class, find, normalize};
        let mut names = self.adapter_capability.clone();
        for name in &names {
            let capability = find(name).with_context(|| {
                format!("{name} is not a harness capability; see the harness capability reference")
            })?;
            ensure!(
                matches!(capability.class, Class::Function | Class::Convenience),
                "{name} is a {} capability, which SuperTag confirms when each Run starts on a custom adapter; declare only function and convenience capabilities",
                capability.class.name()
            );
        }
        ensure!(normalize(&mut names), "too many adapter capabilities");
        Ok(names)
    }

    /// Each `--network-credential` as `(name, variable)`, sorted by name, each name once.
    pub fn network_credentials(&self) -> Result<Vec<(String, String)>> {
        let mut credentials = std::collections::BTreeMap::new();
        for value in &self.network_credential {
            let (name, variable) = supertag_worker_host::egress::parse_credential_flag(value)?;
            ensure!(
                credentials.insert(name.clone(), variable).is_none(),
                "network credential {name} is configured more than once"
            );
        }
        Ok(credentials.into_iter().collect())
    }

    pub fn provider_environment(&self) -> Result<&'static [&'static str]> {
        supertag_worker_host::provider_environment_for(
            self.harness_kind(),
            self.harness_model.as_deref(),
        )
    }
    pub fn worker_args(&self) -> Vec<OsString> {
        if let Some(path) = &self.adapter {
            let mut args = vec![OsString::from("--adapter"), path.as_os_str().to_owned()];
            for value in &self.adapter_arg {
                let mut arg = OsString::from("--adapter-arg=");
                arg.push(value);
                args.push(arg);
            }
            for name in &self.adapter_capability {
                args.push(format!("--adapter-capability={name}").into());
            }
            self.mapping_args(&mut args);
            return args;
        }
        let mut args = vec![
            OsString::from("--harness"),
            OsString::from(
                self.harness
                    .expect("validated harness or adapter selection")
                    .name(),
            ),
        ];
        for (flag, value) in [
            (
                "--harness-runtime",
                self.harness_runtime
                    .as_deref()
                    .map(std::path::Path::as_os_str),
            ),
            (
                "--harness-entrypoint",
                self.harness_entrypoint
                    .as_deref()
                    .map(std::path::Path::as_os_str),
            ),
            (
                "--harness-model",
                self.harness_model.as_deref().map(std::ffi::OsStr::new),
            ),
            (
                "--claude-path",
                self.claude_path.as_deref().map(std::path::Path::as_os_str),
            ),
        ] {
            if let Some(value) = value {
                args.extend([flag.into(), value.to_owned()]);
            }
        }
        for (flag, value) in [
            ("--opencode-path", self.opencode_path.as_ref()),
            ("--opencode-auth-file", self.opencode_auth_file.as_ref()),
            ("--credential-profiles", self.credential_profiles.as_ref()),
        ] {
            if let Some(value) = value {
                args.extend([flag.into(), value.as_os_str().to_owned()]);
            }
        }
        if self.allow_unsandboxed_commands {
            args.push("--allow-unsandboxed-commands".into());
        }
        if self.sandbox_commands {
            args.push("--sandbox-commands".into());
        }
        for credential in &self.network_credential {
            args.extend(["--network-credential".into(), credential.into()]);
        }
        for model in &self.harness_models {
            args.extend(["--harness-models".into(), model.into()]);
        }
        if let Some(path) = &self.codex_path {
            args.extend([OsString::from("--codex-path"), path.as_os_str().to_owned()]);
        }
        self.mapping_args(&mut args);
        args
    }

    fn mapping_args(&self, args: &mut Vec<OsString>) {
        for (index, workspace_id) in self.workspace_id.iter().enumerate() {
            args.extend([OsString::from("--workspace-id"), workspace_id.into()]);
            if let Some(source) = self.workspace_source.get(index) {
                args.extend([
                    OsString::from("--workspace-source"),
                    source.as_os_str().to_owned(),
                ]);
            }
        }
        for setup in &self.workspace_setup {
            args.extend([OsString::from("--workspace-setup"), setup.into()]);
        }
        for mascc in &self.workspace_mascc {
            args.extend([OsString::from("--workspace-mascc"), mascc.into()]);
        }
        for target in &self.workspace_mascc_target {
            args.extend([OsString::from("--workspace-mascc-target"), target.into()]);
        }
        for id in &self.workspace_patch {
            args.extend([OsString::from("--workspace-patch"), id.into()]);
        }
        for id in &self.remote_workspace {
            args.extend([OsString::from("--remote-workspace"), id.into()]);
        }
    }

    pub fn launch(self, timeout_seconds: u64) -> Result<(PathBuf, Vec<OsString>)> {
        self.launch_from(timeout_seconds, || {
            std::env::current_exe().context("locate installed SuperTag executable")
        })
    }

    pub(super) fn launch_from(
        self,
        timeout_seconds: u64,
        installed_executable: impl FnOnce() -> Result<PathBuf>,
    ) -> Result<(PathBuf, Vec<OsString>)> {
        self.provider_environment()?;
        let auth_file = self.opencode_auth_file.clone();
        ensure!(
            matches!(self.harness, Some(Harness::Opencode))
                || (self.opencode_path.is_none() && auth_file.is_none()),
            "OpenCode-specific options require --harness opencode"
        );
        ensure!(
            !self.allow_unsandboxed_commands
                || matches!(
                    self.harness,
                    Some(Harness::ClaudeCode | Harness::Opencode | Harness::Cursor)
                ),
            "--allow-unsandboxed-commands requires --harness claude-code, opencode, or cursor"
        );
        ensure!(
            !self.sandbox_commands || matches!(self.harness, Some(Harness::ClaudeCode)),
            "--sandbox-commands requires --harness claude-code"
        );
        ensure!(
            !self.sandbox_commands || supertag_worker_host::egress::claude_sandbox_available(),
            "--sandbox-commands needs Claude Code's sandbox, which this machine cannot start; on Linux install bubblewrap and socat"
        );
        if let Some(path) = self.adapter {
            return Ok((interpreter_path(path)?, self.adapter_arg));
        }
        match self.harness.context("select a harness or an adapter")? {
            Harness::Codex => {
                ensure!(
                    self.harness_runtime.is_none()
                        && self.harness_entrypoint.is_none()
                        && self.claude_path.is_none(),
                    "use --codex-path to configure the Codex executable"
                );
                let mut args = vec![
                    "__codex-adapter".into(),
                    "--executable".into(),
                    executable_path(self.codex_path.unwrap_or_else(|| "codex".into()))?
                        .into_os_string(),
                    "--timeout-seconds".into(),
                    timeout_seconds.to_string().into(),
                ];
                if let Some(model) = self.harness_model {
                    args.extend(["--model".into(), model.into()]);
                }
                Ok((std::env::current_exe()?, args))
            }
            Harness::Opencode => {
                ensure!(
                    self.codex_path.is_none() && self.claude_path.is_none(),
                    "other harness options cannot configure OpenCode"
                );
                let (runtime, entrypoint) = node_adapter(
                    NodeBridge::Opencode,
                    self.harness_entrypoint,
                    self.harness_runtime,
                    installed_executable,
                )?;
                let executable = opencode_executable(self.opencode_path)?;
                let mut args = vec![
                    entrypoint.into_os_string(),
                    "--executable".into(),
                    executable.into_os_string(),
                    "--model".into(),
                    self.harness_model.expect("validated model").into(),
                    "--timeout-seconds".into(),
                    timeout_seconds.to_string().into(),
                ];
                if let Some(path) = auth_file {
                    ensure!(
                        path.is_absolute(),
                        "OpenCode auth file path must be absolute"
                    );
                    ensure!(
                        std::fs::symlink_metadata(&path)?.file_type().is_file(),
                        "OpenCode auth file must be a regular file without a symlink"
                    );
                    args.extend(["--auth-file".into(), path.into_os_string()]);
                }
                if self.allow_unsandboxed_commands {
                    args.push("--allow-unsandboxed-commands".into());
                }
                Ok((runtime, args))
            }
            Harness::Cursor => {
                ensure!(
                    self.codex_path.is_none() && self.claude_path.is_none(),
                    "other harness options cannot configure Cursor"
                );
                let (runtime, entrypoint) = node_adapter(
                    NodeBridge::Cursor,
                    self.harness_entrypoint,
                    self.harness_runtime,
                    installed_executable,
                )?;
                let mut args = vec![entrypoint.into_os_string()];
                if let Some(model) = self.harness_model {
                    ensure!(
                        !model.is_empty()
                            && model.len() <= 256
                            && !model.chars().any(|c| c.is_whitespace() || c.is_control()),
                        "Cursor model must be a bounded model identifier"
                    );
                    args.extend(["--model".into(), model.into()]);
                }
                args.extend([
                    "--timeout-seconds".into(),
                    timeout_seconds.to_string().into(),
                ]);
                if self.allow_unsandboxed_commands {
                    args.push("--allow-unsandboxed-commands".into());
                }
                Ok((runtime, args))
            }
            harness => {
                ensure!(
                    self.codex_path.is_none(),
                    "Codex-specific options require --harness codex"
                );
                let mut args = Vec::new();
                let runtime = match harness {
                    Harness::ClaudeCode => {
                        // An adapter named with --harness-entrypoint brings its own Claude Code,
                        // if it needs one; the packaged bridge runs the one the user installed.
                        let packaged = self.harness_entrypoint.is_none();
                        let (runtime, entrypoint) = node_adapter(
                            NodeBridge::ClaudeCode,
                            self.harness_entrypoint,
                            self.harness_runtime,
                            installed_executable,
                        )?;
                        args.push(entrypoint.into_os_string());
                        // SuperTag runs the Claude Code the user installed, never one of its own.
                        let claude = match self.claude_path {
                            Some(path) => Some(executable_path(path)?),
                            None if packaged => Some(claude_on_path()?),
                            None => None,
                        };
                        if self.sandbox_commands {
                            let claude = claude.as_deref().context(
                                "--sandbox-commands needs the Claude Code executable: name it with --claude-path",
                            )?;
                            if let Some(problem) = claude_sandbox_version_problem(claude) {
                                anyhow::bail!(problem);
                            }
                        }
                        if let Some(claude) = claude {
                            args.extend(["--executable".into(), claude.into_os_string()]);
                        }
                        runtime
                    }
                    Harness::OpenaiAgents => {
                        ensure!(
                            self.claude_path.is_none(),
                            "--claude-path requires --harness claude-code"
                        );
                        args.push("-I".into());
                        if let Some(entrypoint) = self.harness_entrypoint {
                            args.push(
                                entrypoint
                                    .canonicalize()
                                    .context("resolve OpenAI Agents adapter entrypoint")?
                                    .into_os_string(),
                            );
                        } else {
                            args.extend(["-m".into(), "supertag.openai_agents_adapter".into()]);
                        }
                        interpreter_path(self.harness_runtime.unwrap_or_else(|| "python3".into()))?
                    }
                    Harness::Codex | Harness::Opencode | Harness::Cursor => unreachable!(),
                };
                if let Some(model) = self.harness_model {
                    args.extend(["--model".into(), model.into()]);
                }
                args.extend([
                    "--timeout-seconds".into(),
                    timeout_seconds.to_string().into(),
                ]);
                if self.allow_unsandboxed_commands {
                    args.push("--allow-unsandboxed-commands".into());
                }
                if self.sandbox_commands {
                    args.push("--sandbox-commands".into());
                }
                Ok((runtime, args))
            }
        }
    }
}

/// The packaged local-vm Workspace provider: its Node runtime and entry.
pub fn local_vm_bridge() -> Result<(PathBuf, PathBuf)> {
    node_adapter(NodeBridge::LocalVm, None, None, || {
        std::env::current_exe().context("locate installed SuperTag executable")
    })
}

/// The packaged Cursor bridge: its Node runtime and adapter entry.
pub fn cursor_bridge() -> Result<(PathBuf, PathBuf)> {
    node_adapter(NodeBridge::Cursor, None, None, || {
        std::env::current_exe().context("locate installed SuperTag executable")
    })
}

fn node_adapter(
    bridge: NodeBridge,
    entrypoint: Option<PathBuf>,
    configured_runtime: Option<PathBuf>,
    installed_executable: impl FnOnce() -> Result<PathBuf>,
) -> Result<(PathBuf, PathBuf)> {
    if let Some(entrypoint) = entrypoint {
        ensure!(
            entrypoint.is_file(),
            "harness adapter entrypoint is unavailable"
        );
        let runtime = interpreter_path(configured_runtime.unwrap_or_else(|| "node".into()))?;
        return Ok((runtime, entrypoint.canonicalize()?));
    }
    let runtime = configured_runtime
        .map(interpreter_path)
        .transpose()?
        .unwrap_or_else(|| "node".into());
    node_bridges::launch(&installed_executable()?, bridge, runtime)
}

fn opencode_executable(configured: Option<PathBuf>) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = if let Some(path) = configured {
        ensure!(path.is_absolute(), "--opencode-path must be absolute");
        path
    } else {
        std::env::var_os("PATH")
            .and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|directory| directory.join("opencode"))
                    .find(|path| {
                        path.is_file()
                            && std::fs::metadata(path)
                                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
                    })
            })
            .context("OpenCode executable is unavailable; configure --opencode-path")?
    };
    let metadata = std::fs::metadata(&path).context("OpenCode executable is unavailable")?;
    ensure!(
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
        "OpenCode executable must be an executable regular file"
    );
    Ok(path.canonicalize()?)
}

// Run execution changes cwd to its isolated checkout. Resolve explicit local
// executable paths while the CLI still has the operator's original cwd.
/// The `claude` on PATH, as an absolute path: the Agent SDK runs it as given.
fn claude_on_path() -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;
    let found = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join("claude"))
            .find(|candidate| {
                std::fs::metadata(candidate).is_ok_and(|metadata| {
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                })
            })
    });
    // Not canonicalized: `claude update` moves the link to a new version and removes the old one.
    found.with_context(|| {
        format!(
            "Claude Code isn't installed: no claude on PATH. Install it with {}, sign in with claude and /login, then run supertag up again. (A Worklet you start with supertag worklet can name it with --claude-path.)",
            crate::harness_checks::CLAUDE_CODE_INSTALL
        )
    })
}

/// The oldest Claude Code whose sandbox `--sandbox-commands` relies on. 2.1.281 lets sandboxed
/// commands write the `CLAUDE_CODE_TMPDIR` temporary directory; 2.1.309 runs shell startup files
/// inside the sandbox and applies `denyWrite` globs through symlinked folders; 2.1.319, 2.1.321,
/// and 2.1.323 close cases where a command ran outside the sandbox (a worktree, a read-only
/// command, a symlinked write grant).
pub(crate) const CLAUDE_SANDBOX_MINIMUM: (u64, u64, u64) = (2, 1, 323);

/// Why `claude` is too old to run commands in its sandbox for SuperTag, or `None` when it isn't.
/// A version it doesn't report is a problem too: the sandbox's guarantees can't be checked.
fn claude_sandbox_version_problem(claude: &std::path::Path) -> Option<String> {
    let found = std::process::Command::new(claude)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .and_then(|output| crate::init::claude_version(&String::from_utf8_lossy(&output.stdout)));
    sandbox_version_problem(found)
}

pub(crate) fn sandbox_version_problem(found: Option<(u64, u64, u64)>) -> Option<String> {
    let (major, minor, patch) = CLAUDE_SANDBOX_MINIMUM;
    match found {
        Some(found) if found >= CLAUDE_SANDBOX_MINIMUM => None,
        Some((a, b, c)) => Some(format!(
            "sandbox-commands needs Claude Code {major}.{minor}.{patch} or later, and this is {a}.{b}.{c}; run claude update, then start the host again"
        )),
        None => Some(format!(
            "sandbox-commands needs Claude Code {major}.{minor}.{patch} or later, and claude --version did not report a version; run claude update, then start the host again"
        )),
    }
}

fn executable_path(path: PathBuf) -> Result<PathBuf> {
    if path.components().count() > 1 || path.is_absolute() || path.exists() {
        path.canonicalize()
            .context("adapter executable is unavailable")
    } else {
        Ok(path)
    }
}

// Retain the executable leaf for adapter runtimes and Python virtual environments.
// Resolving the symlink would select the system interpreter and bypass the venv packages.
fn interpreter_path(path: PathBuf) -> Result<PathBuf> {
    if path.components().count() > 1 || path.is_absolute() || path.exists() {
        ensure!(path.is_file(), "adapter interpreter is unavailable");
        Ok(std::path::absolute(path)?)
    } else {
        Ok(path)
    }
}

#[derive(Args)]
pub struct CodexAdapterArgs {
    #[arg(long)]
    executable: PathBuf,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    timeout_seconds: u64,
}

/// The variables the Codex adapter reads of those its Worker gave it. It takes no other: a
/// directory the Worker names for the adapter must be listed here, or the adapter never sees it.
fn codex_adapter_variables() -> impl Iterator<Item = &'static str> {
    provider_environment(HarnessKind::Codex)
        .iter()
        .copied()
        .chain(["PATH", "TMPDIR", "LANG"])
        // The Attempt's egress proxy, for a Run with a network scope.
        .chain(supertag_worker_host::egress::ADAPTER_VARIABLES)
        // A remote Workspace's executor socket, where Codex runs commands and file operations.
        .chain([supertag_protocol::CODEX_EXEC_SOCKET])
        // Where the adapter leaves the turn's trace, and the Tag's Codex memory working copy.
        .chain([
            supertag_protocol::traces::DIRECTORY,
            supertag_worker_host::NATIVE_MEMORY_DIRECTORY,
        ])
}

pub async fn run_codex(args: CodexAdapterArgs) -> Result<()> {
    const MAX_BOOTSTRAP: usize = 4096;
    let mut bytes = Vec::new();
    std::io::stdin()
        .take((MAX_BOOTSTRAP + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_BOOTSTRAP,
        "adapter bootstrap exceeds its size limit"
    );
    let bootstrap =
        AdapterBootstrap::decode(bytes.as_slice()).context("decode adapter bootstrap")?;
    let state_directory = std::env::var_os(ADAPTER_STATE_DIRECTORY)
        .map(PathBuf::from)
        .context("guarded Codex Attempt state is required")?;
    let workspace = std::env::var_os(WORKSPACE_DIRECTORY)
        .map(PathBuf::from)
        .context("guarded Codex workspace is required")?;
    let environment = codex_adapter_variables()
        .filter_map(|name| std::env::var_os(name).map(|value| (OsString::from(name), value)))
        .collect();
    supertag_codex_adapter::run(
        CodexOptions {
            executable: args.executable,
            workspace,
            model: args.model,
            state_directory,
            timeout: Duration::from_secs(args.timeout_seconds),
            environment,
            allow_workspace_write: true,
            // A checkout its Worklet attached to the operator's mascc, as the Worker named it.
            mascc: supertag_workspaces::mascc::hook::Attachment::from_environment(|name| {
                std::env::var_os(name)
            }),
        },
        bootstrap,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Worker names these directories in the adapter's environment; the Codex adapter
    /// reads only the variables it lists, and left no trace and no memory when it listed
    /// neither.
    #[test]
    fn the_codex_adapter_reads_the_directories_its_worker_names() {
        let variables: Vec<_> = codex_adapter_variables().collect();
        for name in [
            "SUPERTAG_TRACE_DIRECTORY",
            "SUPERTAG_NATIVE_MEMORY_DIRECTORY",
        ] {
            assert!(variables.contains(&name), "{name}");
        }
    }
    use clap::Parser;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[derive(Parser)]
    struct Command {
        #[command(flatten)]
        options: AdapterOptions,
    }
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let binary = d.path().join("opencode");
        let entry = d.path().join("adapter.js");
        let node = d.path().join("node");
        for file in [&binary, &entry, &node] {
            std::fs::write(file, "fixture").unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        (d, binary, entry, node)
    }
    fn args(
        binary: &std::path::Path,
        entry: &std::path::Path,
        node: &std::path::Path,
    ) -> Vec<OsString> {
        vec![
            "test".into(),
            "--harness".into(),
            "opencode".into(),
            "--opencode-path".into(),
            binary.into(),
            "--harness-entrypoint".into(),
            entry.into(),
            "--harness-runtime".into(),
            node.into(),
            "--harness-model".into(),
            "openai/fixture-model".into(),
        ]
    }
    #[test]
    fn opencode_launch_and_local_host_forward_exact_explicit_configuration() {
        let (_d, binary, entry, node) = fixture();
        let original = args(&binary, &entry, &node);
        let command = Command::try_parse_from(original).unwrap();
        assert_eq!(command.options.harness_kind(), HarnessKind::Opencode);
        assert_eq!(
            command.options.provider_environment().unwrap(),
            ["OPENAI_API_KEY"]
        );
        assert_eq!(
            command.options.provider_model().as_deref(),
            Some("openai/fixture-model")
        );
        let forwarded = command.options.worker_args();
        let mut nested = vec![OsString::from("test")];
        nested.extend(forwarded);
        let next = Command::try_parse_from(nested).unwrap();
        let (runtime, arguments) = next.options.launch(42).unwrap();
        assert_eq!(runtime, node);
        assert_eq!(
            arguments,
            vec![
                entry.canonicalize().unwrap().into_os_string(),
                "--executable".into(),
                binary.canonicalize().unwrap().into_os_string(),
                "--model".into(),
                "openai/fixture-model".into(),
                "--timeout-seconds".into(),
                "42".into()
            ]
        );
    }
    #[test]
    fn opencode_rejects_relative_executable_auth_symlink_and_foreign_options() {
        let (d, binary, entry, node) = fixture();
        let mut invalid = args(&binary, &entry, &node);
        invalid[4] = "relative/opencode".into();
        assert!(
            Command::try_parse_from(invalid)
                .unwrap()
                .options
                .launch(1)
                .is_err()
        );
        let auth = d.path().join("auth.json");
        std::fs::write(&auth, "{}").unwrap();
        let link = d.path().join("auth-link.json");
        symlink(&auth, &link).unwrap();
        let mut invalid = args(&binary, &entry, &node);
        invalid.extend(["--opencode-auth-file".into(), link.into_os_string()]);
        assert!(
            Command::try_parse_from(invalid)
                .unwrap()
                .options
                .launch(1)
                .is_err()
        );
        let mut invalid = args(&binary, &entry, &node);
        invalid.extend(["--claude-path".into(), binary.into_os_string()]);
        assert!(
            Command::try_parse_from(invalid)
                .unwrap()
                .options
                .launch(1)
                .is_err()
        );
        let mut invalid = args(&node, &entry, &node);
        invalid[10] = "invalid-model".into();
        assert!(
            Command::try_parse_from(invalid)
                .unwrap()
                .options
                .launch(1)
                .is_err()
        );
    }
    #[test]
    fn opencode_command_opt_in_is_explicit_and_preserved_for_local_host() {
        let (_d, binary, entry, node) = fixture();
        let mut opted_in = args(&binary, &entry, &node);
        opted_in.push("--allow-unsandboxed-commands".into());
        let command = Command::try_parse_from(opted_in).unwrap();
        let mut forwarded = vec![OsString::from("test")];
        forwarded.extend(command.options.worker_args());
        let command = Command::try_parse_from(forwarded).unwrap();
        let (_, arguments) = command.options.launch(42).unwrap();
        assert_eq!(arguments.last().unwrap(), "--allow-unsandboxed-commands");

        let other =
            Command::try_parse_from(["test", "--harness", "codex", "--allow-unsandboxed-commands"])
                .unwrap();
        assert!(other.options.launch(42).is_err());
    }

    #[test]
    fn claude_code_command_opt_in_is_explicit_and_preserved_for_local_host() {
        let (_d, binary, entry, node) = fixture();
        let claude = |opt_in: bool| {
            let mut args = vec![
                OsString::from("test"),
                "--harness".into(),
                "claude-code".into(),
                "--harness-runtime".into(),
                node.clone().into_os_string(),
                "--harness-entrypoint".into(),
                entry.clone().into_os_string(),
                // A stand-in for the user's own claude, which CI does not install.
                "--claude-path".into(),
                binary.clone().into_os_string(),
            ];
            if opt_in {
                args.push("--allow-unsandboxed-commands".into());
            }
            let command = Command::try_parse_from(args).unwrap();
            assert_eq!(
                command
                    .options
                    .execution_profile()
                    .unwrap()
                    .allow_unsandboxed_commands,
                opt_in
            );
            let mut forwarded = vec![OsString::from("test")];
            forwarded.extend(command.options.worker_args());
            Command::try_parse_from(forwarded)
                .unwrap()
                .options
                .launch(42)
                .unwrap()
                .1
        };
        assert_eq!(
            claude(true),
            vec![
                entry.canonicalize().unwrap().into_os_string(),
                "--executable".into(),
                binary.canonicalize().unwrap().into_os_string(),
                "--timeout-seconds".into(),
                "42".into(),
                "--allow-unsandboxed-commands".into()
            ]
        );
        assert!(
            !claude(false)
                .iter()
                .any(|argument| argument == "--allow-unsandboxed-commands")
        );
        let other = Command::try_parse_from([
            "test",
            "--harness",
            "openai-agents",
            "--allow-unsandboxed-commands",
        ])
        .unwrap();
        assert!(other.options.launch(42).is_err());
    }

    #[test]
    fn cursor_launch_preserves_explicit_configuration_and_only_its_key() {
        let (_d, _binary, entry, node) = fixture();
        let command = Command::try_parse_from(vec![
            OsString::from("test"),
            "--harness".into(),
            "cursor".into(),
            "--harness-runtime".into(),
            node.clone().into_os_string(),
            "--harness-entrypoint".into(),
            entry.clone().into_os_string(),
            "--harness-model".into(),
            "fixture-model".into(),
            "--allow-unsandboxed-commands".into(),
        ])
        .unwrap();
        assert_eq!(command.options.harness_kind(), HarnessKind::Cursor);
        assert_eq!(
            command.options.provider_environment().unwrap(),
            ["CURSOR_API_KEY"]
        );
        let mut forwarded = vec![OsString::from("test")];
        forwarded.extend(command.options.worker_args());
        let (runtime, arguments) = Command::try_parse_from(forwarded)
            .unwrap()
            .options
            .launch(42)
            .unwrap();
        assert_eq!(runtime, node);
        assert_eq!(
            arguments,
            vec![
                entry.canonicalize().unwrap().into_os_string(),
                "--model".into(),
                "fixture-model".into(),
                "--timeout-seconds".into(),
                "42".into(),
                "--allow-unsandboxed-commands".into()
            ]
        );
    }

    #[test]
    fn cursor_reports_a_missing_packaged_bridge_and_refuses_foreign_options() {
        let (_d, binary, entry, node) = fixture();
        assert!(
            Command::try_parse_from(["test", "--harness", "cursor"])
                .unwrap()
                .options
                .launch_from(1, || Ok(binary.clone()))
                .is_err()
        );
        for (flag, value) in [
            ("--opencode-path", &binary),
            ("--claude-path", &binary),
            ("--codex-path", &binary),
        ] {
            let command = Command::try_parse_from(vec![
                OsString::from("test"),
                "--harness".into(),
                "cursor".into(),
                "--harness-entrypoint".into(),
                entry.clone().into_os_string(),
                "--harness-runtime".into(),
                node.clone().into_os_string(),
                flag.into(),
                value.clone().into_os_string(),
            ])
            .unwrap();
            assert!(command.options.launch(1).is_err(), "{flag}");
        }
        let command = Command::try_parse_from(vec![
            OsString::from("test"),
            "--harness".into(),
            "codex".into(),
            "--harness-entrypoint".into(),
            entry.into_os_string(),
        ])
        .unwrap();
        assert!(command.options.launch(1).is_err());
    }
}
