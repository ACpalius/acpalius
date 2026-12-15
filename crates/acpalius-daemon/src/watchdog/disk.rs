//! How full the disk is, and what may be thrown away when it is nearly full.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Above this the administrator is warned.
pub const WARN_PCT: u64 = 85;
/// Above this old temporary files and logs are removed and backups pause.
pub const EMERGENCY_PCT: u64 = 92;
/// Compressed logs older than this may go.
const LOG_AGE: Duration = Duration::from_secs(7 * 86_400);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    #[default]
    Fine,
    Warning,
    Emergency,
}

pub fn used_pct(total: u64, used: u64) -> u64 {
    if total == 0 {
        0
    } else {
        // Rounded up, as `df` does: 92.1% is above 92.
        (used.saturating_mul(100)).div_ceil(total)
    }
}

pub fn level(pct: u64) -> Level {
    match pct {
        pct if pct > EMERGENCY_PCT => Level::Emergency,
        pct if pct > WARN_PCT => Level::Warning,
        _ => Level::Fine,
    }
}

/// Removes old compressed logs right inside `dir`, which only root may write
/// to. Links are left alone. Returns how many went.
pub fn remove_old_logs(dir: &Path, now: SystemTime) -> io::Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        let old = meta
            .modified()
            .ok()
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age > LOG_AGE);
        if meta.is_file() && old && path.extension().is_some_and(|ext| ext == "gz") {
            fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thresholds_are_above_85_and_above_92() {
        assert_eq!(level(used_pct(100, 85)), Level::Fine);
        assert_eq!(level(used_pct(1000, 851)), Level::Warning);
        assert_eq!(level(used_pct(100, 92)), Level::Warning);
        assert_eq!(level(used_pct(1000, 921)), Level::Emergency);
        assert_eq!(used_pct(0, 0), 0);
    }

    #[test]
    fn only_old_compressed_logs_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["access.log", "access.log.1.gz", "error.log.2.gz"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        // Nothing is old yet.
        assert_eq!(remove_old_logs(dir.path(), SystemTime::now()).unwrap(), 0);
        let later = SystemTime::now() + LOG_AGE + Duration::from_secs(60);
        assert_eq!(remove_old_logs(dir.path(), later).unwrap(), 2);
        assert!(dir.path().join("access.log").exists());
    }
}
