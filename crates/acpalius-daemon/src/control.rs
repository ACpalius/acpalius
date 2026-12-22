//! The services table: what runs, and `systemctl` or a signal on request.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use acpalius_core::admin::{ServiceAction, ServiceDetail, ServiceRef};
use acpalius_core::models::{DbEngine, Site};

use crate::layout::Layout;
use crate::services::{engine_units, postgresql_versions};
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, check};
use crate::{cache, cage};

/// Most per-site units listed, so the answer fits in one IPC frame.
const MAX_SITE_UNITS: usize = 150;
const PROPERTIES: &str =
    "--property=Id,ActiveState,MainPID,MemoryCurrent,ActiveEnterTimestampMonotonic,CanReload";

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("there is no such service on this server")]
    Unknown,
    #[error("that is not allowed for this service or process")]
    Refused,
    #[error("the process has ended or its number was reused")]
    Gone,
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error("signal failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Every controllable service of this server with its unit.
pub fn known(layout: &Layout, sites: &[Site]) -> Vec<(ServiceRef, String)> {
    let has = |file: &str| layout.root.join(file).is_file();
    let mut list = vec![
        (ServiceRef::Openresty, "openresty.service".to_owned()),
        (ServiceRef::Daemon, "acpalius-daemon.service".to_owned()),
        (ServiceRef::Web, "acpalius-web.service".to_owned()),
    ];
    if !engine_units(layout, DbEngine::Mariadb).is_empty() {
        list.push((ServiceRef::Mariadb, "mariadb.service".to_owned()));
    }
    for version in postgresql_versions(layout) {
        list.push((
            ServiceRef::Postgresql { version },
            format!("postgresql@{version}-main.service"),
        ));
    }
    if layout.varnishd.is_file() {
        list.push((ServiceRef::Varnish, "varnish.service".to_owned()));
    }
    if has("usr/bin/cscli") {
        list.push((ServiceRef::Crowdsec, "crowdsec.service".to_owned()));
    }
    if has("usr/sbin/pure-ftpd") {
        list.push((ServiceRef::PureFtpd, "pure-ftpd.service".to_owned()));
    }
    let php = sites
        .iter()
        .filter(|site| site.kind.runs_php())
        .map(|site| {
            (
                ServiceRef::PhpFpm { site_id: site.id },
                cage::unit_name(&site.site_user),
            )
        });
    let redis = sites.iter().filter(|site| site.redis_enabled).map(|site| {
        (
            ServiceRef::Redis { site_id: site.id },
            cache::unit_name(&site.site_user),
        )
    });
    list.extend(php.chain(redis).take(MAX_SITE_UNITS));
    list
}

fn actions(
    service: ServiceRef,
    state: &str,
    can_reload: bool,
    panel_named: bool,
) -> Vec<ServiceAction> {
    // Stopping the panel would leave nobody able to start it again from here.
    if service.is_panel() {
        return vec![ServiceAction::Restart];
    }
    let running = state == "active";
    ServiceAction::ALL
        .into_iter()
        .filter(|action| match action {
            ServiceAction::Start => !running,
            // The same goes for the proxy the panel is reached through.
            ServiceAction::Stop => running && !(panel_named && service == ServiceRef::Openresty),
            ServiceAction::Restart => true,
            ServiceAction::Reload => running && can_reload,
        })
        .collect()
}

/// `systemctl show` prints one block of `key=value` lines per unit.
fn blocks(text: &str) -> Vec<HashMap<&str, &str>> {
    text.split("\n\n")
        .map(|block| {
            block
                .lines()
                .filter_map(|line| line.split_once('='))
                .collect()
        })
        .collect()
}

pub async fn list<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    sites: &[Site],
    panel_named: bool,
) -> Result<Vec<ServiceDetail>, ControlError> {
    let known = known(layout, sites);
    let mut args = vec!["show", PROPERTIES];
    args.extend(known.iter().map(|(_, unit)| unit.as_str()));
    let output = runner
        .run("systemctl", &args)
        .await
        .map_err(ApplyError::from)?;
    let found = blocks(&output.stdout);
    let now = fs::read_to_string(layout.root.join("proc/uptime"))
        .ok()
        .and_then(|text| text.split(['.', ' ']).next()?.parse::<u64>().ok())
        .unwrap_or(0);

    Ok(known
        .into_iter()
        .enumerate()
        .map(|(index, (service, unit))| {
            let value = |key: &str| found.get(index).and_then(|block| block.get(key)).copied();
            let state = value("ActiveState").unwrap_or("unknown").to_owned();
            let number = |key: &str| value(key).and_then(|text| text.parse::<u64>().ok());
            let running = state == "active";
            ServiceDetail {
                pid: number("MainPID")
                    .and_then(|pid| u32::try_from(pid).ok())
                    .unwrap_or(0),
                memory_mb: number("MemoryCurrent")
                    .filter(|_| running)
                    .map(|bytes| ((bytes as f64 / 104_857.6).round() / 10.0) as f32),
                uptime_secs: number("ActiveEnterTimestampMonotonic")
                    .filter(|since| running && *since > 0)
                    .map(|since| now.saturating_sub(since / 1_000_000)),
                actions: actions(
                    service,
                    &state,
                    value("CanReload") == Some("yes"),
                    panel_named,
                ),
                service,
                unit,
                state,
            }
        })
        .collect())
}

/// Carries out `action` if the table offers it right now.
pub async fn control<R: CommandRunner>(
    runner: &R,
    layout: &Layout,
    sites: &[Site],
    panel_named: bool,
    service: ServiceRef,
    action: ServiceAction,
) -> Result<(), ControlError> {
    let found = list(runner, layout, sites, panel_named)
        .await?
        .into_iter()
        .find(|detail| detail.service == service)
        .ok_or(ControlError::Unknown)?;
    if !found.allows(action) {
        return Err(ControlError::Refused);
    }
    let unit = found.unit.as_str();
    if matches!(action, ServiceAction::Start | ServiceAction::Restart) {
        // After repeated crashes systemd refuses until told to forget them.
        // A unit that never failed makes this fail, which does not matter.
        let _ = runner.run("systemctl", &["reset-failed", unit]).await;
    }
    let mut args = vec![action.as_str()];
    // The panel has to answer before it goes away.
    if service.is_panel() {
        args.push("--no-block");
    }
    args.push(unit);
    check(runner, "systemctl", &args).await?;
    Ok(())
}

/// Services whose processes are not for the panel to end: the ones the
/// server, its login and its data stand on. Restart them from the services
/// page, which does it in order.
const CRITICAL_UNITS: [&str; 12] = [
    "acpalius-daemon.service",
    "acpalius-web.service",
    "ssh.service",
    "sshd.service",
    "ssh.socket",
    "mariadb.service",
    "mysql.service",
    "postgresql.service",
    "openresty.service",
    "dbus.service",
    "cron.service",
    "redis-server.service",
];

/// Processes the panel never signals: init, the panel's own, and the services
/// the server stands on.
pub fn protected(pid: u32, cgroup: &str) -> bool {
    pid <= 1
        || cgroup.lines().any(|line| {
            line.split('/').any(|part| {
                CRITICAL_UNITS.contains(&part)
                    || part.starts_with("systemd-")
                    || part.starts_with("postgresql@")
            })
        })
}

/// Whether `pid` is still the process that started at `started` and may be
/// signalled.
pub fn may_signal(root: &Path, pid: u32, started: u64) -> Result<(), ControlError> {
    let read = |name: &str| fs::read_to_string(root.join(format!("proc/{pid}/{name}")));
    let stat = read("stat").map_err(|_| ControlError::Gone)?;
    let found = crate::metrics::parse::stat(&stat).ok_or(ControlError::Gone)?;
    if found.started != started {
        return Err(ControlError::Gone);
    }
    // Kernel threads have no command line.
    let kernel = read("cmdline").is_ok_and(|text| text.is_empty());
    if kernel || protected(pid, &read("cgroup").unwrap_or_default()) {
        return Err(ControlError::Refused);
    }
    Ok(())
}

/// SIGTERM through a pidfd, opened before the checks so the number cannot be
/// reused between them and the signal.
#[cfg(unix)]
pub fn terminate(root: &Path, pid: u32, started: u64) -> Result<(), ControlError> {
    use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

    let raw = i32::try_from(pid).ok().and_then(Pid::from_raw);
    let fd = pidfd_open(raw.ok_or(ControlError::Gone)?, PidfdFlags::empty())
        .map_err(|_| ControlError::Gone)?;
    may_signal(root, pid, started)?;
    pidfd_send_signal(&fd, Signal::TERM).map_err(std::io::Error::from)?;
    Ok(())
}

#[cfg(not(unix))]
pub fn terminate(_root: &Path, _pid: u32, _started: u64) -> Result<(), ControlError> {
    Err(ControlError::Refused)
}

#[cfg(test)]
mod tests;
