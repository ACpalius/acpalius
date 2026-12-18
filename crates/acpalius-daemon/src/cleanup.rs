//! Finding and removing what the cleanup tool is allowed to touch. It only
//! ever looks at the folders the caller names, never follows a link, only
//! removes plain files, and only descends into folders that root owns and
//! nobody else can write to.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A folder with more than this many entries is left alone after this many.
const MAX_VISITED: usize = 200_000;
/// Never entered, wherever they are.
const KEPT_FOLDERS: [&str; 3] = ["journal", "private", "lost+found"];

pub struct Found {
    pub path: PathBuf,
    pub bytes: u64,
}

/// Whether a folder can be trusted to hold only what root put there.
#[cfg(unix)]
fn trusted(meta: &fs::Metadata, owner: Option<u32>) -> bool {
    use std::os::unix::fs::MetadataExt;
    owner.is_none_or(|uid| meta.uid() == uid) && meta.mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn trusted(_: &fs::Metadata, _: Option<u32>) -> bool {
    true
}

/// The plain files below `root`, at most `depth` folders down, that are older
/// than `older` and that `accept` by name. Links, devices, sockets and
/// everything with a name that is not text are skipped.
pub fn collect(
    root: &Path,
    depth: usize,
    older: Duration,
    owner: Option<u32>,
    accept: &dyn Fn(&str) -> bool,
) -> Vec<Found> {
    let now = SystemTime::now();
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), 0)];
    let mut visited = 0;
    while let Some((folder, level)) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_VISITED {
                return found;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = entry.path();
            // `symlink_metadata`: a link is never followed.
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if level < depth && !KEPT_FOLDERS.contains(&name.as_str()) && trusted(&meta, owner)
                {
                    folders.push((path, level + 1));
                }
            } else if meta.is_file() && accept(&name) {
                let age = meta
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok());
                if age.is_some_and(|age| age >= older) {
                    found.push(Found {
                        path,
                        bytes: meta.len(),
                    });
                }
            }
        }
    }
    found
}

/// Removes what was found; returns how many files and bytes went.
pub fn remove(found: &[Found]) -> (u64, u64) {
    let (mut files, mut bytes) = (0, 0);
    for item in found {
        // Looked at again: it may be something else by now.
        let plain = fs::symlink_metadata(&item.path).is_ok_and(|meta| meta.is_file());
        if plain && fs::remove_file(&item.path).is_ok() {
            files += 1;
            bytes += item.bytes;
        }
    }
    (files, bytes)
}

/// `Archived and active journals take up 120.0M in the file system.`
pub fn journal_bytes(text: &str) -> Option<u64> {
    let word = text.split("take up ").nth(1)?.split_whitespace().next()?;
    let (number, unit) = word.split_at(word.find(|c: char| c.is_alphabetic())?);
    let number: f64 = number.parse().ok()?;
    let factor = match unit {
        "B" => 1.0,
        "K" => 1024.0,
        "M" => 1024.0 * 1024.0,
        "G" => 1024.0 * 1024.0 * 1024.0,
        "T" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((number * factor) as u64)
}

/// A rotated or compressed log, not the one being written.
pub fn is_rotated_log(name: &str) -> bool {
    let suffix = name.rsplit('.').next().unwrap_or("");
    name.contains('.')
        && (["gz", "xz", "bz2", "zst", "old"].contains(&suffix)
            || (!suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())))
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    fn old(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        let file = File::options().write(true).open(path).unwrap();
        let ago = SystemTime::now() - Duration::from_secs(40 * 86_400);
        file.set_modified(ago).unwrap();
    }

    #[test]
    fn only_old_plain_files_that_are_accepted_are_found_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        old(&root.join("syslog.1.gz"), "aaaa");
        old(&root.join("syslog"), "keep: being written");
        fs::write(root.join("new.log.gz"), "recent").unwrap();
        fs::create_dir(root.join("nginx")).unwrap();
        old(&root.join("nginx/access.log.2"), "bb");
        fs::create_dir(root.join("journal")).unwrap();
        old(&root.join("journal/system.journal.1"), "never");

        let month = Duration::from_secs(30 * 86_400);
        let found = collect(root, 2, month, None, &is_rotated_log);
        let mut names: Vec<_> = found
            .iter()
            .map(|item| item.path.strip_prefix(root).unwrap().to_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                PathBuf::from("nginx/access.log.2"),
                PathBuf::from("syslog.1.gz")
            ]
        );
        assert_eq!(remove(&found), (2, 6));
        assert!(root.join("syslog").exists());
        assert!(root.join("new.log.gz").exists());
        assert!(root.join("journal/system.journal.1").exists());
    }

    #[test]
    fn a_depth_of_zero_looks_at_the_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        old(&dir.path().join("a.tmp"), "x");
        fs::create_dir(dir.path().join("sub")).unwrap();
        old(&dir.path().join("sub/b.tmp"), "y");
        let found = collect(dir.path(), 0, Duration::ZERO, None, &|_| true);
        assert_eq!(found.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_followed_or_removed_through() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        old(&outside.path().join("precious.gz"), "do not touch");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("evil")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("precious.gz"),
            dir.path().join("link.gz"),
        )
        .unwrap();
        let found = collect(dir.path(), 3, Duration::ZERO, None, &|_| true);
        assert!(found.is_empty());
        assert!(outside.path().join("precious.gz").exists());
    }

    #[test]
    fn the_journal_size_is_read_from_its_sentence() {
        let line = "Archived and active journals take up 120.5M in the file system.";
        assert_eq!(journal_bytes(line), Some(126_353_408));
        assert_eq!(journal_bytes("take up 4.0G in"), Some(4 << 30));
        assert_eq!(journal_bytes("nothing"), None);
    }

    #[test]
    fn rotated_logs_are_told_from_live_ones() {
        for name in ["auth.log.1", "syslog.3.gz", "x.log.old", "a.xz"] {
            assert!(is_rotated_log(name), "{name}");
        }
        for name in ["syslog", "auth.log", "lastlog", "wtmp", "log"] {
            assert!(!is_rotated_log(name), "{name}");
        }
    }
}
