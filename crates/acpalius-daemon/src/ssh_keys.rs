//! The root-owned `authorized_keys` file of each site.

use std::fs;
use std::io;

use acpalius_core::db::panel::SshKey;
use acpalius_core::validation::SiteUser;

use crate::atomic::{StagedFile, remove_if_exists};
use crate::layout::Layout;

/// Replaces the key file with exactly `keys`. Their names are not written, so
/// no free text ever reaches a file sshd reads.
///
/// Returns whether a key that could sign in before no longer can.
pub fn write(layout: &Layout, site_user: &SiteUser, keys: &[SshKey]) -> io::Result<bool> {
    let user = site_user.as_str();
    let before = fs::read_to_string(layout.ssh_keys_dir.join(user)).unwrap_or_default();
    let mut text = String::from("# Managed by ACpalius. Manual changes are overwritten.\n");
    for key in keys {
        text.push_str(key.key.as_str());
        text.push('\n');
    }
    fs::create_dir_all(&layout.ssh_keys_dir)?;
    let staged = StagedFile::write(
        layout.ssh_keys_dir.join(user),
        layout.ssh_keys_dir.join(format!(".{user}.tmp")),
        &text,
    )?;
    // sshd reads the file as the site user.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(staged.path(), fs::Permissions::from_mode(0o644))?;
    }
    staged.commit()?.discard()?;
    Ok(before
        .lines()
        .any(|old| !text.lines().any(|line| line == old)))
}

pub fn remove(layout: &Layout, site_user: &SiteUser) -> io::Result<()> {
    remove_if_exists(&layout.ssh_keys_dir.join(site_user.as_str()))
}

#[cfg(test)]
mod tests;
