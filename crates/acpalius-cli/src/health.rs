//! `acpalius-cli health`: one report of what keeps the panel and the sites up.
//! The checks are plain functions of what was read, so they are tested without
//! a server.

use std::fmt::Write;

use acpalius_core::admin::{ServiceDetail, ServiceRef};
use acpalius_core::metrics::SystemInfo;

/// The disk thresholds of the watchdog (project rules): warning, then emergency.
pub const DISK_WARN_PCT: u64 = 85;
pub const DISK_CRITICAL_PCT: u64 = 92;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

impl Level {
    fn word(self) -> &'static str {
        match self {
            Self::Ok => "OK  ",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub level: Level,
    pub detail: String,
}

impl Check {
    pub fn new(name: &'static str, level: Level, detail: impl Into<String>) -> Self {
        Self {
            name,
            level,
            detail: detail.into(),
        }
    }
}

pub fn daemon(answer: Result<String, String>) -> Check {
    match answer {
        Ok(version) => Check::new("daemon", Level::Ok, format!("answers, version {version}")),
        Err(reason) => Check::new("daemon", Level::Fail, reason),
    }
}

pub fn database(path: &std::path::Path, answer: Result<String, String>) -> Check {
    match answer {
        Ok(text) if text == "ok" => Check::new(
            "state.db",
            Level::Ok,
            format!("integrity check passed ({})", path.display()),
        ),
        Ok(text) => Check::new("state.db", Level::Fail, format!("integrity check: {text}")),
        Err(reason) => Check::new("state.db", Level::Fail, reason),
    }
}

/// The panel, the daemon and the web server must run; any unit that failed is
/// a problem. A stopped Redis of a suspended site is not.
pub fn services(answer: Result<Vec<ServiceDetail>, String>) -> Check {
    let list = match answer {
        Ok(list) => list,
        Err(reason) => return Check::new("services", Level::Fail, reason),
    };
    let mut down = Vec::new();
    let mut failed = Vec::new();
    for service in &list {
        let essential = matches!(
            service.service,
            ServiceRef::Openresty | ServiceRef::Daemon | ServiceRef::Web
        );
        if service.state == "failed" {
            failed.push(service.unit.clone());
        } else if essential && !service.running() {
            down.push(service.unit.clone());
        }
    }
    let running = list.iter().filter(|service| service.running()).count();
    let mut detail = format!("{running} of {} running", list.len());
    if !down.is_empty() {
        let _ = write!(detail, "; not running: {}", down.join(", "));
    }
    if !failed.is_empty() {
        let _ = write!(detail, "; failed: {}", failed.join(", "));
    }
    let level = if down.is_empty() && failed.is_empty() {
        Level::Ok
    } else {
        Level::Fail
    };
    Check::new("services", level, detail)
}

pub fn disk(answer: Result<SystemInfo, String>) -> Check {
    let info = match answer {
        Ok(info) => info,
        Err(reason) => return Check::new("disk", Level::Fail, reason),
    };
    if info.disk_total_mb == 0 {
        return Check::new("disk", Level::Warn, "the size is not known yet");
    }
    let percent = info.disk_used_mb.saturating_mul(100) / info.disk_total_mb;
    let level = match percent {
        p if p >= DISK_CRITICAL_PCT => Level::Fail,
        p if p >= DISK_WARN_PCT => Level::Warn,
        _ => Level::Ok,
    };
    Check::new(
        "disk",
        level,
        format!(
            "{percent}% used ({} of {} MB)",
            info.disk_used_mb, info.disk_total_mb
        ),
    )
}

/// Protocols the installer keeps out of the kernel.
const BLOCKED_MODULES: [&str; 4] = ["sctp", "dccp", "rds", "tipc"];

/// `loaded` is `/proc/modules`. One of those still loaded is worth a
/// warning; a reboot clears it.
pub fn modules(loaded: Result<String, String>) -> Check {
    let text = match loaded {
        Ok(text) => text,
        Err(reason) => return Check::new("modules", Level::Warn, reason),
    };
    let found: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| BLOCKED_MODULES.contains(name))
        .collect();
    if found.is_empty() {
        Check::new("modules", Level::Ok, "no unused network protocol is loaded")
    } else {
        Check::new(
            "modules",
            Level::Warn,
            format!("loaded until a reboot: {}", found.join(", ")),
        )
    }
}

pub fn healthy(checks: &[Check]) -> bool {
    checks.iter().all(|check| check.level != Level::Fail)
}

pub fn render(checks: &[Check]) -> String {
    let mut text = String::from("ACpalius health\n");
    for check in checks {
        let _ = writeln!(
            text,
            "  [{}] {:<9} {}",
            check.level.word(),
            check.name,
            check.detail
        );
    }
    text.push_str(if healthy(checks) {
        "Healthy.\n"
    } else {
        "Not healthy.\n"
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use acpalius_core::admin::ServiceAction;
    use acpalius_core::validation::SiteId;
    use std::path::Path;

    fn service(service: ServiceRef, unit: &str, state: &str) -> ServiceDetail {
        ServiceDetail {
            service,
            unit: unit.into(),
            state: state.into(),
            pid: 0,
            memory_mb: None,
            uptime_secs: None,
            actions: Vec::<ServiceAction>::new(),
        }
    }

    fn info(used: u64, total: u64) -> SystemInfo {
        SystemInfo {
            os: String::new(),
            kernel: String::new(),
            hostname: String::new(),
            uptime_secs: 0,
            ipv4: None,
            ipv6: None,
            cpu_model: String::new(),
            cores: 1,
            ram_mb: 0,
            swap_mb: 0,
            disk_total_mb: total,
            disk_used_mb: used,
            ssd: true,
            timezone: String::new(),
            ..SystemInfo::default()
        }
    }

    #[test]
    fn a_daemon_that_answers_is_ok_and_one_that_does_not_fails() {
        assert_eq!(daemon(Ok("1.2.3".into())).level, Level::Ok);
        let silent = daemon(Err("no socket".into()));
        assert_eq!(
            (silent.level, silent.detail.as_str()),
            (Level::Fail, "no socket")
        );
    }

    #[test]
    fn only_a_database_that_says_ok_passes() {
        let path = Path::new("/var/lib/acpalius/state.db");
        assert_eq!(database(path, Ok("ok".into())).level, Level::Ok);
        assert_eq!(
            database(path, Ok("row 3 missing from index".into())).level,
            Level::Fail
        );
        assert_eq!(database(path, Err("cannot open".into())).level, Level::Fail);
    }

    #[test]
    fn the_essential_services_must_run_and_no_unit_may_have_failed() {
        let all_up = vec![
            service(ServiceRef::Openresty, "openresty.service", "active"),
            service(ServiceRef::Daemon, "acpalius-daemon.service", "active"),
            service(ServiceRef::Web, "acpalius-web.service", "active"),
            // A suspended site's Redis is stopped on purpose.
            service(
                ServiceRef::Redis {
                    site_id: SiteId::new(1).unwrap(),
                },
                "acpalius-redis-site_1.service",
                "inactive",
            ),
        ];
        let check = services(Ok(all_up.clone()));
        assert_eq!(check.level, Level::Ok, "{}", check.detail);
        assert!(check.detail.starts_with("3 of 4 running"));

        let mut web_down = all_up.clone();
        web_down[2].state = "inactive".into();
        let check = services(Ok(web_down));
        assert_eq!(check.level, Level::Fail);
        assert!(check.detail.contains("acpalius-web.service"));

        let mut broken = all_up;
        broken[3].state = "failed".into();
        let check = services(Ok(broken));
        assert_eq!(check.level, Level::Fail);
        assert!(
            check
                .detail
                .contains("failed: acpalius-redis-site_1.service")
        );
    }

    #[test]
    fn the_disk_follows_the_watchdog_thresholds() {
        assert_eq!(disk(Ok(info(84, 100))).level, Level::Ok);
        assert_eq!(disk(Ok(info(85, 100))).level, Level::Warn);
        assert_eq!(disk(Ok(info(91, 100))).level, Level::Warn);
        assert_eq!(disk(Ok(info(92, 100))).level, Level::Fail);
        assert_eq!(disk(Ok(info(0, 0))).level, Level::Warn);
        assert_eq!(disk(Err("no answer".into())).level, Level::Fail);
    }

    #[test]
    fn a_blocked_module_that_is_loaded_is_a_warning() {
        let fine = modules(Ok("nf_tables 1 0 - Live\nsctp_diag 1 0 - Live\n".into()));
        assert_eq!(fine.level, Level::Ok);
        let found = modules(Ok("sctp 4 0 - Live\nrds 1 0 - Live\n".into()));
        assert_eq!(found.level, Level::Warn);
        assert!(found.detail.ends_with("sctp, rds"), "{}", found.detail);
        assert_eq!(modules(Err("unreadable".into())).level, Level::Warn);
    }

    #[test]
    fn a_warning_alone_keeps_the_server_healthy_and_the_report_says_so() {
        let checks = vec![daemon(Ok("1".into())), disk(Ok(info(88, 100)))];
        assert!(healthy(&checks));
        let text = render(&checks);
        assert!(text.contains("[OK  ] daemon"));
        assert!(text.contains("[WARN] disk"));
        assert!(text.ends_with("Healthy.\n"));

        let broken = vec![daemon(Err("down".into()))];
        assert!(!healthy(&broken));
        assert!(render(&broken).ends_with("Not healthy.\n"));
    }
}
