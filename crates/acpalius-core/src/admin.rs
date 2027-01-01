//! What the Admin Area asks of the daemon. Every value that reaches a command
//! line or a system file is a type that only these checks can construct, also
//! when it arrives over IPC.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::models::PhpVersion;
use crate::php::PhpIni;
use crate::validation::{DomainName, IpNetwork, SiteId, ValidationError};

/// The name of this server: RFC 1123 labels, at most the 64 bytes Linux keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hostname(String);

impl Hostname {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let fail = ValidationError::Unsupported("hostname");
        let label_ok = |label: &str| {
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        };
        // All digits would read as an address.
        if input.len() > 64
            || !input.split('.').all(label_ok)
            || !input.bytes().any(|b| b.is_ascii_lowercase())
            || input == "localhost"
        {
            return Err(fail);
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first label.
    pub fn short(&self) -> &str {
        self.0.split('.').next().unwrap_or(&self.0)
    }
}

/// A zone name such as `Europe/Istanbul` or `UTC`. Whether the server knows it
/// is checked where it is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Timezone(String);

impl Timezone {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let part_ok = |part: &str| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        };
        let parts: Vec<&str> = input.split('/').collect();
        if input.len() > 64 || parts.len() > 3 || !parts.iter().all(|part| part_ok(part)) {
            return Err(ValidationError::Unsupported("timezone"));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

macro_rules! string_conversions {
    ($($name:ident),+) => {$(
        impl TryFrom<String> for $name {
            type Error = ValidationError;
            fn try_from(value: String) -> Result<Self, ValidationError> {
                Self::parse(&value)
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

string_conversions!(Hostname, Timezone);

/// A PHP module by the name of its `mods-available/<name>.ini`: `gd`,
/// `mbstring`, `pdo_mysql`. Only lowercase letters, digits and `_`, so a name
/// can never be a path or an argument; the daemon also needs the file to exist.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PhpExtension(String);

impl PhpExtension {
    /// The loader every branch gets, switched off until the administrator
    /// turns it on.
    pub const IONCUBE: &'static str = "ioncube";

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let mut chars = input.chars();
        let valid = chars.next().is_some_and(|first| first.is_ascii_lowercase())
            && input.len() <= 32
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if valid {
            Ok(Self(input.to_owned()))
        } else {
            Err(ValidationError::Unsupported("PHP extension"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_ioncube(&self) -> bool {
        self.0 == Self::IONCUBE
    }
}

impl TryFrom<String> for PhpExtension {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<PhpExtension> for String {
    fn from(extension: PhpExtension) -> Self {
        extension.0
    }
}

/// What the administrator chose for the modules of one PHP branch. A module
/// that is not listed is left as its package set it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhpServerSettings {
    pub custom_ini: Option<PhpIni>,
    #[serde(default)]
    pub modules: std::collections::BTreeMap<PhpExtension, bool>,
    /// Written by older versions, which knew only ZIP and ionCube; read once.
    #[serde(default, skip_serializing)]
    pub enabled_extensions: Vec<PhpExtension>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpExtensionStatus {
    pub extension: PhpExtension,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhpConfiguration {
    pub version: PhpVersion,
    pub custom_ini: Option<PhpIni>,
    pub extensions: Vec<PhpExtensionStatus>,
}

/// A service the panel may control. There is no free unit name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServiceRef {
    Openresty,
    Daemon,
    Web,
    Mariadb,
    Postgresql { version: u32 },
    PhpFpm { site_id: SiteId },
    Redis { site_id: SiteId },
    Varnish,
    Crowdsec,
    PureFtpd,
}

impl ServiceRef {
    /// `openresty`, `postgresql-16`, `php-3`: what a form sends.
    pub fn code(self) -> String {
        match self {
            Self::Openresty => "openresty".into(),
            Self::Daemon => "daemon".into(),
            Self::Web => "web".into(),
            Self::Mariadb => "mariadb".into(),
            Self::Postgresql { version } => format!("postgresql-{version}"),
            Self::PhpFpm { site_id } => format!("php-{}", site_id.get()),
            Self::Redis { site_id } => format!("redis-{}", site_id.get()),
            Self::Varnish => "varnish".into(),
            Self::Crowdsec => "crowdsec".into(),
            Self::PureFtpd => "pureftpd".into(),
        }
    }

    pub fn parse(code: &str) -> Result<Self, ValidationError> {
        let fail = ValidationError::Unsupported("service");
        let site = |number: &str| {
            number
                .parse()
                .ok()
                .and_then(|id| SiteId::new(id).ok())
                .ok_or(ValidationError::SiteId)
        };
        let service = match code.split_once('-') {
            Some(("postgresql", version)) => Self::Postgresql {
                version: version.parse().map_err(|_| fail.clone())?,
            },
            Some(("php", id)) => Self::PhpFpm { site_id: site(id)? },
            Some(("redis", id)) => Self::Redis { site_id: site(id)? },
            Some(_) => return Err(fail),
            None => match code {
                "openresty" => Self::Openresty,
                "daemon" => Self::Daemon,
                "web" => Self::Web,
                "mariadb" => Self::Mariadb,
                "varnish" => Self::Varnish,
                "crowdsec" => Self::Crowdsec,
                "pureftpd" => Self::PureFtpd,
                _ => return Err(fail),
            },
        };
        Ok(service)
    }

    /// The panel itself: stopping it from the panel could not be undone there.
    pub fn is_panel(self) -> bool {
        matches!(self, Self::Daemon | Self::Web)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Reload,
}

impl ServiceAction {
    pub const ALL: [Self; 4] = [Self::Start, Self::Stop, Self::Restart, Self::Reload];

    /// Also the `systemctl` verb.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Reload => "reload",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|action| action.as_str() == input)
            .ok_or(ValidationError::Unsupported("action"))
    }
}

/// One row of the services table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceDetail {
    pub service: ServiceRef,
    /// The systemd unit.
    pub unit: String,
    /// systemd's word: active, inactive, failed, ...
    pub state: String,
    /// 0 when no main process runs.
    pub pid: u32,
    pub memory_mb: Option<f32>,
    pub uptime_secs: Option<u64>,
    /// What the panel offers for it right now.
    pub actions: Vec<ServiceAction>,
}

impl ServiceDetail {
    pub fn running(&self) -> bool {
        self.state == "active"
    }

    pub fn allows(&self, action: ServiceAction) -> bool {
        self.actions.contains(&action)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        match input {
            "tcp" => Ok(Self::Tcp),
            "udp" => Ok(Self::Udp),
            _ => Err(ValidationError::Unsupported("protocol")),
        }
    }
}

/// One open port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PortRule {
    pub port: u16,
    pub protocol: Protocol,
}

impl PortRule {
    pub fn parse(port: &str, protocol: &str) -> Result<Self, ValidationError> {
        let port = port
            .trim()
            .parse()
            .ok()
            .filter(|port| *port > 0)
            .ok_or(ValidationError::Unsupported("port"))?;
        Ok(Self {
            port,
            protocol: Protocol::parse(protocol)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum FirewallChange {
    Enable,
    Disable,
    Open { rule: PortRule },
    Close { rule: PortRule },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallStatus {
    /// `nft` is there.
    pub available: bool,
    pub enabled: bool,
    /// Always open while the firewall is on: SSH and the web.
    pub fixed: Vec<PortRule>,
    pub rules: Vec<PortRule>,
    /// The presets, switches and rule table.
    #[serde(default)]
    pub policy: crate::firewall_policy::FirewallPolicy,
    /// Seconds left to confirm a change before it is taken back.
    #[serde(default)]
    pub confirm_secs: Option<u64>,
}

/// Ports next to each other of one protocol, shown as one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortSpan {
    pub first: u16,
    pub last: u16,
    pub protocol: Protocol,
}

impl PortSpan {
    /// `21`, or `40000-40049`.
    pub fn label(&self) -> String {
        if self.first == self.last {
            self.first.to_string()
        } else {
            format!("{}-{}", self.first, self.last)
        }
    }

    pub fn single(&self) -> bool {
        self.first == self.last
    }
}

/// `rules` as rows: runs of consecutive ports of one protocol become one.
pub fn port_spans(rules: &[PortRule]) -> Vec<PortSpan> {
    let mut sorted = rules.to_vec();
    sorted.sort_by_key(|rule| (rule.protocol, rule.port));
    let mut spans: Vec<PortSpan> = Vec::new();
    for rule in sorted {
        match spans.last_mut() {
            Some(last)
                if last.protocol == rule.protocol
                    && last.last.checked_add(1) == Some(rule.port) =>
            {
                last.last = rule.port;
            }
            Some(last) if last.protocol == rule.protocol && last.last == rule.port => {}
            _ => spans.push(PortSpan {
                first: rule.port,
                last: rule.port,
                protocol: rule.protocol,
            }),
        }
    }
    spans
}

impl FirewallStatus {
    pub fn fixed_spans(&self) -> Vec<PortSpan> {
        port_spans(&self.fixed)
    }

    pub fn rule_spans(&self) -> Vec<PortSpan> {
        port_spans(&self.rules)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub value: String,
    pub kind: String,
    pub reason: String,
    pub duration: String,
}

/// Most bans listed: an answer has to fit in one IPC frame.
pub const MAX_DECISIONS: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrowdsecStatus {
    pub installed: bool,
    pub running: bool,
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub settings: crate::crowdsec_policy::CrowdsecSettings,
}

/// Where the certificate of the panel's own name comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum Certificate {
    /// What is installed already.
    Keep,
    /// Made on this server; browsers will warn.
    SelfSigned,
    /// PEM text the administrator obtained elsewhere.
    Provided { chain: String, key: String },
}

/// Longest PEM text accepted, so a request fits in one frame.
pub const MAX_PEM_BYTES: usize = 20 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelAccess {
    pub port: u16,
    /// Without one the panel stays on loopback only.
    pub domain: Option<DomainName>,
    pub certificate: Certificate,
}

/// A secret for another service: printable, without quotes or spaces.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Secret(String);

impl Secret {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let ok = (8..=256).contains(&input.len())
            && input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b));
        if !ok {
            return Err(ValidationError::Unsupported("token"));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// An `https` address notifications are posted to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HookUrl(String);

impl HookUrl {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let ok = input.len() <= 512
            && input
                .strip_prefix("https://")
                .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
            && input
                .bytes()
                .all(|b| b.is_ascii_graphic() && !b"\"'\\<>".contains(&b));
        if !ok {
            return Err(ValidationError::Unsupported("webhook address"));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

macro_rules! hidden_conversions {
    ($($name:ident),+) => {$(
        impl TryFrom<String> for $name {
            type Error = ValidationError;
            fn try_from(value: String) -> Result<Self, ValidationError> {
                Self::parse(&value)
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }
        // Never ends up in a log.
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(hidden)"))
            }
        }
    )+};
}

/// A login or password of a mail server: anything without control characters.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Credential(String);

impl Credential {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        if input.is_empty() || input.len() > 256 || input.chars().any(char::is_control) {
            return Err(ValidationError::Unsupported("mail credential"));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// The Linux `root` password as typed on the panel's login page. Only the
/// daemon checks it, against the system, and nothing stores or logs it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RootPassword(String);

impl RootPassword {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        // No control characters: a NUL would end the password early on the way
        // to the system, and a newline has no place in one.
        if input.is_empty() || input.len() > 256 || input.chars().any(char::is_control) {
            return Err(ValidationError::Unsupported("root password"));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// A plain `local@domain` address, without names, quotes or comments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EmailAddress(String);

impl EmailAddress {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let ok = input.split_once('@').is_some_and(|(local, domain)| {
            (1..=64).contains(&local.len())
                && local
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(&b))
                && !local.starts_with('.')
                && !local.ends_with('.')
                && !local.contains("..")
                && DomainName::parse(domain).is_ok()
        });
        if !ok {
            return Err(ValidationError::Unsupported("e-mail address"));
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

string_conversions!(EmailAddress);
hidden_conversions!(Secret, HookUrl, Credential, RootPassword);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Telegram,
    Discord,
    Webhook,
    Ntfy,
    Email,
}

impl Channel {
    pub const ALL: [Self; 5] = [
        Self::Telegram,
        Self::Discord,
        Self::Webhook,
        Self::Ntfy,
        Self::Email,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Discord => "discord",
            Self::Webhook => "webhook",
            Self::Ntfy => "ntfy",
            Self::Email => "email",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|channel| channel.as_str() == input)
            .ok_or(ValidationError::Unsupported("channel"))
    }

    /// The row of `settings` that holds its encrypted target.
    pub fn setting(self) -> &'static str {
        match self {
            Self::Telegram => "notify_telegram",
            Self::Discord => "notify_discord",
            Self::Webhook => "notify_webhook",
            Self::Ntfy => "notify_ntfy",
            Self::Email => "notify_email",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "channel", rename_all = "snake_case", deny_unknown_fields)]
pub enum NotifyTarget {
    Telegram {
        token: Secret,
        chat: Secret,
    },
    Discord {
        url: HookUrl,
    },
    Webhook {
        url: HookUrl,
    },
    /// A topic address of ntfy.sh or of an own ntfy server; a phone that
    /// follows the topic gets a push.
    Ntfy {
        url: HookUrl,
    },
    /// Sent to the mail server itself, always over TLS.
    Email {
        host: DomainName,
        port: u16,
        username: Credential,
        password: Credential,
        from: EmailAddress,
        to: EmailAddress,
    },
}

impl NotifyTarget {
    pub fn channel(&self) -> Channel {
        match self {
            Self::Telegram { .. } => Channel::Telegram,
            Self::Discord { .. } => Channel::Discord,
            Self::Webhook { .. } => Channel::Webhook,
            Self::Ntfy { .. } => Channel::Ntfy,
            Self::Email { .. } => Channel::Email,
        }
    }
}

/// A ban to lift.
pub type Banned = IpNetwork;

/// Settings rows the daemon writes and the panel only reads.
/// "on" while the Linux root login may also sign in to the panel. Absent or
/// anything else means off, which is the default.
pub const ROOT_LOGIN_SETTING: &str = "root_login";
/// "on" while the database manager (Adminer) is running on its own port.
pub const DB_MANAGER_SETTING: &str = "db_manager";
/// Which program the database manager runs: the administrator picks one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbTool {
    /// One file, MariaDB and PostgreSQL.
    Adminer,
    /// MariaDB only, and only where PHP 8.3 is installed.
    PhpMyAdmin,
}

impl DbTool {
    pub const ALL: [Self; 2] = [Self::Adminer, Self::PhpMyAdmin];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Adminer => "adminer",
            Self::PhpMyAdmin => "phpmyadmin",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.as_str() == text)
    }
}

/// The program chosen for the database manager; Adminer when nothing is set.
pub const DB_MANAGER_TOOL_SETTING: &str = "db_manager_tool";
/// Where the database manager listens.
pub const DB_MANAGER_PORT: u16 = 8871;
/// Where the manager listens, on loopback only, when the panel has a domain: the
/// panel's OpenResty answers on [`DB_MANAGER_PORT`] with TLS and the panel login.
pub const DB_MANAGER_BACKEND_PORT: u16 = 18871;
/// Minutes without a visit after which the database manager switches itself off.
pub const DB_MANAGER_IDLE_MINUTES: u64 = 30;
pub const PANEL_DOMAIN_SETTING: &str = "panel_domain";
pub const PANEL_PORT_SETTING: &str = "panel_port";
pub const FIREWALL_SETTING: &str = "firewall_enabled";

/// What the panel may ask about its own update. Nothing else travels with it:
/// which release and from where is what the server was installed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateAction {
    Status,
    Check,
    Start,
}

/// What a kept run log is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    Update,
    Packages,
    Move,
}

impl RunKind {
    pub fn name(self) -> &'static str {
        match self {
            RunKind::Update => "update",
            RunKind::Packages => "packages",
            RunKind::Move => "move",
        }
    }

    /// The systemd unit that does this work.
    pub fn unit(self) -> &'static str {
        match self {
            RunKind::Update => "acpalius-update",
            RunKind::Packages => "acpalius-packages",
            RunKind::Move => "acpalius-migrate",
        }
    }
}

/// A run is named by its kind and the Unix second it began, never by a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum RunsAction {
    List {
        kind: RunKind,
    },
    /// A piece of one log, from byte `from`.
    Read {
        kind: RunKind,
        id: u64,
        from: u64,
    },
    Delete {
        kind: RunKind,
        id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    pub id: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UpdateInfo {
    /// The version that is running.
    pub version: String,
    /// A newer release, when one was asked for and exists.
    pub latest: Option<String>,
    /// The newest release was asked for.
    pub checked: bool,
    pub running: bool,
    /// The last lines of the latest run.
    pub log: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_module_names_are_plain_words() {
        for good in ["gd", "mbstring", "pdo_mysql", "sqlite3", "ioncube"] {
            assert_eq!(PhpExtension::parse(good).unwrap().as_str(), good);
        }
        for bad in [
            "",
            "GD",
            "../gd",
            "gd.ini",
            "gd;ls",
            "gd php",
            "1gd",
            "_gd",
            &"a".repeat(33),
        ] {
            assert!(PhpExtension::parse(bad).is_err(), "accepted {bad:?}");
        }
        assert!(PhpExtension::parse("ioncube").unwrap().is_ioncube());
        let spoken: Result<PhpExtension, _> = serde_json::from_str("\"../x\"");
        assert!(spoken.is_err());
    }

    #[test]
    fn php_settings_of_an_older_version_still_read() {
        let old = r#"{"custom_ini":null,"enabled_extensions":["zip"]}"#;
        let settings: PhpServerSettings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.enabled_extensions.len(), 1);
        assert!(settings.modules.is_empty());
        let text = serde_json::to_string(&PhpServerSettings::default()).unwrap();
        assert!(!text.contains("enabled_extensions"));
    }

    #[test]
    fn mail_values_are_strict() {
        for good in ["ops@example.com", "a.b+c@mail.example.com"] {
            assert!(EmailAddress::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "ops",
            "@example.com",
            "a b@example.com",
            "a@b@example.com",
            ".a@example.com",
            "Ops <ops@example.com>",
            "ops@example.com\r\nBcc: x@example.com",
        ] {
            assert!(EmailAddress::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Credential::parse("p ass \"word\" @!").is_ok());
        assert!(Credential::parse("").is_err());
        assert!(Credential::parse("a\nb").is_err());
        let secret = Credential::parse("hunter2hunter2").unwrap();
        assert!(!format!("{secret:?}").contains("hunter2"));
    }

    #[test]
    fn host_names_and_zones_are_strict() {
        for good in ["web1", "web1.example.com", "a-b.c"] {
            assert!(Hostname::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "localhost",
            "Web1",
            "a b",
            "-a",
            "a-",
            "a..b",
            "1.2.3.4",
            "a\nb",
            &"a".repeat(65),
        ] {
            assert!(Hostname::parse(bad).is_err(), "{bad:?}");
        }
        for good in [
            "UTC",
            "Europe/Istanbul",
            "America/Argentina/Salta",
            "Etc/GMT+3",
        ] {
            assert!(Timezone::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "../etc",
            "/etc/passwd",
            "Europe/../x",
            "-a",
            "Europe/Is tanbul",
        ] {
            assert!(Timezone::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn service_codes_round_trip_and_unit_names_cannot_be_sent() {
        for service in [
            ServiceRef::Openresty,
            ServiceRef::Daemon,
            ServiceRef::Postgresql { version: 16 },
            ServiceRef::PhpFpm {
                site_id: SiteId::new(3).unwrap(),
            },
            ServiceRef::Redis {
                site_id: SiteId::new(3).unwrap(),
            },
            ServiceRef::Crowdsec,
            ServiceRef::PureFtpd,
        ] {
            assert_eq!(ServiceRef::parse(&service.code()), Ok(service));
        }
        for bad in [
            "ssh",
            "sshd.service",
            "php-0",
            "php-x",
            "postgresql-16-main",
        ] {
            assert!(ServiceRef::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_and_addresses_refuse_what_could_break_out_and_stay_hidden() {
        let secret = Secret::parse("123456:AAbb_cc-dd").unwrap();
        assert_eq!(format!("{secret:?}"), "Secret(hidden)");
        for bad in ["short", "has space here", "quote\"inside", "line\nbreak123"] {
            assert!(Secret::parse(bad).is_err(), "{bad:?}");
        }
        assert!(HookUrl::parse("https://discord.com/api/webhooks/1/a-b?x=1").is_ok());
        for bad in [
            "http://example.com",
            "https://",
            "https:///x",
            "https://a b",
            "https://a\"b",
            "file:///etc/passwd",
        ] {
            assert!(HookUrl::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ports_start_at_one() {
        assert!(PortRule::parse("8443", "tcp").is_ok());
        for (port, protocol) in [("0", "tcp"), ("70000", "tcp"), ("80", "icmp"), ("", "udp")] {
            assert!(
                PortRule::parse(port, protocol).is_err(),
                "{port}/{protocol}"
            );
        }
    }
}
