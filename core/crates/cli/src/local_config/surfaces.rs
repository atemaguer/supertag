//! The `surfaces` section of `supertag.yaml`: the collaboration accounts the local Gateway
//! connects, and the one location each serves. It never holds a secret: credentials live in the
//! credential vault at `surface/<provider>/<name>`, written by `supertag setup surface`.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    net::SocketAddr,
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

#[derive(
    Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    Slack,
    Github,
    Linear,
    Lark,
    Teams,
    Email,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Slack => "slack",
            Self::Github => "github",
            Self::Linear => "linear",
            Self::Lark => "lark",
            Self::Teams => "teams",
            Self::Email => "email",
        }
    }
}

/// Gateway flags and environment variables for one connector.
pub type GatewayLaunch = (Vec<OsString>, Vec<(String, String)>);

/// One Surface Account entry. `account` is the provider account that setup verified. An email
/// entry is a mailbox, not a Surface Account: `account` is its address, and it names its Tag
/// and allowed senders itself instead of in a `location`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Surface {
    pub provider: Provider,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Slack: `socket` (Socket Mode, default) or `http` (signed webhooks on `listen`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// Loopback webhook listener of a Slack HTTP, GitHub, Linear, or Teams connector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    /// GitHub: `token` (default) or `app`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    /// GitHub App ID, or the Microsoft application (client) ID of a Teams bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<String>,
    /// Lark: `lark` or `feishu`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_open_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_user_id: Option<String>,
    /// Email: the Tag the mailbox belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Email: `HOST:PORT` of the IMAP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap: Option<String>,
    /// Email: `HOST:PORT` of the SMTP submission server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp: Option<String>,
    /// Email: the name the mailbox provider writes `Authentication-Results` headers under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authentication_results: Option<String>,
    /// Email: addresses, and `@domain` entries, that may write to the Tag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_senders: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

/// Where the account's connector admits work for one Tag, and who may ask.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Location {
    pub tag: String,
    pub allowed_users: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<u64>,
}

impl Location {
    /// The provider scope as the Control Plane keys it, such as `channel:C123`.
    pub fn scope_key(&self, provider: Provider) -> Result<String> {
        let field = |value: &Option<String>, flag: &str| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .with_context(|| format!("a {} location requires {flag}", provider.name()))
        };
        Ok(match provider {
            Provider::Slack => format!("channel:{}", field(&self.channel_id, "channel-id")?),
            Provider::Github => {
                field(&self.repository, "repository")?;
                format!(
                    "repository:{}",
                    self.repository_id
                        .context("a github location requires repository-id")?
                )
            }
            Provider::Linear => format!("team:{}", field(&self.team_id, "team-id")?),
            Provider::Lark => format!("chat:{}", field(&self.chat_id, "chat-id")?),
            Provider::Teams => format!(
                "team:{}/channel:{}",
                field(&self.team_id, "team-id")?,
                field(&self.channel_id, "channel-id")?
            ),
            Provider::Email => bail!(
                "an email surface has no location; it names its tag and allowed-senders itself"
            ),
        })
    }

    /// The human form of the scope used in command output.
    pub fn describe(&self, provider: Provider) -> String {
        match provider {
            Provider::Slack => self.channel_id.clone().unwrap_or_default(),
            Provider::Github => self.repository.clone().unwrap_or_default(),
            Provider::Linear => self.team_id.clone().unwrap_or_default(),
            Provider::Lark => self.chat_id.clone().unwrap_or_default(),
            Provider::Teams => format!(
                "{}/{}",
                self.team_id.as_deref().unwrap_or_default(),
                self.channel_id.as_deref().unwrap_or_default()
            ),
            Provider::Email => String::new(),
        }
    }
}

impl Surface {
    /// Lark, email, and Slack Socket Mode keep outbound connections; the others, and Slack
    /// HTTP events, receive webhooks on a loopback listener.
    fn webhook(&self) -> bool {
        match self.provider {
            Provider::Lark | Provider::Email => false,
            Provider::Slack => self.transport.as_deref() == Some("http"),
            _ => true,
        }
    }

    /// Whether the local Gateway runs a connector for this entry: it has a location, or it is
    /// a mailbox.
    fn serves(&self) -> bool {
        self.location.is_some() || self.provider == Provider::Email
    }

    /// The credential vault ID that holds this account's secrets.
    pub fn credential_id(&self, name: &str) -> String {
        format!("surface/{}/{name}", self.provider.name())
    }

    fn unused(&self) -> Vec<&'static str> {
        let present = [
            ("auth", self.auth.is_some()),
            ("app-id", self.app_id.is_some()),
            ("installation-id", self.installation_id.is_some()),
            ("domain", self.domain.is_some()),
            ("tenant-key", self.tenant_key.is_some()),
            ("bot-open-id", self.bot_open_id.is_some()),
            ("bot-id", self.bot_id.is_some()),
            ("bot-user-id", self.bot_user_id.is_some()),
            ("transport", self.transport.is_some()),
            ("listen", self.listen.is_some()),
            ("tag", self.tag.is_some()),
            ("imap", self.imap.is_some()),
            ("smtp", self.smtp.is_some()),
            (
                "authentication-results",
                self.authentication_results.is_some(),
            ),
            ("allowed-senders", !self.allowed_senders.is_empty()),
            (
                "location",
                self.provider == Provider::Email && self.location.is_some(),
            ),
        ];
        let allowed: &[&str] = match self.provider {
            Provider::Slack if self.webhook() => &["bot-id", "bot-user-id", "transport", "listen"],
            Provider::Slack => &["bot-id", "bot-user-id", "transport"],
            Provider::Github => &["auth", "app-id", "installation-id", "listen"],
            Provider::Linear => &["listen"],
            Provider::Lark => &["domain", "tenant-key", "bot-open-id"],
            Provider::Teams => &["app-id", "listen"],
            Provider::Email => &[
                "tag",
                "imap",
                "smtp",
                "authentication-results",
                "allowed-senders",
            ],
        };
        present
            .into_iter()
            .filter(|(key, set)| *set && !allowed.contains(key))
            .map(|(key, _)| key)
            .collect()
    }

    fn validate(&self, name: &str) -> Result<()> {
        let provider = self.provider.name();
        ensure!(
            !self.account.trim().is_empty() && self.account.len() <= 256,
            "surface {name} requires its verified account"
        );
        ensure!(
            self.provider != Provider::Slack || self.webhook() || self.listen.is_none(),
            "surface {name}: Slack Socket Mode does not use listen; set transport: http for webhooks"
        );
        if let Some(key) = self.unused().first() {
            bail!("surface {name}: {provider} does not use {key}");
        }
        match self.provider {
            Provider::Github => match (self.auth.as_deref().unwrap_or("token"), &self.app_id) {
                ("token", None) if self.installation_id.is_none() => {}
                ("app", Some(app))
                    if numeric(app) && self.installation_id.as_deref().is_some_and(numeric) => {}
                ("token" | "app", _) => bail!(
                    "surface {name}: GitHub App authentication requires numeric app-id and installation-id, and token authentication uses neither"
                ),
                _ => bail!("surface {name}: auth must be token or app"),
            },
            Provider::Lark => {
                ensure!(
                    matches!(self.domain.as_deref(), Some("lark" | "feishu")),
                    "surface {name}: domain must be lark or feishu"
                );
                ensure!(
                    self.tenant_key.is_some() && self.bot_open_id.is_some(),
                    "surface {name}: lark requires tenant-key and bot-open-id"
                );
            }
            Provider::Teams => ensure!(
                self.app_id.is_some(),
                "surface {name}: teams requires app-id"
            ),
            Provider::Slack => ensure!(
                matches!(self.transport.as_deref(), None | Some("socket" | "http")),
                "surface {name}: transport must be socket or http"
            ),
            Provider::Linear => {}
            // The Gateway checks each value's form when it starts the connector.
            Provider::Email => {
                let set = |value: &Option<String>| {
                    value
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty())
                };
                ensure!(
                    set(&self.tag) && set(&self.imap) && set(&self.smtp),
                    "surface {name}: email requires tag, imap, and smtp"
                );
                ensure!(
                    set(&self.authentication_results),
                    "surface {name}: email requires authentication-results, the name its mailbox provider writes Authentication-Results headers under"
                );
                ensure!(
                    !self.allowed_senders.is_empty()
                        && self
                            .allowed_senders
                            .iter()
                            .all(|sender| sender.contains('@') && !sender.contains(',')),
                    "surface {name}: email requires allowed-senders, each an address or @domain"
                );
            }
        }
        if let Some(listen) = &self.listen {
            let address: SocketAddr = listen
                .parse()
                .with_context(|| format!("surface {name}: listen must be ADDRESS:PORT"))?;
            ensure!(
                address.ip().is_loopback() && address.port() != 0,
                "surface {name}: listen must be a loopback address with a fixed port"
            );
        }
        if let Some(location) = &self.location {
            ensure!(
                !location.tag.trim().is_empty() && location.tag.len() <= 256,
                "surface {name}: location requires a tag"
            );
            ensure!(
                !location.allowed_users.is_empty()
                    && location
                        .allowed_users
                        .iter()
                        .all(|user| !user.trim().is_empty() && !user.contains(',')),
                "surface {name}: location requires allowed-users"
            );
            ensure!(
                self.provider != Provider::Github
                    || location.allowed_users.iter().all(|user| numeric(user)),
                "surface {name}: GitHub allowed-users must be numeric user IDs, not logins"
            );
            let used: &[&str] = match self.provider {
                Provider::Slack => &["channel-id"],
                Provider::Github => &["repository", "repository-id"],
                Provider::Linear => &["team-id"],
                Provider::Lark => &["chat-id"],
                Provider::Teams => &["team-id", "channel-id"],
                Provider::Email => &[],
            };
            for (key, set) in [
                ("channel-id", location.channel_id.is_some()),
                ("team-id", location.team_id.is_some()),
                ("chat-id", location.chat_id.is_some()),
                ("repository", location.repository.is_some()),
                ("repository-id", location.repository_id.is_some()),
            ] {
                ensure!(
                    !set || used.contains(&key),
                    "surface {name}: a {provider} location does not use {key}"
                );
            }
            location.scope_key(self.provider)?;
            ensure!(
                !self.webhook() || self.listen.is_some(),
                "surface {name}: a {provider} location requires listen"
            );
        }
        Ok(())
    }

    /// The Control Plane location ID, which is also the connector account alias the Gateway
    /// serves it under. It is derived from the Tag and scope because the Control Plane binds
    /// an alias to one location for good.
    pub fn location_id(&self, name: &str, location: &Location) -> Result<String> {
        let digest = Sha256::digest(format!(
            "{}\n{}",
            location.tag,
            location.scope_key(self.provider)?
        ));
        // The account name keeps at most 50 characters, so the ID stays a resource ID.
        let prefix = name
            .get(..name.len().min(50))
            .unwrap_or(name)
            .trim_end_matches('-');
        Ok(format!("{prefix}-{}", crate::lifecycle::hex(&digest[..6])))
    }

    /// The connector account alias in Control Plane policy: bare for Slack, and qualified with
    /// the provider elsewhere, as each Gateway connector qualifies its configured account.
    pub fn connector_alias(&self, name: &str, location: &Location) -> Result<String> {
        let id = self.location_id(name, location)?;
        Ok(match self.provider {
            Provider::Slack => id,
            provider => format!("{}/{id}", provider.name()),
        })
    }

    /// Gateway flags and environment for this entry's connector, or `None` without a location.
    pub fn gateway(&self, name: &str, state: &Path) -> Result<Option<GatewayLaunch>> {
        let directory = state.join("surfaces").join(name);
        if self.provider == Provider::Email {
            let text = |value: &Option<String>| value.clone().unwrap_or_default();
            return Ok(Some((
                vec!["--email-state-directory".into(), directory.into_os_string()],
                [
                    ("ACCOUNT_ID", name.to_owned()),
                    ("TAG_ID", text(&self.tag)),
                    ("ADDRESS", self.account.clone()),
                    ("IMAP", text(&self.imap)),
                    ("SMTP", text(&self.smtp)),
                    ("AUTHENTICATION_RESULTS", text(&self.authentication_results)),
                    ("ALLOWED_SENDERS", self.allowed_senders.join(",")),
                    ("CREDENTIAL_ID", self.credential_id(name)),
                ]
                .into_iter()
                .map(|(key, value)| (format!("SUPERTAG_EMAIL_{key}"), value))
                .collect(),
            )));
        }
        let Some(location) = &self.location else {
            return Ok(None);
        };
        let account = self.location_id(name, location)?;
        let listen = self.listen.clone().unwrap_or_default();
        let (flag, prefix) = match self.provider {
            Provider::Slack => ("slack", "SUPERTAG_SLACK"),
            Provider::Github => ("github", "SUPERTAG_GITHUB"),
            Provider::Linear => ("linear", "SUPERTAG_LINEAR"),
            Provider::Lark => ("lark", "SUPERTAG_LARK"),
            Provider::Teams => ("microsoft-teams", "SUPERTAG_MICROSOFT_TEAMS"),
            Provider::Email => unreachable!("an email entry is launched above"),
        };
        let mut args = Vec::new();
        if self.webhook() {
            args.extend([format!("--{flag}-listen").into(), listen.into()]);
        } else if self.provider == Provider::Slack {
            args.push("--slack-socket-mode".into());
        }
        args.extend([
            format!("--{flag}-state-directory").into(),
            directory.into_os_string(),
        ]);
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let mut environment = vec![
            ("ACCOUNT_ID", account),
            ("TAG_ID", location.tag.clone()),
            ("ALLOWED_USERS", location.allowed_users.join(",")),
            ("CREDENTIAL_ID", self.credential_id(name)),
        ];
        match self.provider {
            Provider::Slack => environment.extend([
                ("TEAM_ID", self.account.clone()),
                ("CHANNEL_ID", text(&location.channel_id)),
            ]),
            Provider::Github => {
                environment.extend([
                    ("REPOSITORY", text(&location.repository)),
                    (
                        "REPOSITORY_ID",
                        location.repository_id.unwrap_or_default().to_string(),
                    ),
                ]);
                if self.auth.as_deref() == Some("app") {
                    environment.extend([
                        ("APP_ID", text(&self.app_id)),
                        ("INSTALLATION_ID", text(&self.installation_id)),
                    ]);
                }
            }
            Provider::Linear => environment.extend([
                ("WORKSPACE_ID", self.account.clone()),
                ("TEAM_ID", text(&location.team_id)),
            ]),
            Provider::Lark => environment.extend([
                ("DOMAIN", text(&self.domain)),
                ("APP_ID", self.account.clone()),
                ("TENANT_KEY", text(&self.tenant_key)),
                ("BOT_OPEN_ID", text(&self.bot_open_id)),
                ("CHAT_ID", text(&location.chat_id)),
            ]),
            Provider::Teams => environment.extend([
                ("APP_ID", text(&self.app_id)),
                ("TENANT_ID", self.account.clone()),
                ("TEAM_ID", text(&location.team_id)),
                ("CHANNEL_ID", text(&location.channel_id)),
            ]),
            Provider::Email => unreachable!("an email entry is launched above"),
        }
        Ok(Some((
            args,
            environment
                .into_iter()
                .map(|(key, value)| (format!("{prefix}_{key}"), value))
                .collect(),
        )))
    }
}

/// Gateway environment naming the Slack Surface Account that Slack `notify` destinations post as
/// when no Slack location runs a connector (TypeScript resolves the account from the store): the
/// account a destination names as `slack:WORKSPACE_ID/TARGET`, or else the only Slack account.
/// `None` when no destination is a Slack one, a Slack connector runs, or no account matches, in
/// which case each Slack delivery fails with its reason.
pub fn notify_slack_account(
    surfaces: &BTreeMap<String, Surface>,
    notify: &[String],
) -> Result<Option<Vec<(String, String)>>> {
    let targets: Vec<&str> = notify
        .iter()
        .filter_map(|value| value.trim().strip_prefix("slack:"))
        .collect();
    if targets.is_empty()
        || surfaces
            .values()
            .any(|surface| surface.provider == Provider::Slack && surface.location.is_some())
    {
        return Ok(None);
    }
    let workspaces: BTreeSet<&str> = targets
        .iter()
        .filter_map(|target| target.split_once('/').map(|(workspace, _)| workspace))
        .collect();
    ensure!(
        workspaces.len() <= 1,
        "Slack notify destinations name several workspaces; the local Gateway posts as one Slack surface"
    );
    let mut accounts = surfaces
        .iter()
        .filter(|(_, surface)| surface.provider == Provider::Slack);
    let chosen = match workspaces.first() {
        Some(workspace) => accounts.find(|(_, surface)| surface.account == *workspace),
        None => {
            let first = accounts.next();
            ensure!(
                accounts.next().is_none(),
                "several Slack surfaces are configured; name the workspace in the notify destination as slack:WORKSPACE_ID/TARGET"
            );
            first
        }
    };
    Ok(chosen.map(|(name, surface)| {
        vec![
            (
                "SUPERTAG_NOTIFY_SLACK_TEAM_ID".to_owned(),
                surface.account.clone(),
            ),
            (
                "SUPERTAG_NOTIFY_SLACK_CREDENTIAL_ID".to_owned(),
                surface.credential_id(name),
            ),
        ]
    }))
}

fn numeric(value: &str) -> bool {
    !value.is_empty() && value.len() <= 19 && value.bytes().all(|b| b.is_ascii_digit())
}

/// Validates every entry, and that the one local Gateway can run all configured locations: it
/// runs one connector per provider, each on its own listener.
pub fn validate(surfaces: &BTreeMap<String, Surface>) -> Result<()> {
    ensure!(surfaces.len() <= 64, "configure at most 64 surfaces");
    let mut serving = BTreeMap::new();
    let mut listeners = BTreeSet::new();
    for (name, surface) in surfaces {
        super::resource_name(name)?;
        surface.validate(name)?;
        if let (Some(listen), Some(_)) = (&surface.listen, &surface.location) {
            ensure!(
                listeners.insert(listen.parse::<SocketAddr>()?),
                "surfaces with locations must use different listen addresses"
            );
        }
        if surface.serves()
            && let Some(other) = serving.insert(surface.provider, name)
        {
            if surface.provider == Provider::Email {
                bail!(
                    "surfaces {other} and {name} are both mailboxes; the local Gateway serves one mailbox"
                );
            }
            bail!(
                "surfaces {other} and {name} both have a {} location; the local Gateway serves one location per provider",
                surface.provider.name()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surfaces(entries: serde_json::Value) -> BTreeMap<String, Surface> {
        serde_json::from_value(entries).unwrap()
    }

    #[test]
    fn slack_notify_destinations_post_as_the_named_or_only_slack_account() {
        let notify = |values: &[&str]| values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        let one = surfaces(serde_json::json!({
            "ops": {"provider": "slack", "account": "T0OPS"},
            "gh": {"provider": "github", "account": "acme"},
        }));
        assert_eq!(
            notify_slack_account(
                &one,
                &notify(&["webhook:https://hooks.example/x", "slack:C0ALERTS"])
            )
            .unwrap(),
            Some(vec![
                ("SUPERTAG_NOTIFY_SLACK_TEAM_ID".into(), "T0OPS".into()),
                (
                    "SUPERTAG_NOTIFY_SLACK_CREDENTIAL_ID".into(),
                    "surface/slack/ops".into()
                ),
            ])
        );
        // No Slack destination, or a workspace no account serves: nothing to name.
        assert_eq!(
            notify_slack_account(&one, &notify(&["webhook:https://hooks.example/x"])).unwrap(),
            None
        );
        assert_eq!(
            notify_slack_account(&one, &notify(&["slack:T0OTHER/U0ME"])).unwrap(),
            None
        );
        let two = surfaces(serde_json::json!({
            "ops": {"provider": "slack", "account": "T0OPS"},
            "eng": {"provider": "slack", "account": "T0ENG"},
        }));
        assert!(notify_slack_account(&two, &notify(&["slack:C0ALERTS"])).is_err());
        assert_eq!(
            notify_slack_account(&two, &notify(&["slack:T0ENG/U0ME"])).unwrap(),
            Some(vec![
                ("SUPERTAG_NOTIFY_SLACK_TEAM_ID".into(), "T0ENG".into()),
                (
                    "SUPERTAG_NOTIFY_SLACK_CREDENTIAL_ID".into(),
                    "surface/slack/eng".into()
                ),
            ])
        );
        assert!(
            notify_slack_account(&two, &notify(&["slack:T0ENG/U0ME", "slack:T0OPS/U0ME"])).is_err()
        );
        // A Slack location runs the connector, which posts the notifications itself.
        let located = surfaces(serde_json::json!({
            "ops": {"provider": "slack", "account": "T0OPS",
                "location": {"tag": "eng", "allowed-users": ["U0ME"], "channel-id": "C0WORK"}},
        }));
        assert_eq!(
            notify_slack_account(&located, &notify(&["slack:C0ALERTS"])).unwrap(),
            None
        );
    }

    #[test]
    fn an_email_surface_is_one_mailbox_for_one_tag_and_holds_no_secret() {
        let mailbox = serde_json::json!({
            "provider": "email", "account": "builder@agents.example", "tag": "builder",
            "imap": "imap.example.net:993", "smtp": "smtp.example.net:465",
            "authentication-results": "mx.example.net",
            "allowed-senders": ["alice@example.com", "@partner.example"],
        });
        let one = surfaces(serde_json::json!({ "mail": mailbox }));
        validate(&one).unwrap();
        let (args, environment) = one["mail"]
            .gateway("mail", Path::new("/state"))
            .unwrap()
            .unwrap();
        assert_eq!(
            args,
            ["--email-state-directory", "/state/surfaces/mail"].map(OsString::from)
        );
        assert_eq!(
            environment,
            [
                ("SUPERTAG_EMAIL_ACCOUNT_ID", "mail"),
                ("SUPERTAG_EMAIL_TAG_ID", "builder"),
                ("SUPERTAG_EMAIL_ADDRESS", "builder@agents.example"),
                ("SUPERTAG_EMAIL_IMAP", "imap.example.net:993"),
                ("SUPERTAG_EMAIL_SMTP", "smtp.example.net:465"),
                ("SUPERTAG_EMAIL_AUTHENTICATION_RESULTS", "mx.example.net"),
                (
                    "SUPERTAG_EMAIL_ALLOWED_SENDERS",
                    "alice@example.com,@partner.example"
                ),
                ("SUPERTAG_EMAIL_CREDENTIAL_ID", "surface/email/mail"),
            ]
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
        );

        let without = |key: &str| {
            let mut entry = mailbox.clone();
            entry.as_object_mut().unwrap().remove(key);
            entry
        };
        let with = |key: &str, value: serde_json::Value| {
            let mut entry = mailbox.clone();
            entry[key] = value;
            entry
        };
        for (entry, error) in [
            (without("tag"), "email requires tag, imap, and smtp"),
            (without("smtp"), "email requires tag, imap, and smtp"),
            // No mode trusts a From address on its own.
            (
                without("authentication-results"),
                "email requires authentication-results",
            ),
            (without("allowed-senders"), "email requires allowed-senders"),
            (
                with("allowed-senders", serde_json::json!(["everyone"])),
                "email requires allowed-senders",
            ),
            (
                with("listen", serde_json::json!("127.0.0.1:3490")),
                "email does not use listen",
            ),
            (
                with(
                    "location",
                    serde_json::json!({"tag": "builder", "allowed-users": ["alice@example.com"]}),
                ),
                "email does not use location",
            ),
        ] {
            let message = validate(&surfaces(serde_json::json!({ "mail": entry })))
                .unwrap_err()
                .to_string();
            assert!(message.contains(error), "{message}");
        }
        // A secret has no field to go in.
        assert!(
            serde_json::from_value::<Surface>(with("password", serde_json::json!("x"))).is_err()
        );
        let message = validate(&surfaces(
            serde_json::json!({ "mail": mailbox, "other": mailbox }),
        ))
        .unwrap_err()
        .to_string();
        assert!(message.contains("both mailboxes"), "{message}");
        // The mailbox fields belong to email alone.
        let message = validate(&surfaces(serde_json::json!({
            "ops": {"provider": "linear", "account": "W1", "imap": "imap.example.net:993"},
        })))
        .unwrap_err()
        .to_string();
        assert!(message.contains("linear does not use imap"), "{message}");
    }

    #[test]
    fn slack_runs_socket_mode_by_default_and_a_webhook_listener_over_http() {
        let location = serde_json::json!({"tag": "eng", "allowed-users": ["U0ME"],
            "channel-id": "C0WORK"});
        let socket = surfaces(serde_json::json!({
            "ops": {"provider": "slack", "account": "T0OPS", "location": location},
        }));
        validate(&socket).unwrap();
        let (args, environment) = socket["ops"]
            .gateway("ops", Path::new("/state"))
            .unwrap()
            .unwrap();
        assert_eq!(
            args,
            [
                "--slack-socket-mode",
                "--slack-state-directory",
                "/state/surfaces/ops"
            ]
            .map(OsString::from)
        );
        assert!(environment.contains(&("SUPERTAG_SLACK_TEAM_ID".into(), "T0OPS".into())));

        let http = surfaces(serde_json::json!({
            "ops": {"provider": "slack", "account": "T0OPS", "transport": "http",
                "listen": "127.0.0.1:3480", "location": location},
        }));
        validate(&http).unwrap();
        let (args, _) = http["ops"]
            .gateway("ops", Path::new("/state"))
            .unwrap()
            .unwrap();
        assert_eq!(
            args,
            [
                "--slack-listen",
                "127.0.0.1:3480",
                "--slack-state-directory",
                "/state/surfaces/ops"
            ]
            .map(OsString::from)
        );

        for (entry, error) in [
            (
                serde_json::json!({"provider": "slack", "account": "T0OPS", "transport": "http",
                    "location": location}),
                "a slack location requires listen",
            ),
            (
                serde_json::json!({"provider": "slack", "account": "T0OPS",
                    "listen": "127.0.0.1:3480"}),
                "Slack Socket Mode does not use listen",
            ),
            (
                serde_json::json!({"provider": "slack", "account": "T0OPS", "transport": "events"}),
                "transport must be socket or http",
            ),
            (
                serde_json::json!({"provider": "linear", "account": "W1", "transport": "socket"}),
                "linear does not use transport",
            ),
        ] {
            let message = validate(&surfaces(serde_json::json!({ "ops": entry })))
                .unwrap_err()
                .to_string();
            assert!(message.contains(error), "{message}");
        }
    }
}
