//! Says when a file that decides who has root changed. The list of digests
//! sits in a file only root writes, not in state.db, which the panel can reach.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Where the accepted digests are kept, under the server's root.
pub const BASELINE: &str = "etc/acpalius/integrity";

const FILES: [&str; 10] = [
    "usr/local/sbin/acpalius-daemon",
    "usr/local/sbin/acpalius-cli",
    "usr/local/bin/acpalius-web",
    "etc/systemd/system/acpalius-daemon.service",
    "etc/systemd/system/acpalius-web.service",
    "etc/ssh/sshd_config",
    "etc/sudoers",
    "etc/crontab",
    "etc/ld.so.preload",
    "root/.ssh/authorized_keys",
];

const DIRS: [&str; 3] = ["etc/ssh/sshd_config.d", "etc/sudoers.d", "etc/cron.d"];

/// What `dpkg` leaves while it upgrades a package. `sudo`, `cron` and `sshd`
/// read none of these names.
const PACKAGING: [&str; 4] = [".dpkg-new", ".dpkg-old", ".dpkg-dist", ".dpkg-tmp"];

/// The panel rewrites this one with every site.
const OWN: &str = "etc/ssh/sshd_config.d/acpalius-sftp.conf";

pub type Snapshot = BTreeMap<String, String>;

fn add(snapshot: &mut Snapshot, root: &Path, name: String) {
    let Ok(content) = std::fs::read(root.join(&name)) else {
        return;
    };
    let digest = Sha256::digest(&content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    snapshot.insert(name, digest);
}

pub fn snapshot(root: &Path) -> Snapshot {
    let mut snapshot = Snapshot::new();
    for name in FILES {
        add(&mut snapshot, root, name.to_owned());
    }
    for dir in DIRS {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = format!("{dir}/{}", entry.file_name().to_string_lossy());
            // Its backup and temporary file too; sshd reads only `*.conf`, so
            // any other `.conf` with a look-alike name is watched.
            let packaging = PACKAGING.iter().any(|suffix| name.ends_with(suffix));
            if !packaging && name != OWN && !(name.starts_with(OWN) && !name.ends_with(".conf")) {
                add(&mut snapshot, root, name);
            }
        }
    }
    snapshot
}

/// Keeps what is there now as the accepted state.
pub fn accept(root: &Path) -> std::io::Result<usize> {
    let now = snapshot(root);
    let target = root.join(BASELINE);
    let temporary = target.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    for (name, digest) in &now {
        writeln!(file, "{digest}  {name}")?;
    }
    file.sync_all()?;
    std::fs::rename(temporary, target)?;
    Ok(now.len())
}

/// The files that differ from the accepted state, or `None` when nothing was
/// accepted yet.
pub fn changed(root: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(root.join(BASELINE)).ok()?;
    let accepted: Snapshot = text
        .lines()
        .filter_map(|line| line.split_once("  "))
        .map(|(digest, name)| (name.to_owned(), digest.to_owned()))
        .collect();
    let now = snapshot(root);
    let mut names: Vec<String> = accepted
        .keys()
        .chain(now.keys())
        .filter(|name| accepted.get(*name) != now.get(*name))
        .cloned()
        .collect();
    names.sort_unstable();
    names.dedup();
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_added_or_removed_file_is_named() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        for sub in ["etc/acpalius", "etc/ssh/sshd_config.d", "etc/sudoers.d"] {
            std::fs::create_dir_all(root.join(sub)).expect("dirs");
        }
        std::fs::write(root.join("etc/sudoers"), "a").expect("write");
        std::fs::write(root.join("etc/ssh/sshd_config"), "a").expect("write");
        assert_eq!(changed(root), None);
        assert_eq!(accept(root).expect("accept"), 2);
        assert_eq!(changed(root), Some(Vec::new()));

        std::fs::write(root.join(OWN), "sites").expect("write");
        std::fs::write(root.join(format!("{OWN}.bak")), "old").expect("write");
        std::fs::write(root.join("etc/sudoers"), "b").expect("write");
        std::fs::write(root.join("etc/sudoers.d/extra"), "x").expect("write");
        // A check in the middle of a `sudo` upgrade.
        std::fs::write(root.join("etc/sudoers.d/README.dpkg-new"), "x").expect("write");
        std::fs::remove_file(root.join("etc/ssh/sshd_config")).expect("remove");
        assert_eq!(
            changed(root).expect("baseline"),
            ["etc/ssh/sshd_config", "etc/sudoers", "etc/sudoers.d/extra"]
        );
    }
}
