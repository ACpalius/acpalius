//! The per-site cage: Linux account, directories, PHP-FPM pool and a hardened
//! systemd unit.

use sqlx::sqlite::SqlitePool;
use std::fs;
use std::sync::Arc;

use acpalius_core::isolation::Isolation;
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
    tasks_max: u32,
    slice: &'a str,
}

/// The cage of a whole site: the limits of everything it runs, together.
#[derive(Template)]
#[template(path = "systemd/site.slice", escape = "none")]
struct SliceTemplate<'a> {
    id: i64,
    user: &'a str,
    memory_high_mb: u32,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    tasks_max: u32,
    io_weight: u32,
    io_directives: &'a str,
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

/// The slice of a site. It is named by the site's number: a user name may
/// hold dashes, and in a slice name every dash is a level of nesting.
pub fn slice_name(id: SiteId) -> String {
    format!("acpalius-cage-{}.slice", id.get())
}

/// A block device the way `findmnt` prints it, or nothing: the text goes into
/// a unit file, so only what a device path is made of gets through.
pub fn clean_device(text: &str) -> Option<&str> {
    let text = text.trim();
    let name = text.strip_prefix("/dev/")?;
    let fine = !name.is_empty()
        && name.len() <= 64
        && !text.contains("..")
        && !text.contains("//")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.' | b':'));
    fine.then_some(text)
}

/// The disk speed lines of the slice. Without a device the speed cannot be
/// limited; the disk share (`IOWeight`) does not need one.
fn io_directives(isolation: Isolation, device: Option<&str>) -> String {
    let Some(device) = device.and_then(clean_device) else {
        return String::new();
    };
    let mut lines = String::new();
    if isolation.io_read_mbps() > 0 {
        lines.push_str(&format!(
            "IOReadBandwidthMax={device} {}M\n",
            isolation.io_read_mbps()
        ));
    }
    if isolation.io_write_mbps() > 0 {
        lines.push_str(&format!(
            "IOWriteBandwidthMax={device} {}M\n",
            isolation.io_write_mbps()
        ));
    }
    lines
}

fn pool_file(layout: &Layout, user: &SiteUser) -> String {
    format!("{}/{}.conf", layout.pool_dir.display(), user.as_str())
}

/// What the marker of a site's quota says: disk gigabytes, then files.
fn quota_marker_text(site: &Site) -> String {
    format!(
        "{}\n{}\n",
        site.limits.disk_limit_gb(),
        site.limits.isolation().inodes()
    )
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
        tasks_max: site.limits.isolation().tasks_max(),
        slice: &slice_name(site.id),
    }
    .render()?)
}

/// The slice of the site. `device` is where the sites live, for the disk speed.
pub fn render_slice(site: &Site, device: Option<&str>) -> Result<String, ApplyError> {
    let isolation = site.limits.isolation();
    Ok(SliceTemplate {
        id: site.id.get(),
        user: site.site_user.as_str(),
        memory_high_mb: crate::cage::memory_high(site.limits.memory_limit_mb()),
        memory_limit_mb: site.limits.memory_limit_mb(),
        cpu_quota_pct: site.limits.cpu_quota_pct(),
        tasks_max: isolation.tasks_max(),
        io_weight: isolation.io_weight(),
        io_directives: &io_directives(isolation, device),
    }
    .render()?)
}

pub fn render_pool(layout: &Layout, site: &Site, php: &PhpSettings) -> Result<String, ApplyError> {
    require_fpm(site)?;
    // Roughly 64 MB per worker unless the administrator chose, and always
    // fewer than the cage has processes for.
    let max_children = site
        .limits
        .isolation()
        .workers(site.limits.memory_limit_mb());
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
    /// The disk the sites are on, found when a limit needs it.
    device: tokio::sync::OnceCell<Option<String>>,
}

impl<R: CommandRunner> CageProvisioner<R> {
    pub fn new(layout: Arc<Layout>, runner: Arc<R>, pool: SqlitePool) -> Self {
        Self {
            layout,
            runner,
            pool,
            lock: Mutex::new(()),
            device: tokio::sync::OnceCell::new(),
        }
    }

    /// Where the sites live, as a block device, or nothing when that cannot be
    /// told. Asked once: the disks of a server do not change while it runs.
    async fn io_device(&self) -> Option<String> {
        self.device
            .get_or_init(|| async {
                let output = self
                    .runner
                    .run(
                        "findmnt",
                        &["-n", "-o", "SOURCE", "--target", &self.layout.sites_root],
                    )
                    .await
                    .ok()
                    .filter(|output| output.success)?;
                let source = output.stdout.lines().next().unwrap_or_default();
                clean_device(source).map(str::to_owned)
            })
            .await
            .clone()
    }

    /// Whether the installed pool and unit are what would be written now.
    pub async fn is_current(&self, site: &Site, php: &PhpSettings) -> Result<bool, ApplyError> {
        let device = if site.limits.isolation().limits_disk_speed() {
            self.io_device().await
        } else {
            None
        };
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
            self.layout.unit_dir.join(slice_name(site.id)),
            render_slice(site, device.as_deref())?,
        ) && (!quotas_active(&self.layout)
            || same(
                quota_marker(&self.layout, &site.site_user),
                quota_marker_text(site),
            )))
    }

    /// Sets the disk quota of the site's account. The marker says it was set,
    /// so it is written only then.
    pub async fn apply_quota(&self, site: &Site) -> Result<(), ApplyError> {
        let user = site.site_user.as_str();
        let blocks = (u64::from(site.limits.disk_limit_gb()) * 1_048_576).to_string();
        let files = site.limits.isolation().inodes().to_string();
        let applied = if quotas_active(&self.layout) {
            self.set_quota(&[
                "-u",
                user,
                &blocks,
                &blocks,
                &files,
                &files,
                &self.layout.sites_root,
            ])
            .await?
        } else {
            // The watchdog tells the administrator.
            tracing::warn!(site_id = %site.id, "no user quotas; the disk limit is not enforced");
            false
        };
        let marker = quota_marker(&self.layout, &site.site_user);
        if !applied {
            return Ok(crate::atomic::remove_if_exists(&marker)?);
        }
        fs::create_dir_all(&self.layout.quota_dir)?;
        let mut marker_tmp = marker.clone().into_os_string();
        marker_tmp.push(".tmp");
        StagedFile::write(marker, marker_tmp.into(), &quota_marker_text(site))?
            .commit()?
            .discard()?;
        Ok(())
    }

    /// Ensures account and directories, installs pool and unit, then enables
    /// and restarts the service. A failure restores the previous files.
    pub async fn apply(&self, site: &Site, php: &PhpSettings) -> Result<(), ApplyError> {
        // A static site and a proxy run no PHP: they get an account and a
        // folder, and no pool or service.
        // The disk is looked up only when a limit needs it.
        let device = if site.limits.isolation().limits_disk_speed() {
            let device = self.io_device().await;
            if device.is_none() {
                tracing::warn!(site_id = %site.id, "the disk of the sites is unknown; its speed is not limited");
            }
            device
        } else {
            None
        };
        let php_text = if site.kind.runs_php() {
            Some((
                render_pool(&self.layout, site, php)?,
                render_unit(&self.layout, site)?,
                render_slice(site, device.as_deref())?,
            ))
        } else {
            None
        };
        let _guard = self.lock.lock().await;
        account::ensure(self.runner.as_ref(), &self.layout, &self.pool, site).await?;

        let unit = unit_name(&site.site_user);
        let staged = match &php_text {
            Some((pool_text, unit_text, slice_text)) => Some(
                self.stage_php(site, &unit, pool_text, unit_text, slice_text)
                    .await?,
            ),
            None => None,
        };

        self.apply_quota(site).await?;

        match staged {
            Some((staged_pool, staged_unit, staged_slice)) => {
                // The slice goes in first: the service names it.
                systemd::install(
                    self.runner.as_ref(),
                    &self.layout,
                    &unit,
                    staged_pool,
                    staged_unit,
                    Some(staged_slice),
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
        slice_text: &str,
    ) -> Result<(StagedFile, StagedFile, StagedFile), ApplyError> {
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
        let slice = slice_name(site.id);
        let staged_slice = StagedFile::write(
            self.layout.unit_dir.join(&slice),
            stage_dir.join(&slice),
            slice_text,
        )?;
        let slice_path = staged_slice.path().display().to_string();
        check(
            self.runner.as_ref(),
            "systemd-analyze",
            &["verify", "--recursive-errors=no", &slice_path],
        )
        .await?;
        Ok((staged_pool, staged_unit, staged_slice))
    }

    /// `setquota`. The disk can be mounted with `usrquota` while the kernel has
    /// the quotas switched off (their file format missing from the kernel, say):
    /// that is the same as having no quotas, not a reason to fail the site.
    async fn set_quota(&self, args: &[&str]) -> Result<bool, ApplyError> {
        let output = self.runner.run("setquota", args).await?;
        if output.success {
            return Ok(true);
        }
        let text = output.stderr.to_lowercase();
        if text.contains("no quota enabled") || text.contains("quota not enabled") {
            tracing::warn!("user quotas are not switched on; the disk limit is not enforced");
            return Ok(false);
        }
        Err(ApplyError::Rejected {
            tool: "setquota".to_owned(),
            output: output.stderr.chars().take(2_000).collect(),
        })
    }

    /// Stops the service and removes the unit, pool, directories and account.
    /// Safe to repeat after a failure.
    pub async fn remove(&self, id: SiteId, site_user: &SiteUser) -> Result<(), ApplyError> {
        let _guard = self.lock.lock().await;
        let user = site_user.as_str();
        let unit = unit_name(site_user);
        let marker = quota_marker(&self.layout, site_user);
        if marker.try_exists()? {
            if quotas_active(&self.layout) {
                self.set_quota(&["-u", user, "0", "0", "0", "0", &self.layout.sites_root])
                    .await?;
            }
            crate::atomic::remove_if_exists(&marker)?;
        }
        let pool_file = self.layout.pool_dir.join(format!("{user}.conf"));
        // Before the reload that `uninstall` ends with, so that it forgets the slice too.
        let slice = self.layout.unit_dir.join(slice_name(id));
        crate::atomic::remove_if_exists(&slice)?;
        let mut backup = slice.into_os_string();
        backup.push(".bak");
        crate::atomic::remove_if_exists(backup.as_ref())?;
        systemd::uninstall(self.runner.as_ref(), &self.layout, &unit, &pool_file).await?;
        account::remove(self.runner.as_ref(), &self.layout, id, site_user).await
    }
}

#[cfg(test)]
mod tests;
