//! Backups: what a site's backup holds, where it goes, when it is made and
//! how many are kept. Every value that reaches a command, a repository
//! address or a file name is a checked type here.
//!
//! Three places can hold backups. A folder on this server keeps them cheaply
//! and restores them fast; AWS S3 and Cloudflare R2 keep them off the server.
//! Each site has its own repository in each place, encrypted with a password
//! only the daemon can work out.

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::validation::{SiteId, ValidationError};

/// The most a site may keep, whatever the administrator allows.
pub const MAX_KEEP: u8 = 30;
/// How many safety copies, made before a restore, stay.
pub const SAFETY_KEEP: usize = 2;
/// Where the daemon is told to keep a site's backups by default.
pub const DEFAULT_LOCAL_DIR: &str = "/var/backups/acpalius";
/// The setting that holds the non-secret part of [`BackupSettings`].
pub const SETTING: &str = "backup";
/// The settings that hold the sealed secret keys.
pub const S3_SECRET_SETTING: &str = "backup_s3_secret";
pub const R2_SECRET_SETTING: &str = "backup_r2_secret";
/// How long a prepared download waits to be fetched.
pub const DOWNLOAD_MINUTES: u64 = 60;
/// Where prepared downloads wait: the daemon writes them, the panel hands them out.
pub const DOWNLOADS_DIR: &str = "/var/lib/acpalius-backup-downloads";

fn fail<T>(what: &'static str) -> Result<T, ValidationError> {
    Err(ValidationError::Unsupported(what))
}

macro_rules! name_enum {
    ($(#[$meta:meta])* $name:ident, $what:literal, { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            pub fn parse(input: &str) -> Result<Self, ValidationError> {
                match input {
                    $($text => Ok(Self::$variant),)+
                    _ => fail($what),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

name_enum!(
    /// A place backups are kept.
    BackupTarget, "backup target", { Local => "local", S3 => "s3", R2 => "r2" }
);
name_enum!(
    /// What a backup holds.
    BackupScope, "backup scope", { All => "all", Files => "files", Databases => "databases" }
);
name_enum!(
    /// Who asked for a backup. A safety copy is made before a restore.
    BackupOrigin, "backup origin", { Manual => "manual", Scheduled => "scheduled", Safety => "safety" }
);
name_enum!(
    /// How often a site is backed up on its own.
    BackupFrequency, "backup frequency", { Daily => "daily", Weekly => "weekly", Monthly => "monthly" }
);
name_enum!(
    /// What the daemon is asked to do.
    TaskAction, "backup task", {
        Backup => "backup", Restore => "restore", Delete => "delete", Download => "download"
    }
);
name_enum!(
    TaskStatus, "task status", {
        Pending => "pending", Running => "running", Done => "done", Failed => "failed"
    }
);

impl BackupScope {
    pub fn files(self) -> bool {
        matches!(self, Self::All | Self::Files)
    }

    pub fn databases(self) -> bool {
        matches!(self, Self::All | Self::Databases)
    }
}

/// A folder on this server, outside everything that belongs to the system,
/// the sites or the panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LocalDir(String);

const FORBIDDEN: &[&str] = &[
    "/etc",
    "/proc",
    "/sys",
    "/dev",
    "/run",
    "/boot",
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/root",
    "/home",
    "/tmp",
    "/opt",
    "/var/lib",
    "/var/log",
    "/var/run",
    "/var/tmp",
    "/var/cache",
    "/var/spool",
    "/snap",
    "/srv/sites",
];

impl LocalDir {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let plain = input.len() <= 120
            && input.starts_with('/')
            && !input.ends_with('/')
            && !input.contains("//")
            && input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
            && input.split('/').skip(1).all(|part| {
                !part.is_empty() && part != "." && part != ".." && !part.starts_with('.')
            });
        let inside = FORBIDDEN
            .iter()
            .any(|bad| input == *bad || input.starts_with(&format!("{bad}/")));
        // "/mnt" itself is a mount point; a folder in it, or in /var/backups, is not.
        if !plain || inside || input.matches('/').count() < 2 {
            return fail("backup folder");
        }
        Ok(Self(input.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LocalDir {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<LocalDir> for String {
    fn from(value: LocalDir) -> Self {
        value.0
    }
}

macro_rules! text_type {
    ($(#[$meta:meta])* $name:ident, $what:literal, |$input:ident| $ok:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn parse($input: &str) -> Result<Self, ValidationError> {
                if $ok { Ok(Self($input.to_owned())) } else { fail($what) }
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = ValidationError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::parse(&value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

text_type!(
    /// An AWS region such as `eu-central-1`.
    Region,
    "region",
    |s| (5..=25).contains(&s.len())
        && s.contains('-')
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
);
text_type!(
    /// A bucket name, as both AWS and Cloudflare spell them.
    Bucket,
    "bucket",
    |s| (3..=63).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b))
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !s.contains("..")
);
text_type!(
    /// A folder inside a bucket: empty, or words joined by slashes.
    KeyPrefix,
    "bucket folder",
    |s| s.len() <= 100
        && (s.is_empty()
            || s.split('/').all(|part| {
                !part.is_empty()
                    && part != "."
                    && part != ".."
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }))
);
text_type!(
    /// The 32 hexadecimal digits that name a Cloudflare account.
    AccountId,
    "Cloudflare account id",
    |s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
);
text_type!(
    /// The public half of an access key pair.
    AccessKeyId,
    "access key id",
    |s| (16..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
);

/// The secret half of an access key pair. It never shows in a log, a page or
/// the process list: it reaches the backup program through its environment.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SecretKey(String);

impl SecretKey {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let ok = (16..=128).contains(&input.len())
            && input
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/+=_.:-".contains(&b));
        if ok {
            Ok(Self(input.to_owned()))
        } else {
            fail("secret access key")
        }
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

impl TryFrom<String> for SecretKey {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<SecretKey> for String {
    fn from(value: SecretKey) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalConfig {
    pub enabled: bool,
    pub dir: LocalDir,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3Config {
    pub enabled: bool,
    pub region: Region,
    pub bucket: Bucket,
    pub prefix: KeyPrefix,
    pub access_key_id: AccessKeyId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct R2Config {
    pub enabled: bool,
    pub account_id: AccountId,
    pub bucket: Bucket,
    pub prefix: KeyPrefix,
    pub access_key_id: AccessKeyId,
}

/// What the administrator sets for the whole server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSettings {
    /// Scheduled backups start only from `window_start` to `window_end`
    /// o'clock, server time; equal hours mean any time.
    pub window_start: u8,
    pub window_end: u8,
    /// The most backups a site may keep in one place.
    pub max_keep: u8,
    pub local: LocalConfig,
    pub s3: Option<S3Config>,
    pub r2: Option<R2Config>,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            window_start: 2,
            window_end: 6,
            max_keep: 5,
            local: LocalConfig {
                enabled: true,
                // A constant that passes its own validator.
                dir: LocalDir(DEFAULT_LOCAL_DIR.to_owned()),
            },
            s3: None,
            r2: None,
        }
    }
}

impl BackupSettings {
    /// Checks the numbers; the types check themselves.
    pub fn check(&self) -> Result<(), ValidationError> {
        let hours = self.window_start <= 23 && self.window_end <= 23;
        if !hours || !(1..=MAX_KEEP).contains(&self.max_keep) {
            return fail("backup settings");
        }
        Ok(())
    }

    pub fn enabled(&self, target: BackupTarget) -> bool {
        match target {
            BackupTarget::Local => self.local.enabled,
            BackupTarget::S3 => self.s3.as_ref().is_some_and(|s3| s3.enabled),
            BackupTarget::R2 => self.r2.as_ref().is_some_and(|r2| r2.enabled),
        }
    }

    /// The targets a site may use.
    pub fn enabled_targets(&self) -> Vec<BackupTarget> {
        BackupTarget::ALL
            .iter()
            .copied()
            .filter(|target| self.enabled(*target))
            .collect()
    }

    /// Whether `hour` (0 to 23) is inside the window.
    pub fn in_window(&self, hour: u8) -> bool {
        let (start, end) = (self.window_start, self.window_end);
        match start.cmp(&end) {
            std::cmp::Ordering::Equal => true,
            std::cmp::Ordering::Less => (start..end).contains(&hour),
            std::cmp::Ordering::Greater => hour >= start || hour < end,
        }
    }
}

/// The secret keys that go with the settings. `None` keeps what is stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSecrets {
    pub s3: Option<SecretKey>,
    pub r2: Option<SecretKey>,
}

/// How a site is backed up on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub enabled: bool,
    pub frequency: BackupFrequency,
    /// 0 is Monday, 6 is Sunday.
    pub weekday: u8,
    pub scope: BackupScope,
    pub keep: u8,
    pub targets: Vec<BackupTarget>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            frequency: BackupFrequency::Daily,
            weekday: 6,
            scope: BackupScope::All,
            keep: 5,
            targets: vec![BackupTarget::Local],
        }
    }
}

impl Policy {
    pub fn check(&self, settings: &BackupSettings) -> Result<(), ValidationError> {
        let keep = (1..=settings.max_keep).contains(&self.keep);
        if self.weekday > 6 || !keep || self.targets.is_empty() {
            return fail("backup policy");
        }
        Ok(())
    }

    /// `local,s3`, as stored.
    pub fn targets_text(&self) -> String {
        self.targets
            .iter()
            .map(|target| target.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Unknown names and repeats are dropped.
    pub fn parse_targets(text: &str) -> Vec<BackupTarget> {
        let mut out = Vec::new();
        for part in text.split(',') {
            if let Ok(target) = BackupTarget::parse(part.trim())
                && !out.contains(&target)
            {
                out.push(target);
            }
        }
        out
    }

    /// Whether a scheduled backup is due. `last` is when the previous one
    /// started, in seconds; `now` is the same clock. Missing a day does not
    /// skip a week: a backup that is overdue is made at the next chance.
    pub fn due(&self, last: Option<i64>, now: &Clock) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(last) = last else { return true };
        let elapsed = now.epoch - last;
        const HOUR: i64 = 3600;
        match self.frequency {
            BackupFrequency::Daily => elapsed >= 20 * HOUR,
            BackupFrequency::Weekly => {
                elapsed >= 8 * 24 * HOUR
                    || (now.weekday == self.weekday && elapsed >= 6 * 24 * HOUR)
            }
            BackupFrequency::Monthly => {
                elapsed >= 33 * 24 * HOUR || (now.day == 1 && elapsed >= 25 * 24 * HOUR)
            }
        }
    }
}

/// The time as the schedule needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub epoch: i64,
    pub hour: u8,
    /// 0 is Monday.
    pub weekday: u8,
    pub day: u8,
}

impl Clock {
    /// Reads what `date "+%H %u %d"` prints (hour, weekday 1 to 7, day).
    pub fn parse(epoch: i64, date: &str) -> Option<Self> {
        let mut parts = date.split_whitespace();
        let hour: u8 = parts.next()?.parse().ok()?;
        let weekday: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        ((hour <= 23) && (1..=7).contains(&weekday) && (1..=31).contains(&day)).then_some(Self {
            epoch,
            hour,
            weekday: weekday - 1,
            day,
        })
    }
}

/// One piece of a backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunItem {
    /// `files`, or `db_` and the database name.
    pub name: String,
    /// What the repository calls it: eight or more hexadecimal digits.
    pub snapshot: String,
    pub bytes: u64,
}

impl RunItem {
    pub const FILES: &'static str = "files";

    pub fn check(&self) -> Result<(), ValidationError> {
        let name = self.name == Self::FILES
            || self.name.strip_prefix("db_").is_some_and(|db| {
                (1..=64).contains(&db.len())
                    && db
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            });
        let snapshot = (8..=64).contains(&self.snapshot.len())
            && self.snapshot.bytes().all(|b| b.is_ascii_hexdigit());
        if name && snapshot {
            Ok(())
        } else {
            fail("backup item")
        }
    }

    /// The name of the file the item is saved as.
    pub fn file_name(&self) -> String {
        if self.name == Self::FILES {
            "files.tar".to_owned()
        } else {
            format!("{}.sql", self.name)
        }
    }

    /// The name inside the repository.
    pub fn stored_name(&self) -> String {
        format!("/{}", self.file_name())
    }
}

/// A backup that exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupRun {
    pub id: i64,
    pub site_id: SiteId,
    pub target: BackupTarget,
    pub scope: BackupScope,
    pub origin: BackupOrigin,
    pub items: Vec<RunItem>,
    pub bytes: u64,
    pub created_at: String,
}

/// Something the daemon was asked to do, or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupTask {
    pub id: i64,
    pub site_id: SiteId,
    pub action: TaskAction,
    pub target: String,
    pub scope: BackupScope,
    pub origin: BackupOrigin,
    pub run_id: Option<i64>,
    pub item: String,
    pub status: TaskStatus,
    pub message: String,
    pub result: String,
    pub created_at: String,
}

type HmacSha256 = Hmac<Sha256>;

/// The password of a site's repositories, worked out from the server's secret
/// key: nothing is stored, so losing `state.db` does not lose the backups.
/// Whoever has the key file can read every backup, and without it none can
/// be read.
pub fn repository_password(secret_key: &[u8], site: SiteId) -> String {
    // A key of any length is accepted by HMAC, so this cannot fail.
    let Ok(mut mac) = HmacSha256::new_from_slice(secret_key) else {
        return String::new();
    };
    mac.update(format!("acpalius backup repository v1 site {site}").as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
