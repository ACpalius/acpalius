//! A Redis server per site: its own user, config, socket and cgroup. There is
//! no TCP port and no shared instance.

use std::fs;
use std::sync::Arc;

use acpalius_core::models::{RedisMemory, Site};
use acpalius_core::validation::SiteId;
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
}

#[derive(Template)]
#[template(path = "systemd/redis-site.service", escape = "none")]
struct UnitTemplate<'a> {
    user: &'a str,
    config_file: &'a str,
    memory_max_mb: u32,
    cpu_quota_pct: u32,
}

pub fn unit_name(id: SiteId) -> String {
    format!("acpalius-redis-{}.service", id.user_name())
}

pub fn render_config(site: &Site, memory: RedisMemory) -> Result<String, ApplyError> {
    Ok(ConfigTemplate {
        user: &site.id.user_name(),
        socket: &site.id.redis_socket(),
        memory_mb: memory.get(),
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
        .join(format!("{}.conf", site.id.user_name()));
    Ok(UnitTemplate {
        user: &site.id.user_name(),
        config_file: &config.display().to_string(),
        // `maxmemory` bounds the data only; the server needs room of its own.
        memory_max_mb: memory.get() * 3 / 2 + 32,
        cpu_quota_pct: site.limits.cpu_quota_pct(),
    }
    .render()?)
}

pub struct RedisProvisioner<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    lock: Mutex<()>,
}

impl<R: CommandRunner> RedisProvisioner<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(()),
        }
    }

    /// Redis has no config test of its own, so a config it cannot start with
    /// is caught by the restart and rolled back.
    pub async fn apply(&self, site: &Site, memory: RedisMemory) -> Result<(), ApplyError> {
        let config_text = render_config(site, memory)?;
        let unit_text = render_unit(&self.layout, site, memory)?;
        let _guard = self.lock.lock().await;
        let user = site.id.user_name();
        let unit = unit_name(site.id);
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

    pub async fn remove(&self, id: SiteId) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let unit = unit_name(id);
        let config = self
            .layout
            .redis_dir
            .join(format!("{}.conf", id.user_name()));
        // Nothing installed: a server without Redis must not be asked about it.
        if !self.layout.unit_dir.join(&unit).try_exists()? && !config.try_exists()? {
            return Ok(());
        }
        systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &config).await
    }
}

#[cfg(test)]
mod tests;
