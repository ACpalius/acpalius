//! `upgrade-packages` and `restart-stale`: the two commands the panel and apt
//! use so that a security update is both installed and running.

use std::process::Command;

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
