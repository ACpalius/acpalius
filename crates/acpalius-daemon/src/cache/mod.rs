//! A Redis server per site: its own user, config, socket and cgroup. There is
//! no TCP port and no shared instance.

use std::fs;
use std::sync::{Arc, PoisonError, RwLock};

use acpalius_core::models::{RedisMemory, Site};
use acpalius_core::service_settings::RedisSettings;
use acpalius_core::tweaks::{Place, Service};
use acpalius_core::validation::SiteUser;
use askama::Template;
use tokio::sync::Mutex;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::systemd;
use crate::webserver::{ApplyError, check};

#[derive(Template)]
#[template(path = "redis/redis-site.conf", escape = "none")]
struct ConfigTemplate<'a> {
    user: &'a str,
    socket: &'a str,
    memory_mb: u32,
    settings: &'a RedisSettings,
    tweak_lines: Vec<String>,
}

#[derive(Template)]
#[template(path = "systemd/redis-site.service", escape = "none")]
struct UnitTemplate<'a> {
    user: &'a str,
    config_file: &'a str,
    memory_high_mb: u32,
    memory_max_mb: u32,
    cpu_quota_pct: u32,
}

pub fn unit_name(site_user: &SiteUser) -> String {
    format!("acpalius-redis-{}.service", site_user.as_str())
}

pub fn render_config(
    site: &Site,
    memory: RedisMemory,
    settings: &RedisSettings,
) -> Result<String, ApplyError> {
    Ok(ConfigTemplate {
        user: site.site_user.as_str(),
        socket: &site.id.redis_socket(&site.site_user),
        memory_mb: memory.get(),
        settings,
        tweak_lines: settings.tweaks().lines(Service::Redis, Place::Anywhere),
    }
    .render()?)
}

pub fn render_unit(
    layout: &Layout,
    site: &Site,
    memory: RedisMemory,
) -> Result<String, ApplyError> {
    let config = layout
        .redis_dir
        .join(format!("{}.conf", site.site_user.as_str()));
    // `maxmemory` bounds the data only; the server needs room of its own.
    let memory_max_mb = memory.get() * 3 / 2 + 32;
    Ok(UnitTemplate {
        user: site.site_user.as_str(),
        config_file: &config.display().to_string(),
        memory_high_mb: crate::cage::memory_high(memory_max_mb),
        memory_max_mb,
        cpu_quota_pct: site.limits.cpu_quota_pct(),
    }
    .render()?)
}

pub struct RedisProvisioner<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    lock: Mutex<()>,
    /// What every site's config is written with.
    settings: RwLock<RedisSettings>,
}

impl<R: CommandRunner> RedisProvisioner<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(()),
            settings: RwLock::new(RedisSettings::default()),
        }
    }

    pub fn settings(&self) -> RedisSettings {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// What the next [`apply`](Self::apply) writes; nothing is written now.
    pub fn use_settings(&self, settings: RedisSettings) {
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = settings;
    }

    /// Whether the installed config and unit are what would be written now.
    pub fn is_current(&self, site: &Site, memory: RedisMemory) -> Result<bool, ApplyError> {
        let same = |path: std::path::PathBuf, text: String| {
            fs::read_to_string(path).is_ok_and(|found| found == text)
        };
        let config = self
            .layout
            .redis_dir
            .join(format!("{}.conf", site.site_user.as_str()));
        Ok(same(config, render_config(site, memory, &self.settings())?)
            && same(
                self.layout.unit_dir.join(unit_name(&site.site_user)),
                render_unit(&self.layout, site, memory)?,
            ))
    }

    /// Redis has no config test of its own, so a config it cannot start with
    /// is caught by the restart and rolled back.
    pub async fn apply(&self, site: &Site, memory: RedisMemory) -> Result<(), ApplyError> {
        let config_text = render_config(site, memory, &self.settings())?;
        let unit_text = render_unit(&self.layout, site, memory)?;
        let _guard = self.lock.lock().await;
        let user = site.site_user.as_str();
        let unit = unit_name(&site.site_user);
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        fs::create_dir_all(&self.layout.redis_dir)?;

        let config = StagedFile::write(
            self.layout.redis_dir.join(format!("{user}.conf")),
            self.layout.redis_dir.join(format!("{user}.conf.tmp")),
            &config_text,
        )?;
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
            config,
            staged_unit,
        )
        .await
    }

    pub async fn remove(&self, site_user: &SiteUser) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let unit = unit_name(site_user);
        let config = self
            .layout
            .redis_dir
            .join(format!("{}.conf", site_user.as_str()));
        // Nothing installed: a server without Redis must not be asked about it.
        if !self.layout.unit_dir.join(&unit).try_exists()? && !config.try_exists()? {
            return Ok(());
        }
        systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &config).await
    }
}

#[cfg(test)]
mod tests;
