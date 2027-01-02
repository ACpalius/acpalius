//! Reading the end of a log. The same code serves two cases: the web server's
//! logs, which the daemon reads itself from the root-owned log folder, and
//! the PHP logs, which the file helper reads as the site's own user. Either
//! way the file is opened without following a link, and only a regular file
//! is read.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use acpalius_core::logs::{LogRequest, LogSource, SCAN_BYTES, select};

use super::ops::FileError;

#[cfg(unix)]
fn open_without_following_links(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    // Not blocking, so a pipe put in place of the log cannot hold a thread.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    Ok(File::from(open(path, flags, Mode::empty())?))
}

#[cfg(not(unix))]
fn open_without_following_links(path: &Path) -> io::Result<File> {
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::other("a link"));
    }
    File::open(path)
}

/// Empties `folder/<the source's file>` and removes what was rotated off it
/// (`access.log.1.gz`, `php-error.log-20270101`). Neither the folder nor the
/// log may be a link, so nothing outside the folder is ever emptied; a link
/// among the rotated copies is removed itself, not what it points at.
pub fn clear(folder: &Path, source: LogSource) -> Result<(), FileError> {
    if !fs::symlink_metadata(folder)?.file_type().is_dir() {
        return Err(FileError::Refused("the log folder is not a folder"));
    }
    let name = source.file_name();
    let path = folder.join(name);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => truncate_without_following_links(&path)
            .map_err(|_| FileError::Refused("that log cannot be opened"))?,
        Ok(_) => return Err(FileError::Refused("that log is not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let old = entry
            .file_name()
            .to_str()
            .and_then(|found| found.strip_prefix(name))
            .is_some_and(|rest| rest.starts_with(['.', '-']));
        if old && !entry.file_type()?.is_dir() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn truncate_without_following_links(path: &Path) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let file = File::from(open(path, flags, Mode::empty())?);
    file.set_len(0)
}

#[cfg(not(unix))]
fn truncate_without_following_links(path: &Path) -> io::Result<()> {
    fs::OpenOptions::new().write(true).open(path)?.set_len(0)
}

/// The end of `folder/<the source's file>` as text.
///
/// `folder` itself must be a real folder, not a link to one.
pub fn read(folder: &Path, request: &LogRequest) -> Result<String, FileError> {
    let kind = fs::symlink_metadata(folder)?.file_type();
    if !kind.is_dir() {
        return Err(FileError::Refused("the log folder is not a folder"));
    }
    let path = folder.join(request.source.file_name());
    let mut file = open_without_following_links(&path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            FileError::NotFound
        } else {
            FileError::Refused("that log cannot be opened")
        }
    })?;
    // Checked on the open file, so it cannot be swapped in between.
    let size = {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(FileError::Refused("that log is not a regular file"));
        }
        meta.len()
    };
    let start = size.saturating_sub(SCAN_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(SCAN_BYTES).read_to_end(&mut bytes)?;
    Ok(select(&bytes, start == 0, request))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use acpalius_core::files::SearchQuery;
    use acpalius_core::logs::{LogLines, LogSource};

    use super::*;

    fn request(source: LogSource, filter: Option<&str>) -> LogRequest {
        LogRequest {
            source,
            lines: Some(LogLines::new(100).unwrap()),
            filter: filter.map(|text| SearchQuery::parse(text).unwrap()),
        }
    }

    #[test]
    fn the_end_of_the_named_file_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let text: String = (1..=250).map(|n| format!("entry {n}\n")).collect();
        fs::write(dir.path().join("php-error.log"), text).unwrap();
        fs::write(dir.path().join("php-fpm.log"), "other\n").unwrap();

        let out = read(dir.path(), &request(LogSource::PhpError, None)).unwrap();
        assert_eq!(out.lines().count(), 100);
        assert!(out.starts_with("entry 151\n") && out.ends_with("entry 250\n"));
        assert_eq!(
            read(dir.path(), &request(LogSource::PhpFpm, None)).unwrap(),
            "other\n"
        );
        let out = read(dir.path(), &request(LogSource::PhpError, Some("ENTRY 24"))).unwrap();
        assert_eq!(out.lines().count(), 11);
    }

    #[test]
    fn a_big_file_is_read_from_its_end_only() {
        let dir = tempfile::tempdir().unwrap();
        let line = format!("{}\n", "z".repeat(99));
        let mut text = line.repeat(60_000);
        text.push_str("the last line\n");
        assert!(text.len() as u64 > SCAN_BYTES);
        fs::write(dir.path().join("access.log"), &text).unwrap();
        let out = read(dir.path(), &request(LogSource::OpenrestyAccess, None)).unwrap();
        assert_eq!(out.lines().count(), 100);
        assert!(out.ends_with("the last line\n"));
    }

    #[test]
    fn clearing_empties_the_log_and_drops_its_rotated_copies_only() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "access.log",
            "access.log.1",
            "access.log.2.gz",
            "error.log",
            "access.logs",
        ] {
            fs::write(dir.path().join(name), "x\n").unwrap();
        }
        clear(dir.path(), LogSource::OpenrestyAccess).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("access.log")).unwrap(),
            ""
        );
        assert!(!dir.path().join("access.log.1").exists());
        assert!(!dir.path().join("access.log.2.gz").exists());
        assert!(dir.path().join("error.log").exists() && dir.path().join("access.logs").exists());
        // A log that was never written is already clear.
        clear(dir.path(), LogSource::PhpFpm).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_put_in_place_of_a_log_is_not_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        fs::write(&secret, "keep\n").unwrap();
        std::os::unix::fs::symlink(&secret, dir.path().join("php-error.log")).unwrap();
        assert!(clear(dir.path(), LogSource::PhpError).is_err());
        assert_eq!(fs::read_to_string(&secret).unwrap(), "keep\n");
    }

    #[test]
    fn a_missing_log_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            read(dir.path(), &request(LogSource::OpenrestyError, None)),
            Err(FileError::NotFound)
        ));
        assert!(matches!(
            read(&dir.path().join("none"), &request(LogSource::PhpFpm, None)),
            Err(FileError::NotFound)
        ));
    }

    #[test]
    fn something_that_is_not_a_regular_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("error.log")).unwrap();
        assert!(read(dir.path(), &request(LogSource::OpenrestyError, None)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        fs::write(&secret, "root only\n").unwrap();

        // The file is a link.
        let logs = dir.path().join("logs");
        fs::create_dir(&logs).unwrap();
        symlink(&secret, logs.join("php-error.log")).unwrap();
        assert!(matches!(
            read(&logs, &request(LogSource::PhpError, None)),
            Err(FileError::Refused(_))
        ));

        // The folder is a link.
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("php-fpm.log"), "inside\n").unwrap();
        let linked = dir.path().join("linked");
        symlink(&real, &linked).unwrap();
        assert!(matches!(
            read(&linked, &request(LogSource::PhpFpm, None)),
            Err(FileError::Refused(_))
        ));
    }
}
