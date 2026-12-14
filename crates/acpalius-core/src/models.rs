//! Domain models stored in `state.db`.

use serde::{Deserialize, Serialize};

use crate::validation::{DomainName, SiteId, ValidationError};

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

text_enum!(Framework, "framework" {
    Generic => "generic",
    Laravel => "laravel",
    Symfony => "symfony",
});

text_enum!(
    /// PHP branches with active security support. 7.x and older do not exist here.
    PhpVersion, "php_version" {
        Php83 => "8.3",
        Php84 => "8.4",
        Php85 => "8.5",
    }
);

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

/// cgroup v2 limits of one site cage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CageLimits {
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
}

impl CageLimits {
    pub const MEMORY_MB: (u32, u32) = (64, 65_536);
    pub const CPU_PCT: (u32, u32) = (5, 6_400);

    pub fn new(memory_limit_mb: u32, cpu_quota_pct: u32) -> Result<Self, ValidationError> {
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
        })
    }

    pub fn memory_limit_mb(self) -> u32 {
        self.memory_limit_mb
    }

    pub fn cpu_quota_pct(self) -> u32 {
        self.cpu_quota_pct
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSite {
    pub domain: DomainName,
    pub framework: Framework,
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
    pub framework: Framework,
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
        for ok in ["8.3", "8.4", "8.5"] {
            assert_eq!(PhpVersion::parse(ok).unwrap().as_str(), ok);
        }
        for bad in ["5.6", "7.4", "8.0", "8.1", "8.2", "8.3; rm -rf /", ""] {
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
        assert!(CageLimits::new(63, 100).is_err());
        assert!(CageLimits::new(65_537, 100).is_err());
        assert!(CageLimits::new(512, 4).is_err());
        assert!(CageLimits::new(512, 6_401).is_err());
    }
}
