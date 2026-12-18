//! What the cleanup tool may remove. The panel sends only which of these to
//! clean; where they are and what is kept is the daemon's own knowledge.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CleanupKind {
    /// Old entries of the system journal.
    Journal,
    /// Downloaded packages that are installed already.
    Apt,
    /// Rotated, compressed logs older than a month.
    Logs,
    /// Files lying around in `/tmp` and `/var/tmp` for days.
    Tmp,
    /// Crash reports and core dumps.
    Crashes,
    /// Backup downloads nobody fetched.
    Downloads,
}

impl CleanupKind {
    pub const ALL: [Self; 6] = [
        Self::Journal,
        Self::Apt,
        Self::Logs,
        Self::Tmp,
        Self::Crashes,
        Self::Downloads,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Journal => "journal",
            Self::Apt => "apt",
            Self::Logs => "logs",
            Self::Tmp => "tmp",
            Self::Crashes => "crashes",
            Self::Downloads => "downloads",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupEntry {
    pub kind: CleanupKind,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CleanupReport {
    pub entries: Vec<CleanupEntry>,
}

impl CleanupReport {
    pub fn total(&self) -> u64 {
        self.entries.iter().map(|entry| entry.bytes).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CleanupAction {
    /// How much each can free; nothing is removed.
    Scan,
    /// Cleans these, and answers with what was removed.
    Run(Vec<CleanupKind>),
}
