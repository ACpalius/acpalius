//! Where `state.db` lives and who may touch it. The daemon and the CLI (both
//! root) prepare it; the unprivileged panel only reads and writes it.

pub const STATE_DB: &str = "/var/lib/acpalius/state.db";
pub const GROUP: &str = "acpalius";

/// Looks a group up in `/etc/group` syntax.
pub fn group_id(etc_group: &str, name: &str) -> Option<u32> {
    etc_group.lines().find_map(|line| {
        let mut fields = line.split(':');
        if fields.next()? != name {
            return None;
        }
        fields.nth(1)?.parse().ok()
    })
}

/// Creates or repairs the state directory and database file.
///
/// The directory is setgid, so SQLite's side files belong to the group, and
/// sticky, so the panel cannot replace the database with a link that root
/// would then follow. SQLite opens its side files with `O_NOFOLLOW`.
#[cfg(unix)]
pub fn prepare(path: &std::path::Path, gid: u32) -> std::io::Result<()> {
    use std::fs::{self, OpenOptions, Permissions};
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, chown, fchown};

    let directory = path
        .parent()
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
    fs::create_dir_all(directory)?;
    chown(directory, None, Some(gid))?;
    fs::set_permissions(directory, Permissions::from_mode(0o3770))?;

    match fs::symlink_metadata(path) {
        Ok(file) if !file.is_file() || file.uid() != fs::metadata(directory)?.uid() => {
            return Err(Error::other(format!(
                "{} is not a regular file owned by the directory owner",
                path.display()
            )));
        }
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    // The directory's owner can swap the path between the check above and here.
    // `create_new` never follows a link; an existing file is opened and then
    // compared with what the path itself names, before anything is changed.
    let created = OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o660)
        .open(path);
    let file = match created {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let file = OpenOptions::new().append(true).open(path)?;
            let (opened, named) = (file.metadata()?, fs::symlink_metadata(path)?);
            if !named.is_file() || (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
                return Err(Error::other(format!(
                    "{} was replaced while it was opened",
                    path.display()
                )));
            }
            file
        }
        Err(error) => return Err(error),
    };
    fchown(&file, None, Some(gid))?;
    // The umask may have narrowed the mode at creation.
    file.set_permissions(Permissions::from_mode(0o660))
}

#[cfg(test)]
mod tests;
