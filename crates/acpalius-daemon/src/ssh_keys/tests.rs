use acpalius_core::db::panel::SshKey;
use acpalius_core::ssh::SshPublicKey;
use acpalius_core::validation::{Label, SiteId, SiteUser};

use super::*;
use crate::testutil::layout;

const KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAQtLgrE26OJTz5p6hC/Ysl9wfyWuNOA+ti4leqDfu5v";

fn key() -> SshKey {
    SshKey {
        id: 1,
        site_id: SiteId::new(1).unwrap(),
        name: Label::parse("laptop").unwrap(),
        key: SshPublicKey::parse(KEY).unwrap(),
        created_at: String::new(),
    }
}

#[test]
fn key_file_holds_exactly_the_stored_keys() {
    let (_dir, layout) = layout();
    let user = SiteUser::parse("site_1").unwrap();
    let path = layout.ssh_keys_dir.join("site_1");

    write(&layout, &user, &[key()]).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let keys: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
    assert_eq!(keys, [KEY]);

    // Revoking must not leave the old key in a backup file.
    write(&layout, &user, &[]).unwrap();
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("ssh-ed25519")
    );
    assert_eq!(std::fs::read_dir(&layout.ssh_keys_dir).unwrap().count(), 1);

    remove(&layout, &user).unwrap();
    remove(&layout, &user).unwrap();
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn key_file_is_readable_by_sshd_but_writable_only_by_root() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, layout) = layout();
    write(&layout, &SiteUser::parse("site_1").unwrap(), &[key()]).unwrap();
    let mode = std::fs::metadata(layout.ssh_keys_dir.join("site_1"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o644);
}
