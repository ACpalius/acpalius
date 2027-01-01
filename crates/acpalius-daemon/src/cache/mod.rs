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
    sessions: bool,
}

#[derive(Template)]
#[template(path = "systemd/redis-site.service", escape = "none")]
struct UnitTemplate<'a> {
    user: &'a str,
    config_file: &'a str,
    memory_high_mb: u32,
    memory_max_mb: u32,
    cpu_quota_pct: u32,
    sessions: bool,
}

#[derive(Template)]
#[template(path = "systemd/memcached-site.service", escape = "none")]
struct MemcachedUnit<'a> {
    user: &'a str,
    memory_mb: u32,
    memory_high_mb: u32,
    memory_max_mb: u32,
    cpu_quota_pct: u32,
}

pub fn memcached_unit_name(site_user: &SiteUser) -> String {
    format!("acpalius-memcached-{}.service", site_user.as_str())
}

fn memcached_unit(site: &Site, memory_mb: u32) -> Result<String, ApplyError> {
    let memory_max_mb = memory_mb * 3 / 2 + 32;
    Ok(MemcachedUnit {
        user: site.site_user.as_str(),
        memory_mb,
        memory_high_mb: crate::cage::memory_high(memory_max_mb),
        memory_max_mb,
        cpu_quota_pct: site.limits.cpu_quota_pct(),
    }
    .render()?)
}

/// What the second instance may hold; sessions are small.
const SESSIONS_MB: u32 = 32;

pub fn unit_name(site_user: &SiteUser) -> String {
    format!("acpalius-redis-{}.service", site_user.as_str())
}

pub fn sessions_unit_name(site_user: &SiteUser) -> String {
    format!("acpalius-sessions-{}.service", site_user.as_str())
}

pub fn render_config(
    site: &Site,
    memory: RedisMemory,
    settings: &RedisSettings,
) -> Result<String, ApplyError> {
    config_of(site, memory, settings, false)
}

fn config_of(
    site: &Site,
    memory: RedisMemory,
    settings: &RedisSettings,
    sessions: bool,
) -> Result<String, ApplyError> {
    let socket = if sessions {
        site.id.sessions_socket(&site.site_user)
    } else {
        site.id.redis_socket(&site.site_user)
    };
    Ok(ConfigTemplate {
        user: site.site_user.as_str(),
        socket: &socket,
        memory_mb: if sessions { SESSIONS_MB } else { memory.get() },
        settings,
        tweak_lines: settings.tweaks().lines(Service::Redis, Place::Anywhere),
        sessions,
    }
    .render()?)
}

pub fn render_unit(
    layout: &Layout,
    site: &Site,
    memory: RedisMemory,
) -> Result<String, ApplyError> {
    unit_of(layout, site, memory, false)
}

fn config_name(site_user: &SiteUser, sessions: bool) -> String {
    let suffix = if sessions { ".sessions" } else { "" };
    format!("{}{suffix}.conf", site_user.as_str())
}

fn unit_of(
    layout: &Layout,
    site: &Site,
    memory: RedisMemory,
    sessions: bool,
) -> Result<String, ApplyError> {
    let config = layout
        .redis_dir
        .join(config_name(&site.site_user, sessions));
    // `maxmemory` bounds the data only; the server needs room of its own.
    let data_mb = if sessions { SESSIONS_MB } else { memory.get() };
    let memory_max_mb = data_mb * 3 / 2 + 32;
    Ok(UnitTemplate {
        user: site.site_user.as_str(),
        config_file: &config.display().to_string(),
        memory_high_mb: crate::cage::memory_high(memory_max_mb),
        memory_max_mb,
        cpu_quota_pct: site.limits.cpu_quota_pct(),
        sessions,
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
        for (sessions, unit) in instances(&site.site_user) {
            let config = self
                .layout
                .redis_dir
                .join(config_name(&site.site_user, sessions));
            let wanted = config_of(site, memory, &self.settings(), sessions)?;
            let unit = self.layout.unit_dir.join(unit);
            if !same(config, wanted) || !same(unit, unit_of(&self.layout, site, memory, sessions)?)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Redis has no config test of its own, so a config it cannot start with
    /// is caught by the restart and rolled back.
    pub async fn apply(&self, site: &Site, memory: RedisMemory) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        for (sessions, unit) in instances(&site.site_user) {
            self.apply_one(site, memory, sessions, &unit).await?;
        }
        Ok(())
    }

    async fn apply_one(
        &self,
        site: &Site,
        memory: RedisMemory,
        sessions: bool,
        unit: &str,
    ) -> Result<(), ApplyError> {
        let config_text = config_of(site, memory, &self.settings(), sessions)?;
        let unit_text = unit_of(&self.layout, site, memory, sessions)?;
        let name = config_name(&site.site_user, sessions);
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        fs::create_dir_all(&self.layout.redis_dir)?;

        let config = StagedFile::write(
            self.layout.redis_dir.join(&name),
            self.layout.redis_dir.join(format!("{name}.tmp")),
            &config_text,
        )?;
        let staged_unit = StagedFile::write(
            self.layout.unit_dir.join(unit),
            stage_dir.join(unit),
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
            unit,
            config,
            staged_unit,
            None,
        )
        .await
    }

    /// Whether the site's Memcached unit is what would be written now.
    pub fn memcached_is_current(&self, site: &Site, memory_mb: u32) -> Result<bool, ApplyError> {
        let path = self
            .layout
            .unit_dir
            .join(memcached_unit_name(&site.site_user));
        let wanted = memcached_unit(site, memory_mb)?;
        Ok(fs::read_to_string(path).is_ok_and(|found| found == wanted))
    }

    /// A server set up without Redis has no Memcached either.
    pub fn memcached_installed(&self) -> bool {
        self.layout.root.join("usr/bin/memcached").is_file()
    }

    /// Memcached takes everything on its command line: the unit is the config.
    pub async fn apply_memcached(&self, site: &Site, memory_mb: u32) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let unit = memcached_unit_name(&site.site_user);
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        let staged = StagedFile::write(
            self.layout.unit_dir.join(&unit),
            stage_dir.join(&unit),
            &memcached_unit(site, memory_mb)?,
        )?;
        let path = staged.path().display().to_string();
        check(
            self.runner.as_ref(),
            "systemd-analyze",
            &["verify", "--recursive-errors=no", &path],
        )
        .await?;
        systemd::install_unit(self.runner.as_ref(), &self.layout, &unit, staged).await
    }

    pub async fn remove_memcached(&self, site_user: &SiteUser) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let unit = memcached_unit_name(site_user);
        let path = self.layout.unit_dir.join(&unit);
        if !path.try_exists()? {
            return Ok(());
        }
        systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &path).await
    }

    pub async fn remove(&self, site_user: &SiteUser) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        for (sessions, unit) in instances(site_user) {
            let config = self.layout.redis_dir.join(config_name(site_user, sessions));
            // Nothing installed: a server without Redis must not be asked about it.
            if !self.layout.unit_dir.join(&unit).try_exists()? && !config.try_exists()? {
                continue;
            }
            systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &config).await?;
        }
        // The next owner of the name starts with no sessions.
        let kept = self
            .layout
            .root
            .join("var/lib/acpalius-sessions")
            .join(site_user.as_str());
        match fs::remove_dir_all(kept) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// The cache and the session store of a site.
fn instances(site_user: &SiteUser) -> [(bool, String); 2] {
    [
        (false, unit_name(site_user)),
        (true, sessions_unit_name(site_user)),
    ]
}

#[cfg(test)]
mod tests;
