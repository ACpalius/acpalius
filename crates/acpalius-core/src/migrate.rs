//! Moving sites in from another server's panel.
//!
//! Each panel has its own reader (CloudPanel, cPanel and Plesk); every reader makes
//! the same [`SourceSite`], and everything after that is shared. What the old
//! server says is input, never configuration: each value passes a validator
//! before it is used in a command or a path.

use std::fmt;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::validation::{DomainName, ValidationError};

pub mod cloudpanel;
pub mod cpanel;
pub mod crontab;
pub mod htaccess;
pub mod logins;
pub mod plesk;

fn refuse<T>(what: &'static str) -> Result<T, ValidationError> {
    Err(ValidationError::Unsupported(what))
}

/// The panel the old server runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcePanel {
    #[default]
    CloudPanel,
    Plesk,
    Cpanel,
    /// No panel: the files of one site, fetched over FTP or FTPS.
    Ftp,
}

impl SourcePanel {
    pub const ALL: [Self; 4] = [Self::CloudPanel, Self::Cpanel, Self::Plesk, Self::Ftp];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::CloudPanel => "cloud_panel",
            Self::Plesk => "plesk",
            Self::Cpanel => "cpanel",
            Self::Ftp => "ftp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CloudPanel => "CloudPanel",
            Self::Plesk => "Plesk",
            Self::Cpanel => "cPanel",
            Self::Ftp => "FTP / FTPS",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|panel| panel.as_str() == input)
            .map_or_else(|| refuse("source panel"), Ok)
    }
}

/// How the old server is reached. Never written to the state database or a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLogin {
    pub panel: SourcePanel,
    host: String,
    port: u16,
    user: String,
    password: String,
}

impl RemoteLogin {
    pub fn new(
        panel: SourcePanel,
        host: &str,
        port: u16,
        user: &str,
        password: &str,
    ) -> Result<Self, ValidationError> {
        let login = Self {
            panel,
            host: host.to_owned(),
            port,
            user: user.to_owned(),
            password: password.to_owned(),
        };
        login.validate()?;
        Ok(login)
    }

    /// Also run by the daemon on what it was sent.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if !is_host(&self.host) {
            return refuse("server address");
        }
        if self.port == 0 {
            return refuse("port");
        }
        let ftp_name = |name: &str| {
            (1..=64).contains(&name.len())
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'))
        };
        let user_ok = if self.panel == SourcePanel::Ftp {
            ftp_name(&self.user)
        } else {
            is_account(&self.user)
        };
        if !user_ok {
            return refuse("user name");
        }
        if self.password.is_empty()
            || self.password.len() > 128
            || self.password.chars().any(char::is_control)
        {
            return refuse("password");
        }
        Ok(())
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn password(&self) -> &str {
        &self.password
    }
}

impl fmt::Debug for RemoteLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RemoteLogin({} {}@{}:{})",
            self.panel.label(),
            self.user,
            self.host,
            self.port
        )
    }
}

/// An IP address or a host name.
pub fn is_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok() || DomainName::parse(host).is_ok()
}

/// What the panel asks the daemon to do about a move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportAction {
    Status,
    /// The old server's key, to be confirmed before any password is sent.
    Fingerprint {
        host: String,
        port: u16,
        #[serde(default)]
        panel: SourcePanel,
    },
    /// Start reading the old server's sites, in a unit of its own.
    Scan {
        job: MigrateJob,
    },
    /// How that reading stands: its log so far and, once over, what it found.
    ScanStatus,
    Start {
        job: MigrateJob,
    },
    /// Give up on the site being moved and go on with the next.
    Skip,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteState {
    Waiting,
    Running,
    Done,
    Failed,
    Skipped,
}

impl SiteState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// Fetching files, fetching databases, building the site, copying the files,
/// loading the databases.
pub const STEPS: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteProgress {
    pub domain: DomainName,
    pub state: SiteState,
    /// The step being done or last reached, 1 to [`STEPS`]; 0 before any.
    pub step: u8,
    /// Why it failed, or what still has to be looked at.
    pub note: String,
}

/// How a move stands, as the command writes it for the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub sites: Vec<SiteProgress>,
}

/// What the reading of the old server leaves for the daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    pub sites: Vec<SourceSite>,
    pub error: Option<String>,
}

pub const SCAN_FILE: &str = "migrate-sites.json";
/// The unix time the reading started: the log shown is what came after it.
pub const SCAN_SINCE_FILE: &str = "migrate-scan-since";

/// Where the command and the daemon leave each other notes.
pub const PROGRESS_FILE: &str = "migrate-status.json";
pub const SKIP_FILE: &str = "migrate-skip";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportState {
    pub fingerprint: Option<String>,
    pub sites: Vec<SourceSite>,
    /// The reading of the old server is going on.
    #[serde(default)]
    pub scanning: bool,
    /// The reading is over and left its result.
    #[serde(default)]
    pub scan_done: bool,
    /// Why the reading failed.
    #[serde(default)]
    pub error: Option<String>,
    pub running: bool,
    pub log: String,
    pub progress: Progress,
}

/// A Linux account name, safe inside a path.
pub fn is_account(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// A database name as the old server has it, safe as a command argument.
pub fn is_source_database(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// The host key's fingerprint as `ssh-keygen -l` prints it. The person confirms
/// it before the password is sent.
pub fn is_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:").is_some_and(|digest| {
        digest.len() == 43
            && digest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Php,
    Wordpress,
    Static,
    Laravel,
    Symfony,
}

/// A site found on the old server, whatever panel it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSite {
    pub domain: DomainName,
    /// The folder to copy, checked by the panel's reader.
    pub folder: String,
    /// `None` for a site without PHP.
    pub php: Option<String>,
    pub kind: SourceKind,
    pub databases: Vec<String>,
}

/// What the daemon hands to the command that does the work, in a file only
/// root can read, removed as soon as it is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrateJob {
    pub login: RemoteLogin,
    pub fingerprint: String,
    /// The sites to move; empty when only looking.
    pub domains: Vec<DomainName>,
    /// Database names the person gave; they replace the ones found.
    pub databases: Vec<(DomainName, String)>,
    /// Only for [`SourcePanel::Ftp`]: where the site is on the old server.
    #[serde(default)]
    pub ftp: Option<FtpSite>,
}

/// A site fetched over FTP: nothing tells what it is, so the person does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FtpSite {
    /// A plain folder path on the FTP server, `/` for its root.
    pub folder: String,
    pub kind: SourceKind,
    /// The person accepted a server whose certificate cannot be checked, or
    /// that has no TLS at all.
    #[serde(default)]
    pub insecure: bool,
}

impl FtpSite {
    pub fn validate(&self) -> Result<(), ValidationError> {
        let plain = self.folder.len() <= 200
            && self.folder.starts_with('/')
            && self.folder.split('/').all(|part| {
                part != ".."
                    && part != "."
                    && part.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b' ')
                    })
            });
        if plain {
            Ok(())
        } else {
            refuse("folder on the FTP server")
        }
    }
}

impl MigrateJob {
    pub fn validate(&self) -> Result<(), ValidationError> {
        self.login.validate()?;
        if !self
            .databases
            .iter()
            .all(|(_, name)| is_source_database(name))
        {
            return refuse("database name");
        }
        if self.login.panel == SourcePanel::Ftp {
            return match &self.ftp {
                Some(site) if self.domains.len() <= 1 => site.validate(),
                _ => refuse("FTP site"),
            };
        }
        if !is_fingerprint(&self.fingerprint) {
            return refuse("server fingerprint");
        }
        Ok(())
    }
}

impl ImportState {
    /// How far the whole move is. A site that is over counts as whole, however
    /// it ended.
    pub fn percent(&self) -> usize {
        let total = self.progress.sites.len() * usize::from(STEPS);
        let done: usize = self
            .progress
            .sites
            .iter()
            .map(|site| match site.state {
                SiteState::Waiting => 0,
                SiteState::Running => usize::from(site.step.saturating_sub(1)),
                _ => usize::from(STEPS),
            })
            .sum();
        (done * 100).checked_div(total).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(host: &str, user: &str, password: &str) -> Result<RemoteLogin, ValidationError> {
        RemoteLogin::new(SourcePanel::CloudPanel, host, 22, user, password)
    }

    #[test]
    fn only_a_plain_address_and_account_are_accepted() {
        assert!(login("203.0.113.5", "root", "p@ss w'ord;$").is_ok());
        assert!(login("old.example.com", "root", "x").is_ok());
        for host in ["-oProxyCommand=id", "a b", "root@x.com", ""] {
            assert!(login(host, "root", "x").is_err(), "{host}");
        }
        assert!(login("203.0.113.5", "-l", "x").is_err());
        assert!(login("203.0.113.5", "root", "a\nb").is_err());
        assert!(RemoteLogin::new(SourcePanel::CloudPanel, "1.1.1.1", 0, "root", "x").is_err());
    }

    #[test]
    fn the_password_is_not_shown() {
        let login = login("203.0.113.5", "root", "Very-Secret-1").expect("login");
        assert!(!format!("{login:?}").contains("Very-Secret-1"));
    }

    #[test]
    fn an_ftp_folder_is_a_plain_path() {
        let site = |folder: &str| FtpSite {
            folder: folder.into(),
            kind: SourceKind::Php,
            insecure: false,
        };
        assert!(site("/").validate().is_ok());
        assert!(site("/htdocs/my site").validate().is_ok());
        for bad in ["", "htdocs", "/a/../b", "/a;b", "/a\"b"] {
            assert!(site(bad).validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn names_from_the_old_server_cannot_be_options_or_commands() {
        assert!(is_source_database("wp_shop-1"));
        assert!(!is_source_database("--all-databases"));
        assert!(!is_source_database("a;rm"));
        assert!(is_fingerprint(&format!("SHA256:{}", "a".repeat(43))));
        assert!(!is_fingerprint("SHA256:abc"));
    }
}
