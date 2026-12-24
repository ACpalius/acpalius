//! Giving files back to the site's own account.
//!
//! This is the one file operation that needs root, so it is the strictest:
//! nothing is reached by a path string. The walk starts at the site folder,
//! opens every part with `O_NOFOLLOW` relative to the one before, and changes
//! only what the open descriptor itself says is a plain file or folder with no
//! other name, on the same filesystem. A link, a second hard link, a device or
//! another mount is counted and left alone, so a site that swaps a folder for
//! a link while this runs gains nothing. The owner is always the site's own
//! account; no request can name another.

use std::path::Path;

use acpalius_core::files::{FilePath, PROTECTED_TOP, RepairReport};

use super::ops::FileError;

/// The site's own account, as `/etc/passwd` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

impl Owner {
    /// A `getent passwd` line of an account ACpalius made for `home`.
    pub fn from_passwd(line: &str, user: &str, home: &str) -> Option<Self> {
        let fields: Vec<&str> = line.trim_end().split(':').collect();
        match fields[..] {
            [name, _, uid, gid, comment, dir, _]
                if name == user
                    && comment == acpalius_core::validation::SiteUser::ACCOUNT_COMMENT
                    && dir == home =>
            {
                let (uid, gid) = (uid.parse().ok()?, gid.parse().ok()?);
                // Never root, however the file reads.
                (uid != 0 && gid != 0).then_some(Self { uid, gid })
            }
            _ => None,
        }
    }
}

const MAX_ENTRIES: u64 = 200_000;
const MAX_DEPTH: usize = 64;

/// Repairs the named paths, which must lie in `htdocs`, `tmp` or `logs`.
pub fn repair(
    site_dir: &Path,
    owner: Owner,
    paths: &[FilePath],
    recursive: bool,
) -> Result<RepairReport, FileError> {
    for path in paths {
        if path.is_root() || !PROTECTED_TOP.contains(&path.top()) {
            return Err(FileError::Refused(
                "only htdocs, tmp and logs can be repaired",
            ));
        }
    }
    imp::repair(site_dir, owner, paths, recursive)
}

#[cfg(unix)]
mod imp {
    use std::ffi::CString;
    use std::io;
    use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
    use std::path::Path;

    use acpalius_core::files::{FilePath, RepairReport};
    use rustix::fs::{CWD, Dir, FileType, Gid, Mode, OFlags, Uid, fchown, fstat, openat};
    use rustix::io::Errno;

    use super::{MAX_DEPTH, MAX_ENTRIES, Owner};
    use crate::files::ops::FileError;

    fn io_error(errno: Errno) -> FileError {
        FileError::from(io::Error::from(errno))
    }

    struct Walk {
        owner: Owner,
        device: u64,
        report: RepairReport,
        seen: u64,
        collected: u64,
    }

    impl Walk {
        /// Opens `name` below `parent` without following a link in the last
        /// place; `None` for a link.
        fn open(
            parent: BorrowedFd<'_>,
            name: &str,
            extra: OFlags,
        ) -> Result<Option<OwnedFd>, FileError> {
            let flags = OFlags::RDONLY
                | OFlags::NOFOLLOW
                | OFlags::NONBLOCK
                | OFlags::NOCTTY
                | OFlags::CLOEXEC
                | extra;
            match openat(parent, name, flags, Mode::empty()) {
                Ok(fd) => Ok(Some(fd)),
                // A link, or a name that became one.
                Err(Errno::LOOP) => Ok(None),
                Err(error) => Err(io_error(error)),
            }
        }

        fn change(&mut self, fd: &OwnedFd) -> Result<(), FileError> {
            fchown(
                fd,
                Some(Uid::from_raw(self.owner.uid)),
                Some(Gid::from_raw(self.owner.gid)),
            )
            .map_err(io_error)?;
            self.report.changed += 1;
            Ok(())
        }

        fn entry(
            &mut self,
            parent: BorrowedFd<'_>,
            name: &str,
            recursive: bool,
            depth: usize,
        ) -> Result<(), FileError> {
            self.seen += 1;
            if self.seen > MAX_ENTRIES || depth > MAX_DEPTH {
                return Err(FileError::Refused("too many entries to repair"));
            }
            let Some(fd) = Self::open(parent, name, OFlags::empty())? else {
                self.report.skipped += 1;
                return Ok(());
            };
            // What the descriptor is, not what the name was a moment ago.
            let stat = fstat(&fd).map_err(io_error)?;
            let kind = FileType::from_raw_mode(stat.st_mode);
            let same_disk = stat.st_dev == self.device;
            match kind {
                FileType::RegularFile if same_disk && stat.st_nlink == 1 => self.change(&fd)?,
                FileType::Directory if same_disk => {
                    self.change(&fd)?;
                    if recursive {
                        self.children(&fd, depth)?;
                    }
                }
                _ => self.report.skipped += 1,
            }
            Ok(())
        }

        fn children(&mut self, dir: &OwnedFd, depth: usize) -> Result<(), FileError> {
            let mut names = Vec::new();
            for item in Dir::read_from(dir.as_fd()).map_err(io_error)? {
                let item = item.map_err(io_error)?;
                let bytes = item.file_name().to_bytes();
                if bytes == b"." || bytes == b".." {
                    continue;
                }
                names.push(item.file_name().to_owned());
                // One budget for every level: a level's names stay in memory
                // while the ones below are walked.
                self.collected += 1;
                if self.collected > MAX_ENTRIES {
                    return Err(FileError::Refused("too many entries to repair"));
                }
            }
            for name in names {
                let name = name_str(&name)?;
                self.entry(dir.as_fd(), name, true, depth + 1)?;
            }
            Ok(())
        }
    }

    fn name_str(name: &CString) -> Result<&str, FileError> {
        name.to_str()
            .map_err(|_| FileError::Refused("a name that is not text"))
    }

    pub fn repair(
        site_dir: &Path,
        owner: Owner,
        paths: &[FilePath],
        recursive: bool,
    ) -> Result<RepairReport, FileError> {
        let root = openat(
            CWD,
            site_dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io_error)?;
        let device = fstat(&root).map_err(io_error)?.st_dev;
        let mut walk = Walk {
            owner,
            device,
            report: RepairReport::default(),
            seen: 0,
            collected: 0,
        };
        for path in paths {
            let parts: Vec<&str> = path.as_str().split('/').collect();
            let Some((last, folders)) = parts.split_last() else {
                continue;
            };
            let mut held: Option<OwnedFd> = None;
            for folder in folders {
                let parent = held.as_ref().map_or(root.as_fd(), AsFd::as_fd);
                let Some(next) = Walk::open(parent, folder, OFlags::DIRECTORY)? else {
                    return Err(FileError::Refused("a link is in the way"));
                };
                held = Some(next);
            }
            let parent = held.as_ref().map_or(root.as_fd(), AsFd::as_fd);
            walk.entry(parent, last, recursive, 0)?;
        }
        Ok(walk.report)
    }
}

#[cfg(not(unix))]
mod imp {
    use std::path::Path;

    use acpalius_core::files::{FilePath, RepairReport};

    use super::Owner;
    use crate::files::ops::FileError;

    pub fn repair(
        _site_dir: &Path,
        _owner: Owner,
        _paths: &[FilePath],
        _recursive: bool,
    ) -> Result<RepairReport, FileError> {
        Err(FileError::Refused("only Linux hosts sites"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> FilePath {
        FilePath::parse(text).unwrap()
    }

    #[test]
    fn only_accounts_made_for_the_site_count() {
        let line = "s1:x:1001:1001:ACpalius site:/home/s1:/usr/sbin/nologin";
        assert_eq!(
            Owner::from_passwd(line, "s1", "/home/s1"),
            Some(Owner {
                uid: 1001,
                gid: 1001
            })
        );
        for bad in [
            "s1:x:1001:1001:Somebody:/home/s1:/bin/bash",
            "s1:x:1001:1001:ACpalius site:/home/other:/usr/sbin/nologin",
            "s2:x:1001:1001:ACpalius site:/home/s1:/usr/sbin/nologin",
            "s1:x:0:0:ACpalius site:/home/s1:/usr/sbin/nologin",
            "s1:x:1001:0:ACpalius site:/home/s1:/usr/sbin/nologin",
            "nonsense",
        ] {
            assert_eq!(Owner::from_passwd(bad, "s1", "/home/s1"), None, "{bad}");
        }
    }

    #[test]
    fn only_the_three_main_folders_can_be_repaired() {
        let owner = Owner {
            uid: 1001,
            gid: 1001,
        };
        for bad in ["", "other", "other/htdocs", ".ssh"] {
            let result = repair(Path::new("/nonexistent"), owner, &[path(bad)], true);
            assert!(
                matches!(result, Err(FileError::Refused(_))),
                "{bad:?} was accepted"
            );
        }
    }

    #[cfg(unix)]
    mod unix {
        use std::fs;
        use std::os::unix::fs::symlink;

        use super::*;

        fn me() -> Owner {
            let (uid, gid) = (rustix::process::getuid(), rustix::process::getgid());
            Owner {
                uid: uid.as_raw(),
                gid: gid.as_raw(),
            }
        }

        fn site() -> (tempfile::TempDir, std::path::PathBuf) {
            let dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(dir.path()).unwrap().join("s1");
            fs::create_dir_all(root.join("htdocs/site/sub")).unwrap();
            fs::write(root.join("htdocs/site/a.php"), "x").unwrap();
            fs::write(root.join("htdocs/site/sub/b.php"), "y").unwrap();
            (dir, root)
        }

        #[test]
        fn a_tree_is_repaired_and_counted() {
            let (_dir, root) = site();
            let report = repair(&root, me(), &[path("htdocs")], true).unwrap();
            // htdocs, site, sub and the two files.
            assert_eq!(report.changed, 5);
            assert_eq!(report.skipped, 0);
            let report = repair(&root, me(), &[path("htdocs/site")], false).unwrap();
            assert_eq!(report.changed, 1);
        }

        #[test]
        fn links_are_neither_followed_nor_changed() {
            let (_dir, root) = site();
            let outside = root.parent().unwrap().join("other");
            fs::create_dir_all(outside.join("deep")).unwrap();
            fs::write(outside.join("secret"), "s").unwrap();
            symlink(&outside, root.join("htdocs/site/to-dir")).unwrap();
            symlink(outside.join("secret"), root.join("htdocs/site/to-file")).unwrap();
            let report = repair(&root, me(), &[path("htdocs")], true).unwrap();
            assert_eq!((report.changed, report.skipped), (5, 2));
        }

        #[test]
        fn a_link_in_the_path_stops_the_repair() {
            let (_dir, root) = site();
            let outside = root.parent().unwrap().join("other");
            fs::create_dir_all(&outside).unwrap();
            fs::remove_dir_all(root.join("htdocs/site")).unwrap();
            symlink(&outside, root.join("htdocs/site")).unwrap();
            let result = repair(&root, me(), &[path("htdocs/site/x")], true);
            assert!(result.is_err());
            // The link itself, named directly, is skipped, not followed.
            let report = repair(&root, me(), &[path("htdocs/site")], true).unwrap();
            assert_eq!((report.changed, report.skipped), (0, 1));
        }

        #[test]
        fn shared_hard_links_are_left_alone() {
            let (_dir, root) = site();
            fs::hard_link(
                root.join("htdocs/site/a.php"),
                root.join("htdocs/site/linked.php"),
            )
            .unwrap();
            let report = repair(&root, me(), &[path("htdocs/site")], true).unwrap();
            // The folder, `sub` and its file; both names of the shared file skipped.
            assert_eq!((report.changed, report.skipped), (3, 2));
        }

        #[test]
        fn a_site_folder_that_is_a_link_is_refused() {
            let (_dir, root) = site();
            let alias = root.parent().unwrap().join("alias");
            symlink(&root, &alias).unwrap();
            assert!(repair(&alias, me(), &[path("htdocs")], true).is_err());
        }
    }
}
