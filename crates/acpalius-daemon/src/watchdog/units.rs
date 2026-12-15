//! What `systemctl show` says of a unit, what kind of unit that makes it, and
//! whether it is well.

use std::collections::HashMap;

pub const PROPERTIES: &str =
    "--property=Id,LoadState,ActiveState,Type,UnitFileState,TriggeredBy,ExecMainStatus";

/// Watched and restarted whatever else is installed. Both names of SSH: one
/// of them is an alias, or missing.
pub const CRITICAL: [&str; 7] = [
    "acpalius-daemon.service",
    "acpalius-web.service",
    "openresty.service",
    "ssh.service",
    "sshd.service",
    "systemd-journald.service",
    "cron.service",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unit {
    pub id: String,
    pub load: String,
    pub active: String,
    pub kind: String,
    pub file_state: String,
    pub sockets: Vec<String>,
    pub exit_status: i32,
}

/// One block of `key=value` lines per unit, in the order they were asked for.
pub fn parse(text: &str) -> Vec<Unit> {
    text.split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .map(|block| {
            let values: HashMap<&str, &str> = block
                .lines()
                .filter_map(|line| line.split_once('='))
                .collect();
            let value = |key: &str| values.get(key).copied().unwrap_or_default().to_owned();
            Unit {
                id: value("Id"),
                load: value("LoadState"),
                active: value("ActiveState"),
                kind: value("Type"),
                file_state: value("UnitFileState"),
                sockets: value("TriggeredBy")
                    .split_whitespace()
                    .filter(|name| name.ends_with(".socket"))
                    .map(str::to_owned)
                    .collect(),
                exit_status: value("ExecMainStatus").parse().unwrap_or(0),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Critical,
    Application,
    /// Started by its socket, so being inactive is normal.
    SocketActivated,
    /// Runs when asked and ends: a failure is reported, nothing is restarted.
    OnDemand,
}

/// A socket comes first, even for a critical unit: restarting a service its
/// socket starts would fight systemd. Critical units come before the static
/// rule, which would otherwise cover journald.
pub fn classify(unit: &Unit, critical: bool) -> Class {
    if !unit.sockets.is_empty() {
        Class::SocketActivated
    } else if critical {
        Class::Critical
    } else if unit.kind == "oneshot" || unit.file_state == "static" {
        Class::OnDemand
    } else {
        Class::Application
    }
}

/// `None` where there is nothing to judge: not installed, switched off on
/// purpose, or in the middle of starting or stopping.
pub fn healthy(unit: &Unit, class: Class, sockets: &[Unit]) -> Option<bool> {
    if unit.load != "loaded" {
        return None;
    }
    if matches!(
        unit.active.as_str(),
        "activating" | "deactivating" | "reloading"
    ) {
        return None;
    }
    let off = |state: &str| matches!(state, "disabled" | "masked" | "masked-runtime");
    let failed = unit.active == "failed";
    match class {
        Class::SocketActivated => {
            let mine = sockets
                .iter()
                .filter(|socket| unit.sockets.contains(&socket.id));
            let listening = mine.clone().any(|socket| socket.active == "active");
            // A socket somebody switched off is not to be switched on again.
            let wanted = mine.clone().any(|socket| !off(&socket.file_state));
            if !listening && !wanted && !failed {
                return None;
            }
            Some(listening && !failed)
        }
        Class::OnDemand => Some(!failed && unit.exit_status == 0),
        Class::Critical | Class::Application => {
            if unit.active == "active" {
                Some(true)
            } else if off(&unit.file_state) && !failed {
                None
            } else {
                Some(false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(active: &str, kind: &str, file_state: &str) -> Unit {
        Unit {
            id: "x.service".into(),
            load: "loaded".into(),
            active: active.into(),
            kind: kind.into(),
            file_state: file_state.into(),
            ..Unit::default()
        }
    }

    fn socket(active: &str, file_state: &str) -> Unit {
        Unit {
            id: "x.socket".into(),
            ..unit(active, "", file_state)
        }
    }

    #[test]
    fn show_output_is_read_block_by_block() {
        let units = parse(
            "Id=ssh.service\nLoadState=loaded\nActiveState=inactive\nType=notify\n\
             UnitFileState=disabled\nTriggeredBy=ssh.socket\nExecMainStatus=0\n\n\
             Id=nope.service\nLoadState=not-found\nActiveState=inactive\n",
        );
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].sockets, ["ssh.socket"]);
        assert_eq!(units[1].load, "not-found");
    }

    #[test]
    fn units_fall_into_the_four_classes() {
        let plain = unit("active", "simple", "enabled");
        assert_eq!(classify(&plain, true), Class::Critical);
        assert_eq!(classify(&plain, false), Class::Application);
        let oneshot = unit("inactive", "oneshot", "enabled");
        assert_eq!(classify(&oneshot, false), Class::OnDemand);
        let fixed = unit("active", "notify", "static");
        assert_eq!(classify(&fixed, false), Class::OnDemand);
        // journald is static, yet critical.
        assert_eq!(classify(&fixed, true), Class::Critical);
        let mut triggered = plain.clone();
        triggered.sockets = vec!["x.socket".into()];
        assert_eq!(classify(&triggered, true), Class::SocketActivated);
    }

    #[test]
    fn a_socket_activated_service_may_rest_while_its_socket_listens() {
        let mut idle = unit("inactive", "notify", "disabled");
        idle.sockets = vec!["x.socket".into()];
        let class = Class::SocketActivated;
        let listening = [socket("active", "enabled")];
        assert_eq!(healthy(&idle, class, &listening), Some(true));
        let deaf = [socket("inactive", "enabled")];
        assert_eq!(healthy(&idle, class, &deaf), Some(false));
        let off = [socket("inactive", "disabled")];
        assert_eq!(healthy(&idle, class, &off), None);
        idle.active = "failed".into();
        assert_eq!(healthy(&idle, class, &listening), Some(false));
    }

    #[test]
    fn a_stopped_service_is_down_unless_it_was_switched_off() {
        let class = Class::Application;
        let stopped = unit("inactive", "simple", "enabled");
        assert_eq!(healthy(&stopped, class, &[]), Some(false));
        let disabled = unit("inactive", "simple", "disabled");
        assert_eq!(healthy(&disabled, class, &[]), None);
        let crashed = unit("failed", "simple", "disabled");
        assert_eq!(healthy(&crashed, class, &[]), Some(false));
        let busy = unit("activating", "simple", "enabled");
        assert_eq!(healthy(&busy, class, &[]), None);
        let mut missing = stopped;
        missing.load = "not-found".into();
        assert_eq!(healthy(&missing, class, &[]), None);
    }

    #[test]
    fn a_job_is_only_judged_by_how_it_ended() {
        let mut job = unit("inactive", "oneshot", "static");
        assert_eq!(healthy(&job, Class::OnDemand, &[]), Some(true));
        job.exit_status = 2;
        assert_eq!(healthy(&job, Class::OnDemand, &[]), Some(false));
    }
}
