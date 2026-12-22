//! Isolation: what one site may take from the server.
//!
//! Every site lives in its own cage: an account, a PHP-FPM service in a cgroup
//! and a disk quota. The limits of the cage are [`CageLimits`] (memory, CPU,
//! disk, transfer) and [`Isolation`] (processes, disk speed, files, PHP
//! workers and database use). A [`ProfileName`] names a set of them, so that
//! hundreds of sites can share one decision.
//!
//! Every number is checked here and again where it is read back, because the
//! web process can write the database the daemon reads.

use serde::{Deserialize, Serialize};

use crate::validation::ValidationError;

/// Inclusive range of a limit, and `0` standing for "no limit" where the field
/// allows it.
fn within(
    field: &'static str,
    value: u32,
    (min, max): (u32, u32),
    zero_is_off: bool,
) -> Result<u32, ValidationError> {
    if (zero_is_off && value == 0) || (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(ValidationError::OutOfRange { field, min, max })
    }
}

/// The limits of a cage that [`CageLimits`](crate::models::CageLimits) does not
/// hold. The default is what every cage had before they existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Isolation {
    tasks_max: u32,
    io_weight: u32,
    io_read_mbps: u32,
    io_write_mbps: u32,
    inodes: u32,
    php_workers: u32,
    db_connections: u32,
    db_queries_per_hour: u32,
}

impl Isolation {
    /// Processes and threads of the whole cage.
    pub const TASKS: (u32, u32) = (16, 4_096);
    /// Share of the disk when several cages want it; 100 is the system's own.
    pub const IO_WEIGHT: (u32, u32) = (1, 10_000);
    /// Megabytes per second, `0` for no ceiling.
    pub const IO_MBPS: (u32, u32) = (1, 100_000);
    /// Files and folders the account may own, `0` for no ceiling.
    pub const INODES: (u32, u32) = (1_000, 1_000_000_000);
    /// PHP workers, `0` to work them out from the memory.
    pub const PHP_WORKERS: (u32, u32) = (1, 512);
    /// Simultaneous connections of the site's database users, `0` for no ceiling.
    pub const DB_CONNECTIONS: (u32, u32) = (1, 10_000);
    /// Queries per hour of the site's database users, `0` for no ceiling.
    pub const DB_QUERIES: (u32, u32) = (100, 100_000_000);
    pub const DEFAULT_TASKS: u32 = 64;
    pub const DEFAULT_IO_WEIGHT: u32 = 100;
    /// Threads the master process and the shell-outs of PHP need beyond the workers.
    pub const TASKS_HEADROOM: u32 = 8;

    /// No ceiling anywhere except the processes, and the system's own disk share.
    pub fn standard() -> Self {
        Self {
            tasks_max: Self::DEFAULT_TASKS,
            io_weight: Self::DEFAULT_IO_WEIGHT,
            io_read_mbps: 0,
            io_write_mbps: 0,
            inodes: 0,
            php_workers: 0,
            db_connections: 0,
            db_queries_per_hour: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tasks_max: u32,
        io_weight: u32,
        io_read_mbps: u32,
        io_write_mbps: u32,
        inodes: u32,
        php_workers: u32,
        db_connections: u32,
        db_queries_per_hour: u32,
    ) -> Result<Self, ValidationError> {
        let tasks_max = within("tasks_max", tasks_max, Self::TASKS, false)?;
        let php_workers = within("php_workers", php_workers, Self::PHP_WORKERS, true)?;
        // The workers have to fit in the processes, with room for the rest.
        if php_workers > 0 && php_workers + Self::TASKS_HEADROOM > tasks_max {
            return Err(ValidationError::OutOfRange {
                field: "php_workers",
                min: Self::PHP_WORKERS.0,
                max: tasks_max - Self::TASKS_HEADROOM,
            });
        }
        Ok(Self {
            tasks_max,
            io_weight: within("io_weight", io_weight, Self::IO_WEIGHT, false)?,
            io_read_mbps: within("io_read_mbps", io_read_mbps, Self::IO_MBPS, true)?,
            io_write_mbps: within("io_write_mbps", io_write_mbps, Self::IO_MBPS, true)?,
            inodes: within("inodes", inodes, Self::INODES, true)?,
            php_workers,
            db_connections: within("db_connections", db_connections, Self::DB_CONNECTIONS, true)?,
            db_queries_per_hour: within(
                "db_queries_per_hour",
                db_queries_per_hour,
                Self::DB_QUERIES,
                true,
            )?,
        })
    }

    pub fn tasks_max(self) -> u32 {
        self.tasks_max
    }

    pub fn io_weight(self) -> u32 {
        self.io_weight
    }

    pub fn io_read_mbps(self) -> u32 {
        self.io_read_mbps
    }

    pub fn io_write_mbps(self) -> u32 {
        self.io_write_mbps
    }

    pub fn inodes(self) -> u32 {
        self.inodes
    }

    pub fn php_workers(self) -> u32 {
        self.php_workers
    }

    pub fn db_connections(self) -> u32 {
        self.db_connections
    }

    pub fn db_queries_per_hour(self) -> u32 {
        self.db_queries_per_hour
    }

    /// Whether the cage has a ceiling on how fast it reads or writes.
    pub fn limits_disk_speed(self) -> bool {
        self.io_read_mbps > 0 || self.io_write_mbps > 0
    }

    /// Whether the site's database users are limited at all.
    pub fn limits_database(self) -> bool {
        self.db_connections > 0 || self.db_queries_per_hour > 0
    }

    /// PHP workers of the pool: the chosen number, or one per 64 MB of memory,
    /// and never more than the cage's processes leave room for.
    pub fn workers(self, memory_limit_mb: u32) -> u32 {
        let wanted = if self.php_workers > 0 {
            self.php_workers
        } else {
            (memory_limit_mb / 64).clamp(2, 48)
        };
        wanted.min(self.tasks_max.saturating_sub(Self::TASKS_HEADROOM).max(1))
    }
}

impl Default for Isolation {
    fn default() -> Self {
        Self::standard()
    }
}

/// The name of a profile: a short line a person can read, with nothing a page,
/// a file name or a unit could mistake for something else.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProfileName(String);

impl ProfileName {
    pub const MAX_LEN: usize = 40;

    pub fn parse(text: &str) -> Result<Self, ValidationError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ValidationError::Label("a profile needs a name"));
        }
        if text.chars().count() > Self::MAX_LEN {
            return Err(ValidationError::Label(
                "a profile name has 40 characters at most",
            ));
        }
        if !text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
        {
            return Err(ValidationError::Label(
                "a profile name has letters, digits, spaces, dots, dashes and underscores",
            ));
        }
        // Two spaces in a row read as one in a page, and as two in a database.
        if text.contains("  ") {
            return Err(ValidationError::Label(
                "a profile name has no double spaces",
            ));
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ProfileName {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ProfileName> for String {
    fn from(value: ProfileName) -> Self {
        value.0
    }
}

impl std::fmt::Display for ProfileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the kernel counted for one cage since it started. Every counter only
/// grows; the panel shows the difference between two looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CagePressure {
    /// Memory in use, bytes.
    pub memory_bytes: u64,
    /// Times the cage went past `MemoryHigh` and was slowed to reclaim.
    pub memory_high: u64,
    /// Times it reached `MemoryMax`.
    pub memory_max: u64,
    /// Processes the kernel killed for want of memory.
    pub oom_kills: u64,
    /// Times CPU was held back to the quota.
    pub cpu_throttled: u64,
    /// The part of `cpu_throttled` that came within the last `recent_secs`
    /// seconds, as far back as the daemon has watched (a day at most).
    pub cpu_throttled_recent: u64,
    /// How long the daemon has been watching, seconds; `0` when it has not yet.
    pub recent_secs: u64,
    /// Processes and threads now.
    pub tasks: u64,
    /// Times a fork failed for the process limit.
    pub tasks_denied: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
}

impl CagePressure {
    /// Whether the cage ever ran into one of its ceilings.
    pub fn hit_a_limit(&self) -> bool {
        self.memory_max > 0 || self.oom_kills > 0 || self.cpu_throttled > 0 || self.tasks_denied > 0
    }
}

#[cfg(test)]
mod tests;
