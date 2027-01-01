//! Domain models stored in `state.db`.

use serde::{Deserialize, Serialize};

use crate::validation::{DomainName, ProxyUpstream, SiteId, SiteUser, ValidationError};

/// String-backed enum: one spelling for the database, IPC and templates.
macro_rules! text_enum {
    (
        $(#[$meta:meta])*
        $name:ident, $field:literal { $($variant:ident => $text:literal),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub fn parse(input: &str) -> Result<Self, ValidationError> {
                match input {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(ValidationError::Unsupported($field)),
                }
            }
        }
    };
}

/// What a site is. A static site and a proxy run no PHP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiteKind {
    Php,
    Wordpress,
    Static,
    Proxy(ProxyUpstream),
}

impl SiteKind {
    /// The spellings the form and the database use.
    pub const NAMES: [&'static str; 4] = ["php", "wordpress", "static", "proxy"];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Php => "php",
            Self::Wordpress => "wordpress",
            Self::Static => "static",
            Self::Proxy(_) => "proxy",
        }
    }

    /// From a stored or submitted name; a proxy needs its address.
    pub fn parse(name: &str, upstream: Option<&str>) -> Result<Self, ValidationError> {
        match name {
            "php" => Ok(Self::Php),
            "wordpress" => Ok(Self::Wordpress),
            "static" => Ok(Self::Static),
            "proxy" => Ok(Self::Proxy(ProxyUpstream::parse(
                upstream.unwrap_or_default(),
            )?)),
            _ => Err(ValidationError::Unsupported("site kind")),
        }
    }

    /// PHP-FPM, PHP settings, cron tasks and the caches exist only for these.
    pub fn runs_php(&self) -> bool {
        matches!(self, Self::Php | Self::Wordpress)
    }

    pub fn upstream(&self) -> Option<&ProxyUpstream> {
        match self {
            Self::Proxy(upstream) => Some(upstream),
            _ => None,
        }
    }
}

text_enum!(
    /// What happens to a site's connections to unusual ports.
    Egress, "egress" {
        Open => "",
        Watch => "watch",
        Block => "block",
    }
);

text_enum!(Framework, "framework" {
    Generic => "generic",
    Laravel => "laravel",
    Symfony => "symfony",
    Cpalius => "cpalius",
    Whmcs => "whmcs",
    Opencart => "opencart",
});

impl Framework {
    /// The `framework` and `template` columns that hold this value.
    pub fn columns(self) -> (&'static str, &'static str) {
        match self {
            Self::Generic | Self::Laravel | Self::Symfony => (self.as_str(), ""),
            Self::Cpalius | Self::Whmcs | Self::Opencart => ("generic", self.as_str()),
        }
    }
}

text_enum!(
    /// PHP branches a server can have. Only the newest ones are supported
    /// upstream; the older ones are an administrator's choice, for a while.
    PhpVersion, "php_version" {
        Php70 => "7.0",
        Php71 => "7.1",
        Php72 => "7.2",
        Php73 => "7.3",
        Php74 => "7.4",
        Php80 => "8.0",
        Php81 => "8.1",
        Php82 => "8.2",
        Php83 => "8.3",
        Php84 => "8.4",
        Php85 => "8.5",
    }
);

impl PhpVersion {
    /// The branches that still get security fixes, and the ones installed by
    /// default.
    pub const SUPPORTED: [Self; 3] = [Self::Php83, Self::Php84, Self::Php85];

    /// False for a branch that no longer gets security fixes.
    pub fn supported(self) -> bool {
        Self::SUPPORTED.contains(&self)
    }
}

text_enum!(RuntimeMode, "runtime_mode" {
    Fpm => "fpm",
    FrankenPhp => "frankenphp",
});

text_enum!(SiteStatus, "status" {
    Pending => "pending",
    Active => "active",
    Suspended => "suspended",
    Failed => "failed",
});

text_enum!(JobStatus, "job status" {
    Pending => "pending",
    Running => "running",
    Done => "done",
    Failed => "failed",
});

text_enum!(
    /// Work the panel asks the daemon to do through the `jobs` table.
    JobKind, "job type" {
        ProvisionSite => "provision_site",
        DeleteSite => "delete_site",
        SyncSshKeys => "sync_ssh_keys",
        SyncDatabases => "sync_databases",
        SyncRedis => "sync_redis",
        ApplySite => "apply_site",
        FlushRedis => "flush_redis",
        PurgeVarnish => "purge_varnish",
        SyncCron => "sync_cron",
        SyncFtp => "sync_ftp",
    }
);

text_enum!(
    /// What the administrator asks of one PHP branch that takes minutes.
    PhpTaskAction, "PHP task" {
        Install => "install",
        Remove => "remove",
    }
);

text_enum!(DbEngine, "engine" {
    Mariadb => "mariadb",
    Postgresql => "postgresql",
});

text_enum!(DatabaseStatus, "database status" {
    Pending => "pending",
    Active => "active",
    Failed => "failed",
    Deleting => "deleting",
});

/// `maxmemory` of a site's Redis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedisMemory(u32);

impl RedisMemory {
    pub const MB: (u32, u32) = (16, 4096);

    pub fn new(mb: u32) -> Result<Self, ValidationError> {
        let (min, max) = Self::MB;
        if (min..=max).contains(&mb) {
            Ok(Self(mb))
        } else {
            Err(ValidationError::OutOfRange {
                field: "redis_memory_mb",
                min,
                max,
            })
        }
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

text_enum!(ApiScope, "scope" {
    Read => "read",
    Write => "write",
});

text_enum!(
    /// What a panel account may do.
    Role, "role" {
        Admin => "admin",
        SiteManager => "site_manager",
    }
);

/// What the roles of an account add to a site manager's own sites. Nothing
/// here reaches the server's own pages or a secret: those stay with
/// administrators.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Permissions {
    /// Open every site and read it, change nothing.
    pub sites_view: bool,
    /// Change every site, as if it were assigned to the account.
    pub sites_edit: bool,
}

impl Permissions {
    /// Everything: an administrator.
    pub const ALL: Self = Self {
        sites_view: true,
        sites_edit: true,
    };

    /// Whether every site may be opened. Changing a site includes reading it.
    pub fn views_sites(self) -> bool {
        self.sites_view || self.sites_edit
    }

    pub fn edits_sites(self) -> bool {
        self.sites_edit
    }
}

/// Maximum number of sites that may be assigned to one site manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct SiteCountLimit(u32);

impl SiteCountLimit {
    pub const RANGE: (u32, u32) = (1, u32::MAX);

    pub fn new(value: u32) -> Result<Self, ValidationError> {
        let (min, max) = Self::RANGE;
        if (min..=max).contains(&value) {
            Ok(Self(value))
        } else {
            Err(ValidationError::OutOfRange {
                field: "max_sites",
                min,
                max,
            })
        }
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for SiteCountLimit {
    type Error = ValidationError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SiteCountLimit> for u32 {
    fn from(value: SiteCountLimit) -> Self {
        value.get()
    }
}

text_enum!(IpAction, "action" {
    Allow => "allow",
    Deny => "deny",
});

text_enum!(
    /// How much of the server the database engines may take.
    Profile, "profile" {
        LowRam => "low_ram",
        Balanced => "balanced",
        HighTraffic => "high_traffic",
    }
);

/// The only thing a job carries: everything else is read from the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobPayload {
    pub site_id: SiteId,
}

/// Resource limits of one site; CPU and memory are enforced by its cgroup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CageLimits {
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    disk_limit_gb: u32,
    monthly_transfer_gb: u32,
    isolation: crate::isolation::Isolation,
}

impl CageLimits {
    pub const MEMORY_MB: (u32, u32) = (64, 65_536);
    pub const CPU_PCT: (u32, u32) = (5, 6_400);
    pub const DISK_GB: (u32, u32) = (1, 1_048_576);
    pub const MONTHLY_TRANSFER_GB: (u32, u32) = (1, 1_048_576);
    pub const DEFAULT_DISK_GB: u32 = 10;
    pub const DEFAULT_MONTHLY_TRANSFER_GB: u32 = 100;

    pub fn new(memory_limit_mb: u32, cpu_quota_pct: u32) -> Result<Self, ValidationError> {
        Self::with_quotas(
            memory_limit_mb,
            cpu_quota_pct,
            Self::DEFAULT_DISK_GB,
            Self::DEFAULT_MONTHLY_TRANSFER_GB,
        )
    }

    pub fn with_quotas(
        memory_limit_mb: u32,
        cpu_quota_pct: u32,
        disk_limit_gb: u32,
        monthly_transfer_gb: u32,
    ) -> Result<Self, ValidationError> {
        let check = |field, value, (min, max): (u32, u32)| {
            if (min..=max).contains(&value) {
                Ok(value)
            } else {
                Err(ValidationError::OutOfRange { field, min, max })
            }
        };
        Ok(Self {
            memory_limit_mb: check("memory_limit_mb", memory_limit_mb, Self::MEMORY_MB)?,
            cpu_quota_pct: check("cpu_quota_pct", cpu_quota_pct, Self::CPU_PCT)?,
            disk_limit_gb: check("disk_limit_gb", disk_limit_gb, Self::DISK_GB)?,
            monthly_transfer_gb: check(
                "monthly_transfer_gb",
                monthly_transfer_gb,
                Self::MONTHLY_TRANSFER_GB,
            )?,
            isolation: crate::isolation::Isolation::standard(),
        })
    }

    /// The same limits with these processes, disk speed, file, worker and
    /// database limits.
    pub fn with_isolation(self, isolation: crate::isolation::Isolation) -> Self {
        Self { isolation, ..self }
    }

    pub fn isolation(self) -> crate::isolation::Isolation {
        self.isolation
    }

    pub fn memory_limit_mb(self) -> u32 {
        self.memory_limit_mb
    }

    pub fn cpu_quota_pct(self) -> u32 {
        self.cpu_quota_pct
    }

    pub fn disk_limit_gb(self) -> u32 {
        self.disk_limit_gb
    }

    pub fn monthly_transfer_gb(self) -> u32 {
        self.monthly_transfer_gb
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSite {
    pub domain: DomainName,
    pub site_user: SiteUser,
    pub framework: Framework,
    pub kind: SiteKind,
    pub php_version: PhpVersion,
    pub runtime_mode: RuntimeMode,
    pub limits: CageLimits,
    pub redis_enabled: bool,
    pub varnish_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub id: SiteId,
    pub domain: DomainName,
    pub site_user: SiteUser,
    pub framework: Framework,
    pub kind: SiteKind,
    pub php_version: PhpVersion,
    pub runtime_mode: RuntimeMode,
    pub limits: CageLimits,
    pub redis_enabled: bool,
    pub varnish_enabled: bool,
    pub cf_zone_id: Option<String>,
    pub status: SiteStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub job_type: String,
    pub payload_json: String,
    pub status: JobStatus,
    pub log_output: String,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_php_branches_parse() {
        for ok in ["7.0", "7.4", "8.0", "8.2", "8.3", "8.4", "8.5"] {
            assert_eq!(PhpVersion::parse(ok).unwrap().as_str(), ok);
        }
        assert!(PhpVersion::Php85.supported());
        assert!(!PhpVersion::Php74.supported());
        for bad in ["5.6", "7", "8.6", "9.0", "8.3; rm -rf /", ""] {
            assert!(PhpVersion::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn enum_text_and_serde_spellings_agree() {
        for version in PhpVersion::ALL {
            let json = serde_json::to_string(version).unwrap();
            assert_eq!(json, format!("\"{}\"", version.as_str()));
        }
        for framework in Framework::ALL {
            assert_eq!(Framework::parse(framework.as_str()).unwrap(), *framework);
        }
    }

    #[test]
    fn cage_limits_are_bounded() {
        let limits = CageLimits::new(512, 100).unwrap();
        assert_eq!(limits.memory_limit_mb(), 512);
        assert_eq!(limits.cpu_quota_pct(), 100);
        assert_eq!(limits.disk_limit_gb(), CageLimits::DEFAULT_DISK_GB);
        assert_eq!(
            limits.monthly_transfer_gb(),
            CageLimits::DEFAULT_MONTHLY_TRANSFER_GB
        );
        let limits = CageLimits::with_quotas(512, 100, 25, 300).unwrap();
        assert_eq!(limits.disk_limit_gb(), 25);
        assert_eq!(limits.monthly_transfer_gb(), 300);
        assert!(CageLimits::new(63, 100).is_err());
        assert!(CageLimits::new(65_537, 100).is_err());
        assert!(CageLimits::new(512, 4).is_err());
        assert!(CageLimits::new(512, 6_401).is_err());
        assert!(CageLimits::with_quotas(512, 100, 0, 100).is_err());
        assert!(CageLimits::with_quotas(512, 100, 10, 0).is_err());
    }

    #[test]
    fn site_count_limit_is_bounded_and_checked_on_deserialization() {
        assert_eq!(SiteCountLimit::new(10).unwrap().get(), 10);
        assert!(SiteCountLimit::new(0).is_err());
        assert!(SiteCountLimit::new(u32::MAX).is_ok());
        assert!(serde_json::from_str::<SiteCountLimit>("0").is_err());
    }
}
