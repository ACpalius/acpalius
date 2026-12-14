//! The per-site cage: Linux account, directories, PHP-FPM pool and a hardened
//! systemd unit.

use std::fs;
use std::sync::Arc;

use acpalius_core::models::{RuntimeMode, Site};
use acpalius_core::validation::SiteId;
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::{Committed, StagedFile, remove_if_exists};
use crate::layout::Layout;
use crate::system::CommandRunner;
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

pub fn render_pool(layout: &Layout, site: &Site) -> Result<String, ApplyError> {
    require_fpm(site)?;
    // Roughly 64 MB per worker, kept below the unit's TasksMax=64.
    let max_children = (site.limits.memory_limit_mb() / 64).clamp(2, 48);
    Ok(PoolTemplate {
        user: &site.id.user_name(),
        web_user: &layout.web_user,
        site_dir: &layout.site_dir(site.id),
        fpm_socket: &layout.fpm_socket(site.id),
        max_children,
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
    pub async fn apply(&self, site: &Site) -> Result<(), ApplyError> {
        let pool_text = render_pool(&self.layout, site)?;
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

        let had_service = self.layout.unit_dir.join(&unit).try_exists()?;
        let pool = staged_pool.commit()?;
        let committed_unit = match staged_unit.commit() {
            Ok(committed) => committed,
            Err(error) => {
                pool.rollback()?;
                return Err(error.into());
            }
        };
        self.start(&unit, had_service, [pool, committed_unit]).await
    }

    /// Stops the service and removes the unit, pool, directories and account.
    /// Safe to repeat after a failure.
    pub async fn remove(&self, id: SiteId) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let user = id.user_name();
        let unit = unit_name(id);
        let unit_path = self.layout.unit_dir.join(&unit);
        if unit_path.try_exists()? {
            self.required(&["disable", "--now", &unit]).await?;
        }
        for path in [unit_path, self.layout.pool_dir.join(format!("{user}.conf"))] {
            let mut backup = path.clone().into_os_string();
            backup.push(".bak");
            remove_if_exists(&path)?;
            remove_if_exists(backup.as_ref())?;
        }
        self.required(&["daemon-reload"]).await?;
        self.best_effort(&["reset-failed", &unit]).await;
        account::remove(self.runner.as_ref(), &self.layout, id).await
    }

    async fn required(&self, args: &[&str]) -> Result<(), ApplyError> {
        self.systemctl(args)
            .await
            .map_err(|output| ApplyError::CommandFailed {
                tool: "systemctl".into(),
                output,
            })
    }

    async fn start(
        &self,
        unit: &str,
        had_service: bool,
        committed: [Committed; 2],
    ) -> Result<(), ApplyError> {
        let Err(reason) = self.enable_and_restart(unit).await else {
            return Ok(());
        };
        // `disable` needs the unit file, so it goes before the rollback.
        if !had_service {
            self.best_effort(&["disable", unit]).await;
        }
        for file in committed {
            file.rollback()?;
        }
        self.best_effort(&["daemon-reload"]).await;
        if had_service {
            self.best_effort(&["restart", unit]).await;
        }
        Err(ApplyError::Activation(reason))
    }

    async fn enable_and_restart(&self, unit: &str) -> Result<(), String> {
        self.systemctl(&["daemon-reload"]).await?;
        self.systemctl(&["enable", unit]).await?;
        // Clears the start limit, which repeated applies would otherwise hit.
        // Fails harmlessly for a unit that was never started.
        self.best_effort(&["reset-failed", unit]).await;
        self.systemctl(&["restart", unit]).await
    }

    async fn systemctl(&self, args: &[&str]) -> Result<(), String> {
        match self.runner.run("systemctl", args).await {
            Ok(output) if output.success => Ok(()),
            Ok(output) => Err(output.stderr),
            Err(error) => Err(error.to_string()),
        }
    }

    /// For cleanup and optional steps, where the first error matters more.
    async fn best_effort(&self, args: &[&str]) {
        if let Err(error) = self.systemctl(args).await {
            tracing::debug!(?args, %error, "systemctl failed, continuing");
        }
    }
}

#[cfg(test)]
mod tests;
