//! PHP branches on the server. The administrator installs, switches off and
//! removes whole branches; a site uses any branch that is installed and on.

use crate::models::{JobStatus, PhpTaskAction, PhpVersion};

/// Branches the administrator switched off, comma separated. An installed
/// branch that is off is not offered to sites.
pub const INACTIVE_SETTING: &str = "php_inactive";
/// Branches found on the server, written by the daemon; `none` when empty.
pub const INSTALLED_SETTING: &str = "php_installed";

/// One installation or removal, queued by the web and done by the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpTask {
    pub id: i64,
    pub version: PhpVersion,
    pub action: PhpTaskAction,
    pub status: JobStatus,
    pub message: String,
    pub created_at: String,
    pub finished_at: Option<String>,
}

impl PhpTask {
    /// Still waiting or running.
    pub fn open(&self) -> bool {
        matches!(self.status, JobStatus::Pending | JobStatus::Running)
    }
}

/// What was asked of the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    Task(i64),
    /// Another installation or removal is still going; apt runs one at a time.
    Busy,
    /// Sites still use the branch.
    InUse,
}

/// `8.3,8.4` for the settings table; `none` for an empty list.
pub fn join(versions: &[PhpVersion]) -> String {
    if versions.is_empty() {
        return "none".into();
    }
    versions
        .iter()
        .map(|version| version.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// The branches in a stored list; anything unknown is left out.
pub fn split(text: &str) -> Vec<PhpVersion> {
    PhpVersion::ALL
        .iter()
        .copied()
        .filter(|version| text.split(',').any(|part| part == version.as_str()))
        .collect()
}

#[cfg(test)]
mod tests;
