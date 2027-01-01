//! How well the server is set up: the few things that make it safe to leave
//! running, each with the page that does it. The same list feeds the score on
//! the dashboard, the first-run dialog and Tools → Server health. A check is
//! done or not; the score is the share that is done, so it reads 100% only
//! when every one is.

use acpalius_core::acme::ACME_STAGING_SETTING;
use acpalius_core::admin::{
    Channel, DB_MANAGER_SETTING, FIREWALL_SETTING, PANEL_DOMAIN_SETTING, ROOT_LOGIN_SETTING,
};
use acpalius_core::db::accounts::Account;
use acpalius_core::db::{self, DbError, SqlitePool, backup, config};
use acpalius_core::ftp::{FTP_SETTING, FTP_TLS_SETTING};
use acpalius_core::metrics::SystemInfo;
use acpalius_core::models::{Role, Site, SiteStatus};

use crate::i18n::Texts;

/// Set once the person asked not to see the first-run dialog again.
pub(crate) const WIZARD_SETTING: &str = "setup_wizard";
/// Written by the daemon when the disk limits of the sites cannot be enforced.
const QUOTA_TOLD: &str = "disk_quota_told";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Area {
    Security,
    Backups,
    Alerts,
    Sites,
    Updates,
    Server,
}

impl Area {
    pub(crate) fn label(self, t: &Texts) -> &'static str {
        match self {
            Self::Security => t.health_area_security,
            Self::Backups => t.health_area_backups,
            Self::Alerts => t.health_area_alerts,
            Self::Sites => t.health_area_sites,
            Self::Updates => t.health_area_updates,
            Self::Server => t.health_area_server,
        }
    }
}

pub(crate) struct Check {
    /// What the page can do about it by itself, if anything: `swap` or `quota`.
    pub fix: Option<&'static str>,
    pub area: &'static str,
    /// What to do, or what is fine.
    pub text: &'static str,
    pub href: &'static str,
    pub done: bool,
}

pub(crate) struct Health {
    pub checks: Vec<Check>,
}

impl Health {
    /// The share of checks that are done, as a whole percentage.
    pub fn score(&self) -> u8 {
        if self.checks.is_empty() {
            return 100;
        }
        let done = self.checks.iter().filter(|check| check.done).count();
        (done * 100 / self.checks.len()) as u8
    }

    pub fn passed(&self) -> usize {
        self.checks.iter().filter(|check| check.done).count()
    }

    pub fn open(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|check| !check.done)
    }

    pub fn tone(&self) -> &'static str {
        match self.score() {
            100 => "ok",
            70..=99 => "warn",
            _ => "danger",
        }
    }
}

async fn is_set(pool: &SqlitePool, name: &str) -> Result<bool, DbError> {
    Ok(config::setting(pool, name)
        .await?
        .is_some_and(|value| !value.is_empty()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn check(
    pool: &SqlitePool,
    t: &'static Texts,
    me: &str,
    accounts: &[Account],
    sites: &[Site],
    newer_release: bool,
    machine: Option<&SystemInfo>,
    packages: Option<&acpalius_core::packages::PackageReport>,
) -> Result<Health, DbError> {
    let mut checks = Vec::new();
    let mut add = |area: Area, done: bool, text: &'static str, href: &'static str| {
        // Two of the checks have a button of their own.
        let fix = if text == t.health_swap {
            Some("swap")
        } else if text == t.health_quotas {
            Some("quota")
        } else {
            None
        };
        checks.push(Check {
            fix,
            area: area.label(t),
            text,
            href,
            done,
        });
    };
    let two_factor = accounts
        .iter()
        .any(|account| account.username.as_str() == me && account.two_factor);
    add(
        Area::Security,
        two_factor,
        t.advice_two_factor,
        "/admin/security/two-factor",
    );
    let unguarded = accounts
        .iter()
        .filter(|account| account.role == Role::Admin && !account.two_factor)
        .count();
    if accounts.iter().filter(|a| a.role == Role::Admin).count() > 1 {
        add(
            Area::Security,
            unguarded == 0,
            t.health_admins_two_factor,
            "/admin/users",
        );
    }
    let panel_domain = is_set(pool, PANEL_DOMAIN_SETTING).await?;
    add(
        Area::Security,
        panel_domain,
        t.advice_panel_domain,
        "/admin/settings",
    );
    if config::setting(pool, DB_MANAGER_SETTING).await?.as_deref() == Some("on") {
        add(
            Area::Security,
            panel_domain,
            t.health_db_manager,
            "/admin/settings",
        );
    }
    add(
        Area::Security,
        acpalius_core::db::malware::schedule(pool).await?.enabled,
        t.health_malware,
        "/admin/security/malware",
    );
    add(
        Area::Security,
        config::setting(pool, FIREWALL_SETTING).await?.as_deref() == Some("1"),
        t.advice_firewall,
        "/admin/security/firewall",
    );
    add(
        Area::Security,
        config::setting(pool, ROOT_LOGIN_SETTING).await?.as_deref() != Some("on"),
        t.health_root_login,
        "/admin/security",
    );
    if config::setting(pool, FTP_SETTING).await?.as_deref() == Some("on") {
        let plain = config::setting(pool, FTP_TLS_SETTING).await?.as_deref() == Some("off");
        add(
            Area::Security,
            !plain,
            t.health_ftp_plain,
            "/admin/settings",
        );
    }
    add(
        Area::Security,
        config::setting(pool, ACME_STAGING_SETTING)
            .await?
            .as_deref()
            != Some("1"),
        t.health_acme_staging,
        "/admin/settings",
    );
    let mut notified = false;
    for channel in Channel::ALL {
        notified |= is_set(pool, channel.setting()).await?;
    }
    add(Area::Alerts, notified, t.advice_notify, "/admin/settings");
    add(
        Area::Updates,
        !newer_release,
        t.health_panel_update,
        "/admin/updates",
    );
    add(
        Area::Security,
        !acpalius_core::db::malware::last_nightly_failed(pool).await?,
        t.health_scan_failed,
        "/admin/security/malware",
    );
    if let Some(report) = packages {
        use acpalius_core::packages::Component;
        let waiting = |php: bool| {
            report
                .components
                .iter()
                .filter(|state| (state.component == Component::Php) == php)
                .any(|state| !state.upgrades.is_empty())
        };
        add(
            Area::Updates,
            !report.reboot_required,
            t.health_reboot,
            "/admin/instance",
        );
        add(
            Area::Updates,
            !waiting(true),
            t.health_php_updates,
            "/admin/updates?tab=packages",
        );
        add(
            Area::Updates,
            !waiting(false),
            t.health_package_updates,
            "/admin/updates?tab=packages",
        );
    }
    add(
        Area::Sites,
        !sites.is_empty(),
        t.advice_first_site,
        "/sites",
    );
    if !sites.is_empty() {
        let scheduled = backup::scheduled(pool).await?.len();
        add(
            Area::Backups,
            scheduled >= sites.len(),
            t.advice_backups,
            "/admin/backups",
        );
        let settings = backup::settings(pool).await?;
        add(
            Area::Backups,
            settings.s3.is_some() || settings.r2.is_some(),
            t.advice_offsite,
            "/admin/backups",
        );
        let mut uncovered = false;
        for site in sites.iter().filter(|s| s.status == SiteStatus::Active) {
            uncovered |= db::certificates::installed(pool, site.id).await?.is_none();
        }
        add(Area::Sites, !uncovered, t.health_no_https, "/sites");
        let old_php = sites
            .iter()
            .any(|site| site.kind.runs_php() && !site.php_version.supported());
        add(Area::Sites, !old_php, t.health_old_php, "/sites");
        add(
            Area::Sites,
            !is_set(pool, QUOTA_TOLD).await?,
            t.health_quotas,
            "/admin/events",
        );
    }
    if let Some(info) = machine {
        let name = info.hostname.trim();
        add(
            Area::Server,
            name.contains('.') && !name.eq_ignore_ascii_case("localhost"),
            t.health_hostname,
            "/admin/settings",
        );
        let full = info.disk_total_mb > 0 && info.disk_used_mb * 100 / info.disk_total_mb >= 90;
        add(Area::Server, !full, t.health_disk_full, "/admin/tools");
        add(
            Area::Server,
            info.swap_mb > 0,
            t.health_swap,
            "/admin/instance",
        );
    }
    // What is left to do comes first; the order within each part is kept.
    checks.sort_by_key(|check| check.done);
    Ok(Health { checks })
}

/// Whether the daemon found that the disk limits of the sites cannot be enforced.
pub(crate) async fn quota_not_enforced(pool: &SqlitePool) -> Result<bool, DbError> {
    is_set(pool, QUOTA_TOLD).await
}

/// What the system packages wait for, asked of the daemon; `None` when it does
/// not answer soon, so a slow answer never holds a page up.
pub(crate) async fn package_report(
    state: &crate::state::AppState,
) -> Option<acpalius_core::packages::PackageReport> {
    use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
    use acpalius_core::packages::PackageAction;
    let request = DaemonRequest::Packages {
        action: PackageAction::Status,
    };
    match crate::ipc_client::request(
        &state.daemon_socket,
        request,
        std::time::Duration::from_secs(4),
    )
    .await
    {
        Some(DaemonResponse::Packages { report }) => Some(report),
        _ => None,
    }
}
