//! The root-owned `authorized_keys` file of each site.

use std::fs;
use std::io;

use acpalius_core::db::panel::SshKey;
use acpalius_core::validation::SiteId;

use crate::atomic::{StagedFile, remove_if_exists};
use crate::layout::Layout;

/// Replaces the key file with exactly `keys`. Their names are not written, so
/// no free text ever reaches a file sshd reads.
pub fn write(layout: &Layout, id: SiteId, keys: &[SshKey]) -> io::Result<()> {
    let user = id.user_name();
    let mut text = String::from("# Managed by ACpalius. Manual changes are overwritten.\n");
    for key in keys {
        text.push_str(key.key.as_str());
        text.push('\n');
    }
    fs::create_dir_all(&layout.ssh_keys_dir)?;
    let staged = StagedFile::write(
        layout.ssh_keys_dir.join(&user),
        layout.ssh_keys_dir.join(format!(".{user}.tmp")),
        &text,
    )?;
    // sshd reads the file as the site user.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(staged.path(), fs::Permissions::from_mode(0o644))?;
    }
    staged.commit()?.discard()
}

pub fn remove(layout: &Layout, id: SiteId) -> io::Result<()> {
    remove_if_exists(&layout.ssh_keys_dir.join(id.user_name()))
}

#[cfg(test)]
mod tests;
