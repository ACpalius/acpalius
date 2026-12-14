//! The per-site cage: Linux account, directories, PHP-FPM pool and a hardened
//! systemd unit.

use std::fs;
use std::sync::Arc;

use acpalius_core::models::{RuntimeMode, Site};
use acpalius_core::php::{PhpSettings, PhpValues};
use acpalius_core::validation::SiteId;
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::systemd;
use crate::webserver::{ApplyError, check};

mod account;

#[derive(Template)]
#[template(path = "systemd/php-fpm-site.service", escape = "none")]
struct UnitTemplate<'a> {
    user: &'a str,
    php_version: &'a str,
    pool_file: &'a str,
    site_dir: &'a str,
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

pub fn unit_name(id: SiteId) -> String {
    format!("acpalius-fpm-{}.service", id.user_name())
}

fn pool_file(layout: &Layout, id: SiteId) -> String {
    format!("{}/{}.conf", layout.pool_dir.display(), id.user_name())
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
        user: &site.id.user_name(),
        php_version: site.php_version.as_str(),
        pool_file: &pool_file(layout, site.id),
        site_dir: &layout.site_dir(site.id),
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
        user: &site.id.user_name(),
        web_user: &layout.web_user,
        site_dir: &layout.site_dir(site.id),
        fpm_socket: &layout.fpm_socket(site.id),
        max_children,
        php: php.values(),
        directives: php.directives().pairs(),
    }
    .render()?)
}

pub struct CageProvisioner<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    lock: Mutex<()>,
}

impl<R: CommandRunner> CageProvisioner<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(()),
        }
    }

    /// Ensures account and directories, installs pool and unit, then enables
    /// and restarts the service. A failure restores the previous files.
    pub async fn apply(&self, site: &Site, php: &PhpSettings) -> Result<(), ApplyError> {
        let pool_text = render_pool(&self.layout, site, php)?;
        let unit_text = render_unit(&self.layout, site)?;
        let _guard = self.lock.lock().await;
        account::ensure(self.runner.as_ref(), &self.layout, site).await?;

        let user = site.id.user_name();
        let unit = unit_name(site.id);
        // `systemd-analyze` insists on the real unit name, so the unit is
        // staged in a subdirectory, which systemd does not load units from.
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        fs::create_dir_all(&self.layout.pool_dir)?;

        let staged_pool = StagedFile::write(
            self.layout.pool_dir.join(format!("{user}.conf")),
            self.layout.pool_dir.join(format!("{user}.conf.tmp")),
            &pool_text,
        )?;
        let pool_path = staged_pool.path().display().to_string();
        // As the site user: `-t` opens the error log inside a directory that
        // user controls, which root must not do.
        let fpm = format!("/usr/sbin/php-fpm{}", site.php_version.as_str());
        check(
            self.runner.as_ref(),
            "runuser",
            &["-u", &user, "--", &fpm, "-t", "--fpm-config", &pool_path],
        )
        .await?;

        let staged_unit = StagedFile::write(
            self.layout.unit_dir.join(&unit),
            stage_dir.join(&unit),
            &unit_text,
        )?;
        let unit_path = staged_unit.path().display().to_string();
        check(
            self.runner.as_ref(),
            "systemd-analyze",
            &["verify", "--recursive-errors=no", &unit_path],
        )
        .await?;

        systemd::install(
            self.runner.as_ref(),
            &self.layout,
            &unit,
            staged_pool,
            staged_unit,
        )
        .await
    }

    /// Stops the service and removes the unit, pool, directories and account.
    /// Safe to repeat after a failure.
    pub async fn remove(&self, id: SiteId) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let user = id.user_name();
        let unit = unit_name(id);
        let pool_file = self.layout.pool_dir.join(format!("{user}.conf"));
        systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &pool_file).await?;
        account::remove(self.runner.as_ref(), &self.layout, id).await
    }
}

#[cfg(test)]
mod tests;
