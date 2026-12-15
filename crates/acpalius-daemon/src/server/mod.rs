//! Server-wide configuration: OpenResty main config, SFTP chroot rules and the
//! failure notification unit.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use askama::Template;
use tokio::sync::Mutex;

use acpalius_core::service_settings::OpenrestySettings;
use acpalius_core::tweaks::{Place, Service};
use acpalius_core::validation::SiteUser;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::system::CommandRunner;
use crate::webserver::{ApplyError, RELOAD_OPENRESTY, activate, check};

pub const NOTIFY_UNIT: &str = "acpalius-notify@.service";
/// Privilege separation directory, required even by `sshd -t`.
const SSHD_RUN_DIR: &str = "/run/sshd";

#[derive(Template)]
#[template(path = "openresty/nginx.conf", escape = "none")]
struct OpenRestyTemplate<'a> {
    web_user: &'a str,
    log_root: &'a str,
    vhost_dir: &'a str,
    panel_dir: &'a str,
    site_limits_map: &'a str,
    settings: &'a OpenrestySettings,
    main_lines: Vec<String>,
    events_lines: Vec<String>,
    http_lines: Vec<String>,
}

#[derive(Template)]
#[template(path = "ssh/sftp-chroot.conf", escape = "none")]
struct SshdTemplate<'a> {
    sites_root: &'a str,
    ssh_keys_dir: &'a str,
    site_users: &'a str,
}

#[derive(Template)]
#[template(path = "systemd/acpalius-notify@.service", escape = "none")]
struct NotifyTemplate;

pub fn render_openresty(
    layout: &Layout,
    settings: &OpenrestySettings,
) -> Result<String, ApplyError> {
    Ok(OpenRestyTemplate {
        web_user: &layout.web_user,
        log_root: &layout.log_root,
        vhost_dir: &layout.vhost_dir.display().to_string(),
        panel_dir: &layout.panel_dir.display().to_string(),
        site_limits_map: &layout.site_limits_map.display().to_string(),
        settings,
        main_lines: settings.tweaks().lines(Service::Openresty, Place::Main),
        events_lines: settings.tweaks().lines(Service::Openresty, Place::Events),
        http_lines: settings.tweaks().lines(Service::Openresty, Place::Http),
    }
    .render()?)
}

pub fn render_sshd(layout: &Layout, users: &[SiteUser]) -> Result<String, ApplyError> {
    let site_users = users
        .iter()
        .map(SiteUser::as_str)
        .collect::<Vec<_>>()
        .join(",");
    Ok(SshdTemplate {
        sites_root: &layout.sites_root,
        ssh_keys_dir: &layout.ssh_keys_dir.display().to_string(),
        site_users: &site_users,
    }
    .render()?)
}

pub fn render_notify_unit() -> Result<String, ApplyError> {
    Ok(NotifyTemplate.render()?)
}

/// `<path>.tmp`, outside every `*.conf` glob.
fn staged_path(path: &std::path::Path) -> PathBuf {
    let mut name = path.to_path_buf().into_os_string();
    name.push(".tmp");
    PathBuf::from(name)
}

pub struct ServerConfigurator<R> {
    layout: Arc<Layout>,
    runner: Arc<R>,
    /// Serializes the changes and holds the OpenResty settings in force.
    lock: Mutex<OpenrestySettings>,
}

impl<R: CommandRunner> ServerConfigurator<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            layout,
            runner,
            lock: Mutex::new(OpenrestySettings::default()),
        }
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Each file is tested and swapped in on its own; a failure stops there
    /// and leaves that service on its previous configuration.
    pub async fn apply(&self, users: &[SiteUser]) -> Result<(), ApplyError> {
        let guard = self.lock.lock().await;
        self.directories().await?;
        self.notify_unit().await?;
        self.openresty(&guard).await?;
        self.sshd(users).await
    }

    /// What the next [`apply`](Self::apply) writes, without writing it.
    pub async fn use_openresty_settings(&self, settings: OpenrestySettings) {
        *self.lock.lock().await = settings;
    }

    /// Writes the main configuration with `settings`; they are kept only if
    /// OpenResty accepted them.
    pub async fn set_openresty_settings(
        &self,
        settings: OpenrestySettings,
    ) -> Result<(), ApplyError> {
        let mut guard = self.lock.lock().await;
        self.openresty(&settings).await?;
        *guard = settings;
        Ok(())
    }

    pub async fn apply_site_users(&self, users: &[SiteUser]) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        self.sshd(users).await
    }

    async fn directories(&self) -> Result<(), ApplyError> {
        let layout = &self.layout;
        for dir in [
            &layout.vhost_dir,
            &layout.pool_dir,
            &layout.ssh_keys_dir,
            &layout.base_dir,
            &layout.access_dir,
            &layout.panel_dir,
            &layout.quota_dir,
            &layout.logrotate_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        if let Some(parent) = layout.site_limits_map.parent() {
            fs::create_dir_all(parent)?;
        }
        if !layout.site_limits_map.try_exists()? {
            StagedFile::write(
                layout.site_limits_map.clone(),
                staged_path(&layout.site_limits_map),
                "",
            )?
            .commit()?
            .discard()?;
        }
        fs::create_dir_all(&layout.log_root)?;

        let pool_dir = layout.pool_dir.display().to_string();
        let keys_dir = layout.ssh_keys_dir.display().to_string();
        let quota_dir = layout.quota_dir.display().to_string();
        // The sites root is the system's `/home` and keeps its mode. Site users
        // must not read each other's web logs.
        for (mode, dirs) in [
            ("0755", vec![pool_dir.as_str(), keys_dir.as_str()]),
            ("0750", vec![quota_dir.as_str()]),
            ("0750", vec![layout.log_root.as_str()]),
        ] {
            let mut args = vec!["-d", "-o", "root", "-g", "root", "-m", mode];
            args.extend(dirs);
            check(self.runner.as_ref(), "install", &args).await?;
        }
        // On log rotation the workers reopen their files by path, so they
        // need to pass through, though not to list.
        let pass = format!("u:{}:x", layout.web_user);
        check(
            self.runner.as_ref(),
            "setfacl",
            &["-m", &pass, &layout.log_root],
        )
        .await?;
        Ok(())
    }

    async fn notify_unit(&self) -> Result<(), ApplyError> {
        let text = render_notify_unit()?;
        let stage_dir = self.layout.unit_dir.join(".acpalius-stage");
        fs::create_dir_all(&stage_dir)?;
        let staged = StagedFile::write(
            self.layout.unit_dir.join(NOTIFY_UNIT),
            stage_dir.join(NOTIFY_UNIT),
            &text,
        )?;
        let path = staged.path().display().to_string();
        check(
            self.runner.as_ref(),
            "systemd-analyze",
            &["verify", "--recursive-errors=no", &path],
        )
        .await?;
        let committed = staged.commit()?;
        activate(self.runner.as_ref(), &["daemon-reload"], vec![committed]).await
    }

    async fn openresty(&self, settings: &OpenrestySettings) -> Result<(), ApplyError> {
        let text = render_openresty(&self.layout, settings)?;
        let target = self.layout.openresty_conf.clone();
        let staged = StagedFile::write(target.clone(), staged_path(&target), &text)?;
        let path = staged.path().display().to_string();
        check(self.runner.as_ref(), "openresty", &["-t", "-c", &path]).await?;
        let committed = staged.commit()?;
        activate(self.runner.as_ref(), RELOAD_OPENRESTY, vec![committed]).await
    }

    async fn sshd(&self, users: &[SiteUser]) -> Result<(), ApplyError> {
        let text = render_sshd(&self.layout, users)?;
        let target = self.layout.sshd_dropin.clone();
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        check(
            self.runner.as_ref(),
            "install",
            &["-d", "-o", "root", "-g", "root", "-m", "0755", SSHD_RUN_DIR],
        )
        .await?;
        let staged = StagedFile::write(target.clone(), staged_path(&target), &text)?;
        let path = staged.path().display().to_string();
        check(self.runner.as_ref(), "sshd", &["-t", "-f", &path]).await?;
        let committed = staged.commit()?;
        // The drop-in alone parsed; now test it as part of the whole config.
        if let Err(error) = check(self.runner.as_ref(), "sshd", &["-t"]).await {
            committed.rollback()?;
            return Err(error);
        }
        // An inactive (socket activated) sshd reads the new file when it starts.
        activate(
            self.runner.as_ref(),
            &["try-reload-or-restart", "ssh"],
            vec![committed],
        )
        .await
    }
}

#[cfg(test)]
mod tests;
