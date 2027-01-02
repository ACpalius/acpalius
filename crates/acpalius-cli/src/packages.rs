//! `upgrade-packages` and `restart-stale`: the two commands the panel and apt
//! use so that a security update is both installed and running.

use std::path::Path;
use std::process::Command;

use acpalius_core::integrity;
use acpalius_core::models::PhpVersion;
use acpalius_core::packages::{Component, upgrades};

#[derive(Debug, thiserror::Error)]
pub enum PackagesError {
    #[error("unknown component: {0}")]
    Component(String),
    #[error("{0} failed")]
    Step(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env("LC_ALL", "C")
        .env("DEBIAN_FRONTEND", "noninteractive")
        // The restarts are ours to do.
        .env("NEEDRESTART_MODE", "l");
    command
}

fn run(program: &str, args: &[&str], step: &'static str) -> Result<(), PackagesError> {
    if command(program).args(args).status()?.success() {
        Ok(())
    } else {
        Err(PackagesError::Step(step))
    }
}

/// Upgrades the installed packages of one component and restarts what runs
/// them. Settings files that were changed are kept, and nothing is removed.
pub fn upgrade(name: &str) -> Result<(), PackagesError> {
    let component =
        Component::parse(name).ok_or_else(|| PackagesError::Component(name.to_owned()))?;
    println!("==> Reading the package lists");
    run(
        "apt-get",
        &["-o", "DPkg::Lock::Timeout=600", "update"],
        "apt-get update",
    )?;
    let listed = command("apt").args(["list", "--upgradable"]).output()?;
    if !listed.status.success() {
        return Err(PackagesError::Step("apt list"));
    }
    let wanted: Vec<String> = upgrades(&String::from_utf8_lossy(&listed.stdout))
        .into_iter()
        .filter(|(of, _)| *of == component)
        .map(|(_, upgrade)| upgrade.package)
        .collect();
    if wanted.is_empty() {
        println!("{} is up to date", component.label());
        return Ok(());
    }
    println!("==> Upgrading {}", wanted.join(" "));
    let mut args = vec![
        "install",
        "--only-upgrade",
        "--no-remove",
        "-y",
        "-o",
        "DPkg::Lock::Timeout=600",
        "-o",
        "Dpkg::Options::=--force-confdef",
        "-o",
        "Dpkg::Options::=--force-confold",
    ];
    args.extend(wanted.iter().map(String::as_str));
    run("apt-get", &args, "apt-get install")?;
    println!("==> Restarting the services");
    for unit in component.restarts() {
        // try-restart: only what is running, and a pattern may match nothing.
        if let Err(error) = run("systemctl", &["try-restart", unit], "systemctl") {
            println!("warning: {unit} could not be restarted: {error}");
        }
    }
    println!("{} is updated", component.label());
    Ok(())
}

/// Installs an optional component and restarts the panel, which looks for the
/// server programs when it starts.
pub fn install(name: &str) -> Result<(), PackagesError> {
    let component = Component::parse(name)
        .filter(|component| component.is_optional())
        .ok_or_else(|| PackagesError::Component(name.to_owned()))?;
    let root = Path::new("/");
    // What was already changed before this stays reported.
    let clean = integrity::changed(root).is_some_and(|changed| changed.is_empty());
    println!("==> Reading the package lists");
    run(
        "apt-get",
        &["-o", "DPkg::Lock::Timeout=600", "update"],
        "apt-get update",
    )?;
    println!("==> Installing {}", component.label());
    let packages = packages_of(component, root);
    let mut args = vec![
        "install",
        "--no-remove",
        "-y",
        "-o",
        "DPkg::Lock::Timeout=600",
    ];
    args.extend(packages.iter().map(String::as_str));
    run("apt-get", &args, "apt-get install")?;
    if component == Component::Postgresql {
        run("systemctl", &["enable", "--now", "postgresql"], "systemctl")?;
        // The sites' PHP loads the new extension.
        for unit in ["acpalius-fpm-*.service", "acpalius-dbadmin.service"] {
            run("systemctl", &["try-restart", unit], "systemctl")?;
        }
    } else {
        // The package listens on a public port. The daemon gives Varnish its
        // own settings and starts it only when a site uses it.
        run(
            "systemctl",
            &["disable", "--now", "varnish", "varnishncsa"],
            "systemctl",
        )?;
    }
    if clean {
        integrity::accept(root)?;
    }
    println!("==> Restarting the panel");
    run(
        "systemctl",
        &["restart", "acpalius-daemon", "acpalius-web"],
        "systemctl",
    )?;
    println!("{} is installed", component.label());
    Ok(())
}

/// What apt is asked for: PostgreSQL comes with the module of every PHP here.
fn packages_of(component: Component, root: &Path) -> Vec<String> {
    let mut packages = vec![component.name().to_owned()];
    if component == Component::Postgresql {
        packages.extend(
            PhpVersion::ALL
                .iter()
                .map(|version| version.as_str())
                .filter(|v| root.join(format!("usr/sbin/php-fpm{v}")).is_file())
                .map(|v| format!("php{v}-pgsql")),
        );
    }
    packages
}

/// Restarts the sites' PHP services that still run a program an upgrade has
/// replaced. apt calls it after every change, so an automatic security update
/// takes effect too.
pub fn restart_stale() -> Result<(), PackagesError> {
    let listed = command("systemctl")
        .args([
            "list-units",
            "--plain",
            "--no-legend",
            "--state=active",
            "acpalius-fpm-*.service",
            // The database manager runs the same PHP.
            "acpalius-dbadmin.service",
        ])
        .output()?;
    for unit in String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next())
    {
        let shown = command("systemctl")
            .args(["show", "-p", "MainPID", "--value", unit])
            .output()?;
        let pid = String::from_utf8_lossy(&shown.stdout).trim().to_owned();
        let stale = pid.parse::<u32>().is_ok_and(|pid| pid > 0)
            && std::fs::read_link(format!("/proc/{pid}/exe"))
                .is_ok_and(|exe| exe.to_string_lossy().ends_with(" (deleted)"));
        if stale {
            println!("restarting {unit}");
            run("systemctl", &["try-restart", unit], "systemctl")?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn postgresql_brings_the_module_of_each_installed_php() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("usr/sbin")).unwrap();
        std::fs::write(dir.path().join("usr/sbin/php-fpm8.4"), "").unwrap();
        assert_eq!(
            packages_of(Component::Postgresql, dir.path()),
            ["postgresql", "php8.4-pgsql"]
        );
        assert_eq!(packages_of(Component::Varnish, dir.path()), ["varnish"]);
        assert!(install("ssh").is_err());
    }
}
