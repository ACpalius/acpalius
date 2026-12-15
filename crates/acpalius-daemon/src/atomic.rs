//! Replace a config file without ever leaving a half-written or untested one:
//! stage → fsync → (caller tests the staged file) → backup → rename.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// A new version waiting next to its target. Removed on drop unless committed.
#[derive(Debug)]
pub struct StagedFile {
    target: PathBuf,
    staged: PathBuf,
    armed: bool,
}

/// A replaced file that can still be rolled back.
#[derive(Debug)]
pub struct Committed {
    target: PathBuf,
    backup: Option<PathBuf>,
}

impl StagedFile {
    /// `staged` must be on the same filesystem as `target`.
    pub fn write(target: PathBuf, staged: PathBuf, contents: &str) -> io::Result<Self> {
        match fs::remove_file(&staged) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        // Armed before writing, so a failed write does not leave the file behind.
        let this = Self {
            target,
            staged,
            armed: true,
        };
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        Ok(this)
    }

    pub fn path(&self) -> &Path {
        &self.staged
    }

    /// Atomically replaces the target, keeping the previous version as `.bak`.
    pub fn commit(mut self) -> io::Result<Committed> {
        let backup = if self.target.try_exists()? {
            let mut name = self.target.clone().into_os_string();
            name.push(".bak");
            let backup = PathBuf::from(name);
            fs::copy(&self.target, &backup)?;
            OpenOptions::new().write(true).open(&backup)?.sync_all()?;
            Some(backup)
        } else {
            None
        };
        fs::rename(&self.staged, &self.target)?;
        self.armed = false;

        let committed = Committed {
            target: self.target.clone(),
            backup,
        };
        match sync_parent(&committed.target) {
            Ok(()) => Ok(committed),
            Err(error) => {
                committed.rollback()?;
                Err(error)
            }
        }
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if self.armed
            && let Err(error) = fs::remove_file(&self.staged)
        {
            tracing::warn!(path = %self.staged.display(), %error, "could not remove staged file");
        }
    }
}

impl Committed {
    /// Drops the backup, for files whose old version must not linger.
    pub fn discard(self) -> io::Result<()> {
        match &self.backup {
            Some(backup) => remove_if_exists(backup),
            None => Ok(()),
        }
    }

    pub fn rollback(self) -> io::Result<()> {
        match &self.backup {
            Some(backup) => fs::rename(backup, &self.target)?,
            None => remove_if_exists(&self.target)?,
        }
        sync_parent(&self.target)
    }
}

/// Removing something that is already gone is success.
pub(crate) fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub(crate) fn remove_and_sync(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) => Err(error),
        Ok(()) => sync_parent(path),
    }
}

/// Makes a rename durable. Only Unix allows syncing a directory handle.
fn sync_parent(path: &Path) -> io::Result<()> {
    if cfg!(unix)
        && let Some(parent) = path.parent()
    {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
