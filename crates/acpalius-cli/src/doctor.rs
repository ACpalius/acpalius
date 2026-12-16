//! `acpalius-cli doctor` looks for the breakages we know and writes nothing;
//! `repair` fixes them. Every program is started with an argument list.
//
// The daemon records the digest of every file it writes; a file that no longer
// matches was changed by hand or by a package.

use std::path::Path;
use std::process::Command;

use acpalius_core::models::{RuntimeMode, Site, SiteStatus};

use crate::health::{Check, Level};

pub const SECRET: &str = "/etc/acpalius/secret.key";
pub const SOCKET_DIR: &str = "/run/acpalius";
const VHOSTS: &str = "/etc/acpalius/openresty/sites";
const UNITS: &str = "/etc/systemd/system";
const CERTIFICATES: &str = "/etc/acpalius/ssl";
const MANIFEST: &str = "/etc/acpalius/generated";
/// Let's Encrypt renews 30 days ahead; 14 means renewal has been failing.
const EXPIRY_WARNING_SECS: &str = "1209600";
/// What a restart may start again.
pub const ESSENTIAL: [&str; 3] = ["acpalius-daemon", "acpalius-web", "openresty"];

fn output(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{program}: {error}"))
}

pub fn succeeds(program: &str, args: &[&str]) -> bool {
    output(program, args).is_ok_and(|done| done.status.success())
}

fn listed(name: &'static str, bad: &[String], level: Level, fine: &str) -> Check {
    if bad.is_empty() {
        Check::new(name, Level::Ok, fine)
    } else {
        Check::new(name, level, bad.join(", "))
    }
}

/// The files every set-up site needs, as far as they are missing.
pub fn missing_files(sites: &[Site], vhosts: &Path, units: &Path) -> Vec<String> {
    let mut missing = Vec::new();
    for site in sites {
        if !matches!(site.status, SiteStatus::Active | SiteStatus::Suspended) {
            continue;
        }
        let vhost = vhosts.join(format!("{}.conf", site.id.file_stem()));
        let unit = units.join(format!("acpalius-fpm-{}.service", site.site_user.as_str()));
        let needs_unit = site.kind.runs_php() && site.runtime_mode == RuntimeMode::Fpm;
        if !vhost.exists() || (needs_unit && !unit.exists()) {
            missing.push(site.domain.as_str().to_owned());
        }
    }
    missing
}

/// Files that differ from what the daemon last wrote. A file that is gone
/// belongs to a removed site or is reported by the other checks.
pub fn changed_files(manifest: &Path) -> Vec<String> {
    let mut changed: Vec<String> = std::fs::read_dir(manifest)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|record| {
            let (path, digest) = record.trim_end().split_once('\n')?;
            let now = std::fs::read_to_string(path).ok()?;
            (acpalius_core::auth::token_digest(&now) != digest).then(|| path.to_owned())
        })
        .collect();
    changed.sort();
    changed
}

pub fn versions(daemon: Result<&str, &str>, own: &str) -> Check {
    match daemon {
        Ok(version) if version == own => Check::new("build", Level::Ok, format!("all {own}")),
        Ok(version) => Check::new(
            "build",
            Level::Fail,
            format!("half updated: daemon {version}, cli {own}; run the update again"),
        ),
        Err(reason) => Check::new("build", Level::Warn, reason),
    }
}

#[cfg(unix)]
pub fn mode_of(path: &Path) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    let data = std::fs::symlink_metadata(path).ok()?;
    Some((data.mode() & 0o7777, data.uid()))
}

#[cfg(not(unix))]
pub fn mode_of(_path: &Path) -> Option<(u32, u32)> {
    None
}

/// The key is made when the first secret is stored, so a new server has none.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn key(found: Option<(u32, u32)>) -> Check {
    match found {
        None => Check::new("secret.key", Level::Ok, "not made yet: no secret is stored"),
        found => permissions("secret.key", found, 0o600),
    }
}

/// `found` is (mode, owner) of a file that must be root's alone to write.
pub fn permissions(name: &'static str, found: Option<(u32, u32)>, wanted: u32) -> Check {
    match found {
        Some((mode, 0)) if mode == wanted => Check::new(name, Level::Ok, format!("{mode:o}, root")),
        Some((mode, owner)) => Check::new(
            name,
            Level::Fail,
            format!("mode {mode:o}, uid {owner}; wanted {wanted:o}, uid 0"),
        ),
        None => Check::new(name, Level::Fail, "missing"),
    }
}

fn web_server() -> Check {
    match output("openresty", &["-t"]) {
        Ok(done) if done.status.success() => {
            Check::new("openresty", Level::Ok, "configuration passes")
        }
        Ok(done) => Check::new(
            "openresty",
            Level::Fail,
            String::from_utf8_lossy(&done.stderr).trim().to_owned(),
        ),
        Err(reason) => Check::new("openresty", Level::Fail, reason),
    }
}

pub fn needs_reload() -> bool {
    let args = [
        "show",
        "--property=NeedDaemonReload",
        "--value",
        "acpalius-*.service",
        "openresty.service",
    ];
    output("systemctl", &args).is_ok_and(|done| {
        String::from_utf8_lossy(&done.stdout)
            .lines()
            .any(|l| l == "yes")
    })
}

fn certificates() -> Check {
    let mut old = Vec::new();
    for entry in std::fs::read_dir(CERTIFICATES)
        .into_iter()
        .flatten()
        .flatten()
    {
        let chain = entry.path().join("fullchain.pem");
        let Some(path) = chain.to_str().filter(|_| chain.exists()) else {
            continue;
        };
        let args = [
            "x509",
            "-noout",
            "-checkend",
            EXPIRY_WARNING_SECS,
            "-in",
            path,
        ];
        if !succeeds("openssl", &args) {
            old.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    listed("certs", &old, Level::Warn, "none expires within 14 days")
}

fn names(sites: &[Site]) -> Check {
    use std::net::ToSocketAddrs;
    let lost: Vec<String> = sites
        .iter()
        .filter(|site| site.status == SiteStatus::Active)
        .map(|site| site.domain.as_str().to_owned())
        .filter(|domain| (domain.as_str(), 443).to_socket_addrs().is_err())
        .collect();
    listed("dns", &lost, Level::Warn, "every active domain resolves")
}

/// Everything `doctor` adds to the health report.
pub fn checks(database: &Path, sites: Result<Vec<Site>, String>) -> Vec<Check> {
    let mut list = Vec::new();
    match sites {
        Ok(sites) => {
            let missing = missing_files(&sites, Path::new(VHOSTS), Path::new(UNITS));
            list.push(listed(
                "site files",
                &missing,
                Level::Fail,
                "every site has its vhost and unit",
            ));
            list.push(names(&sites));
        }
        Err(reason) => list.push(Check::new("site files", Level::Fail, reason)),
    }
    list.push(listed(
        "edited files",
        &changed_files(Path::new(MANIFEST)),
        Level::Warn,
        "generated files are as they were written",
    ));
    list.push(web_server());
    list.push(if needs_reload() {
        Check::new(
            "systemd",
            Level::Warn,
            "unit files changed without daemon-reload",
        )
    } else {
        Check::new("systemd", Level::Ok, "units are loaded")
    });
    list.push(key(mode_of(Path::new(SECRET))));
    list.push(permissions("state file", mode_of(database), 0o660));
    list.push(if Path::new(SOCKET_DIR).is_dir() {
        Check::new("socket dir", Level::Ok, SOCKET_DIR)
    } else {
        Check::new(
            "socket dir",
            Level::Fail,
            format!("{SOCKET_DIR} is missing"),
        )
    });
    list.push(certificates());
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_daemon_of_another_version_is_a_half_update() {
        assert_eq!(versions(Ok("1.0.9"), "1.0.9").level, Level::Ok);
        assert_eq!(versions(Ok("1.0.8"), "1.0.9").level, Level::Fail);
        assert_eq!(versions(Err("silent"), "1.0.9").level, Level::Warn);
    }

    #[test]
    fn a_file_changed_by_hand_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("site.conf");
        let manifest = dir.path().join("generated");
        std::fs::create_dir(&manifest).unwrap();
        std::fs::write(&file, "written").unwrap();
        std::fs::write(
            manifest.join("a"),
            format!(
                "{}\n{}\n",
                file.display(),
                acpalius_core::auth::token_digest("written")
            ),
        )
        .unwrap();
        assert!(changed_files(&manifest).is_empty());
        std::fs::write(&file, "by hand").unwrap();
        assert_eq!(changed_files(&manifest), [file.display().to_string()]);
        std::fs::remove_file(&file).unwrap();
        assert!(changed_files(&manifest).is_empty());
    }

    #[test]
    fn a_key_others_can_read_fails() {
        assert_eq!(permissions("k", Some((0o600, 0)), 0o600).level, Level::Ok);
        assert_eq!(permissions("k", Some((0o644, 0)), 0o600).level, Level::Fail);
        assert_eq!(
            permissions("k", Some((0o600, 33)), 0o600).level,
            Level::Fail
        );
        assert_eq!(permissions("k", None, 0o600).level, Level::Fail);
        assert_eq!(key(None).level, Level::Ok);
        assert_eq!(key(Some((0o644, 0))).level, Level::Fail);
    }
}
