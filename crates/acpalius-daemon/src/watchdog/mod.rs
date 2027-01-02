//! Keeps the server alive: watches the services and the disk, restarts what
//! fell, says so, and copies `state.db` every hour.

pub mod backup;
pub mod disk;
pub mod logs;
pub mod notify;
pub mod tracker;
pub mod units;

mod sites;
mod traffic;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use acpalius_core::db::events::Severity;
use acpalius_core::db::{DbError, config, panel};
use acpalius_core::integrity;
use acpalius_core::models::{DbEngine, Site, SiteStatus};
use sqlx::sqlite::SqlitePool;
use tokio::sync::Mutex;

use crate::layout::Layout;
use crate::metrics::{parse, system};
use crate::services::{engine_units, postgresql_versions};
use crate::system::CommandRunner;
use crate::webserver::VhostWriter;
use crate::{cache, cage};
use disk::Level;
use notify::{Alert, Notifier};
use tracker::{Change, Tracker};
use units::{Class, Unit};

const SERVICES_EVERY: Duration = Duration::from_secs(15);
/// Health is looked at on every fourth round: once a minute.
const HEALTH_ROUNDS: u64 = 4;
/// At boot the services are still coming up.
const GRACE: Duration = Duration::from_secs(30);
const HOUR: u64 = 3600;
const SELF: &str = "acpalius-daemon.service";
/// Set once the administrator has heard that disk limits are not enforced.
const QUOTA_TOLD: &str = "disk_quota_told";
/// The last list of available updates people were told of.
const UPDATES_TOLD: &str = "updates_told";
/// Services the administrator stopped from the panel, space separated.
pub const PAUSED_SETTING: &str = "watchdog_paused";
pub const EMERGENCY_SETTING: &str = "disk_emergency";

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

async fn paused(pool: &SqlitePool) -> Result<BTreeSet<String>, DbError> {
    Ok(config::setting(pool, PAUSED_SETTING)
        .await?
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect())
}

/// Stopped on purpose, or wanted again: the watchdog leaves a paused unit be.
pub async fn set_paused(pool: &SqlitePool, unit: &str, stop: bool) -> Result<(), DbError> {
    let mut list = paused(pool).await?;
    let changed = if stop {
        list.insert(unit.to_owned())
    } else {
        list.remove(unit)
    };
    if changed {
        let text = list.into_iter().collect::<Vec<_>>().join(" ");
        config::set_setting(pool, PAUSED_SETTING, &text).await?;
    }
    Ok(())
}

/// The units that serve the sites and their data, as installed here.
fn applications(layout: &Layout, sites: &[Site]) -> Vec<String> {
    let mut list = Vec::new();
    if !engine_units(layout, DbEngine::Mariadb).is_empty() {
        list.push("mariadb.service".to_owned());
    }
    for version in postgresql_versions(layout) {
        list.push(format!("postgresql@{version}-main.service"));
    }
    if layout.varnishd.is_file() && sites.iter().any(|site| site.varnish_enabled) {
        list.push("varnish.service".to_owned());
    }
    for site in sites
        .iter()
        .filter(|site| site.status == SiteStatus::Active)
    {
        if site.kind.runs_php() {
            list.push(cage::unit_name(&site.site_user));
        }
        if site.redis_enabled {
            list.push(cache::unit_name(&site.site_user));
            list.push(cache::sessions_unit_name(&site.site_user));
        }
    }
    list
}

pub struct Watchdog<R> {
    pool: SqlitePool,
    layout: Arc<Layout>,
    runner: Arc<R>,
    vhosts: VhostWriter<R>,
    notifier: Notifier,
    backup_dir: PathBuf,
    trackers: HashMap<String, Tracker>,
    disk: Level,
    disk_warned: Tracker,
    disk_full: Tracker,
    failed: BTreeSet<String>,
    cleaned_at: Option<u64>,
    backed_up: Option<u64>,
    rotated: Option<u64>,
    quota_told: bool,
    /// The changed system files that were already reported.
    integrity: Vec<String>,
    /// When the packages and the panel were last asked for news.
    updates_at: Option<u64>,
}

/// Units of the operating system that fail on many rented servers and that
/// nothing here depends on.
const BOOT_NOISE: [&str; 3] = [
    "cloud-init.service",
    "motd-news.service",
    "systemd-networkd-wait-online.service",
];

impl<R: CommandRunner> Watchdog<R> {
    pub fn new(pool: SqlitePool, layout: Arc<Layout>, runner: Arc<R>) -> Self {
        let vhosts = VhostWriter::new(layout.clone(), runner.clone());
        Self {
            notifier: Notifier::new(pool.clone(), layout.secret_key.clone()),
            backup_dir: layout.backup_dir.clone(),
            pool,
            layout,
            runner,
            vhosts,
            trackers: HashMap::new(),
            disk: Level::Fine,
            disk_warned: Tracker::default(),
            disk_full: Tracker::default(),
            failed: BTreeSet::new(),
            cleaned_at: None,
            backed_up: None,
            rotated: None,
            quota_told: false,
            integrity: Vec::new(),
            updates_at: None,
        }
    }

    /// Watches until `shutdown` resolves. `gate` is held while services are
    /// looked at, so a restart never crosses a job that is changing them.
    pub async fn run(mut self, gate: &Mutex<()>, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        tokio::select! {
            () = &mut shutdown => return,
            () = tokio::time::sleep(GRACE) => {}
        }
        let mut ticker = tokio::time::interval(SERVICES_EVERY);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut round = 0_u64;
        loop {
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                _ = ticker.tick() => {}
            }
            let mut alerts = {
                let _gate = gate.lock().await;
                let alerts = self.check_services(unix_now()).await;
                self.check_traffic().await;
                alerts
            };
            if round.is_multiple_of(HEALTH_ROUNDS) {
                let now = unix_now();
                if let Err(error) =
                    crate::crowdsec::expire_admins(self.runner.as_ref(), &self.layout, now).await
                {
                    tracing::warn!(%error, "old administrator addresses stay on the whitelist");
                }
                alerts.extend(self.check_health(unix_now()).await);
                alerts.extend(self.check_updates(unix_now()).await);
                self.check_sites(unix_now()).await;
                self.back_up(unix_now()).await;
                self.rotate_logs(unix_now()).await;
            }
            round = round.wrapping_add(1);
            // The gate is free again: sending may take seconds.
            for alert in &alerts {
                self.notifier.deliver(alert).await;
            }
        }
    }

    async fn check_traffic(&self) {
        if let Err(error) = traffic::enforce(&self.pool, &self.layout, &self.vhosts).await {
            tracing::error!(%error, "monthly site transfer limits could not be applied");
        }
    }

    async fn show(&self, names: &[String]) -> Option<Vec<Unit>> {
        if names.is_empty() {
            return Some(Vec::new());
        }
        let mut args = vec!["show", units::PROPERTIES];
        args.extend(names.iter().map(String::as_str));
        match self.runner.run("systemctl", &args).await {
            Ok(output) if output.success => Some(units::parse(&output.stdout)),
            Ok(output) => {
                tracing::warn!(error = output.stderr, "cannot ask systemd");
                None
            }
            Err(error) => {
                tracing::warn!(%error, "cannot ask systemd");
                None
            }
        }
    }

    async fn systemctl(&self, args: &[&str]) {
        match self.runner.run("systemctl", args).await {
            Ok(output) if output.success => {}
            // `reset-failed` of a unit that never failed says so; harmless.
            Ok(output) => tracing::debug!(?args, error = output.stderr, "systemctl"),
            Err(error) => tracing::warn!(?args, %error, "systemctl could not run"),
        }
    }

    /// Stopping the server must not be fought by starting services again.
    async fn shutting_down(&self) -> bool {
        self.runner
            .run("systemctl", &["is-system-running"])
            .await
            .is_ok_and(|output| output.stdout.trim() == "stopping")
    }

    pub async fn check_services(&mut self, now: u64) -> Vec<Alert> {
        let mut alerts = Vec::new();
        if self.shutting_down().await {
            return alerts;
        }
        let (sites, mut paused) = match (
            panel::list_sites(&self.pool).await,
            paused(&self.pool).await,
        ) {
            (Ok(sites), Ok(paused)) => (sites, paused),
            (Err(error), _) | (_, Err(error)) => {
                tracing::warn!(%error, "watching without the database");
                (Vec::new(), BTreeSet::new())
            }
        };
        let mut names: Vec<String> = units::CRITICAL.iter().map(|&n| n.to_owned()).collect();
        let critical = names.len();
        names.extend(applications(&self.layout, &sites));
        // Watched like the rest: CrowdSec when it is installed, the FTP server
        // while FTP is switched on.
        if self.layout.root.join("usr/bin/cscli").is_file() {
            names.push("crowdsec.service".to_owned());
        }
        if self
            .layout
            .root
            .join("usr/bin/crowdsec-firewall-bouncer")
            .is_file()
        {
            names.push("crowdsec-firewall-bouncer.service".to_owned());
        }
        let ftp_on = config::setting(&self.pool, acpalius_core::ftp::FTP_SETTING)
            .await
            .ok()
            .flatten()
            .as_deref()
            == Some("on");
        if ftp_on && self.layout.root.join("usr/sbin/pure-ftpd").is_file() {
            names.push("pure-ftpd.service".to_owned());
        }
        let Some(found) = self.show(&names).await else {
            return alerts;
        };
        let socket_names: Vec<String> = found
            .iter()
            .flat_map(|unit| unit.sockets.iter().cloned())
            .collect();
        let Some(sockets) = self.show(&socket_names).await else {
            return alerts;
        };

        let mut seen = BTreeSet::new();
        for (index, unit) in found.iter().enumerate() {
            // An alias answers with the name of the unit it stands for.
            if unit.id.is_empty() || !seen.insert(unit.id.clone()) {
                continue;
            }
            let class = units::classify(unit, index < critical);
            let Some(healthy) = units::healthy(unit, class, &sockets) else {
                continue;
            };
            if paused.contains(&unit.id) {
                if !healthy {
                    continue;
                }
                // Someone started it again: watch it again.
                paused.remove(&unit.id);
                if let Err(error) = set_paused(&self.pool, &unit.id, false).await {
                    tracing::warn!(%error, "cannot resume watching");
                }
            }
            // The daemon cannot restart itself; systemd does that.
            let can_restart = class != Class::OnDemand && unit.id != SELF;
            let tracker = self.trackers.entry(unit.id.clone()).or_default();
            let step = tracker.observe(healthy, can_restart, now);
            if step.restart {
                self.restart(unit, class, &sockets).await;
            }
            if let Some(change) = step.change {
                alerts.push(Alert {
                    severity: match change {
                        Change::Down => Severity::Warning,
                        Change::Critical => Severity::Critical,
                        Change::Recovered => Severity::Info,
                    },
                    source: unit.id.clone(),
                    message: match change {
                        Change::Down => format!("{} is down; restarting it", unit.id),
                        Change::Critical if can_restart => format!(
                            "{} is still down after {} restarts: somebody has to look",
                            unit.id,
                            tracker::MAX_ATTEMPTS
                        ),
                        Change::Critical => format!(
                            "{} failed (exit status {}); it is not restarted",
                            unit.id, unit.exit_status
                        ),
                        Change::Recovered => format!("{} is running again", unit.id),
                    },
                    announce: step.announce,
                });
            }
        }
        // Deleted sites are forgotten.
        self.trackers.retain(|name, _| seen.contains(name));
        alerts
    }

    async fn restart(&self, unit: &Unit, class: Class, sockets: &[Unit]) {
        let name = unit.id.as_str();
        // After repeated crashes systemd refuses until told to forget them.
        self.systemctl(&["reset-failed", name]).await;
        if class == Class::SocketActivated {
            // The socket starts the service at the next connection.
            for socket in sockets.iter().filter(|s| unit.sockets.contains(&s.id)) {
                if socket.active != "active" && socket.file_state != "disabled" {
                    self.systemctl(&["reset-failed", &socket.id]).await;
                    self.systemctl(&["restart", "--no-block", &socket.id]).await;
                }
            }
        } else {
            // Not waited for: the next round sees how it went.
            self.systemctl(&["restart", "--no-block", name]).await;
        }
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.layout.root.join(path)).unwrap_or_default()
    }

    async fn failed_units(&self) -> Option<BTreeSet<String>> {
        let args = [
            "list-units",
            "--state=failed",
            "--plain",
            "--no-legend",
            "--no-pager",
        ];
        let output = self.runner.run("systemctl", &args).await.ok()?;
        output.success.then(|| {
            output
                .stdout
                .lines()
                .filter_map(|line| line.split_whitespace().next())
                .filter(|unit| !BOOT_NOISE.contains(unit))
                .map(str::to_owned)
                .collect()
        })
    }

    /// Once a day: the repositories and the panel's releases are asked for news.
    /// People are told when the list changes, once, and choose for themselves.
    pub async fn check_updates(&mut self, now: u64) -> Vec<Alert> {
        if self
            .updates_at
            .is_some_and(|at| now.saturating_sub(at) < 24 * HOUR)
        {
            return Vec::new();
        }
        self.updates_at = Some(now);
        let plain = [("LC_ALL", "C"), ("DEBIAN_FRONTEND", "noninteractive")];
        let refresh = ["-o", "DPkg::Lock::Timeout=60", "update"];
        if let Err(error) = self
            .runner
            .run_with("apt-get", &refresh, &plain, Duration::from_secs(240))
            .await
        {
            tracing::warn!(%error, "the package lists could not be refreshed");
        }
        let mut news: Vec<String> = Vec::new();
        let cli = "/usr/local/sbin/acpalius-cli";
        if let Ok(output) = self.runner.run(cli, &["update", "--check"]).await
            && let Some(release) = crate::dispatch::newer(&output.stdout)
        {
            news.push(format!("ACpalius {release}"));
        }
        let list = self
            .runner
            .run_with(
                "apt",
                &["list", "--upgradable"],
                &plain,
                Duration::from_secs(60),
            )
            .await;
        if let Ok(list) = list {
            let mut counts: std::collections::BTreeMap<&str, usize> =
                std::collections::BTreeMap::new();
            for (component, _) in acpalius_core::packages::upgrades(&list.stdout) {
                *counts.entry(component.label()).or_default() += 1;
            }
            news.extend(
                counts
                    .into_iter()
                    .map(|(name, count)| format!("{name} ({count})")),
            );
        }
        let message = if news.is_empty() {
            String::new()
        } else {
            format!(
                "Updates are available: {}. Open Tools, Updates to look at them; nothing is installed unless you ask.",
                news.join(", ")
            )
        };
        let before = config::setting(&self.pool, UPDATES_TOLD)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        if message == before {
            return Vec::new();
        }
        if let Err(error) = config::set_setting(&self.pool, UPDATES_TOLD, &message).await {
            tracing::warn!(%error, "cannot keep what was told about updates");
        }
        if message.is_empty() {
            return Vec::new();
        }
        vec![Alert {
            severity: Severity::Info,
            source: "updates".into(),
            message,
            announce: true,
        }]
    }

    pub async fn check_health(&mut self, now: u64) -> Vec<Alert> {
        let (total, used) = system::disk_space(&self.layout.root);
        let load = parse::loadavg(&self.read("proc/loadavg"));
        let memory = parse::meminfo(&self.read("proc/meminfo"));
        let pct = disk::used_pct(total, used);
        let failed = self.failed_units().await;
        tracing::info!(
            disk_pct = pct,
            load = f64::from(load[0]),
            memory_pct = f64::from(memory.used_pct()),
            failed_units = failed.as_ref().map_or(0, BTreeSet::len),
            "health"
        );
        let mut alerts = self.judge_disk(pct, now).await;
        alerts.extend(self.check_integrity());
        if let Some(failed) = failed {
            let new: Vec<&str> = failed
                .difference(&self.failed)
                .map(String::as_str)
                .collect();
            if !new.is_empty() {
                let mut message = format!("{} failed unit(s): {}", failed.len(), new.join(", "));
                // Why, from the journal: the Events page shows it under the line.
                for unit in &new {
                    let tail = self
                        .runner
                        .run(
                            "journalctl",
                            &["-u", unit, "-n", "15", "--no-pager", "-o", "cat"],
                        )
                        .await;
                    if let Ok(done) = tail {
                        message.push_str(&format!("\n\n{unit}:\n{}", done.stdout.trim()));
                    }
                }
                alerts.push(Alert {
                    severity: Severity::Warning,
                    source: "systemd".into(),
                    message,
                    announce: true,
                });
            }
            self.failed = failed;
        }
        if !self.quota_told
            && !cage::quotas_active(&self.layout)
            && panel::list_sites(&self.pool)
                .await
                .is_ok_and(|sites| !sites.is_empty())
        {
            self.quota_told = true;
            // Said once, not again after every restart.
            let told = config::setting(&self.pool, QUOTA_TOLD).await;
            if !matches!(told, Ok(Some(_))) {
                if let Err(error) = config::set_setting(&self.pool, QUOTA_TOLD, "1").await {
                    tracing::warn!(%error, "cannot remember the disk quota warning");
                }
                alerts.push(Alert {
                    severity: Severity::Warning,
                    source: "disk".into(),
                    message: "site disk limits are not enforced: add usrquota to the /home line \
                              of /etc/fstab (the / line if there is no /home) and reboot"
                        .into(),
                    announce: true,
                });
            }
        }
        alerts
    }

    /// The first look on a server accepts what is there.
    fn check_integrity(&mut self) -> Option<Alert> {
        let root = &self.layout.root;
        let Some(changed) = integrity::changed(root) else {
            if let Err(error) = integrity::accept(root) {
                tracing::warn!(%error, "cannot keep the digests of the system files");
            }
            return None;
        };
        if changed == self.integrity {
            return None;
        }
        self.integrity.clone_from(&changed);
        (!changed.is_empty()).then(|| Alert {
            severity: Severity::Critical,
            source: "integrity".into(),
            message: format!(
                "system files changed: {}. If that was you, run: acpalius-cli integrity accept",
                changed.join(", ")
            ),
            announce: true,
        })
    }

    async fn judge_disk(&mut self, pct: u64, now: u64) -> Vec<Alert> {
        let level = disk::level(pct);
        let mut alerts = Vec::new();
        if level != self.disk {
            let emergency = level == Level::Emergency;
            if let Err(error) = config::set_setting(
                &self.pool,
                EMERGENCY_SETTING,
                if emergency { "1" } else { "" },
            )
            .await
            {
                tracing::warn!(%error, "cannot note the disk state");
            }
            self.disk = level;
        }
        // Two thresholds, each announced on its own cooldown.
        let steps = [
            (
                self.disk_full.observe(level < Level::Emergency, false, now),
                Severity::Critical,
                format!(
                    "the disk is {pct}% full: old temporary files and logs are removed, backups pause"
                ),
            ),
            (
                self.disk_warned.observe(level < Level::Warning, false, now),
                Severity::Warning,
                format!("the disk is {pct}% full"),
            ),
        ];
        let mut told_recovery = false;
        for (step, severity, full) in steps {
            let Some(change) = step.change else { continue };
            let recovered = change == Change::Recovered;
            // Falling below both thresholds at once is one piece of news.
            let repeated = recovered && std::mem::replace(&mut told_recovery, step.announce);
            alerts.push(Alert {
                severity: if recovered { Severity::Info } else { severity },
                source: "disk".into(),
                message: if recovered {
                    format!("the disk is down to {pct}%")
                } else {
                    full
                },
                // In an emergency the warning would say the same twice.
                announce: step.announce
                    && !repeated
                    && !(severity == Severity::Warning && level == Level::Emergency),
            });
        }
        let cleanup_due = self
            .cleaned_at
            .is_none_or(|at| now.saturating_sub(at) >= HOUR);
        if level == Level::Emergency && cleanup_due {
            self.cleaned_at = Some(now);
            self.clean().await;
        }
        alerts
    }

    /// Inside a site's directories everything is done as the site's user; the
    /// logs OpenResty writes sit where only root can, and are removed directly.
    async fn clean(&self) {
        let Ok(sites) = panel::list_sites(&self.pool).await else {
            return;
        };
        // A site that was never set up may carry somebody else's name.
        let set_up = sites
            .into_iter()
            .filter(|site| matches!(site.status, SiteStatus::Active | SiteStatus::Suspended));
        for site in set_up {
            let user = site.site_user.as_str();
            let dir = self.layout.site_dir(&site.site_user);
            let (tmp, logs) = (format!("{dir}/tmp"), format!("{dir}/logs"));
            // `-type f` leaves links and sockets; `-xdev` stays on this disk.
            let old_tmp = [
                "-u",
                user,
                "--",
                "find",
                &tmp,
                "-xdev",
                "-mindepth",
                "1",
                "-type",
                "f",
                "-mmin",
                "+1440",
                "-delete",
            ];
            let old_logs = [
                "-u",
                user,
                "--",
                "find",
                &logs,
                "-xdev",
                "-mindepth",
                "1",
                "-type",
                "f",
                "-name",
                "*.gz",
                "-mtime",
                "+7",
                "-delete",
            ];
            for args in [old_tmp.as_slice(), old_logs.as_slice()] {
                if let Err(error) = self.runner.run("runuser", args).await {
                    tracing::warn!(site_id = %site.id, %error, "cleanup failed");
                }
            }
            let web_logs = PathBuf::from(self.layout.web_log_dir(site.id));
            match disk::remove_old_logs(&web_logs, SystemTime::now()) {
                Ok(count) => tracing::info!(site_id = %site.id, count, "old web logs removed"),
                Err(error) => tracing::debug!(site_id = %site.id, %error, "no web logs to remove"),
            }
        }
    }

    /// Looks once in every clock hour; `logrotate` rotates what is due, by
    /// day or by size.
    async fn rotate_logs(&mut self, now: u64) {
        let hour = now / HOUR;
        if self.rotated.is_some_and(|last| last >= hour) {
            return;
        }
        self.rotated = Some(hour);
        let sites = match panel::list_sites(&self.pool).await {
            Ok(sites) => sites,
            Err(error) => {
                tracing::warn!(%error, "PHP logs not rotated: cannot list the sites");
                return;
            }
        };
        if let Err(error) = logs::rotate(self.runner.as_ref(), &self.layout, &sites).await {
            tracing::warn!(%error, "PHP logs not rotated");
        }
    }

    /// Once in every clock hour, and at the start if there is no copy yet.
    /// Not while the disk is nearly full.
    async fn back_up(&mut self, now: u64) {
        let hour = now / HOUR;
        let missing = !self.backup_dir.join(backup::FILE).exists();
        let due = self.backed_up.is_some_and(|last| hour > last);
        if self.backed_up.is_none() && !missing {
            self.backed_up = Some(hour);
            return;
        }
        if self.disk == Level::Emergency || !(due || missing) {
            return;
        }
        match backup::take(&self.pool, &self.backup_dir).await {
            Ok(()) => self.backed_up = Some(hour),
            Err(error) => tracing::error!(%error, "state.db could not be backed up"),
        }
    }
}

#[cfg(test)]
mod tests;
