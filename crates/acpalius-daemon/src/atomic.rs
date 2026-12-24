//! Replace a config file without ever leaving a half-written or untested one:
//! stage → fsync → (caller tests the staged file) → backup → rename.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use acpalius_core::auth::token_digest;

/// Where the digest of every file written here is kept, so that `doctor` can
/// say which ones were changed by hand. Unset in tests.
static MANIFEST: OnceLock<PathBuf> = OnceLock::new();

pub fn record_in(dir: PathBuf) {
    let _ = MANIFEST.set(dir);
}

/// One small file per target: its path and the digest of what was written.
/// A target that cannot be read as text is forgotten. Never fails a write: the
/// record is only there to explain.
fn note(dir: &Path, target: &Path) {
    let entry = dir.join(token_digest(&target.to_string_lossy()));
    let result = match fs::read_to_string(target) {
        Ok(text) => fs::create_dir_all(dir).and_then(|()| {
            fs::write(
                &entry,
                format!("{}\n{}\n", target.display(), token_digest(&text)),
            )
        }),
        Err(_) => remove_if_exists(&entry),
    };
    if let Err(error) = result {
        tracing::warn!(path = %target.display(), %error, "could not record the written file");
    }
}

fn record(target: &Path) {
    if let Some(dir) = MANIFEST.get() {
        note(dir, target);
    }
}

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
        Self::create(target, staged, contents, None)
    }

    /// As [`write`](Self::write), for a secret: the file has `mode` from the
    /// moment it exists, so there is no time in which others can read it.
    pub fn write_mode(
        target: PathBuf,
        staged: PathBuf,
        contents: &str,
        mode: u32,
    ) -> io::Result<Self> {
        Self::create(target, staged, contents, Some(mode))
    }

    fn create(
        target: PathBuf,
        staged: PathBuf,
        contents: &str,
        mode: Option<u32>,
    ) -> io::Result<Self> {
        match fs::remove_file(&staged) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(mode) = mode {
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut file = options.open(&staged)?;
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
            Ok(()) => {
                record(&committed.target);
                Ok(committed)
            }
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
        record(&self.target);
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
