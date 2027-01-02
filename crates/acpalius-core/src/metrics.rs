//! What the daemon measures on the server and the dashboard draws.

use serde::{Deserialize, Serialize};

use crate::validation::ValidationError;

/// Most points of one chart, and most processes listed: an answer has to fit in
/// one IPC frame.
pub const MAX_POINTS: usize = 120;
pub const MAX_PROCESSES: usize = 100;
pub const MAX_COMMAND_BYTES: usize = 100;

/// How far back a chart reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MetricRange {
    #[serde(rename = "15m")]
    Quarter,
    #[serde(rename = "30m")]
    Half,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "6h")]
    SixHours,
    #[serde(rename = "24h")]
    Day,
}

impl MetricRange {
    pub const ALL: [Self; 5] = [
        Self::Quarter,
        Self::Half,
        Self::Hour,
        Self::SixHours,
        Self::Day,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quarter => "15m",
            Self::Half => "30m",
            Self::Hour => "1h",
            Self::SixHours => "6h",
            Self::Day => "24h",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|range| range.as_str() == input)
            .ok_or(ValidationError::Unsupported("range"))
    }

    pub fn seconds(self) -> u64 {
        match self {
            Self::Quarter => 15 * 60,
            Self::Half => 30 * 60,
            Self::Hour => 60 * 60,
            Self::SixHours => 6 * 60 * 60,
            Self::Day => 24 * 60 * 60,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemInfo {
    pub os: String,
    pub kernel: String,
    pub hostname: String,
    pub uptime_secs: u64,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub cpu_model: String,
    pub cores: u32,
    pub ram_mb: u64,
    pub swap_mb: u64,
    pub disk_total_mb: u64,
    pub disk_used_mb: u64,
    /// No rotating disk.
    pub ssd: bool,
    pub timezone: String,
    /// `x86_64` or `aarch64`.
    #[serde(default)]
    pub arch: String,
    /// `nameserver` lines of `/etc/resolv.conf`.
    #[serde(default)]
    pub nameservers: Vec<String>,
    /// The 1, 5 and 15 minute load averages, as the kernel writes them.
    #[serde(default)]
    pub load: String,
    #[serde(default)]
    pub cpu_vendor: String,
    /// Zero when the processor does not say.
    #[serde(default)]
    pub cpu_mhz: u32,
    /// As `/proc/cpuinfo` writes it, such as `16384 KB`.
    #[serde(default)]
    pub cpu_cache: String,
    /// Memory that a new program could use, swap aside.
    #[serde(default)]
    pub ram_free_mb: u64,
}

/// One named line of a chart, a value per point in time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub values: Vec<f32>,
}

/// The share one site takes right now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteUsage {
    pub user: String,
    pub cpu_pct: f32,
    pub memory_mb: f32,
}

/// One site's history, for the charts of its dashboard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SiteMetrics {
    /// Unix seconds, one per point, oldest first.
    pub times: Vec<u64>,
    /// Percent of one core.
    pub cpu: Vec<Series>,
    /// Megabytes in use by the site's services.
    pub memory: Vec<Series>,
}

/// The size of one of a site's databases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseSize {
    pub name: String,
    pub engine: crate::models::DbEngine,
    /// `None` when the server could not say.
    pub size_mb: Option<f32>,
}

/// What costs a little to find out, so the dashboard asks for it separately.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SiteStats {
    /// The site's own files, in megabytes; `None` when they could not be counted.
    pub disk_mb: Option<u64>,
    pub databases: Vec<DatabaseSize>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    /// Unix seconds, one per point, oldest first.
    pub times: Vec<u64>,
    /// Percent of all cores: user, system, iowait.
    pub cpu: Vec<Series>,
    /// Percent used: memory, swap.
    pub memory: Vec<Series>,
    /// MB per second: read, write.
    pub disk_io: Vec<Series>,
    /// MB per second, received and sent of each interface.
    pub network: Vec<Series>,
    /// Load average: 1, 5 and 15 minutes.
    pub load: Vec<Series>,
    /// Percent of the root filesystem in use now.
    pub disk_used_pct: f32,
    /// Busiest sites now, largest memory first.
    pub sites: Vec<SiteUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    pub user: String,
    pub command: String,
    /// Percent of one core.
    pub cpu_pct: f32,
    pub memory_mb: f32,
    /// The kernel's one-letter state.
    pub state: String,
    /// Clock ticks after boot, which tells a reused pid apart.
    pub started: u64,
    /// Part of the panel or the system; it may not be signalled.
    pub protected: bool,
}
