//! FTP accounts of a site. FTP is for programs that cannot speak SFTP; the
//! account is a virtual user of the FTP server, shut into one folder of the
//! site, and the connection is encrypted. Everything that reaches the server's
//! password file is a checked type here, whose alphabet cannot add a field or
//! a line to it.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::files::FilePath;
use crate::validation::{DomainName, SiteUser, ValidationError};

/// What a site may have, so the passive ports and the file stay small.
pub const MAX_ACCOUNTS_PER_SITE: i64 = 20;
/// Port of the FTP server, and the ports its data connections use.
pub const FTP_PORT: u16 = 21;
pub const PASSIVE_PORTS: (u16, u16) = (40000, 40049);

/// "on" while the FTP server runs.
pub const FTP_SETTING: &str = "ftp";
/// "off" lets plain, unencrypted FTP in as well. Anything else keeps TLS
/// required, which is the default.
pub const FTP_TLS_SETTING: &str = "ftp_tls";

/// JSON of [`FtpLimits`]; missing means the defaults.
pub const FTP_LIMITS_SETTING: &str = "ftp_limits";

/// How many connections Pure-FTPd takes and how long it keeps an idle one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawFtpLimits")]
pub struct FtpLimits {
    pub max_clients: u32,
    pub per_ip: u32,
    pub idle_minutes: u32,
}

/// As written, before the ranges are checked.
#[derive(Deserialize)]
struct RawFtpLimits {
    max_clients: u32,
    per_ip: u32,
    idle_minutes: u32,
}

impl TryFrom<RawFtpLimits> for FtpLimits {
    type Error = ValidationError;

    fn try_from(raw: RawFtpLimits) -> Result<Self, Self::Error> {
        Self::new(raw.max_clients, raw.per_ip, raw.idle_minutes)
    }
}

impl Default for FtpLimits {
    fn default() -> Self {
        Self {
            max_clients: 50,
            per_ip: 8,
            idle_minutes: 15,
        }
    }
}

impl FtpLimits {
    pub const CLIENTS: (u32, u32) = (1, 500);
    pub const PER_IP: (u32, u32) = (1, 100);
    pub const IDLE: (u32, u32) = (1, 120);

    pub fn new(max_clients: u32, per_ip: u32, idle_minutes: u32) -> Result<Self, ValidationError> {
        let within = |field, value: u32, (min, max): (u32, u32)| {
            if (min..=max).contains(&value) {
                Ok(value)
            } else {
                Err(ValidationError::OutOfRange { field, min, max })
            }
        };
        Ok(Self {
            max_clients: within("max clients", max_clients, Self::CLIENTS)?,
            per_ip: within("clients per address", per_ip, Self::PER_IP)?,
            idle_minutes: within("idle minutes", idle_minutes, Self::IDLE)?,
        })
    }
}

fn fail<T>(what: &'static str) -> Result<T, ValidationError> {
    Err(ValidationError::Unsupported(what))
}

/// The login of an FTP account: the site user, an underscore and a short word,
/// so no two sites can ever share one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FtpName(String);

impl FtpName {
    pub const SUFFIX_LENGTH: usize = 16;

    pub fn new(site_user: &SiteUser, suffix: &str) -> Result<Self, ValidationError> {
        let plain = suffix.starts_with(|c: char| c.is_ascii_lowercase())
            && suffix.len() <= Self::SUFFIX_LENGTH
            && suffix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !plain {
            return fail("FTP user name");
        }
        Ok(Self(format!("{site_user}_{suffix}")))
    }

    /// A stored name; it must belong to `site_user`.
    pub fn parse(site_user: &SiteUser, name: &str) -> Result<Self, ValidationError> {
        match name.strip_prefix(&format!("{site_user}_")) {
            Some(suffix) => Self::new(site_user, suffix),
            None => fail("FTP user name"),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FtpName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for FtpName {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, ValidationError> {
        let ok = value.len() <= 64
            && value.starts_with(|c: char| c.is_ascii_lowercase())
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
        if ok {
            Ok(Self(value))
        } else {
            fail("FTP user name")
        }
    }
}

impl From<FtpName> for String {
    fn from(name: FtpName) -> String {
        name.0
    }
}

/// The folder an account is shut into, below the site's project folder
/// (`htdocs/<domain>`). Empty is the project folder itself. Plain names only:
/// no `..`, no dots at the start of a name, no odd characters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FtpFolder(String);

impl FtpFolder {
    const MAX_DEPTH: usize = 8;
    const MAX_NAME: usize = 64;

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let trimmed = input.trim().trim_matches('/');
        // The checks of any path below a site come first.
        FilePath::parse(trimmed)?;
        if trimmed.is_empty() {
            return Ok(Self(String::new()));
        }
        let parts: Vec<&str> = trimmed.split('/').collect();
        let plain = |part: &&str| {
            part.len() <= Self::MAX_NAME
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        };
        if parts.len() > Self::MAX_DEPTH || !parts.iter().all(plain) {
            return fail("FTP folder");
        }
        Ok(Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_project_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The absolute folder on the server; the daemon checks again that it is
    /// still inside the site before using it.
    pub fn absolute(&self, home_root: &str, site_user: &SiteUser, domain: &DomainName) -> String {
        let base = format!("{home_root}/{site_user}/htdocs/{domain}");
        if self.0.is_empty() {
            base
        } else {
            format!("{base}/{}", self.0)
        }
    }
}

impl TryFrom<String> for FtpFolder {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, ValidationError> {
        Self::parse(&value)
    }
}

impl From<FtpFolder> for String {
    fn from(folder: FtpFolder) -> String {
        folder.0
    }
}

/// A `crypt(3)` SHA-512 hash, as the FTP server's password file keeps it. Its
/// alphabet has no `:`, so it cannot start a new field.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FtpHash(String);

impl FtpHash {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let ok = input.starts_with("$6$")
            && input.len() <= 200
            && input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'$' | b'.' | b'/' | b'='));
        if ok {
            Ok(Self(input.to_owned()))
        } else {
            fail("FTP password hash")
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// Never ends up in a log.
impl fmt::Debug for FtpHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FtpHash(hidden)")
    }
}

impl TryFrom<String> for FtpHash {
    type Error = ValidationError;
    fn try_from(value: String) -> Result<Self, ValidationError> {
        Self::parse(&value)
    }
}

impl From<FtpHash> for String {
    fn from(hash: FtpHash) -> String {
        hash.0
    }
}
