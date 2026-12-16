//! The per-site cage: Linux account, directories, PHP-FPM pool and a hardened
//! systemd unit.

use sqlx::sqlite::SqlitePool;
use std::fs;
use std::sync::Arc;

use acpalius_core::models::{RuntimeMode, Site};
use acpalius_core::php::{PhpSettings, PhpValues};
use acpalius_core::validation::{SiteId, SiteUser};
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::systemd;
use crate::webserver::{ApplyError, check};

mod account;
mod ids;

#[derive(Template)]
#[template(path = "systemd/php-fpm-site.service", escape = "none")]
struct UnitTemplate<'a> {
    user: &'a str,
    php_version: &'a str,
    pool_file: &'a str,
    site_dir: &'a str,
    memory_high_mb: u32,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
}

#[derive(Template)]
#[template(path = "php/fpm-pool.conf", escape = "none")]
struct PoolTemplate<'a> {
    user: &'a str,
    web_user: &'a str,
    site_dir: &'a str,
    fpm_socket: &'a str,
    max_children: u32,
    php: PhpValues,
    directives: &'a [(String, String)],
}

/// Where the kernel starts to reclaim from a cage, before its hard limit.
pub fn memory_high(limit_mb: u32) -> u32 {
    limit_mb - limit_mb / 10
}

pub fn unit_name(user: &SiteUser) -> String {
    format!("acpalius-fpm-{}.service", user.as_str())
}

fn pool_file(layout: &Layout, user: &SiteUser) -> String {
    format!("{}/{}.conf", layout.pool_dir.display(), user.as_str())
}

fn quota_marker(layout: &Layout, user: &SiteUser) -> std::path::PathBuf {
    layout.quota_dir.join(user.as_str())
}

/// Whether the filesystem that holds the sites enforces user quotas.
pub fn quotas_active(layout: &Layout) -> bool {
    let mounts = fs::read_to_string(layout.root.join("proc/mounts")).unwrap_or_default();
    let sites = std::path::Path::new(&layout.sites_root);
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (point, options) = (fields.nth(1)?, fields.nth(1)?);
            sites.starts_with(point).then_some((point.len(), options))
        })
        // The mount nearest to the sites; of two on one point, the later one.
        .max_by_key(|(length, _)| *length)
        .is_some_and(|(_, options)| {
            options.split(',').any(|option| {
                matches!(option, "usrquota" | "uquota") || option.starts_with("usrjquota=")
            })
        })
}

fn require_fpm(site: &Site) -> Result<(), ApplyError> {
    match site.runtime_mode {
        RuntimeMode::Fpm => Ok(()),
        RuntimeMode::FrankenPhp => Err(ApplyError::Unsupported("the FrankenPHP runtime")),
    }
}

pub fn render_unit(layout: &Layout, site: &Site) -> Result<String, ApplyError> {
    require_fpm(site)?;
    Ok(UnitTemplate {
        user: site.site_user.as_str(),
        php_version: site.php_version.as_str(),
        pool_file: &pool_file(layout, &site.site_user),
        site_dir: &layout.site_dir(&site.site_user),
        memory_high_mb: crate::cage::memory_high(site.limits.memory_limit_mb()),
        memory_limit_mb: site.limits.memory_limit_mb(),
        cpu_quota_pct: site.limits.cpu_quota_pct(),
    }
    .render()?)
}

pub fn render_pool(layout: &Layout, site: &Site, php: &PhpSettings) -> Result<String, ApplyError> {
    require_fpm(site)?;
    // Roughly 64 MB per worker, kept below the unit's TasksMax=64.
    let max_children = (site.limits.memory_limit_mb() / 64).clamp(2, 48);
    Ok(PoolTemplate {
        user: site.site_user.as_str(),
        web_user: &layout.web_user,
        site_dir: &layout.site_dir(&site.site_user),
        fpm_socket: &layout.fpm_socket(&site.site_user),
        max_children,
        php: php.values(),
        directives: php.directives().pairs(),
    }
    .render()?)
}

pub struct CageProvisioner<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    /// Where the numbers of new accounts are counted.
    pool: SqlitePool,
    lock: Mutex<()>,
}

impl<R: CommandRunner> CageProvisioner<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>, pool: SqlitePool) -> Self {
        Self {
            layout,
            runner,
            pool,
            lock: Mutex::new(()),
        }
    }

    /// Whether the installed pool and unit are what would be written now.
    pub fn is_current(&self, site: &Site, php: &PhpSettings) -> Result<bool, ApplyError> {
        let same = |path: std::path::PathBuf, text: String| {
            fs::read_to_string(path).is_ok_and(|found| found == text)
        };
        let user = site.site_user.as_str();
        Ok(same(
            self.layout.pool_dir.join(format!("{user}.conf")),
            render_pool(&self.layout, site, php)?,
        ) && same(
            self.layout.unit_dir.join(unit_name(&site.site_user)),
            render_unit(&self.layout, site)?,
        ) && same(
            quota_marker(&self.layout, &site.site_user),
            format!("{}\n", site.limits.disk_limit_gb()),
        ))
    }

    /// Ensures account and directories, installs pool and unit, then enables
    /// and restarts the service. A failure restores the previous files.
    pub async fn apply(&self, site: &Site, php: &PhpSettings) -> Result<(), ApplyError> {
        // A static site and a proxy run no PHP: they get an account and a
        // folder, and no pool or service.
        let php_text = if site.kind.runs_php() {
            Some((
                render_pool(&self.layout, site, php)?,
                render_unit(&self.layout, site)?,
            ))
        } else {
            None
        };
        let _guard = self.lock.lock().await;
        account::ensure(self.runner.as_ref(), &self.layout, &self.pool, site).await?;

        let user = site.site_user.as_str();
        let unit = unit_name(&site.site_user);
        let staged = match &php_text {
            Some((pool_text, unit_text)) => {
                Some(self.stage_php(site, &unit, pool_text, unit_text).await?)
            }
            None => None,
        };

        let blocks = (u64::from(site.limits.disk_limit_gb()) * 1_048_576).to_string();
        if quotas_active(&self.layout) {
            check(
                self.runner.as_ref(),
                "setquota",
                &[
                    "-u",
                    user,
                    &blocks,
                    &blocks,
                    "0",
                    "0",
                    &self.layout.sites_root,
                ],
            )
            .await?;
        } else {
            // The watchdog tells the administrator.
            tracing::warn!(site_id = %site.id, "no user quotas; the disk limit is not enforced");
        }
        fs::create_dir_all(&self.layout.quota_dir)?;
        let marker = quota_marker(&self.layout, &site.site_user);
        let mut marker_tmp = marker.clone().into_os_string();
        marker_tmp.push(".tmp");
        StagedFile::write(
            marker,
            marker_tmp.into(),
            &format!("{}\n", site.limits.disk_limit_gb()),
        )?
        .commit()?
        .discard()?;

        match staged {
            Some((staged_pool, staged_unit)) => {
                systemd::install(
                    self.runner.as_ref(),
                    &self.layout,
                    &unit,
                    staged_pool,
                    staged_unit,
                )
                .await
            }
            None => Ok(()),
        }
    }

    /// The pool and the unit, written aside and tested, ready to be committed.
    async fn stage_php(
        &self,
        site: &Site,
        unit: &str,
        pool_text: &str,
        unit_text: &str,
    ) -> Result<(StagedFile, StagedFile), ApplyError> {
        let user = site.site_user.as_str();
        // `systemd-analyze` insists on the real unit name, so the unit is
        // staged in a subdirectory, which systemd does not load units from.
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        fs::create_dir_all(&self.layout.pool_dir)?;

        let staged_pool = StagedFile::write(
            self.layout.pool_dir.join(format!("{user}.conf")),
            self.layout.pool_dir.join(format!("{user}.conf.tmp")),
            pool_text,
        )?;
        let pool_path = staged_pool.path().display().to_string();
        // As the site user: `-t` opens the error log inside a directory that
        // user controls, which root must not do.
        let fpm = format!("/usr/sbin/php-fpm{}", site.php_version.as_str());
        check(
            self.runner.as_ref(),
            "runuser",
            &["-u", user, "--", &fpm, "-t", "--fpm-config", &pool_path],
        )
        .await?;

        let staged_unit = StagedFile::write(
            self.layout.unit_dir.join(unit),
            stage_dir.join(unit),
            unit_text,
        )?;
        let unit_path = staged_unit.path().display().to_string();
        check(
            self.runner.as_ref(),
            "systemd-analyze",
            &["verify", "--recursive-errors=no", &unit_path],
        )
        .await?;
        Ok((staged_pool, staged_unit))
    }

    /// Stops the service and removes the unit, pool, directories and account.
    /// Safe to repeat after a failure.
    pub async fn remove(&self, _id: SiteId, site_user: &SiteUser) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let user = site_user.as_str();
        let unit = unit_name(site_user);
        let marker = quota_marker(&self.layout, site_user);
        if marker.try_exists()? {
            if quotas_active(&self.layout) {
                check(
                    self.runner.as_ref(),
                    "setquota",
                    &["-u", user, "0", "0", "0", "0", &self.layout.sites_root],
                )
                .await?;
            }
            crate::atomic::remove_if_exists(&marker)?;
        }
        let pool_file = self.layout.pool_dir.join(format!("{user}.conf"));
        systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &pool_file).await?;
        account::remove(self.runner.as_ref(), &self.layout, _id, site_user).await
    }
}

#[cfg(test)]
mod tests;
